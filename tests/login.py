#!/usr/bin/env python3
"""Exercise the installed login entry with GIO in a disposable Wayland profile."""
from pathlib import Path
import subprocess
import sys
import tempfile

from workspace import ROOT, check_grid, poll, views

sys.path.insert(0, str(ROOT / 'scripts'))
from benchmark_workspace import private_environment, socket_path  # noqa: E402


def exercise(temp, prefix):
    env, run, cfg = private_environment(Path(temp), '1280x720')
    # Keep the installed files on the build filesystem and the socket paths short.
    base = Path(prefix)
    env.update(XDG_DATA_HOME=str(base / 'data'), XDG_CONFIG_HOME=str(base / 'settings'),
               XDG_BIN_HOME=str(base / 'bin'))
    config = Path(env['XDG_CONFIG_HOME'])
    config.mkdir()
    exe = base / 'bin/sc7-vitals'
    entry = config / 'autostart/dev.sc7labs.vitals.desktop'

    def run_command(*cmd):
        subprocess.run(cmd, check=True, env=env, timeout=15)

    run_command(ROOT / 'install.sh', '--no-build')
    assert not entry.exists()
    run_command(exe, '--autostart', 'on')
    run_command('desktop-file-validate', entry)
    host = subprocess.Popen(['sway', '-c', cfg], env=env, stderr=subprocess.DEVNULL)
    try:
        env.update(WAYLAND_DISPLAY=Path(poll(lambda: socket_path(run, 'wayland-*'), 'Wayland')).name,
                   SWAYSOCK=poll(lambda: socket_path(run, 'sway-ipc*'), 'host IPC'))
        run_command('gio', 'launch', entry)
        ipc = poll(lambda: socket_path(run, 'sc7-vitals-*/sway-ipc*'), 'private compositor')
        nested = dict(env, SWAYSOCK=ipc)
        poll(lambda: len(views(nested)) == 4, 'login workspace')
        # Mapping the last pane precedes the final compositor focus command.
        # Wait for it before closing the outer display.
        poll(lambda: any(v.get('focused') and v.get('name') == 'SC7Vitals'
                         for v in views(nested)), 'initial telemetry focus')
        surfaces = views(nested)
        check_grid(surfaces)
        for v in surfaces:
            if v['app_id'] == 'dev.sc7labs.vitals':
                assert Path(f"/proc/{v['pid']}/exe").samefile(exe)
        outer, = views(env)
        assert outer['app_id'] == 'dev.sc7labs.vitals'
        run_command('swaymsg', f"[con_id={outer['id']}] kill")
        poll(lambda: not Path(ipc).exists(), 'workspace cleanup')
        run_command(exe, '--autostart', 'off')
        assert not entry.exists()
        run_command(ROOT / 'uninstall.sh')
        print('Installed login entry opened the four-pane workspace and disabled cleanly.')
    finally:
        if host.poll() is None:
            host.terminate()
            host.wait(timeout=5)


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='vitals-login-', dir='/tmp') as temp, \
            tempfile.TemporaryDirectory(prefix='Login Δ 50% ', dir=ROOT / 'target') as prefix:
        exercise(temp, prefix)
