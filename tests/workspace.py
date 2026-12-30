#!/usr/bin/env python3
"""Exercise the default four-pane session on a disposable headless Wayland host."""
import argparse
import json
from pathlib import Path
import runpy
import subprocess
import tempfile
import time
import shutil
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
PROBE_TITLE = 'SC7Vitals test text viewer'


def check_protocol():
    """Exercise stream framing without opening a display or reading a clipboard."""
    session = runpy.run_path(str(ROOT / 'workspace/session.py'))
    ws = session['Workspace'](None)
    ws.host = {'SC7_VITALS_NO_CLIPBOARD': '1'}
    events = []
    ws.notify = events.append
    ws.focus_files = lambda: events.append(b'files')

    def missing(*_, **kwargs):
        assert kwargs['stderr'] == subprocess.DEVNULL
        raise FileNotFoundError()

    try:
        ws.commands(b'clipbo')
        assert not events
        ws.commands(b'ard on\nfi')
        ws.commands(b'les\nclipboard off\nnotfiles\n' + b'x' * 16384)
        assert len(ws.pending) <= 64
        ws.commands(b'clipboard on\nfiles\n')
        assert events == [b'clipboard error', b'files', b'clipboard off', b'files']
        assert ws.bridge is None
        # Simulate the two halves of a ready banner and a later disconnect.
        ws.connect_until = time.monotonic() + 1
        ws.banner = b''
        ws.bridge_event(b'SC7 Rack Clipboard')
        assert events[-1] == b'files'
        ws.bridge_event(b' Bridge connected (Host: test, Nested: test)\n')
        ws.bridge_event(b'')
        assert events[-2:] == [b'clipboard on', b'clipboard error']
        ws.spawn = missing
        ws.host_display = 'test'
        ws.host = {}
        ws.commands(b'clipboard on\nfiles\nclipboard off\n')
        assert events[-3:] == [b'clipboard error', b'files', b'clipboard off']
    finally:
        ws.selector.close()


def prepare_host_open(home, folder, env):
    """Associate one harmless text document with a private GTK test viewer."""
    document = folder / 'Host open Δ 50% #1.txt'
    document.write_text('SC7Vitals temporary document\n')
    application = 'dev.sc7labs.VitalsTestViewer.desktop'
    applications = home / '.local/share/applications'
    applications.mkdir(parents=True)
    # Run a real Wayland client, so the test can verify its compositor and
    # process ID instead of relying on environment variables alone.
    viewer = home / 'viewer.py'
    viewer.write_text(f"""import json, os, sys
from pathlib import Path

# Record the inherited socket state before GTK can consume WAYLAND_SOCKET.
receipt = dict(pid=os.getpid(), args=sys.argv[1:], display=os.getenv('WAYLAND_DISPLAY'),
               socket='WAYLAND_SOCKET' in os.environ)
Path.home().joinpath('opened.json').write_text(json.dumps(receipt))

import gi
gi.require_version('Gtk', '3.0')
from gi.repository import GLib, Gtk

GLib.set_prgname('dev.sc7labs.VitalsTestViewer')
win = Gtk.Window(title={PROBE_TITLE!r})
win.set_default_size(340, 120)
win.connect('destroy', Gtk.main_quit)
win.show_all()
GLib.timeout_add_seconds(12, Gtk.main_quit)
Gtk.main()
""")
    desktop = applications / application
    desktop.write_text(f"""[Desktop Entry]
Type=Application
Name=SC7Vitals test text viewer
Exec=/usr/bin/python3 -I "{viewer}" %f
MimeType=text/plain;
""")
    (home / '.config/mimeapps.list').write_text(
        f'[Default Applications]\ntext/plain={application};\n')
    subprocess.run(['desktop-file-validate', desktop], env=env, check=True)
    subprocess.run(['update-desktop-database', applications], env=env, check=True)
    info = subprocess.check_output(['gio', 'mime', 'text/plain'], env=env, text=True)
    assert application in info.splitlines()[0], 'Test viewer is not the default application'
    return document


def poll(fn, label):
    deadline = time.monotonic() + 16
    while time.monotonic() < deadline:
        result = fn()
        if result:
            return result
        time.sleep(.055)
    raise RuntimeError(f"timeout waiting for {label}")


def views(env):
    raw = subprocess.check_output(['swaymsg', '-t', 'get_tree', '-r'], env=env, timeout=3)
    def walk(n):
        if n.get('app_id'):
            yield n
        for node in n.get('nodes', []) + n.get('floating_nodes', []):
            yield from walk(node)
    return list(walk(json.loads(raw)))


def check_grid(surface):
    assert len(surface) == 4
    f, = [v for v in surface if v['app_id'] == 'com.system76.CosmicFiles']
    rest = [v for v in surface if v['app_id'] == 'dev.sc7labs.vitals']
    assert len(rest) == 3 and len({v['pid'] for v in rest}) == 1
    assert Path(f"/proc/{f['pid']}/exe").resolve() == Path('/usr/bin/cosmic-files').resolve()
    assert all(v['shell'] == 'xdg_shell' and not v['type'].startswith('floating') for v in surface)
    positions = {v['name']:v['rect'] for v in rest}
    a, b, c = (positions['SC7Vitals' + suffix] for suffix in ['', ' System', ' Inference'])
    d = f['rect']
    print('Pane geometry',a,b,c,d)
    assert a['x'] == b['x'] < d['x'] == c['x']
    assert a['y'] == d['y'] < b['y'] == c['y']
    for axis in ['width', 'height']:
        sizes = [v['rect'][axis] for v in surface]
        assert max(sizes) - min(sizes) <= 2, sizes
    print('One GTK client with three native panes. Stock COSMIC Files top right.', d, flush=True)
    return f


def test(args, tmp):
    home = tmp / 'home'
    run = tmp / 'run'
    run.mkdir(mode=0o700)
    docs = home / 'Documents'
    docs.mkdir(parents=True)
    (home / '.config').mkdir()
    (home / '.config/user-dirs.dirs').write_text('XDG_DOCUMENTS_DIR="$HOME/Documents"\n')
    folder = home / 'SC7Vitals' / 'Reference'
    folder.mkdir(parents=True)
    env = dict(HOME=str(home), XDG_RUNTIME_DIR=str(run), PATH='/usr/bin:/bin', LANG='C.UTF-8',
               XDG_SESSION_TYPE='wayland', GDK_BACKEND='wayland', LIBGL_ALWAYS_SOFTWARE='1',
               GIO_USE_VFS='local', GSETTINGS_BACKEND='memory', NO_AT_BRIDGE='1',
               DBUS_SESSION_BUS_ADDRESS=f'unix:path={tmp}/no-bus',
               WLR_BACKENDS='headless', WLR_RENDERER='pixman', WLR_HEADLESS_OUTPUTS='1',
               WLR_LIBINPUT_NO_DEVICES='1', SC7_VITALS_FILES_PATH=str(folder))
    settings = home / '.config/sc7-vitals/settings.json'
    if args.session_controls:
        env.pop('SC7_VITALS_FILES_PATH')
        settings.parent.mkdir()
        settings.write_text(json.dumps(dict(files_path=str(folder),economy=True,
                                             interval_ms=100,share_clipboard=args.clipboard!='off')))
    elif args.clipboard == 'off':
        settings.parent.mkdir()
        settings.write_text(json.dumps({'share_clipboard': False}))
    if args.clipboard == 'locked':
        env['SC7_VITALS_NO_CLIPBOARD'] = '1'
    cfg = tmp / 'sway.conf'
    cfg.write_text(f'xwayland disable\ndefault_border none\noutput * mode {args.size}\n')
    if args.host_open:
        document = prepare_host_open(home, folder, env)
        # The outer test compositor tiles by default. Float just the private
        # viewer so a host resize cannot mask changes inside the workspace.
        with cfg.open('a') as out:
            out.write(f'for_window [title="^{PROBE_TITLE}$"] floating enable\n')
    else:
        for name in ['ARCHITECTURE', 'GPU', 'HARDWARE', 'INFERENCE', 'PERFORMANCE', 'SYSTEM']:
            source = ROOT / 'docs' / (name + '.md')
            dest = folder / (name.title() + '.md')
            if source.is_file():
                shutil.copyfile(source, dest)
            else:
                dest.write_text(f'# {name.title()}\n\nSC7Vitals document fixture.\n')
    children = []
    def child(command, **kw):
        process = subprocess.Popen(command, **kw)
        children.append(process)
        return process
    def sock(root, pattern):
        return poll(lambda: next((str(p) for p in root.glob(pattern) if p.is_socket()), None), pattern)
    def key(where, *args):
        subprocess.run(['wtype','-s','150',*args,'-s','150'],env=where,check=True,timeout=5)
    def command(where, message):
        subprocess.run(['swaymsg',message],env=where,check=True,timeout=3,stdout=subprocess.DEVNULL)
    def ctrl(where, letter):
        key(where,'-M','ctrl','-k',letter,'-m','ctrl')
    def paste(where):
        copied = subprocess.run(['wl-paste', '-n'], env=where, capture_output=True, timeout=2)
        return copied.stdout if copied.returncode == 0 else None
    def clipboard(enabled, stage):
        # Both seats belong exclusively to the temporary headless desktop.
        for i, (src, dst) in enumerate([(env, nested), (nested, env)]):
            value = f'vitals-private-{stage}-{i}'
            before = paste(dst)
            child(['wl-copy', '-f', value], env=src)
            poll(lambda: paste(src) == value.encode(), 'local clipboard ownership')
            if enabled:
                poll(lambda: paste(dst) == value.encode(), 'clipboard bridge')
            else:
                time.sleep(.35)
                assert paste(dst) == before, 'Selection crossed a disabled bridge'
        assert {v['id']: (v['pid'], v['rect']) for v in views(nested)} == original
        print('Clipboard', stage, 'shared' if enabled else 'isolated',
              'in both directions, same Files PID and pane IDs.', flush=True)
    def toggle(expected):
        command(nested, '[title="^SC7Vitals$"] focus')
        key(nested, '-M', 'ctrl', '-M', 'shift', '-k', 'c', '-m', 'shift', '-m', 'ctrl')
        if args.clipboard != 'locked':
            poll(lambda: settings.is_file() and
                 json.loads(settings.read_text())['share_clipboard'] is expected,
                 f'saved clipboard setting {expected}')
        time.sleep(.25)
    try:
        child(['sway','-c',cfg], env=env, stderr=subprocess.DEVNULL)
        env.update(WAYLAND_DISPLAY=Path(sock(run,'wayland-*')).name, SWAYSOCK=sock(run,'sway-ipc*'))
        cmd = [args.binary.resolve(), '--source', '', '--hide-pids', '--light' if args.light else '--dark']
        if args.replay:
            cmd += [args.replay.resolve()]
        app = child(cmd,env=env)
        nested = dict(env, SWAYSOCK=sock(run,'sc7-vitals-*/sway-ipc*'),
                      WAYLAND_DISPLAY=sock(run,'sc7-vitals-*/wayland-*'))
        def complete():
            if app.poll() is not None:
                raise RuntimeError(f"Session exited with {app.returncode}")
            return len(views(nested)) >= 4
        poll(complete, 'four panes')
        time.sleep(.7)
        if args.session_controls:
            def control(option, code=0):
                result = subprocess.run([args.binary.resolve(), option], env=env, capture_output=True,
                                        timeout=5, text=True)
                assert result.returncode == code, result.stderr
                return result.stdout
            assert 'running' in control('--status')
            assert 'running' in control('--workspace')
            assert (run/'dev.sc7labs.vitals.fifo').stat().st_mode & 0o777 == 0o600
            key(nested, '-k', 'Shift_L')  # establish a keyboard seat on the headless host
            assert 'running' in control('--settings')
            dialog = poll(lambda: next((v for v in views(nested) if
                            'Settings' in v['name'] and v['focused']), None), 'focused settings')
            assert dialog['type'] == 'floating_con'
            print('Forwarded Settings dialog',dialog['rect'],flush=True)
            key(nested, '-s', '250', '-k', 'Escape')
            if len(views(nested)) == 5:
                key(nested, '-k', 'Escape')
            poll(lambda: len(views(nested)) == 4, 'settings closed')
        outer, = views(env)
        assert outer['app_id'] == 'dev.sc7labs.vitals', outer['app_id']
        assert outer['name'] == 'SC7Vitals', outer['name']
        if args.image:
            subprocess.run([args.grim, args.image], env=env, check=True, timeout=6)
        f = check_grid(views(nested))
        original = {v['id']: (v['pid'], v['rect']) for v in views(nested)}
        initial = args.clipboard == 'on'
        changed = args.clipboard == 'off'
        if args.clipboard == 'off':
            # Files should open the configured nonempty directory and accept
            # normal local copy commands even before the bridge first starts.
            command(nested, f"[con_id={f['id']}] focus")
            ctrl(nested, 'a')
            ctrl(nested, 'c')
            raw = subprocess.check_output(['wl-paste', '-n', '-t', 'text/uri-list'],
                                          env=nested, timeout=3, text=True)
            selected = [urlsplit(line) for line in raw.splitlines()]
            assert selected and all(u.scheme == 'file' and not u.netloc for u in selected)
            assert {Path(unquote(u.path)) for u in selected} == set(folder.iterdir())
            assert paste(env) is None, 'The initial local selection reached the outer desktop'
            print(f'Sharing saved off. Files selected every local document ({len(selected)}).',
                  flush=True)
        clipboard(initial, 'initial')
        toggle(changed)
        clipboard(changed, 'after shortcut')
        toggle(initial)
        clipboard(initial, 'after second shortcut')
        for size in ['1280x720','3440x1440',args.size]:
            command(env,'output * mode '+size)
            time.sleep(.4)
            check_grid(views(nested))
        command(nested,'[title="^SC7Vitals System$"] focus')
        ctrl(nested, 't')
        poll(lambda: any('Thermal history' in v['name'] for v in views(nested)), 'thermal graphs')
        thermal, = [v for v in views(nested) if 'Thermal history' in v['name']]
        assert thermal['type'] == 'floating_con'
        assert thermal['focused'], 'Thermal history must accept keyboard input on open'
        if args.thermal_image:
            time.sleep(.25)
            subprocess.run([args.grim, args.thermal_image], env=env, check=True, timeout=6)
        key(nested, '-k', 'Escape')
        poll(lambda: len(views(nested)) == 4, 'thermal close')
        print('Ctrl+T opened the floating thermal graphs and Escape restored the grid.', flush=True)
        if args.session_controls:
            # The lower-right surface keeps its original supervisor title.
            # Its last card in the default hardware layout is Cooling.
            command(nested, '[title="^SC7Vitals Inference$"] focus')
            key(nested, '-M', 'shift', '-k', 'F6', '-m', 'shift')
            key(nested, '-k', 'Return')
            poll(lambda: any('Sample details' in v['name'] and v['focused']
                             for v in views(nested)), 'cooling readings')
            key(nested, '-k', 'Escape')
            poll(lambda: len(views(nested)) == 4, 'cooling close')
            print('Cooling details opened from the keyboard and Escape restored the grid.', flush=True)
        command(nested,'[title="^SC7Vitals System$"] focus')
        ctrl(nested, 's')
        saved = poll(lambda: list(docs.glob('SC7Vitals/*.sc7vitals')), 'saved capture')
        assert json.loads(saved[0].read_text())['frames']
        poll(lambda: any(n['name']=='Capture saved' for n in views(nested)), 'floating save dialog')
        command(nested,'[title="^Capture saved$"] kill')
        time.sleep(.25)
        check_grid(views(nested))
        command(nested,'[title="^SC7Vitals Inference$"] focus')
        ctrl(nested, 'f')
        poll(lambda: any(n['id'] == f['id'] and n['focused'] for n in views(nested)), 'Files focus')
        if args.host_open:
            def layout():
                return {v['id']: (v['pid'], v['app_id'], v['rect']) for v in views(nested)}
            before = layout()
            assert len(before) == 4 and list(folder.iterdir()) == [document]
            ctrl(nested, 'a')
            key(nested, '-k', 'Return')
            viewer = poll(lambda: next((v for v in views(env) if v['name'] == PROBE_TITLE), None),
                          'text viewer on outer display')
            opened = json.loads((home / 'opened.json').read_text())
            assert opened == dict(pid=viewer['pid'], args=[str(document)],
                                  display=env['WAYLAND_DISPLAY'], socket=False), opened
            assert viewer['shell'] == 'xdg_shell'
            assert {v['id'] for v in views(env)} == {viewer['id'], outer['id']}
            assert layout() == before, 'Nested panes changed while the text viewer was open'
            command(env, f"[con_id={viewer['id']}] kill")
            poll(lambda: [v['id'] for v in views(env)] == [outer['id']], 'viewer close')
            assert layout() == before, 'Nested panes changed after the viewer closed'
            print('Files opened the selected document in an outer Wayland viewer. '
                  'All four inner panes kept their identities and geometry.', flush=True)
        command(nested,f"[con_id={f['id']}] kill")
        poll(lambda: len(views(nested))==3, 'Files close')
        command(nested,'[title="^SC7Vitals$"] focus')
        ctrl(nested, 'f')
        poll(complete,'reopened Files')
        time.sleep(.3)
        check_grid(views(nested))
        if args.session_controls:
            assert 'stop requested' in control('--stop')
        else:
            command(env,f"[con_id={outer['id']}] kill")
        assert app.wait(timeout=8) == 0
        if args.session_controls:
            assert 'stopped' in control('--status',1)
            assert not (run/'dev.sc7labs.vitals.fifo').exists()
            print('Primary workspace controls, saved Files path and cleanup passed.')
        assert not list(run.glob('sc7-vitals-*'))
        print('Export, dialog return, Files focus, reopen, outer close and teardown passed.')
    finally:
        for proc in reversed(children):
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=5)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=Path,default=ROOT/'target/release/sc7-vitals')
    parser.add_argument('--size',choices=['1280x720','1480x840','1920x1080','3440x1440'],default='1920x1080')
    parser.add_argument('--grim',default='grim')
    parser.add_argument('--image',type=Path)
    parser.add_argument('--thermal-image',type=Path)
    parser.add_argument('--replay',type=Path)
    parser.add_argument('--light',action='store_true')
    parser.add_argument('--clipboard', choices=['on', 'off', 'locked'], default='on',
                        help='test default, saved off or forced off sharing across live toggles')
    parser.add_argument('--host-open', action='store_true',
                        help='open a temporary text document from Files on the outer test display')
    parser.add_argument('--session-controls', action='store_true')
    args = parser.parse_args()
    if args.session_controls and args.replay:
        parser.error("Replays are independent sessions")
    check_protocol()
    with tempfile.TemporaryDirectory(prefix='vitals-check-',dir='/tmp') as temp:
        test(args,Path(temp))
