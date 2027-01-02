#!/usr/bin/env python3
"""SC7Vitals' independent adaptation of SC7Rack's Wayland session and Files launcher.

The parent owns only its own child handles and fresh runtime directory. No
scanning user processes, guessing display names or changing the host environment.
"""
import contextlib
import fcntl
import json
import stat
import os
from pathlib import Path
import selectors
import signal
import socket
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
BIN = HERE if (HERE / 'sway').is_file() else HERE.parent / 'target' / 'workspace'
FILES = 'com.system76.CosmicFiles'
VITALS = 'dev.sc7labs.vitals'
BRIDGE_READY = b'SC7 Rack Clipboard Bridge connected ('


def walk(node):
    yield node
    for child in node.get('nodes', []) + node.get('floating_nodes', []):
        yield from walk(child)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


class Workspace:
    def __init__(self, runtime):
        self.runtime = runtime
        self.host = dict(os.environ)
        self.host.pop("WAYLAND_SOCKET", None)
        self.children = []
        self.files = []
        self.client = None
        self.sway = None
        self.ipc = None
        self.display = None
        self.bridge = None
        self.connect_until = None
        self.pending = b''
        self.selector = selectors.DefaultSelector()
        self.control = None

    def spawn(self, argv, **kwargs):
        child = subprocess.Popen(argv, **kwargs)
        self.children.append(child)
        return child

    def close(self):
        for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            signal.signal(sig, signal.SIG_IGN)
        self.selector.close()
        for child in reversed(self.children):
            stop(child)

    def ipc_call(self, *args):
        # Always select the private socket. Never fall through to host SWAYSOCK.
        result = subprocess.run([BIN / 'swaymsg', '-r', '-s', str(self.ipc), *args],
                                capture_output=True, timeout=3)
        if result.returncode:
            raise RuntimeError("Private compositor rejected a layout command")
        return json.loads(result.stdout)

    def wait_for(self, condition):
        deadline = time.monotonic() + 15
        while self.sway.poll() is None and (self.client is None or self.client.poll() is None):
            found = condition()
            if found:
                return found
            if time.monotonic() > deadline:
                raise RuntimeError("Timed out arranging the four workspace panes")
            time.sleep(.035)
        raise RuntimeError("Workspace closed during startup")

    def wait_view(self, pid, title=None):
        def find():
            for node in walk(self.ipc_call('-t', 'get_tree')):
                if node.get('pid') == pid and (title is None or node.get('name') == title):
                    return node['id']
        return self.wait_for(find)

    def compositor(self):
        host = Path(self.host['XDG_RUNTIME_DIR']) / self.host['WAYLAND_DISPLAY']
        if not host.is_socket():
            raise RuntimeError("The host Wayland display is unavailable")
        self.host_display = host
        env = dict(self.host, WAYLAND_DISPLAY=str(host), XDG_RUNTIME_DIR=str(self.runtime),
                   WLR_BACKENDS='wayland', WLR_LIBINPUT_NO_DEVICES='1', WLR_WL_OUTPUTS='1',
                   WLR_RENDERER=self.host.get('SC7_VITALS_RENDERER', 'pixman'),
                   SC7_APP_ID=VITALS, SC7_APP_TITLE='SC7Vitals')
        for key in ('SWAYSOCK', 'I3SOCK', 'DISPLAY', 'LD_LIBRARY_PATH'):
            env.pop(key, None)
        command = [BIN / 'sway', '--config', HERE / 'config']
        version = Path('/proc/driver/nvidia/version')
        if version.exists() and 'NVIDIA UNIX Open Kernel Module' in version.read_text():
            command.append('--unsupported-gpu')
            env['WLR_EGL_NO_MODIFIERS'] = '0'
        else:
            env['WLR_EGL_NO_MODIFIERS'] = '1'
        diagnostics = None if self.host.get('SC7_VITALS_DEBUG') == '1' else subprocess.DEVNULL
        self.sway = self.spawn(command, env=env, cwd=Path.home(), stderr=diagnostics)
        self.ipc = self.runtime / f'sway-ipc.{os.getuid()}.{self.sway.pid}.sock'
        self.wait_for(self.ipc.is_socket)
        self.display = self.wait_for(lambda: next(
            (p for p in self.runtime.glob('wayland-*') if p.is_socket()), None))
        self.wait_for(lambda: self.ipc_call('-t', 'get_outputs'))
        self.host.pop('XDG_ACTIVATION_TOKEN', None)

    def notify(self, message):
        self.client.stdin.write(message + b'\n')
        self.client.stdin.flush()

    def stop_bridge(self):
        if self.bridge is not None:
            self.selector.unregister(self.bridge.stdout)
            stop(self.bridge)
            self.bridge.stdout.close()
            self.bridge = None
        self.connect_until = None

    def bridge_error(self):
        self.stop_bridge()
        self.notify(b'clipboard error')

    def set_clipboard(self, enabled):
        if not enabled:
            self.stop_bridge()
            self.notify(b'clipboard off')
            return
        if self.host.get('SC7_VITALS_NO_CLIPBOARD') == '1':
            self.notify(b'clipboard error')
            return
        if self.bridge is not None:
            if self.bridge.poll() is None:
                if self.connect_until is None:
                    self.notify(b'clipboard on')
                return
            self.stop_bridge()
        bridge = None
        try:
            # Rack emits its connection banner only after binding both seats.
            # Keep stdout private and discard all per-offer diagnostics.
            bridge = self.spawn([BIN / 'clipboard-bridge', '--host', self.host_display,
                                 '--nested', self.display, '--debug'], env=self.host,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL)
            self.selector.register(bridge.stdout, selectors.EVENT_READ)
        except OSError:
            if bridge is not None:
                stop(bridge)
                bridge.stdout.close()
            self.notify(b'clipboard error')
            return
        self.bridge = bridge
        self.banner = b''
        self.connect_until = time.monotonic() + 7

    def bridge_event(self, data):
        if not data:
            self.bridge_error()
        elif self.connect_until is not None:
            self.banner += data
            if self.banner.startswith(BRIDGE_READY):
                self.banner = b''
                self.connect_until = None
                self.notify(b'clipboard on')
            elif not BRIDGE_READY.startswith(self.banner):
                self.bridge_error()

    def commands(self, data):
        # Pipe reads need not match line boundaries. Only exact commands
        # count. Keep invalid overlong fragments invalid with bounded memory.
        lines = (self.pending + data).split(b'\n')
        self.pending = lines.pop()[:64]
        for line in lines:
            if line == b'files':
                self.focus_files()
            elif line in (b'clipboard on', b'clipboard off'):
                self.set_clipboard(line == b'clipboard on')

    def launch_files(self, directory):
        # As in sc7-rack-files, only Files consumes the connected socket.
        # Files' subprocesses inherit the real host display, bus, PATH and opener.
        child = self.spawn([sys.executable, '-I', __file__, '--files', self.display,
                            directory], cwd=directory, env=self.host,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.files.append(child)
        return child

    def arrange(self, argv):
        self.compositor()
        env = dict(self.host, WAYLAND_DISPLAY=str(self.display), SWAYSOCK=str(self.ipc),
                   GDK_BACKEND='wayland', SC7_VITALS_INNER='1',
                   SC7_VITALS_PARENT=self.host['WAYLAND_DISPLAY'])
        if 'SWAYSOCK' in self.host:
            env['SC7_VITALS_PARENT_IPC'] = self.host['SWAYSOCK']
        self.client = self.spawn(argv, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        top = self.wait_view(self.client.pid, 'SC7Vitals')
        self.ipc_call(f'[con_id={top}] focus; split h')
        folder = Path(self.host.get('SC7_VITALS_FILES_PATH', '~')).expanduser()
        self.folder = folder if folder.is_absolute() and folder.is_dir() else Path.home()
        files = self.wait_view(self.launch_files(self.folder).pid)
        self.ipc_call(f'[con_id={top}] focus; split v')
        self.notify(b'system')
        self.wait_view(self.client.pid, 'SC7Vitals System')
        self.ipc_call(f'[con_id={files}] focus; split v')
        self.notify(b'resources')
        self.bottom = self.wait_view(self.client.pid, 'SC7Vitals Resources')
        # Sway divides the space remaining after gaps exactly in half.
        self.ipc_call(f'[con_id={top}] focus')
        self.notify(b'ready')

    def focus_files(self):
        candidates = [n for n in walk(self.ipc_call('-t', 'get_tree'))
                      if n.get('app_id') == FILES]
        if candidates:
            self.ipc_call(f"[con_id={candidates[0]['id']}] focus")
        else:
            self.ipc_call(f'[con_id={self.bottom}] focus; split v')
            new = self.wait_view(self.launch_files(self.folder).pid)
            self.ipc_call(f'[con_id={new}] focus; move up')

    def supervise(self, clipboard=True):
        watcher = self.spawn([BIN / 'swaymsg', '-s', str(self.ipc), '-m', '-r', '-t',
                              'subscribe', '["output"]'], stdout=subprocess.PIPE)
        self.selector.register(watcher.stdout, selectors.EVENT_READ)
        self.selector.register(self.client.stdout, selectors.EVENT_READ)
        self.set_clipboard(clipboard and self.host.get('SC7_VITALS_NO_CLIPBOARD') != '1')
        while self.client.poll() is None and self.sway.poll() is None:
            timeout = 2
            if self.connect_until is not None:
                timeout = min(timeout, max(0, self.connect_until - time.monotonic()))
            for key, _ in self.selector.select(timeout=timeout):
                if key.fileobj == self.control:
                    actions = os.read(key.fd, 256)
                    if b'q' in actions:
                        return
                    if b's' in actions:
                        self.notify(b'settings')
                elif key.fileobj is watcher.stdout:
                    if not os.read(key.fd, 4096) or not self.ipc_call('-t', 'get_outputs'):
                        return
                elif key.fileobj is self.client.stdout:
                    data = os.read(key.fd, 4096)
                    if not data:
                        return
                    self.commands(data)
                elif self.bridge is not None and key.fileobj is self.bridge.stdout:
                    # A command above may have already replaced the old pipe.
                    self.bridge_event(os.read(key.fd, 4096))
            if self.connect_until is not None and time.monotonic() >= self.connect_until:
                self.bridge_error()
            self.children = [child for child in self.children if child.poll() is None]
            self.files = [child for child in self.files if child.poll() is None]


@contextlib.contextmanager
def primary(root, mode):
    """One owner per private runtime. Only fixed, single-byte actions cross the FIFO."""
    if mode == "independent":
        yield None
        return
    meta = root.lstat()
    if (not root.is_absolute() or not stat.S_ISDIR(meta.st_mode)
            or meta.st_uid != os.getuid() or meta.st_mode & 0o077):
        raise RuntimeError("A private, user-owned XDG_RUNTIME_DIR is required")
    path = root / 'dev.sc7labs.vitals.fifo'
    query = mode in ('--status', '--stop')
    if not query:
        with contextlib.suppress(FileExistsError):
            os.mkfifo(path, 0o600)
    try:
        fd = os.open(path, os.O_RDWR | os.O_NONBLOCK | os.O_NOFOLLOW | os.O_CLOEXEC)
    except FileNotFoundError:
        if not query:
            raise
        print("SC7Vitals primary workspace stopped")
        if mode == "--status":
            raise SystemExit(1)
        yield False
        return
    owner = False
    try:
        info = os.fstat(fd)
        if (not stat.S_ISFIFO(info.st_mode) or info.st_uid != os.getuid()
                or info.st_mode & 0o077 or info.st_nlink != 1):
            raise RuntimeError("Invalid workspace control FIFO")
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            if mode in ('--stop', '--settings'):
                os.write(fd, b'q' if mode == '--stop' else b's')
            print("SC7Vitals primary workspace " +
                  ("stop requested" if mode == '--stop' else "running"))
            yield False
            return
        if not os.path.samestat(info, path.lstat()):
            raise RuntimeError("Workspace changed during startup. Retry the launch.")
        owner = True
        if query:
            print("SC7Vitals primary workspace stopped")
            if mode == "--status":
                raise SystemExit(1)
            yield False
        else:
            yield fd
    finally:
        try:
            if owner:
                with contextlib.suppress(FileNotFoundError):
                    if os.path.samestat(info, path.lstat()):
                        path.unlink()
        finally:
            os.close(fd)


def main():
    if len(sys.argv) == 4 and sys.argv[1] == '--files':
        # Connect from the process that will become Files so Sway sees its PID.
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as conn:
            conn.connect(sys.argv[2])
            conn.set_inheritable(True)
            env = dict(os.environ, WAYLAND_SOCKET=str(conn.fileno()))
            os.execve('/usr/bin/cosmic-files', ['cosmic-files', sys.argv[3]], env)
    argv = sys.argv[1:]
    root = Path(os.environ.get('XDG_RUNTIME_DIR', ''))
    if argv in (['--status'], ['--stop']):
        with primary(root, argv[0]):
            return
    mode = '--settings' if '--settings' in argv else 'start'
    if argv[:1] == ['--independent']:
        mode = 'independent'
        argv = argv[1:]
    clipboard = argv[:1] != ['--no-clipboard']
    if not clipboard:
        argv = argv[1:]
    if not argv:
        raise RuntimeError("Missing SC7Vitals executable")
    if not all((BIN / name).is_file() for name in ('sway', 'swaymsg', 'libwlroots-0.20.so')):
        raise RuntimeError("Workspace files missing. Reinstall SC7Vitals or use --dashboard")
    if not os.environ.get('WAYLAND_DISPLAY') or not os.environ.get('XDG_RUNTIME_DIR'):
        raise RuntimeError("Launch from your Wayland desktop or use --dashboard")
    if not os.access('/usr/bin/cosmic-files', os.X_OK):
        raise RuntimeError("Install COSMIC Files for the four-pane workspace or use --dashboard")
    with primary(root, mode) as control:
        if control is False:
            return
        run_workspace(root, control, argv, clipboard)


def run_workspace(root, control, argv, clipboard):
    with tempfile.TemporaryDirectory(prefix='sc7-vitals-', dir=root) as runtime:
        workspace = Workspace(Path(runtime))
        def shutdown(*_):
            raise SystemExit(0)
        for signum in (signal.SIGHUP, signal.SIGTERM, signal.SIGINT):
            signal.signal(signum, shutdown)
        try:
            if control is not None:
                workspace.control = control
                workspace.selector.register(control, selectors.EVENT_READ)
            workspace.arrange(argv)
            workspace.supervise(clipboard)
        finally:
            workspace.close()


if __name__ == '__main__':
    try:
        main()
    except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"SC7Vitals workspace: {error}", file=sys.stderr)
        sys.exit(1)
