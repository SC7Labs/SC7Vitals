#!/usr/bin/env python3
"""Exercise the installer preflight without launching any package programs."""
import contextlib
import io
import os
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import doctor


def fixture(path, machine=62, exporting=False):
    """Small non-runnable ELF with a DT_NEEDED, global symbol and weak import."""
    strings = b"\0libexample.so.1\0GLIBC_2.39\0required_fn\0optional_fn\0"
    dynamic = struct.pack("<QQ", 1, 1)
    symbols = struct.pack("<IBBH16x", strings.index(b"required"), 16, 0, int(exporting))
    symbols += struct.pack("<IBBH16x", strings.index(b"optional"), 32, 0, 0)
    header = bytearray(64)
    header[:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<H", header, 18, machine)
    struct.pack_into("<Q", header, 40, 64)
    struct.pack_into("<HH", header, 58, 64, 3)
    tables = bytearray()
    data = bytearray()
    for kind, content in ((3, strings), (6, dynamic), (11, symbols)):
        tables += struct.pack("<4xI16xQQI20x", kind, 256 + len(data), len(content), 0)
        data += content
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(header + tables + data)
    path.chmod(0o755)


class RuntimeTests(unittest.TestCase):
    def setUp(self):
        # A temporary system partition may disallow executable files.
        target = doctor.ROOT / "target"
        target.mkdir(exist_ok=True)
        temp = tempfile.TemporaryDirectory(dir=target)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for entry in doctor.PAYLOAD:
            fixture(self.root / entry)
        self.library = self.root / "libexample.so.1"
        fixture(self.library, exporting=True)
        self.cache = {self.library.name: [self.library]}
        for mock in (patch.object(doctor, "system_libraries", return_value=self.cache),
                     patch.object(os, "confstr", return_value="glibc 2.39")):
            mock.start()
            self.addCleanup(mock.stop)

    def test_static_checks_accept_weak_import_and_skip_wrong_architecture_library(self):
        other = self.root / "another-abi"
        fixture(other, machine=183)
        self.cache[self.library.name].insert(0, other)
        with patch.object(doctor.subprocess, "Popen", side_effect=AssertionError):
            self.assertEqual(doctor.check_runtime(self.root, 62), "2.39")

    def test_old_glibc_and_wrong_architecture(self):
        with patch.object(os, "confstr", return_value="glibc 2.9"):
            with self.assertRaisesRegex(ValueError, "glibc 2.39"):
                doctor.check_runtime(self.root, 62)
        with self.assertRaisesRegex(ValueError, "CPU"):
            doctor.check_runtime(self.root, 183)

    def test_missing_library_and_incompatible_symbol(self):
        fixture(self.library, exporting=False)
        with self.assertRaisesRegex(ValueError, "required_fn"):
            doctor.check_runtime(self.root, 62)
        self.cache.clear()
        with self.assertRaisesRegex(ValueError, "libexample.so.1"):
            doctor.check_runtime(self.root, 62)

    def test_private_swaymsg_is_required_even_with_system_copy(self):
        (self.root / "workspace/swaymsg").unlink()
        with self.assertRaisesRegex(ValueError, "swaymsg"):
            doctor.check_runtime(self.root, 62)

    def test_truncated_binary_is_reported_without_a_traceback(self):
        path = self.root / "workspace/sway"
        path.write_bytes(path.read_bytes()[:70])
        with self.assertRaisesRegex(ValueError, "Truncated ELF"):
            doctor.check_runtime(self.root, 62)


class PreflightTests(unittest.TestCase):
    def run_check(self, *args):
        out = io.StringIO()
        with (patch.dict(os.environ, {}, clear=True), patch.object(os, "geteuid", return_value=1000),
              patch.object(doctor, "FILES", Path("/dev/null")),
              patch.object(doctor, "check_runtime", return_value="2.39"),
              contextlib.redirect_stdout(out), contextlib.redirect_stderr(out)):
            code = doctor.main(args)
        return code, out.getvalue()

    def test_offline_login_and_missing_files_are_advisory(self):
        with patch.object(doctor.shutil, "which", return_value=True):
            code, out = self.run_check()
        self.assertEqual(code, 0)
        self.assertIn("--dashboard", out)
        self.assertIn("Wayland login", out)

    def test_missing_desktop_tools_block_setup(self):
        with patch.object(doctor.shutil, "which", return_value=None):
            code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("shared-mime-info", out)
        self.assertIn("desktop-file-utils", out)

    def test_only_source_builds_need_compiler_tools(self):
        with patch.object(doctor.shutil, "which", side_effect=lambda tool: tool != "rustc"):
            self.assertEqual(self.run_check()[0], 0)
            code, out = self.run_check("--source")
        self.assertEqual(code, 1)
        self.assertIn("rustc", out)

    def test_python_minimum_applies_to_both_packages(self):
        with (patch.object(sys, "version_info", (3, 9)), patch.object(doctor.shutil, "which", return_value=True)):
            for args in ((), ("--source",)):
                code, out = self.run_check(*args)
                self.assertEqual(code, 1)
                self.assertIn("Python 3.10", out)

    def test_private_wayland_socket(self):
        with tempfile.TemporaryDirectory() as runtime:
            env = dict(XDG_RUNTIME_DIR=runtime, WAYLAND_DISPLAY="test-display")
            with patch.dict(os.environ, env, clear=True):
                self.assertFalse(doctor.wayland_ready())
                with patch.object(Path, "is_socket", return_value=True):
                    self.assertTrue(doctor.wayland_ready())
                    Path(runtime).chmod(0o755)
                    self.assertFalse(doctor.wayland_ready())


if __name__ == "__main__":
    unittest.main()
