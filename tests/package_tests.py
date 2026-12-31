#!/usr/bin/env python3
"""Verify local review archives and install under an isolated desktop profile."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from scripts import package as packager

DIST = ROOT / "dist"
VERSION = (ROOT / "VERSION").read_text().strip()
HOST = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]


class ArchiveTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="release Δ ", dir=ROOT / "target")
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)

    def unpack(self, kind):
        prefix = f"SC7Vitals-{VERSION}-{kind}"
        archive = DIST / (prefix + ".tar.gz")
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.assertIn(f"{checksum}  {archive.name}", (DIST / "SHA256SUMS").read_text().splitlines())
        with tarfile.open(archive) as payload:
            for entry in payload:
                path = Path(entry.name)
                self.assertTrue(entry.isfile() and path.parts[0] == prefix and ".." not in path.parts)
                self.assertFalse({".agent", ".git", "__pycache__"} & set(path.parts))
                self.assertNotIn(path.name, ("AGENTS.md", ".env", "HANDOFF.md"))
                self.assertNotIn(path.suffix, (".sc7vitals", ".pyc", ".log", ".jsonl", ".png", ".jpg"))
                if path.parts[1] == "docs":
                    self.assertIn(path.name, ("DEPLOYMENT.md", "USER_GUIDE.md", "COMPATIBILITY.md",
                                              "COMPOSITOR_BUILD.md"))
                self.assertEqual((entry.uid, entry.gid, entry.mtime), (0, 0, 0))
                self.assertIn(entry.mode, (0o644, 0o755))
                dest = self.temp / path
                dest.parent.mkdir(parents=True, exist_ok=True)
                with payload.extractfile(entry) as src, dest.open("xb") as out:
                    data = src.read()
                    packager.check_content({entry.name: data})
                    out.write(data)
                dest.chmod(entry.mode)
        return self.temp / prefix

    def test_source_includes_private_compositor_inputs(self):
        repo = self.unpack("source")
        self.assertFalse((repo / "target").exists())
        for relative in ("Cargo.toml", "Cargo.lock", "workspace/build.sh", "workspace/notices.py",
                         "workspace/session.py", "workspace/config", "scripts/release.sh",
                         "tests/package_tests.py"):
            self.assertEqual((repo / relative).read_bytes(), (ROOT / relative).read_bytes())
        for subdir in ("bridge", "patches"):
            for path in (ROOT / "workspace" / subdir).iterdir():
                if path.is_file():
                    self.assertEqual((repo / path.relative_to(ROOT)).read_bytes(), path.read_bytes())
        self.assertEqual((repo / "workspace/build.sh").stat().st_mode & 0o777, 0o755)
        subprocess.run(["bash", "-n", "workspace/build.sh"], cwd=repo, check=True)
        for source in (ROOT / "src").rglob("*.rs"):
            self.assertEqual((repo / source.relative_to(ROOT)).read_bytes(), source.read_bytes())
        self.assertFalse((repo / "assets/screenshots").exists())

    def test_repack_and_reject_private_inputs(self):
        # Use the extracted source, with only the existing platform build
        # products added. This checks the published inputs are self-contained.
        repo = self.unpack("source")
        platform = self.unpack(HOST)
        shutil.copytree(platform / "target", repo / "target")
        subprocess.run([sys.executable, "-B", "scripts/package.py"], cwd=repo, check=True, timeout=60)
        self.assertEqual((DIST / "SHA256SUMS").read_bytes(), (repo / "dist/SHA256SUMS").read_bytes())
        for data in (str(ROOT / "build").encode(), b"/" + b"home/example/work", b"\x89PNG\r\n"):
            with self.assertRaises(SystemExit):
                packager.check_content({"unexpected": data})

    def test_target_inventory_notices_and_native_versions(self):
        package = self.unpack(HOST)
        src = self.unpack("source")
        report = json.loads((package / "DEPENDENCIES.json").read_text())
        self.assertEqual(report["version"], VERSION)
        self.assertEqual(report["source_archive_sha256"],
                         packager.digest((DIST / f"SC7Vitals-{VERSION}-source.tar.gz").read_bytes()))
        for rel, digest in report["install_sha256"].items():
            self.assertEqual(packager.digest((package / rel).read_bytes()), digest)
        self.assertEqual(report["target"], HOST)
        self.assertEqual(report["cargo_lock_sha256"], packager.digest((src / "Cargo.lock").read_bytes()))
        for rel, digest in report["runtime_sha256"].items():
            self.assertEqual(packager.digest((package / rel).read_bytes()), digest)
        for rel, digest in report["patches_sha256"].items():
            self.assertEqual(packager.digest((src / rel).read_bytes()), digest)
        notices = (package / "THIRD_PARTY_NOTICES.txt").read_text()
        self.assertTrue(report["rust_build_dependencies"])
        for dep in report["rust_build_dependencies"]:
            self.assertIn(f"{dep['name']} {dep['version']}    {dep['license']}\n", notices)
        workspace = package / "target/workspace"
        native = (workspace / "NOTICES.txt").read_text()
        for text in ("LGPL 2.1", "server-decoration.xml (source)", "idle.xml (source)",
                     "pointer-gestures-unstable-v1.xml", "Copyright © 2015, 2021 Red Hat Inc."):
            self.assertIn(text, native)
        self.assertEqual({c["name"] for c in report["native"]}, {"sway", "wlroots"})
        for component in report["native"]:
            self.assertIn(component["revision"], native)
            self.assertEqual(component["sha256"], packager.digest((workspace / component["file"]).read_bytes()))
            pattern = component["name"] + r" version (\d+\.\d+(?:\.\d+)?)"
            observed = re.search(pattern.encode(), (workspace / "sway").read_bytes())
            self.assertEqual(observed[1].decode(), component["version"])

    def test_retired_source_is_ignored_without_disclosing_its_value(self):
        package = self.unpack(HOST)
        exe = package / "target/release/sc7-vitals"
        env = {"HOME": str(self.temp), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}
        value = "unused-legacy-source"
        for flags in (["--source", value], ["--source=" + value], ["--source", ""]):
            result = subprocess.run([exe, *flags, "--sample", "1"], env=env, check=True,
                                    text=True, timeout=15, capture_output=True)
            self.assertNotIn(value, result.stdout + result.stderr)
            self.assertNotIn("inference", json.loads(result.stdout))
            if flags[-1]:
                self.assertIn("retired", result.stderr)

    def test_upgrade_failure_and_rollback_preserve_user_data_and_rack(self):
        original = self.unpack(HOST)
        updated = self.temp / "candidate"
        shutil.copytree(original, updated)
        for name in ("config", "session.py"):
            with (updated / "workspace" / name).open("a") as f:
                f.write("\n# isolated package transition fixture\n")

        home = self.temp / "Desktop Δ"
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}
        app = home / ".local/share/sc7-vitals"
        binary = home / ".local/bin/sc7-vitals"
        preserved = {
            home / ".config/sc7-vitals/settings.json": b'{"history_secs":30,"interval_ms":100}',
            home / ".config/sc7-vitals/bookmarks/offsets.json": b'[100]',
            home / "Documents/SC7Vitals/example.sc7vitals": b"document fixture",
            home / ".config/sc7-rack/renderer": b"rack renderer fixture",
            home / ".local/share/applications/sc7-rack.desktop": b"rack launcher fixture",
        }
        for path, data in preserved.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

        def change(folder, action="install", environment=env, expect_success=True):
            args = ["./install.sh", "--no-build"] if action == "install" else ["./uninstall.sh"]
            proc = subprocess.run(args, cwd=folder, env=environment, capture_output=True, timeout=15)
            self.assertEqual(proc.returncode == 0, expect_success, proc.stderr)
            for path, data in preserved.items():
                self.assertEqual(path.read_bytes(), data)

        def snapshot():
            receipt = app / "install.json"
            files = json.loads(receipt.read_text())["files"]
            for name, expected in files.items():
                self.assertTrue(Path(name).is_relative_to(home))
                self.assertEqual(packager.digest(Path(name).read_bytes()), expected)
            return receipt.read_bytes(), login.read_bytes()

        # Reject a modified install input before writing anything. Create an
        # intentionally distinct, internally consistent package for rollback.
        change(updated, expect_success=False)
        self.assertFalse(binary.exists() or app.exists())
        manifest = updated / "DEPENDENCIES.json"
        inventory = json.loads(manifest.read_text())
        for rel in ("workspace/config", "workspace/session.py"):
            inventory["install_sha256"][rel] = packager.digest((updated / rel).read_bytes())
        manifest.write_text(json.dumps(inventory))
        change(original)
        subprocess.run([binary, "--autostart", "on"], check=True, env=env, capture_output=True)
        login = home / ".config/autostart/dev.sc7labs.vitals.desktop"
        before = snapshot()
        shim = self.temp / "fail"
        shim.mkdir()
        helper = shim / "update-desktop-database"
        helper.write_text("#!/bin/sh\nexit 23\n")
        helper.chmod(0o755)
        change(updated, environment=dict(env, PATH=f"{shim}:{env['PATH']}"), expect_success=False)
        self.assertEqual(snapshot(), before)
        change(updated)
        candidate = snapshot()
        self.assertNotEqual(before[0], candidate[0])
        self.assertEqual(before[1], candidate[1])
        change(original)
        self.assertEqual(snapshot(), before)
        change(original, "uninstall")
        self.assertFalse(binary.exists() or app.exists() or login.exists())

    def test_first_run_import_and_inactive_controls(self):
        package = self.unpack(HOST)
        home = self.temp / "Import profile Δ"
        runtime = home / "runtime"
        runtime.mkdir(parents=True, mode=0o700)
        env = dict(HOME=str(home), PATH="/usr/bin:/bin", LANG="C.UTF-8",
                   XDG_RUNTIME_DIR=str(runtime))
        rack = home / ".config/sc7-rack/settings.json"
        rack.parent.mkdir(parents=True)
        (home / "Files Δ").mkdir()
        source = dict(files_path="~/Files Δ", share_clipboard=False, endpoint="lad",
                      gpu_custom_command="fixture only", interval_ms=50)
        rack.write_text(json.dumps(source))
        binary = package / "target/release/sc7-vitals"
        subprocess.run([binary, "--import-rack"], env=env, check=True, capture_output=True)
        settings = home / ".config/sc7-vitals/settings.json"
        initial = settings.read_bytes()
        prefs = json.loads(initial)
        self.assertEqual(prefs["files_path"], str(home / "Files Δ"))
        self.assertFalse(prefs["share_clipboard"])
        self.assertNotIn("endpoint", prefs)
        self.assertNotIn("gpu_custom_command", prefs)
        self.assertNotEqual(prefs["interval_ms"], source["interval_ms"])
        self.assertEqual(settings.stat().st_mode & 0o777, 0o600)
        self.assertEqual(json.loads(rack.read_text()), source)
        self.assertFalse((home / ".config/autostart").exists())
        rack.write_text(json.dumps(dict(files_path=str(home), share_clipboard=True)))
        result = subprocess.run([binary, "--import-rack"], env=env, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(settings.read_bytes(), initial)
        for option in ("--status", "--stop"):
            result = subprocess.run([binary, option], env=env, text=True, timeout=10, capture_output=True)
            self.assertEqual(result.returncode, int(option == "--status"))
            self.assertIn("stopped", result.stdout)
        self.assertFalse(list(runtime.iterdir()))

    def test_missing_inventory_never_falls_back_to_unchecked_install(self):
        package = self.unpack(HOST)
        home = self.temp / "Empty"
        home.mkdir()
        (package / "DEPENDENCIES.json").unlink()
        env = dict(HOME=str(home), PATH="/usr/bin:/bin", LANG="C.UTF-8")
        for args in (["./install.sh"], ["./install.sh", "--no-build"],
                     ["/usr/bin/python3", "-I", "scripts/install_launchers.py", "install"]):
            result = subprocess.run(args, cwd=package, env=env, capture_output=True, timeout=15)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(list(home.iterdir()))

    def test_platform_install_reinstall_and_remove(self):
        package = self.unpack(HOST)
        home = self.temp / 'Disposable home 50% $ " Δ'
        home.mkdir()
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}
        binary = home / ".local/bin/sc7-vitals"
        app = home / ".local/share/sc7-vitals"
        workspace = app / "workspace"

        def run(*args):
            return subprocess.check_output(args, cwd=package, env=env, text=True, timeout=15)

        self.assertGreater((package / "THIRD_PARTY_NOTICES.txt").stat().st_size, 0)
        self.assertFalse((package / "workspace/build.sh").exists())
        login = home / ".config/autostart/dev.sc7labs.vitals.desktop"
        for upgrade in (False, True):
            if not upgrade:
                self.assertIn("match the included inventory", run("./install.sh", "--check"))
                self.assertFalse(app.exists() or binary.exists())
                run("./install.sh")
            else:
                run("./install.sh", "--no-build")
            self.assertEqual(run(binary, "--version").strip(), f"SC7Vitals {VERSION}")
            self.assertIn("--workspace", run(binary, "--help"))
            self.assertEqual(login.exists(), upgrade)
            self.assertTrue(run(binary, "--autostart", "status").strip().endswith("on" if upgrade else "off"))
            run(binary, "--autostart", "on")
            run("desktop-file-validate", login)
            self.assertIn(next(s for s in login.read_text().splitlines() if s.startswith("Exec=")) + " %f\n",
                          (home / ".local/share/applications/dev.sc7labs.vitals.desktop").read_text())
            receipt = json.loads((app / "install.json").read_text())
            self.assertEqual(len(receipt["files"]), 13)
            for path in ("workspace/session.py", "workspace/config", "target/workspace/sway",
                         "target/workspace/clipboard-bridge", "target/workspace/libwlroots.so.12",
                         "target/workspace/swaymsg",
                         "target/workspace/NOTICES.txt"):
                installed = workspace / Path(path).name
                self.assertEqual(installed.read_bytes(), (ROOT / path).read_bytes())
                self.assertEqual(installed.stat().st_mode, (package / path).stat().st_mode)
            for notice in packager.NOTICES:
                self.assertEqual((workspace / notice).read_bytes(), (package / notice).read_bytes())
            self.assertIn("swaymsg version", run(workspace / "swaymsg", "--version"))
            self.assertIn(str(workspace / "libwlroots.so.12"), run("ldd", workspace / "sway"))
            self.assertIn("sway version", run(workspace / "sway", "--version").lower())
            run(workspace / "clipboard-bridge", "--help")
        run("./uninstall.sh")
        self.assertFalse(binary.exists() or app.exists() or login.exists())


if __name__ == "__main__":
    unittest.main()
