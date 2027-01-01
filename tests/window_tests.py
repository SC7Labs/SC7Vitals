#!/usr/bin/env python3
"""Exercise native controls on a disposable, authenticated Xvfb display.

Build the release binary first, or pass --debug for a debug build.
Requires python3-xlib, xvfb, xauth,
adwaita-icon-theme and dbus-daemon. No live Wayland input is generated.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

from Xlib import X, XK, display, error, protocol
from Xlib.ext import xtest

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target" / ("debug" if "--debug" in sys.argv else "release") / "sc7-vitals"


def isolated_test():
    """Never use an inherited DISPLAY, Wayland socket, D-Bus, HOME or desktop profile."""
    with tempfile.TemporaryDirectory(prefix="vitals-window-") as sandbox:
        base = Path(sandbox)
        home = base / "Profile Δ"
        # GTK writes the recent-files list when the chooser opens a capture.
        (home / ".local/share").mkdir(parents=True)
        runtime = base / "runtime"
        runtime.mkdir(mode=0o700)
        config = home / ".config"
        config.mkdir()
        (config / "user-dirs.dirs").write_text('XDG_DOCUMENTS_DIR="$HOME/Documents Δ"\n')
        # Keep the bus free of service activation directories. GTK gets a
        # private session bus without starting portals or mounting a document store.
        bus = base / "test-bus.conf"
        bus.write_text(
            '<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>'
            '<policy context="default"><allow send_destination="*"/>'
            '<allow receive_sender="*"/><allow own="*"/></policy></busconfig>'
        )
        env = dict(
            LANG="C.UTF-8", PATH="/usr/bin:/bin", HOME=str(home),
            XDG_RUNTIME_DIR=str(runtime), TMPDIR=sandbox,
            # Xvfb can still be writing its Mesa cache when xvfb-run returns.
            MESA_SHADER_CACHE_DISABLE="true",
            XDG_SESSION_TYPE="x11", GDK_BACKEND="x11", GTK_THEME="Adwaita",
            GIO_USE_VFS="local", GSETTINGS_BACKEND="memory", GTK_USE_PORTAL="0", NO_AT_BRIDGE="1",
        )
        geometry = "1720x1080"
        if "--hidpi" in sys.argv:
            env["GDK_SCALE"] = "2"
            geometry = "3440x2000"
        subprocess.run(
            ["xvfb-run", "-a", "-s", f"-screen 0 {geometry}x24 -nolisten tcp",
             "dbus-run-session", "--config-file=" + str(bus), "--", sys.executable, "-B", "-c",
             "import window_tests; window_tests.exercise()", *sys.argv[1:]],
            env=env, cwd=ROOT / "tests", check=True, timeout=300,
        )


class WindowTest:
    def __init__(self, app, log):
        self.app, self.log = app, log
        self.d = display.Display()
        if not self.d.has_extension("XTEST"):
            raise RuntimeError("Xvfb requires XTEST")
        self.root = self.d.screen().root
        self.pid = self.d.intern_atom("_NET_WM_PID")
        self.folder = Path.home() / "Documents Δ/SC7Vitals"
        self.captures = set()

    # A hosted machine can need many seconds for the first window. Waiting costs a passing test nothing.
    def until(self, what, predicate, timeout=20):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline and self.app.poll() is None:
            value = predicate()
            if value:
                return value
            time.sleep(.03)
        raise AssertionError(f"{what} failed, visible windows {list(self.windows().values())}")

    def windows(self):
        result = {}
        for w in self.root.query_tree().children:
            try:
                pid = w.get_full_property(self.pid, X.AnyPropertyType)
                if (pid and pid.value[0] == self.app.pid
                        and w.get_attributes().map_state == X.IsViewable):
                    result[w] = w.get_wm_name() or ""
            except error.BadWindow:
                pass  # Transients can disappear between X requests.
        return result

    def find(self, title):
        return self.until(title, lambda: next((w for w, name in self.windows().items()
                                                if title in name), None))

    def focus(self, win):
        if win not in self.windows():
            raise AssertionError("Input target is not one of the isolated application windows")
        win.set_input_focus(X.RevertToParent, X.CurrentTime)
        self.d.sync()

    def key(self, win, *names):
        self.focus(win)
        codes = [self.d.keysym_to_keycode(XK.string_to_keysym(name)) for name in names]
        assert all(codes), names
        for code in codes:
            xtest.fake_input(self.d, X.KeyPress, code)
        for code in reversed(codes):
            xtest.fake_input(self.d, X.KeyRelease, code)
        self.d.sync()

    def click(self, win, x, y):
        self.focus(win)
        pos = self.root.translate_coords(win, x, y)
        xtest.fake_input(self.d, X.MotionNotify, x=pos.x, y=pos.y)
        xtest.fake_input(self.d, X.ButtonPress, 1)
        xtest.fake_input(self.d, X.ButtonRelease, 1)
        self.d.sync()

    def dismiss(self, dialog):
        self.key(dialog, "Escape")
        self.until("close dialog", lambda: dialog not in self.windows())

    def read_clipboard(self, name):
        # This X server has no clipboard connection to the user's desktop.
        atom = self.d.intern_atom
        selection = atom("CLIPBOARD")
        self.until("clipboard ownership", lambda: self.d.get_selection_owner(selection))
        win = self.root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
        prop = atom("SC7_TEST_VALUE")
        try:
            win.convert_selection(selection, atom(name), prop, X.CurrentTime)
            return self.until(name, lambda: win.get_full_property(prop, X.AnyPropertyType)).value
        finally:
            win.destroy()

    def capture(self, copy=False):
        self.key(self.main, "Control_L", "s")
        return self.read_saved(copy)

    def read_saved(self, copy=False, redacted=False):
        notice = self.find("Capture saved")
        if copy:
            self.key(notice, "Control_L", "c")
        self.dismiss(notice)
        new = set(self.folder.glob("*.sc7vitals")) - self.captures
        assert len(new) == 1, "Expected one new capture in XDG Documents"
        self.captures.update(new)
        path = new.pop()
        assert path.name.startswith("Vitals-redacted") == redacted
        if copy:
            uri = path.as_uri().encode()
            assert self.read_clipboard("text/uri-list").strip() == uri
            assert self.read_clipboard("x-special/gnome-copied-files") == b"copy\n" + uri
        assert path.stat().st_mode & 0o777 == 0o600
        doc = json.loads(path.read_text())
        assert doc["sc7vitals"] == 1
        frames = doc["frames"]
        assert frames and "system" in frames[-1]
        return frames

    def bookmarks(self):
        directory = Path.home() / ".config/sc7-vitals/bookmarks"
        return {p: json.loads(p.read_text()) for p in directory.glob("*.json")}

    def paste_replay(self, frames):
        offset = len(self.log.read_text())
        self.key(self.main, "Control_L", "v")
        last = frames[-1]["elapsed_ms"]
        self.until("paste replay", lambda: f"frame_ms={last}\n" in self.log.read_text()[offset:])

    def timeline(self, frames):
        def step(key, count):
            self.key(self.main, key)
            assert self.capture() == frames[:count], f"{key} should export {count} frames"

        count = len(frames)
        assert count >= 6
        self.key(self.main, "Control_L", "l")
        self.dismiss(self.find("Alerts and events"))
        step("Home", 1)
        step("Right", 2)
        self.key(self.main, "b")
        self.key(self.main, "Right")
        self.key(self.main, "b")
        step("End", count)
        step("Left", count - 1)
        self.key(self.main, "b")
        # The original replay has three bookmarks. Earlier Ctrl+S copies
        # have only the first two. Verify the offsets are stored privately.
        expected = [frames[i]["elapsed_ms"] for i in (1, 2, -2)]
        marker = self.until("three bookmarks", lambda: next(
            (p for p, marks in self.bookmarks().items() if marks == expected), None))
        assert marker.stat().st_mode & 0o777 == 0o600
        step("bracketleft", 3)
        step("bracketright", count - 1)
        # Reopen the original from its clipboard URI. A fresh replay starts at
        # the end, and [ should reload the bookmark just before that frame.
        self.paste_replay(frames)
        step("bracketleft", count - 1)
        print("Home, End, arrows, B, both bookmark jumps and bookmark reload saved exact prefixes.")

    def event_jump(self):
        # In this synthetic replay a sustained alert begins at the second
        # sample. Starting at Home lets us verify a jump to that specific row.
        frames = [
            dict(epoch_ms=1700000000000 + t, elapsed_ms=t, delayed=[], gpus=[],
                 inference=dict(status="Off", derived_rates=False, context_derived=False),
                 system=dict(cpu=dict(model="Synthetic CPU", cores=[], ccd_c=[]),
                             memory=dict(pressure_pct=pressure), disks=[], volumes=[], io_tasks=[]))
            for t, pressure in [(7700, 0), (7800, 8), (7900, 8)]
        ]
        path = self.folder / "event.sc7vitals"
        path.write_text(json.dumps(dict(sc7vitals=1, frames=frames)))
        self.captures.add(path)
        self.key(self.main, "Control_L", "o")
        chooser = self.find("Open SC7Vitals capture")
        time.sleep(.4)  # Let GTK finish enumerating the initial folder.
        self.key(chooser, "Control_L", "l")
        self.key(chooser, "Control_L", "a")
        for ch in path.name:
            self.key(chooser, "period" if ch == "." else ch)
        offset = len(self.log.read_text())
        # GTK resolves location entry matches asynchronously and drops a Return that
        # arrives before. A slow machine needs more than one.
        for patience in (.4, 1, 2, 4):
            time.sleep(patience)
            if chooser in self.windows():
                self.key(chooser, "Return")
        self.until("close file chooser", lambda: chooser not in self.windows())
        self.until("open event fixture", lambda: "frame_ms=7900\n" in self.log.read_text()[offset:])
        self.key(self.main, "Home")
        self.key(self.main, "Control_L", "l")
        dialog = self.find("Alerts and events")
        self.click(dialog, dialog.get_geometry().width // 2, 58)
        self.dismiss(self.find("Sample details"))
        self.until("close event list after opening Details", lambda: dialog not in self.windows())
        assert [f["elapsed_ms"] for f in self.capture()] == [7700, 7800]
        print("Ctrl+O opened a synthetic replay. Selecting a Ctrl+L event sought its sample and opened Details.")

    def keyboard_readings(self):
        # Exercise both directions using only the synthetic replay. Inspect
        # the selected panel's text via the private Xvfb clipboard.
        def readings(*keys):
            self.key(self.main, *keys)
            self.key(self.main, "Return")
            dialog = self.find("Sample details")
            self.key(dialog, "Control_L", "a")
            self.key(dialog, "Control_L", "c")
            self.dismiss(dialog)
            return self.read_clipboard("UTF8_STRING")

        assert b"COLLECTOR UPDATES" in readings("F6")
        cpu = readings("F6")
        assert b"PROCESSOR    Synthetic CPU" in cpu and b"COLLECTOR UPDATES" not in cpu
        assert b"COLLECTOR UPDATES" in readings("Shift_L", "F6")
        self.key(self.main, "Escape")
        self.key(self.main, "Return")
        time.sleep(.15)
        assert not any("Sample details" in name for name in self.windows().values())
        print("F6, Shift+F6 and Enter opened the selected readings. Escape cleared panel focus.")

    def redacted_export(self, visible):
        before = self.bookmarks()
        self.key(self.main, "Control_L", "e")
        self.dismiss(self.find("Redacted export"))
        assert set(self.folder.glob("*.sc7vitals")) == self.captures, "Cancel wrote a capture"
        self.key(self.main, "Control_L", "e")
        confirm = self.find("Redacted export")
        size = confirm.get_geometry()
        self.click(confirm, size.width * 3 // 4, size.height - 24)
        frames = self.read_saved(copy=True, redacted=True)
        assert self.bookmarks() == before, "Redacted export wrote bookmark data"
        assert len(frames) == len(visible)
        base = visible[0]["elapsed_ms"]
        for current, original in zip(frames, visible):
            assert current["epoch_ms"] == current["elapsed_ms"] == original["elapsed_ms"] - base
            assert current.get("refresh") == original.get("refresh")
            assert "uptime_secs" not in current
            system = current["system"]
            assert system["cpu"]["model"] == "Processor (redacted)"
            assert system["cpu"]["usage_pct"] == original["system"]["cpu"]["usage_pct"]
            assert system["memory"] == original["system"]["memory"]
            assert all(p["name"] == f'Process {p["pid"]}' for p in system["processes"])
            assert all(re.fullmatch(r"gpu-\d+", g["id"]) for g in current["gpus"])
        assert self.capture() == visible, "Export changed the selected history"
        # The original selection and the copy can have the same ending time.
        # Let GTK finish moving to the first frame before monitoring for the
        # pasted replay, or a pending repaint can be mistaken for that replay.
        offset = len(self.log.read_text())
        self.key(self.main, "Home")
        self.until("paint first original sample", lambda:
                   f"frame_ms={base}\n" in self.log.read_text()[offset:])
        self.paste_replay(frames)
        assert self.capture() == frames, "Redacted replay did not round trip"
        print("Ctrl+E cancel, redacted save, private bookmarks and replay passed.")

    def graph_scale(self, config):
        for fixed in (True, False):
            self.key(self.main, "Control_L", "g")
            self.until("save graph scale", lambda:
                       config.is_file() and json.loads(config.read_text())["fixed_scale"] == fixed)
        print("Ctrl+G persisted fixed and adaptive graph scales.")

    def resize(self, width, height):
        # Wait for a matching content allocation. GTK can draw an intermediate
        # frame using its old height, then lay out the scrolled area on idle.
        start = len(self.log.read_text())
        self.main.configure(width=width, height=height)
        self.d.sync()

        def repainted():
            for w, h in re.findall(r"paint_us=\d+ width=(\d+) height=(\d+)", self.log.read_text()[start:]):
                if width - 50 <= int(w) <= width and ((width < 600) == (int(h) > 1200)):
                    return int(h)
            return None

        return self.until(f"repaint at {width}", repainted)

    def apply_settings(self, settings):
        size = settings.get_geometry()
        self.click(settings, size.width - 50, size.height - 24)
        self.until("apply settings", lambda: settings not in self.windows())

    def fast_refresh(self, config, period):
        self.key(self.main, "Control_L", "comma")
        settings = self.find("Settings")
        self.key(settings, "Tab")  # appearance to refresh
        self.key(settings, "Home")  # 50 ms
        if period == 100:
            self.key(settings, "Down")
        self.apply_settings(settings)
        prefs = json.loads(config.read_text())
        assert prefs["interval_ms"] == period, prefs

        # Each change starts a new history. Wait for enough live frames, then
        # measure the whole exported recording independently of GUI paint time.
        offset = len(self.log.read_text())
        self.until(f"live frames at {period} ms",
                   lambda: self.log.read_text()[offset:].count("sample_ms=") >= 12)
        frames = self.capture()
        groups = {f.get("refresh", "all") for f in frames}
        assert groups == {"all"}, (period, groups)
        stamps = [f["elapsed_ms"] for f in frames]
        assert len(stamps) >= 12 and all(b > a for a, b in zip(stamps, stamps[1:])), stamps
        mean = (stamps[-1] - stamps[0]) / (len(stamps) - 1)
        assert abs(mean - period) <= period * .2, (period, mean, stamps)
        print(f"Saved {period} ms setting. All panels averaged {mean:.1f} ms over {len(stamps)} frames.")

    def run(self):
        self.main = self.find("SC7Vitals")
        self.until("start painting", lambda: "paint_us=" in self.log.read_text())
        time.sleep(1.7)  # include the first shared 1500 ms boundary
        self.key(self.main, "Control_L", "t")
        self.dismiss(self.find("Thermal history"))
        self.key(self.main, "Control_L", "i")
        self.dismiss(self.find("Sample details"))
        self.click(self.main, 150, 220)
        self.dismiss(self.find("Sample details"))
        print("Details opened by Ctrl+I and dashboard click, dismissed with Escape.")

        self.key(self.main, "space")
        first = self.capture(copy=True)
        for group, period in [("main", 300), ("other", 500)]:
            stamps = [v["elapsed_ms"] for v in first if v.get("refresh", group) == group]
            assert len(stamps) >= 3, (group, stamps)
            assert abs((stamps[-1] - stamps[0]) / (len(stamps) - 1) - period) < 50, (group, stamps)
        print("The capture contains separate 300 ms and 500 ms histories.")
        time.sleep(1.3)
        assert self.capture() == first, "Pause advanced the visible capture"
        self.key(self.main, "space")
        time.sleep(1.2)
        next_frames = self.capture()
        assert next_frames[-1]["epoch_ms"] > first[-1]["epoch_ms"], "Resume left stale data"
        print("Space paused and resumed live frames. Ctrl+S saved private XDG Documents captures.")

        self.paste_replay(first)
        replay = self.capture()
        assert [v["epoch_ms"] for v in replay] == [v["epoch_ms"] for v in first]
        self.timeline(replay)
        self.redacted_export(replay[:-1])
        self.event_jump()
        self.keyboard_readings()
        self.key(self.main, "space")
        time.sleep(.7)
        assert self.capture()[-1]["epoch_ms"] > next_frames[-1]["epoch_ms"]
        print("Copy file supplied both clipboard formats. Ctrl+V replayed it and Space returned live.")

        config = Path.home() / ".config/sc7-vitals/settings.json"
        self.graph_scale(config)
        for period in (100, 50):
            self.fast_refresh(config, period)

        self.key(self.main, "Control_L", "comma")
        settings = self.find("Settings")
        self.key(settings, "End")  # last entry in the appearance combo
        self.key(settings, "Tab")
        self.key(settings, "End")
        self.key(settings, "Up")  # sample every two seconds
        self.key(settings, "Tab")  # GPU
        self.key(settings, "Tab")  # first panel checkbox
        self.key(settings, "space")
        startup = Path.home() / ".config/autostart/dev.sc7labs.vitals.desktop"
        assert not startup.exists()
        self.key(settings, "Alt_L", "f")  # fixed graph scale
        self.key(settings, "Alt_L", "c")  # clipboard sharing
        self.key(settings, "Alt_L", "b")
        self.key(settings, "Tab")  # Files folder and resource use
        self.key(settings, "space")  # expand
        self.key(settings, "Tab")  # Files folder
        for key in ("slash", "t", "m", "p"):
            self.key(settings, key)
        self.key(settings, "Tab")  # Economy
        self.key(settings, "space")
        self.apply_settings(settings)
        prefs = json.loads(config.read_text())
        assert prefs["theme"] == "Light", prefs
        assert prefs["interval_ms"] == 2000 and prefs["hidden"] == ["Processor"], prefs
        assert prefs["fixed_scale"] and not prefs["share_clipboard"], prefs
        assert prefs["files_path"] == "/tmp" and prefs["economy"], prefs
        print("Applied light appearance, two-second sampling and a hidden panel.")
        print("Applied fixed graphs, disabled clipboard sharing, selected the Files folder and enabled Economy.")
        assert startup.is_file()
        subprocess.run(["desktop-file-validate", startup], check=True)
        assert f'Exec="{BINARY}"\n' in startup.read_text()
        for cancel in (True, False):
            self.key(self.main, "Control_L", "comma")
            settings = self.find("Settings")
            self.key(settings, "Alt_L", "b")
            if cancel:
                self.dismiss(settings)
            else:
                self.apply_settings(settings)
            assert startup.exists() == cancel
        print("Start at boot was off initially. Enable, cancel and disable passed.")

        self.key(self.main, "Control_L", "o")
        self.dismiss(self.find("Open SC7Vitals capture"))
        print("Ctrl+O opened the native chooser. Escape cancelled.")
        narrow = self.resize(490, 540)
        wide = self.resize(1480, 840)
        assert narrow > wide, "Responsive layout did not reflow"
        print(f"Repainted at 490 and 1480 pixels. Content heights {narrow} and {wide}.")
        event = protocol.event.ClientMessage(
            window=self.main, client_type=self.d.intern_atom("WM_PROTOCOLS"),
            data=(32, [self.d.intern_atom("WM_DELETE_WINDOW"), X.CurrentTime, 0, 0, 0]),
        )
        self.main.send_event(event)
        self.d.sync()
        assert self.app.wait(timeout=20) == 0, "Nonzero exit on window close"
        self.d.close()
        print("Window closed cleanly.")


def exercise():
    # xvfb-run creates this fresh temporary authority file beneath the private TMPDIR.
    auth = Path(os.environ["XAUTHORITY"])
    if (auth.parent.parent != Path(os.environ["TMPDIR"]) or not auth.parent.name.startswith("xvfb-run.")
            or "WAYLAND_DISPLAY" in os.environ or "DBUS_SESSION_BUS_ADDRESS" not in os.environ):
        raise RuntimeError("Run tests/window_tests.py via its isolated entry point")
    log = Path.home() / "window.log"
    with log.open("w") as stream:
        app = subprocess.Popen([BINARY, "--timings", "--quit-after", "60"],
                               stderr=stream, stdout=subprocess.DEVNULL)
        try:
            suite = WindowTest(app, log)
            if "--hidpi" in sys.argv:
                main = suite.find("SC7Vitals")
                suite.until("high DPI draw", lambda: "paint_us=" in log.read_text())
                bounds = main.get_geometry()
                assert bounds.width >= 2960 and bounds.height >= 1680, (bounds.width, bounds.height)
                suite.key(main, "Control_L", "comma")
                dialog = suite.find("Settings")
                geometry = dialog.get_geometry()
                # The compact dialog has no source controls. Leave room on screen
                # for the window frame even when the display is scaled.
                assert 700 < geometry.width < 3440 and 700 < geometry.height < 1800, (
                    geometry.width, geometry.height)
                suite.dismiss(dialog)
                suite.key(main, "Control_L", "i")
                suite.dismiss(suite.find("Sample details"))
                print(f"GTK 2× window {bounds.width}×{bounds.height}, Settings {geometry.width}×{geometry.height}.")
                suite.d.close()
            else:
                suite.run()
            diagnostics = [line for line in log.read_text().splitlines()
                           if re.search(r"CRITICAL|panicked|WARNING|Theme error", line)]
            assert not diagnostics, diagnostics[:10]
        except Exception:
            errors = [line for line in log.read_text().splitlines() if line and not line.startswith(("paint_us=", "sample_ms="))]
            print("\n".join(errors[:10] + log.read_text().splitlines()[-8:]), file=sys.stderr)
            raise
        finally:
            if app.poll() is None:
                app.terminate()
                app.wait(timeout=20)


if __name__ == "__main__":
    isolated_test()
