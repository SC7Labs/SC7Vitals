#!/usr/bin/env python3
"""Rack-derived launcher checks in a disposable desktop profile."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest


ROOT = Path(__file__).resolve().parents[1]
APP = "dev.sc7labs.vitals"
MIME = "application/x-sc7vitals"


class InstalledLauncherTests(unittest.TestCase):
    def setUp(self):
        # /tmp is often mounted noexec. Use the Cargo output filesystem.
        target = ROOT / "target"
        target.mkdir(exist_ok=True)
        temp = tempfile.TemporaryDirectory(prefix="SC7Vitals Δ test ", dir=target)
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.repo = self.work / "SC7Vitals copy"
        for name in ("scripts/install.sh", "scripts/uninstall.sh", "scripts/install_launchers.py", "scripts/doctor.py",
                     "install.sh", "uninstall.sh", f"desktop/{APP}.desktop",
                     f"desktop/{APP}.xml", f"assets/icons/{APP}.svg"):
            target = self.repo / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, target)
        self.built = self.repo / "target/release/sc7-vitals"
        self.built.parent.mkdir(parents=True)
        self.built.write_text(
            "#!/usr/bin/python3\nimport json, os, sys\n"
            "with open(os.environ['SC7_TEST_LAUNCHES'], 'a') as out:\n"
            "    out.write(json.dumps(sys.argv) + '\\n')\n"
        )
        self.built.chmod(0o755)
        (self.repo / "Cargo.toml").touch()
        self.outputs = self.repo / "target/workspace"
        self.sources = self.repo / "workspace"
        self.outputs.mkdir()
        self.sources.mkdir()
        for name in ("sway", "swaymsg", "clipboard-bridge", "libwlroots-0.20.so", "NOTICES.txt"):
            output = self.outputs / name
            output.write_text(f"built {name}\n")
            output.chmod(0o755 if name in ("sway", "swaymsg", "clipboard-bridge") else 0o644)
        for name in ("session.py", "config"):
            (self.sources / name).write_text(f"# fixture {name}\n")
        builder = self.sources / "build.sh"
        builder.write_text('#!/bin/sh\nset -eu\nif [ "${1-}" = --check ]; then exit 0; fi\ntest -f "$HOME/build.args"\n'
                           'printf "%s\\n" "$RACK_SOURCE" > "$HOME/workspace.args"\n')
        builder.chmod(0o755)
        self.home = self.work / "home ünicode"
        self.home.mkdir()
        self.runtime = self.work / "runtime"
        self.runtime.mkdir(mode=0o700)
        self.log = self.work / "launches.jsonl"
        # No real session bus, display or application settings are inherited.
        self.env = dict(
            HOME=str(self.home), LANG="C.UTF-8", XDG_CURRENT_DESKTOP="COSMIC",
            XDG_RUNTIME_DIR=str(self.runtime), XDG_SESSION_TYPE="wayland",
            PATH="/usr/bin:/bin", SC7_TEST_LAUNCHES=str(self.log),
        )
        self.data = self.home / ".local/share"
        self.binary = self.home / ".local/bin/sc7-vitals"
        self.sample = self.home / "Documents" / "Δ #1 & 25% ü.sc7vitals"
        self.protected = [
            self.home / ".config/sc7-vitals/settings.json",
            self.home / ".config/sc7-rack/renderer",
            self.home / ".local/bin/sc7-rack",
            self.data / "applications/dev.sc7labs.rack.desktop",
            self.home / ".bashrc",
            self.home / ".zshrc",
            self.data / "sc7-rack/workspace/config",
            self.home / ".config/autostart/sc7-rack.desktop",
            self.sample,
        ]
        for path in self.protected:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("preserve\n")

    def assert_preserved(self):
        for path in self.protected:
            self.assertEqual(path.read_text(), "preserve\n")

    @property
    def desktop(self):
        return self.data / f"applications/{APP}.desktop"

    @property
    def workspace(self):
        return self.data / "sc7-vitals/workspace"

    @property
    def receipt(self):
        return self.data / "sc7-vitals/install.json"

    @property
    def autostart(self):
        config = Path(self.env.get("XDG_CONFIG_HOME", self.home / ".config"))
        return config / f"autostart/{APP}.desktop"

    def enable_autostart(self):
        # Mirror the Rust settings format using the installed executable's
        # desktop quoting, without its document argument.
        command, settings = [line for line in self.desktop.read_text().splitlines() if line.startswith("Exec=")]
        self.assertEqual(settings, command[:-3] + " --settings")
        self.assertTrue(command.endswith(" %f"))
        contents = (
            "[Desktop Entry]\nType=Application\nName=SC7Vitals\n"
            f"{command[:-3]}\nIcon=dev.sc7labs.vitals\nTerminal=false\n"
            "StartupWMClass=dev.sc7labs.vitals\nX-SC7Vitals-Autostart=true\n"
        ).encode()
        self.autostart.parent.mkdir(parents=True, exist_ok=True)
        self.autostart.write_bytes(contents)
        self.autostart.chmod(0o600)
        return contents

    def check_workspace(self):
        entries = {
            "sway": 0o755, "swaymsg": 0o755, "clipboard-bridge": 0o755, "libwlroots-0.20.so": 0o644,
            "NOTICES.txt": 0o644, "session.py": 0o644, "config": 0o644,
        }
        self.assertEqual({f.name for f in self.workspace.iterdir()}, set(entries))
        for name, mode in entries.items():
            path = self.workspace / name
            directory = self.sources if name in ("session.py", "config") else self.outputs
            self.assertEqual(path.read_bytes(), (directory / name).read_bytes())
            self.assertEqual(path.stat().st_mode & 0o777, mode)
        self.assertEqual(len(json.loads(self.receipt.read_text())["files"]), 11)

    def old_preview(self):
        self.install()
        record = json.loads(self.receipt.read_text())
        for path in self.workspace.iterdir():
            del record["files"][str(path)]
            path.unlink()
        self.workspace.rmdir()
        self.assertEqual(len(record["files"]), 4)
        self.receipt.write_text(json.dumps(record))

    def old_generation(self):
        """What a wlroots 0.17 release left: the same files under the old library name."""
        self.install()
        record = json.loads(self.receipt.read_text())
        current = self.workspace / "libwlroots-0.20.so"
        retired = current.rename(self.workspace / "libwlroots.so.12")
        record["files"][str(retired)] = record["files"].pop(str(current))
        self.receipt.write_text(json.dumps(record))
        return retired

    def test_replaces_and_removes_a_wlroots_0_17_installation(self):
        retired = self.old_generation()
        self.install()
        self.assertFalse(retired.exists())
        self.check_workspace()
        self.uninstall()
        retired = self.old_generation()
        self.uninstall()
        self.assertFalse(retired.exists() or self.receipt.exists() or self.workspace.exists())
        retired = self.old_generation()
        retired.write_text("edited")
        before = self.receipt.read_bytes()
        self.install(success=False)
        self.assertEqual(retired.read_text(), "edited")
        self.assertEqual(self.receipt.read_bytes(), before)
        self.assert_preserved()

    def invoke(self, *command, success=True):
        result = subprocess.run(command, env=self.env, capture_output=True, text=True,
                                cwd=self.work, timeout=10)
        if success:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
        return result.stdout

    def install(self, success=True):
        self.invoke(self.repo / "install.sh", "--no-build", success=success)

    def uninstall(self, success=True):
        self.invoke(self.repo / "uninstall.sh", success=success)

    def test_update_and_uninstall_preserve_user_and_rack_files(self):
        self.install()
        self.assert_preserved()
        self.check_workspace()
        self.assertFalse((self.home / "workspace.args").exists())
        icon = self.data / f"icons/hicolor/scalable/apps/{APP}.svg"
        mime = self.data / f"mime/packages/{APP}.xml"
        receipt = self.data / "sc7-vitals/install.json"
        managed = (self.binary, self.desktop, icon, mime, receipt, *self.workspace.iterdir())
        before = {p: p.read_bytes() for p in managed}
        self.install()
        self.assertEqual(before, {p: p.read_bytes() for p in managed})
        self.assertEqual(self.binary.stat().st_mode & 0o777, 0o755)
        self.assertEqual(self.desktop.stat().st_mode & 0o777, 0o644)
        self.assertEqual(receipt.stat().st_mode & 0o777, 0o600)
        self.built.write_text("#!/bin/sh\nexit 0\n")
        (self.outputs / "sway").write_text("new compositor\n")
        self.install()
        self.check_workspace()
        self.assertEqual(self.binary.read_bytes(), self.built.read_bytes())
        self.uninstall()
        self.assertFalse(any(p.exists() for p in managed))
        self.assertFalse(receipt.parent.exists())
        self.assertNotIn(APP, (self.data / "applications/mimeinfo.cache").read_text())
        self.assertNotIn(MIME, (self.data / "mime/globs2").read_text())
        self.uninstall()
        self.assert_preserved()

    def test_gio_launch_and_document_association(self):
        self.install()
        self.invoke("desktop-file-validate", self.desktop)
        info = self.invoke("gio", "info", "-a", "standard::content-type", self.sample)
        self.assertIn(MIME, info)
        self.assertIn(APP, self.invoke("gio", "mime", MIME))
        self.launches()

    def launches(self):
        for i, args in enumerate([[], [str(self.sample)]]):
            self.invoke("gio", "launch", self.desktop, *args)
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline:
                lines = self.log.read_text().splitlines() if self.log.exists() else []
                if len(lines) > i:
                    self.assertEqual(json.loads(lines[i]), [str(self.binary), *args])
                    break
                time.sleep(0.02)
            else:
                self.fail("Desktop launcher did not start the fixture")

    def test_custom_data_and_bin_paths_and_literal_metacharacters(self):
        self.data = self.work / "user data"
        self.binary = self.work / 'bin "quote $cash `tick %percent =equals \\slash' / "sc7-vitals"
        self.env.update(XDG_DATA_HOME=str(self.data), XDG_BIN_HOME=str(self.binary.parent),
                        XDG_CONFIG_HOME=str(self.work / "custom config Δ"))
        self.install()
        self.assertFalse(self.autostart.exists())
        self.enable_autostart()
        self.invoke("desktop-file-validate", self.autostart)
        self.launches()
        self.check_workspace()
        self.uninstall()
        self.assertFalse(self.binary.exists() or self.desktop.exists())
        self.assertFalse(self.autostart.exists())
        self.assert_preserved()

    def test_autostart_is_opt_in_and_survives_an_upgrade(self):
        self.install()
        self.assertFalse(self.autostart.exists())
        original = self.enable_autostart()
        inode = self.autostart.stat().st_ino
        self.built.write_text("#!/bin/sh\nexit 0\n")
        self.install()
        self.assertEqual(self.autostart.stat().st_ino, inode)
        self.assertEqual(self.autostart.read_bytes(), original)
        self.assertNotIn(str(self.autostart), json.loads(self.receipt.read_text())["files"])
        self.uninstall()
        self.assertFalse(self.autostart.exists())
        self.assert_preserved()

    def test_autostart_requires_installation_receipt(self):
        self.install()
        original = self.enable_autostart()
        self.receipt.unlink()
        self.uninstall()
        self.assertEqual(self.autostart.read_bytes(), original)
        self.assertTrue(self.binary.is_file())
        self.assert_preserved()

    def test_edited_or_unrelated_autostart_survives(self):
        self.install()
        original = self.enable_autostart()
        for contents in (original[:-1], original.replace(b"Terminal=false", b"Terminal=true "),
                         original + b"Hidden=true\n", b"[Desktop Entry]\nExec=unrelated\n"):
            with self.subTest(contents=contents[-19:]):
                self.autostart.write_bytes(contents)
                self.install()
                self.assertEqual(self.autostart.read_bytes(), contents)
                self.uninstall()
                self.assertEqual(self.autostart.read_bytes(), contents)
        self.assert_preserved()

    def test_linked_autostart_is_left_alone(self):
        self.install()
        original = self.enable_autostart()
        target = self.work / "managed elsewhere.desktop"
        self.autostart.rename(target)
        self.autostart.symlink_to(target)
        self.install()
        self.uninstall()
        self.assertTrue(self.autostart.is_symlink())
        self.assertEqual(target.read_bytes(), original)
        config = self.work / "linked login folder"
        config.mkdir()
        (config / "autostart").symlink_to(self.work / "managed elsewhere")
        self.env["XDG_CONFIG_HOME"] = str(config)
        self.autostart.parent.resolve().mkdir()
        self.autostart.write_bytes(original)
        self.install()
        self.uninstall()
        self.assertEqual(self.autostart.read_bytes(), original)
        self.assert_preserved()

    def test_installer_can_upgrade_the_four_file_preview(self):
        self.old_preview()
        old = self.receipt.read_bytes()
        self.workspace.mkdir()
        foreign = self.workspace / "session.py"
        foreign.write_text("unmanaged\n")
        self.install(success=False)
        self.assertEqual(self.receipt.read_bytes(), old)
        self.assertEqual(foreign.read_text(), "unmanaged\n")
        foreign.unlink()
        self.install()
        self.check_workspace()
        self.uninstall()
        self.assertFalse(self.workspace.exists())
        self.assert_preserved()

    def test_old_receipt_cannot_remove_an_unmanaged_workspace(self):
        self.old_preview()
        self.workspace.mkdir()
        foreign = self.workspace / "sway"
        foreign.write_text("unmanaged\n")
        self.uninstall()
        self.assertFalse(self.binary.exists() or self.receipt.exists())
        self.assertEqual(foreign.read_text(), "unmanaged\n")
        self.assert_preserved()

    def test_workspace_changes_and_symlinks_are_protected(self):
        self.workspace.parent.mkdir(parents=True)
        self.workspace.symlink_to(self.data / "sc7-rack/workspace")
        self.install(success=False)
        self.assertFalse(self.binary.exists())
        self.workspace.unlink()
        self.install()
        config = self.workspace / "config"
        config.write_text("edited\n")
        self.install(success=False)
        self.uninstall(success=False)
        self.assertEqual(config.read_text(), "edited\n")
        self.assertTrue(self.binary.exists())
        shutil.copyfile(self.sources / "config", config)
        extra = self.workspace / "user.txt"
        extra.write_text("user content")
        self.uninstall()
        self.assertEqual(list(self.workspace.iterdir()), [extra])
        self.assert_preserved()

    def test_incomplete_workspace_build_never_changes_installation(self):
        (self.outputs / "sway").chmod(0o644)
        self.install(success=False)
        self.assertFalse(self.binary.exists() or self.receipt.exists())
        (self.outputs / "sway").chmod(0o755)
        self.install()
        old = self.receipt.read_bytes()
        (self.outputs / "libwlroots-0.20.so").unlink()
        self.built.write_text("new release\n")
        self.install(success=False)
        self.assertNotEqual(self.binary.read_bytes(), self.built.read_bytes())
        self.assertEqual(self.receipt.read_bytes(), old)
        self.uninstall()
        self.assert_preserved()

    def test_foreign_files_symlinks_and_user_edits_stop_replacement(self):
        self.desktop.write_text("unrelated")
        self.install(success=False)
        self.assertFalse(self.binary.exists())
        self.assertEqual(self.desktop.read_text(), "unrelated")
        self.desktop.unlink()
        self.binary.symlink_to(self.protected[2])
        self.install(success=False)
        self.assertTrue(self.binary.is_symlink())
        self.binary.unlink()
        self.install()
        self.desktop.write_text("edited")
        self.install(success=False)
        self.uninstall(success=False)
        self.assertEqual(self.desktop.read_text(), "edited")
        self.assertTrue(self.binary.is_file())
        self.assert_preserved()

    def test_failed_cache_update_rolls_back_old_installation(self):
        self.install()
        startup = self.enable_autostart()
        previous = self.binary.read_bytes()
        old_workspace = {f: f.read_bytes() for f in self.workspace.iterdir()}
        self.built.write_text("#!/bin/sh\nexit 7\n")
        (self.sources / "config").write_text("new\n")
        fake = self.work / "update-desktop-database"
        fake.write_text("#!/bin/sh\nexit 4\n")
        fake.chmod(0o755)
        self.env["PATH"] = str(self.work) + ":/usr/bin:/bin"
        self.install(success=False)
        self.assertEqual(self.binary.read_bytes(), previous)
        self.assertEqual(old_workspace, {f: f.read_bytes() for f in self.workspace.iterdir()})
        self.uninstall(success=False)
        self.assertTrue(self.desktop.is_file())
        self.assertEqual(self.autostart.read_bytes(), startup)
        self.assertEqual(self.autostart.stat().st_mode & 0o777, 0o600)
        self.assertEqual(old_workspace, {f: f.read_bytes() for f in self.workspace.iterdir()})
        fake.unlink()
        self.uninstall()
        self.assertFalse(self.autostart.exists())
        self.assert_preserved()

    def killed_after(self, writes, action="install"):
        """Run the installer and end it with SIGKILL after it placed this many files."""
        wrapper = (
            "import os, runpy, signal, sys\n"
            "left = [int(sys.argv[2])]\n"
            "def counted(call):\n"
            "    def run(*args, **kwargs):\n"
            "        call(*args, **kwargs)\n"
            "        left[0] -= 1\n"
            "        if not left[0]:\n"
            "            os.kill(os.getpid(), signal.SIGKILL)\n"
            "    return run\n"
            "os.replace, os.link = counted(os.replace), counted(os.link)\n"
            "sys.argv = [sys.argv[1], sys.argv[3]]\n"
            "runpy.run_path(sys.argv[0], run_name='__main__')\n"
        )
        script = self.repo / "scripts/install_launchers.py"
        result = subprocess.run(["/usr/bin/python3", "-B", "-c", wrapper, script, str(writes), action],
                                env=self.env, capture_output=True, text=True, cwd=self.work, timeout=10)
        self.assertEqual(result.returncode, -9, result.stderr)

    def test_an_interrupted_installation_or_upgrade_can_be_run_again(self):
        for writes in (1, 6, 10):
            self.killed_after(writes)
            self.assertFalse(self.receipt.exists())
            self.install()
            self.check_workspace()
            self.uninstall()
        for writes in (1, 3):
            self.install()
            self.built.write_text(f"#!/bin/sh\nexit {writes}\n")
            for name in ("sway", "swaymsg"):
                (self.outputs / name).write_text(f"{name} after {writes}\n")
            before = self.receipt.read_bytes()
            self.killed_after(writes)
            self.assertEqual(self.receipt.read_bytes(), before)
            self.install()
            self.check_workspace()
            self.assertEqual(self.binary.read_bytes(), self.built.read_bytes())
            self.uninstall()
        self.assertFalse(self.binary.exists() or self.receipt.exists() or self.workspace.exists())
        self.assertEqual(list(self.home.rglob(".sc7vitals-partial-*")), [])
        self.assert_preserved()

    def test_default_build_is_locked_before_copy(self):
        cargo = self.work / "cargo"
        cargo.write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$HOME/build.args"\n')
        cargo.chmod(0o755)
        (self.work / "rustc").symlink_to("/bin/true")
        self.env["PATH"] = str(self.work) + ":/usr/bin:/bin"
        self.env["RACK_SOURCE"] = str(self.work / "read-only Rack checkout")
        self.invoke(self.repo / "install.sh")
        self.assertEqual((self.home / "build.args").read_text().splitlines(),
                         ["build", "--release", "--locked", "--target-dir", "target"])
        self.assertTrue(self.binary.exists())
        self.assertEqual((self.home / "workspace.args").read_text().strip(), self.env["RACK_SOURCE"])
        self.check_workspace()
        self.uninstall()
        self.assert_preserved()


if __name__ == "__main__":
    unittest.main()
