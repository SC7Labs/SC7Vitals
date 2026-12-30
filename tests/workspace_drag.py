#!/usr/bin/env python3
"""Verify document transfers across the four-pane workspace in a private Wayland seat."""

import argparse
import json
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import time

from workspace import ROOT, check_grid, poll, views

FILES = 'com.system76.CosmicFiles'
VITALS = 'dev.sc7labs.vitals'


def pointer_client(temp, xml, env):
    header = temp / 'virtual-pointer.h'
    source = temp / 'virtual-pointer.c'
    command = temp / 'private-pointer'
    for mode, path in [('client-header', header), ('private-code', source)]:
        subprocess.run(['wayland-scanner', mode, xml, path], env=env, check=True)
    flags = subprocess.check_output(['pkg-config', '--cflags', '--libs', 'wayland-client'],
                                    env=env, text=True)
    subprocess.run(['cc', '-Wall', '-Wextra', '-Werror', '-I', temp,
                    ROOT / 'tests/private_pointer.c', source, '-o', command, *shlex.split(flags)],
                   env=env, check=True)
    return command


def capture(app, env, folder, title, count):
    subprocess.run([app, '--dashboard', '--source', '', '--sample', str(count), '--record', folder],
                   env=env, check=True, timeout=15, stdout=subprocess.DEVNULL)
    file, = folder.glob('*.sc7vitals')
    assert len(json.loads(file.read_text())['frames']) == count
    return file.rename(folder / (title + ' Δ 50% #1.sc7vitals'))


def check_file(path, expected):
    for _ in range(60):
        if path.is_file() and path.read_bytes() == expected:
            return
        time.sleep(.05)
    raise AssertionError(f'Expected exact bytes in {path.name}, found {list(path.parent.glob("*"))}')


def test(args, tmp, build):
    home, runtime = tmp / 'home', tmp / 'run'
    docs = home / 'Documents'
    inside, outside = home / 'Embedded', home / 'Outer'
    for directory in [runtime, home / '.config', docs, inside, outside]:
        directory.mkdir(mode=0o700, parents=True)
    (home / '.config/user-dirs.dirs').write_text('XDG_DOCUMENTS_DIR="$HOME/Documents"\n')
    env = dict(HOME=str(home), XDG_RUNTIME_DIR=str(runtime), PATH='/usr/bin:/bin', LANG='C.UTF-8',
               XDG_SESSION_TYPE='wayland', GDK_BACKEND='wayland', LIBGL_ALWAYS_SOFTWARE='1',
               GIO_USE_VFS='local', GSETTINGS_BACKEND='memory', NO_AT_BRIDGE='1',
               DBUS_SESSION_BUS_ADDRESS=f'unix:path={tmp}/no-bus',
               WLR_BACKENDS='headless', WLR_RENDERER='pixman', WLR_HEADLESS_OUTPUTS='1',
               WLR_LIBINPUT_NO_DEVICES='1', SC7_VITALS_FILES_PATH=str(inside),
               SC7_VITALS_DEBUG='1')
    if args.without_bridge:
        env['SC7_VITALS_NO_CLIPBOARD'] = '1'

    pointer = pointer_client(build, args.xml, env)
    app = args.binary.resolve()
    embedded = capture(app, env, inside, 'Nested', 2)
    external = capture(app, env, outside, 'Outer', 1)
    initial, alternate = embedded.read_bytes(), external.read_bytes()
    cfg = tmp / 'sway.conf'
    cfg.write_text('xwayland disable\ndefault_border none\noutput * mode 2960x900\n')
    children = []

    def child(command, where=env, **kwargs):
        proc = subprocess.Popen(command, env=where, **kwargs)
        children.append(proc)
        return proc

    def sock(pattern):
        return poll(lambda: next((p for p in runtime.glob(pattern) if p.is_socket()), None), pattern)

    def ipc(where, message):
        subprocess.run(['swaymsg', message], env=where, check=True, timeout=3, stdout=subprocess.DEVNULL)

    def key(where, *keys):
        subprocess.run(['wtype', '-s', '150', *keys, '-s', '150'], env=where, check=True, timeout=4)

    def clipboard(source, destination, mime, data):
        encoded = data.encode()
        owner = child(['wl-copy', '--foreground', '--type', mime], source, stdin=subprocess.PIPE)
        owner.stdin.write(encoded)
        owner.stdin.close()

        def read(where):
            result = subprocess.run(['wl-paste', '-n', '--type', mime], env=where,
                                    timeout=2, capture_output=True)
            return result.stdout if result.returncode == 0 else None

        poll(lambda: read(source) == encoded, 'source clipboard')
        if args.without_bridge:
            time.sleep(.3)
            assert read(destination) is None
        else:
            poll(lambda: read(destination) == encoded, mime)
        subprocess.run(['wl-copy', '--clear'], env=source, check=True, timeout=3)
        poll(lambda: read(destination) is None, 'empty clipboard')
        print(mime, 'isolated' if args.without_bridge else 'mirrored and cleared', flush=True)

    def drag(gesture):
        subprocess.run(['wl-copy', '--clear'], env=env, check=True, timeout=3)
        time.sleep(.25)
        subprocess.run([pointer, str(server.pid), 'workspace-' + gesture],
                       env=env, check=True, timeout=5)
        time.sleep(.4)
        assert session.poll() is None, 'Workspace exited during drag'

    def transfer(source, destination, gesture, original):
        # These are disposable documents. Observe Files' native copy or move
        # decision, then restore the original folder layout for the next check.
        target = destination / source.name
        assert not target.exists()
        drag(gesture)
        check_file(target, original)
        if source.exists():
            check_file(source, original)
            target.rename(tmp / target.name)
            action = 'copy'
        else:
            target.rename(source)
            action = 'move'
        print(gesture, action, 'matched the original bytes', flush=True)
        time.sleep(.5)

    def replay_save(expected):
        output = docs / 'SC7Vitals'
        previous = set(output.glob('*.sc7vitals'))
        ipc(env, f"[con_id={outer['id']}] focus")
        ipc(inner, '[title="^SC7Vitals$"] focus')
        key(inner, '-M', 'ctrl', '-k', 's', '-m', 'ctrl')
        poll(lambda: any(v['name'] == 'Capture saved' for v in views(inner)), 'save dialog')
        saved, = set(output.glob('*.sc7vitals')) - previous
        check_file(saved, expected)
        return saved

    def dismiss():
        ipc(inner, '[title="^Capture saved$"] kill')
        poll(lambda: len(views(inner)) == 4, 'four panes after save')

    log = tmp / 'session.log'
    try:
        server = child(['sway', '-c', cfg], stderr=subprocess.DEVNULL)
        env.update(WAYLAND_DISPLAY=sock('wayland-*').name, SWAYSOCK=str(sock('sway-ipc*')))
        child([pointer, str(server.pid), 'seat'])
        child(['wtype', '-s', '55000'])
        time.sleep(.25)
        with log.open('wb') as out:
            session = child([app, '--workspace', '--hide-pids', embedded], stderr=out)
        inner = dict(env, WAYLAND_DISPLAY=str(sock('sc7-vitals-*/wayland-*')),
                     SWAYSOCK=str(sock('sc7-vitals-*/sway-ipc*')))
        poll(lambda: len(views(inner)) == 4, 'four panes')
        time.sleep(.5)
        outer, = views(env)
        assert outer['app_id'] == VITALS
        files = child(['/usr/bin/cosmic-files', outside], stderr=subprocess.DEVNULL)
        poll(lambda: len(views(env)) == 2, 'external Files')
        time.sleep(1)
        embedded_view = check_grid(views(inner))
        assert embedded_view['app_id'] == FILES
        other, = [v for v in views(env) if v['app_id'] == FILES]
        print('External Files', other['rect'], flush=True)
        assert other['pid'] == files.pid and other['rect']['x'] == 1480
        assert other['rect']['width'] == 1480
        clipboard(env, inner, 'text/uri-list', external.as_uri() + '\r\n')
        clipboard(inner, env, 'x-special/gnome-copied-files', 'copy\n' + embedded.as_uri())
        clipboard(env, inner, 'text/plain', 'Private test ✓')
        key(env, '-M', 'ctrl', '-k', 'a', '-m', 'ctrl')
        ipc(env, f"[con_id={outer['id']}] focus")
        ipc(inner, f"[con_id={embedded_view['id']}] focus")
        key(inner, '-M', 'ctrl', '-k', 'a', '-m', 'ctrl')
        transfer(embedded, outside, 'files-out', initial)
        ipc(env, f"[con_id={other['id']}] focus")
        key(env, '-M', 'ctrl', '-k', 'a', '-m', 'ctrl')
        transfer(external, inside, 'files-in', alternate)

        # Replay a different recording dragged from the outer file manager,
        # then send its saved filename back across the compositor boundary.
        ipc(env, f"[con_id={other['id']}] focus")
        key(env, '-M', 'ctrl', '-k', 'a', '-m', 'ctrl')
        drag('replay')
        check_file(external, alternate)
        saved = replay_save(alternate)
        print('Outer Files → nested telemetry replay matched the one-frame source', flush=True)
        ipc(inner, '[title="^Capture saved$"] move position 100 250,focus')
        target = outside / saved.name
        assert not target.exists()
        drag('save')
        check_file(saved, alternate)
        check_file(target, alternate)
        print('Nested save dialog → outer Files created a byte-identical copy', flush=True)
        dismiss()

        # Both previous drags must have released the pointer. A gesture wholly
        # inside the nested compositor reloads the original two-frame document.
        ipc(env, f"[con_id={outer['id']}] focus")
        ipc(inner, f"[con_id={embedded_view['id']}] focus")
        key(inner, '-M', 'ctrl', '-k', 'a', '-m', 'ctrl')
        drag('inner')
        check_file(embedded, initial)
        replay_save(initial)
        dismiss()
        print('Embedded Files → telemetry replay matched the two-frame source', flush=True)
        check_grid(views(inner))
        ipc(env, f"[con_id={outer['id']}] kill")
        assert session.wait(timeout=8) == 0
        assert not list(runtime.glob('sc7-vitals-*'))
        assert files.poll() is None
        print('Workspace exited and left the separate Files process running', flush=True)
    except Exception:
        if log.is_file():
            print('\n'.join(log.read_text(errors='replace').splitlines()[-28:]))
        raise
    finally:
        for proc in reversed(children):
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=6)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, default=ROOT / 'target/release/sc7-vitals')
    parser.add_argument('--xml', type=Path, default=os.environ.get(
        'SC7_WLR_POINTER_XML', '/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml'))
    parser.add_argument('--without-bridge', action='store_true')
    args = parser.parse_args()
    if not args.xml.is_file():
        parser.error('Set SC7_WLR_POINTER_XML to wlr-virtual-pointer-unstable-v1.xml')
    with tempfile.TemporaryDirectory(prefix='vitals-check-', dir='/tmp') as temp:
        with tempfile.TemporaryDirectory(prefix="drag-", dir=ROOT / "target") as directory:
            test(args, Path(temp), Path(directory))
