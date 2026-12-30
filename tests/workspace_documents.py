#!/usr/bin/env python3
"""Exercise stock COSMIC Files in a real SC7Vitals quadrant on private Wayland."""
import os
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.parse import unquote, urlsplit
import zipfile

from workspace import ROOT, check_grid, poll, views
from workspace_drag import pointer_client

DATA = 'Synthetic résumé Δ\n'.encode()


def wait_for(fn, description):
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        if fn():
            return
        time.sleep(.08)
    raise AssertionError(f'Timed out waiting for {description}')


def exercise(home, folder, inner, files):
    def key(*args):
        subprocess.run(['wtype', '-s', '55', *args, '-s', '95'], env=inner, check=True, timeout=4)

    def ctrl(k):
        key('-M', 'ctrl', '-k', k, '-m', 'ctrl')

    def enter(value):
        ctrl('a')
        key(value)
        key('-k', 'Return')
        time.sleep(.2)

    def visit(directory):
        assert directory.is_relative_to(home) and directory.is_dir()
        ctrl('l')
        enter(str(directory))

    def selected(path):
        # Confirm that the selection is the single intended disposable document
        # before any edit. The clipboard belongs only to this private fixture.
        assert path.is_file() and path.resolve().is_relative_to(home)
        ctrl('a')
        ctrl('c')
        raw = subprocess.check_output(['wl-paste', '-n', '-t', 'text/uri-list'],
                                      env=inner, timeout=3, text=True)
        uri, = raw.splitlines()
        parsed = urlsplit(uri)
        assert parsed.scheme == 'file' and not parsed.netloc
        assert Path(unquote(parsed.path)) == path

    def click(x, y, button=1):
        assert 0 < x < files['rect']['width'] and 0 < y < files['rect']['height']
        x += files['rect']['x']
        y += files['rect']['y']
        for operation in [f'set {x} {y}', f'press button{button}', f'release button{button}']:
            subprocess.run(['swaymsg', 'seat seat0 cursor ' + operation], env=inner, check=True,
                           timeout=3, stdout=subprocess.DEVNULL)
            time.sleep(.09)

    initial, = folder.iterdir()
    renamed = folder / 'Edited Notes.txt'
    selected(initial)
    key('-k', 'F2')
    enter(renamed.name)

    wait_for(lambda: renamed.exists() and not initial.exists(), 'Files rename')
    assert renamed.read_bytes() == DATA
    print('Rename passed', flush=True)

    selected(renamed)
    key('-M', 'ctrl', '-M', 'shift', '-k', 'n', '-m', 'shift', '-m', 'ctrl')
    destination = folder / 'Copies'
    enter(destination.name)

    wait_for(destination.is_dir, 'new folder')
    visit(destination)
    ctrl('v')

    copy = destination / renamed.name
    wait_for(lambda: copy.is_file() and copy.read_bytes() == DATA, 'document copy')
    assert renamed.read_bytes() == DATA
    print('New folder and clipboard copy passed', flush=True)

    # Fixed list-view geometry, 1920 × 1080 outer headless test output.
    selected(copy)
    click(400, 140, 3)
    click(465, 415)  # Compress…
    time.sleep(.3)
    key('-k', 'Return')
    archive = copy.with_suffix('.zip')
    wait_for(lambda: archive.is_file() and zipfile.is_zipfile(archive), 'ZIP archive')
    with zipfile.ZipFile(archive) as z:
        assert z.read(copy.name) == DATA
    print('Native ZIP compression passed', flush=True)

    # Stage the generated archive alone in a fresh folder, then invoke
    # Extract from the actual Files context menu.
    extract = home / 'Extract'
    extract.mkdir()
    archive = archive.rename(extract / archive.name)
    visit(extract)
    selected(archive)
    click(400, 140, 3)
    click(460, 415)
    time.sleep(.5)
    wait_for(lambda: any(p.read_bytes() == DATA for p in extract.rglob(copy.name)),
             'extracted document')
    print('Native ZIP extraction passed', flush=True)

    visit(destination)
    selected(copy)
    key('-k', 'Delete')
    trash = home / '.local/share/Trash'
    info = trash / 'info' / (copy.name + '.trashinfo')
    item = trash / 'files' / copy.name
    wait_for(lambda: not copy.exists() and item.is_file() and info.is_file(), 'Trash entry')
    assert item.read_bytes() == DATA
    entry, = [line[5:] for line in info.read_text().splitlines() if line.startswith('Path=')]
    assert unquote(entry) == str(copy)
    assert renamed.read_bytes() == DATA
    print('Trash content, path metadata and original passed', flush=True)


def run(tmp, build):
    home = tmp / 'home'
    runtime = tmp / 'run'
    folder = home / 'Work'
    for path in [runtime, folder, home / '.config', home / '.local/share/Trash/info', home / '.local/share/Trash/files']:
        path.mkdir(mode=0o700, parents=True)
    (folder / 'Brief Δ 50% #1.txt').write_bytes(DATA)
    # No inherited display, bus, clipboard or account settings.
    env = dict(HOME=str(home), XDG_DATA_HOME=str(home/'.local/share'), XDG_RUNTIME_DIR=str(runtime),
               PATH='/usr/bin:/bin', LANG='C.UTF-8', XDG_SESSION_TYPE='wayland', GDK_BACKEND='wayland',
               LIBGL_ALWAYS_SOFTWARE='1', GIO_USE_VFS='local', GSETTINGS_BACKEND='memory',
               NO_AT_BRIDGE='1', DBUS_SESSION_BUS_ADDRESS=f'unix:path={tmp}/no-bus',
               WLR_BACKENDS='headless', WLR_RENDERER='pixman', WLR_HEADLESS_OUTPUTS='1',
               WLR_LIBINPUT_NO_DEVICES='1', SC7_VITALS_FILES_PATH=str(folder))
    cfg = tmp / 'sway.conf'
    cfg.write_text('xwayland disable\ndefault_border none\noutput * mode 1920x1080\n')
    children = []

    def child(command):
        proc = subprocess.Popen(command, env=env, stderr=subprocess.DEVNULL)
        children.append(proc)
        return proc

    def socket(pattern):
        return poll(lambda: next((p for p in runtime.glob(pattern) if p.is_socket()), None), pattern)

    def command(where, message):
        subprocess.run(['swaymsg', message], env=where, timeout=3, check=True, stdout=subprocess.DEVNULL)

    try:
        xml = Path(os.environ.get('SC7_WLR_POINTER_XML',
                                 '/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml'))
        if not xml.is_file():
            raise SystemExit('Set SC7_WLR_POINTER_XML to the wlr virtual pointer protocol XML')
        pointer = pointer_client(build, xml, env)
        server = child(['sway', '-c', cfg])
        env.update(WAYLAND_DISPLAY=socket('wayland-*').name, SWAYSOCK=str(socket('sway-ipc*')))
        child([pointer, str(server.pid), 'seat'])
        time.sleep(.35)
        session = child([ROOT / 'target/release/sc7-vitals', '--workspace', '--hide-pids',
                         '--source', '', '--interval', '5000'])
        inner = dict(env, WAYLAND_DISPLAY=str(socket('sc7-vitals-*/wayland-*')),
                     SWAYSOCK=str(socket('sc7-vitals-*/sway-ipc*')))
        poll(lambda: len(views(inner)) == 4, 'four panes')
        time.sleep(.65)
        outer, = views(env)
        assert outer['app_id'] == 'dev.sc7labs.vitals'
        files = check_grid(views(inner))
        command(inner, f"[con_id={files['id']}] focus")
        poll(lambda: any(v['id'] == files['id'] and v['focused'] for v in views(inner)), 'Files focus')
        exercise(home, folder, inner, files)
        after = check_grid(views(inner))
        assert after['id'] == files['id'] and after['pid'] == files['pid']
        command(env, f"[con_id={outer['id']}] kill")
        assert session.wait(timeout=8) == 0
        assert not list(runtime.glob('sc7-vitals-*'))
    finally:
        for proc in reversed(children):
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=6)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='vitals-check-', dir='/tmp') as temp:
        with tempfile.TemporaryDirectory(dir=ROOT / 'target') as build:
            run(Path(temp), Path(build))
