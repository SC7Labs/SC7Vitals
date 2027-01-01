#!/usr/bin/env python3
"""Build and extract a Debian package in a temporary directory, without installing it."""
import hashlib
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
VERSION = (ROOT / "VERSION").read_text().strip()
APP = "dev.sc7labs.vitals"


class DebianPackage(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory(prefix="Debian Δ ", dir=ROOT / "target")
        cls.addClassCleanup(temp.cleanup)
        cls.work = Path(temp.name)
        cls.dist = cls.work / "dist"
        cls.dist.mkdir()
        (cls.work / "scripts").mkdir()
        shutil.copy(ROOT / "scripts/build_deb.py", cls.work / "scripts")
        shutil.copy(ROOT / "VERSION", cls.work)
        platform, = (ROOT / "dist").glob(f"SC7Vitals-{VERSION}-*-linux-gnu.tar.gz")
        shutil.copy(platform, cls.dist)
        shutil.copy(ROOT / "dist/SHA256SUMS", cls.dist)
        cls.arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
        cls.deb = cls.dist / f"sc7vitals_{VERSION.replace('-', '~')}_{cls.arch}.deb"
        cls.command = [sys.executable, "-I", "-B", cls.work / "scripts/build_deb.py"]
        cls.checksum = subprocess.check_output(cls.command, text=True)
        cls.tree = cls.work / "extracted"
        subprocess.run(["dpkg-deb", "--raw-extract", cls.deb, cls.tree], check=True)

    def test_reproducible_build_and_checksum(self):
        line = f"{hashlib.sha256(self.deb.read_bytes()).hexdigest()}  {self.deb.name}\n"
        self.assertEqual(self.checksum, line)
        self.assertEqual(subprocess.check_output(self.command, text=True), line)
        self.assertEqual((self.dist / "SHA256SUMS").read_bytes(), (ROOT / "dist/SHA256SUMS").read_bytes())
        published = ROOT / "dist" / self.deb.name
        if published.exists():
            self.assertEqual(published.read_bytes(), self.deb.read_bytes())

    def test_bad_checksum_rejected_before_packaging(self):
        manifest = self.dist / "SHA256SUMS"
        original = manifest.read_bytes()
        try:
            manifest.write_text("")
            result = subprocess.run(self.command, text=True, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("checksum", result.stderr)
        finally:
            manifest.write_bytes(original)

    def test_package_identity_and_preview_replacement(self):
        def field(name):
            return subprocess.check_output(["dpkg-deb", "-f", self.deb, name], text=True).strip()

        self.assertEqual(field("Package"), "sc7vitals")
        self.assertEqual(field("Version"), VERSION.replace("-", "~"))
        self.assertEqual(field("Architecture"), self.arch)
        self.assertEqual(field("Conflicts"), "sc7-vitals")
        self.assertEqual(field("Replaces"), "sc7-vitals")
        self.assertTrue(field("Maintainer").startswith("SC7Labs <"))
        self.assertEqual(field("Homepage"), "https://sc7labs.dev")
        self.assertIn("SC7Vitals", field("Description"))
        self.assertFalse((self.tree / "usr/share/doc/sc7-vitals").exists())

    def test_control_and_ownership(self):
        self.assertEqual([p.name for p in (self.tree / "DEBIAN").iterdir()], ["control"])
        deps = subprocess.check_output(["dpkg-deb", "-f", self.deb, "Depends"], text=True)
        for required in ("python3 (>= 3.10)", "cosmic-files", "desktop-file-utils",
                         "shared-mime-info", "libgtk-3-", "libc6", "libwayland-client"):
            self.assertIn(required, deps)
        for private in ("sway", "wlroots", "sc7-vitals", "sc7vitals"):
            self.assertNotIn(private, deps)
        contents = subprocess.check_output(["dpkg-deb", "--fsys-tarfile", self.deb])
        with tarfile.open(fileobj=io.BytesIO(contents)) as tar:
            for item in tar:
                self.assertEqual((item.uid, item.gid, item.mtime), (0, 0, 0))
                self.assertNotIn(".agent", Path(item.name).parts)
                self.assertTrue(item.name in (".", "./usr") or item.name.startswith("./usr/"))
                if not item.issym():
                    executable = Path(item.name).name in {"sc7-vitals", "sway", "swaymsg", "clipboard-bridge"}
                    self.assertEqual(item.mode, 0o755 if item.isdir() or executable else 0o644)

    def test_workspace_and_desktop(self):
        usr = self.tree / "usr"
        exe = usr / "bin/sc7-vitals"
        self.assertEqual(str(exe.readlink()), "../lib/sc7-vitals/sc7-vitals")
        workspace = usr / "lib/sc7-vitals/workspace"
        self.assertEqual({p.name for p in workspace.iterdir()}, {
            "sway", "swaymsg", "libwlroots-0.20.so", "config", "session.py", "clipboard-bridge", "NOTICES.txt"})
        docs = usr / "share/doc/sc7vitals"
        for name in ("copyright", "COPYRIGHT-library.html", "THIRD_PARTY_NOTICES.txt", "NOTICES.txt",
                     "SECURITY.md", "RELEASE_NOTES.md", "docs/USER_GUIDE.md", "docs/DEPLOYMENT.md"):
            self.assertGreater((docs / name).stat().st_size, 0)
        for src, digest in json.loads((docs / "DEPENDENCIES.json").read_text())["runtime_sha256"].items():
            if src == "target/release/sc7-vitals":
                path = exe
            elif src.startswith("target/workspace/"):
                path = workspace / Path(src).name
            else:
                path = docs / Path(src).name
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), digest)
        desktop = usr / f"share/applications/{APP}.desktop"
        subprocess.run(["desktop-file-validate", desktop], check=True)
        for arg in ("%f", "--settings"):
            self.assertIn(f"Exec=/usr/bin/sc7-vitals {arg}\n", desktop.read_text())
        for asset in (f"metainfo/{APP}.metainfo.xml", f"mime/packages/{APP}.xml",
                      f"icons/hicolor/scalable/apps/{APP}.svg"):
            self.assertTrue((usr / "share" / asset).is_file())
        home = self.work / "home"
        runtime = home / "runtime"
        runtime.mkdir(mode=0o700, parents=True)
        env = dict(HOME=str(home), XDG_RUNTIME_DIR=str(runtime), PATH="/usr/bin:/bin", LANG="C.UTF-8")
        version = subprocess.check_output([exe, "--version"], env=env, text=True, timeout=10)
        self.assertEqual(version.strip(), f"SC7Vitals {VERSION}")
        status = subprocess.run([exe, "--status"], env=env, text=True, capture_output=True, timeout=10)
        self.assertEqual(status.returncode, 1, status.stderr)
        self.assertIn("stopped", status.stdout)
        self.assertFalse(list(runtime.iterdir()))


if __name__ == "__main__":
    unittest.main()
