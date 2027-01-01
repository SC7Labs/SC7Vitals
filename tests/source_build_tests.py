#!/usr/bin/env python3
"""Check source setup in a fresh directory without external Git access or a build."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]


class WorkspacePrerequisites(unittest.TestCase):
    def setUp(self):
        # Keep executable fixtures on the source filesystem. TMPDIR can be noexec.
        home = tempfile.TemporaryDirectory(prefix="Vitals build Δ ", dir=ROOT)
        self.addCleanup(home.cleanup)
        self.root = Path(home.name)
        self.workspace = self.root / "workspace"
        self.patches = self.workspace / "patches"
        self.patches.mkdir(parents=True)
        self.script = self.workspace / "build.sh"
        shutil.copy2(ROOT / "workspace/build.sh", self.script)
        for pin in (ROOT / "workspace/patches").glob("*_BASE_REVISION"):
            shutil.copy2(pin, self.patches)
        tools = self.root / "tools"
        tools.mkdir()
        self.env = dict(HOME=str(self.root), PATH=f"{tools}:/usr/bin:/bin", LANG="C.UTF-8",
                        GIT_ALLOW_PROTOCOL="", GIT_CONFIG_NOSYSTEM="1",
                        LGPL21_PATH=str(ROOT / "LICENSE"), JOBS="2")
        # Limit the tool shims to the probes. Invoking a builder fails the test.
        for tool, check in {
            "meson": 'test "$1" = --version',
            "pkg-config": 'test "$1" = --exists && { test -z "$MISSING" || '
                          '{ test "$2" != egl && test "$2" != "wayland-server >= 1.24"; }; }',
            "cc": 'test "$1" = -E',
            "ninja": "exit 1",
            "wayland-scanner": "exit 1",
        }.items():
            path = tools / tool
            path.write_text("#!/bin/sh\n" + check + "\n")
            path.chmod(0o755)

    def check(self, *, success=True, **options):
        result = subprocess.run([self.script, "--check"], cwd=self.root,
                                env=self.env | options, capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0 if success else 1, result.stderr)
        self.assertFalse((self.root / "target").exists())
        return result.stdout if success else result.stderr

    def test_fresh_tarball_does_not_fetch_or_require_rack(self):
        self.assertIn("No sources fetched", self.check())

    def test_collect_missing_packages_and_reject_invalid_settings(self):
        errors = self.check(success=False, MISSING="1")
        self.assertIn("wayland-server >= 1.24", errors)
        self.assertIn("egl", errors)
        self.assertIn("JOBS", self.check(success=False, JOBS="0"))
        self.assertIn("LGPL21_PATH", self.check(success=False, LGPL21_PATH="missing"))
        self.assertIn("Missing build tools", self.check(success=False, MESON="missing"))

    def test_local_commits_work_in_mirrors_and_checkouts(self):
        vendor = self.root / "vendor"
        self.assertIn("Missing local Git repository",
                      self.check(success=False, VITALS_VENDOR_DIR=str(vendor)))
        for name in ("wlroots", "sway"):
            repo = vendor / name
            repo.mkdir(parents=True)

            def git(*args, data=""):
                return subprocess.check_output(
                    ["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid", *args],
                    cwd=repo, env=self.env, input=data, text=True, timeout=5).strip()

            git("init", "--quiet", *(["--bare"] if name == "wlroots" else []))
            commit = git("commit-tree", git("mktree"), "-m", "fixture")
            (self.patches / f"{name.upper()}_BASE_REVISION").write_text(commit + "\n")
        self.check(VITALS_VENDOR_DIR=str(vendor))
        self.check(RACK_SOURCE=str(self.root))
        self.assertIn("either", self.check(success=False, RACK_SOURCE=str(self.root),
                                           VITALS_VENDOR_DIR=str(vendor)))
        (self.patches / "SWAY_BASE_REVISION").write_text("0" * 40 + "\n")
        self.assertIn("Missing pinned sway commit",
                      self.check(success=False, VITALS_VENDOR_DIR=str(vendor)))


if __name__ == "__main__":
    unittest.main()
