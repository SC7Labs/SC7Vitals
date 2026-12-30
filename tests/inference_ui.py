#!/usr/bin/env python3
"""Exercise the debug renderer with synthetic, aggregate-only LAD reports.

Build with cargo build --locked. Compare the same renderer across small changes
instead of relying on exact fonts, OCR packages or a live inference server.
"""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

BIN = Path(__file__).resolve().parents[1] / "target/debug/sc7-vitals"
PANELS = ["Processor", "Graphics", "Memory", "Storage", "Inference"]


class InferenceUI(unittest.TestCase):
    def setUp(self):
        home = tempfile.TemporaryDirectory(prefix="vitals-Δ-ui-")
        self.addCleanup(home.cleanup)
        self.root = Path(home.name)
        self.env = dict(os.environ, XDG_CONFIG_HOME=home.name, TZ="UTC")
        self.settings = self.root / "sc7-vitals/settings.json"
        self.settings.parent.mkdir()
        self.counter = 0
        self.sample = self.report(
            model="Synthetic-Q4", promptTokS=840.1, decodeTokS=35.7, sessions=1, queued=3,
            modelTtftSec=0.184, contextUsed=6000, contextMax=8192, model_bytes=12 * 2**30,
            weights_bytes=10 * 2**30, gpu_layers=20, total_layers=40,
            promptTokens=6024, outputTokens=484)

    def report(self, **data):
        src = self.root / "Synthetic report.json"
        src.write_text(json.dumps(dict(data, backend="Synthetic test")))
        src.chmod(0o600)
        # Only the fixture's normalized inference fields enter the replay.
        raw = subprocess.check_output([BIN, "--source", src, "--sample", "1"],
                                      env=self.env, timeout=10)
        return json.loads(raw)["inference"]

    def picture(self, samples, *, hidden=False, pressure=0, focus="Auto"):
        self.counter += 1
        self.settings.write_text(json.dumps({"hidden": PANELS if hidden else [], "focus": focus}))
        frames = [
            dict(epoch_ms=1735689600000 + i * 1000, elapsed_ms=i * 1000,
                 inference=sample, delayed=[], gpus=[],
                 system=dict(cpu=dict(model="Synthetic CPU", cores=[], ccd_c=[]),
                             memory=dict(pressure_pct=pressure), disks=[], volumes=[], io_tasks=[]))
            for i, sample in enumerate(samples)
        ]
        doc = self.root / "Synthetic.sc7vitals"
        doc.write_text(json.dumps({"sc7vitals": 1, "frames": frames}))
        png = self.root / f"{self.counter}.png"
        subprocess.run([BIN, doc, "--source", "", "--render", png, "--range", "30",
                        "--size", "1150x840", "--dark"], env=self.env, check=True, timeout=10)
        return hashlib.sha256(png.read_bytes()).digest()

    def test_sidecar_units_and_visible_provenance(self):
        s = self.sample
        self.assertEqual(s["status"], "Connected")
        self.assertEqual(s["ttft_ms"], 184)
        self.assertEqual(s["context_pct"], 73.2421875)
        self.assertTrue(s["context_derived"])
        self.assertEqual(s["model_bytes"], 12 * 2**30)
        self.assertEqual(s["weights_bytes"], 10 * 2**30)
        base = self.picture([s], focus="Inference")
        for change in [dict(context_derived=False), dict(generation_derived=True),
                       dict(prompt_derived=True), dict(model_bytes=None),
                       dict(context_pct=None, kv_cache_pct=s["context_pct"])]:
            with self.subTest(change=change):
                self.assertNotEqual(base, self.picture([dict(s, **change)], focus="Inference"))

    def test_focus_uses_rates_without_sessions_and_prioritizes_alerts(self):
        def chart_changes(sessions, **options):
            a = dict(self.sample, sessions=sessions)
            b = dict(a, generation_tps=456)
            return self.picture([a], hidden=True, **options) != self.picture([b], hidden=True, **options)

        self.assertTrue(chart_changes(1))
        self.assertTrue(chart_changes(None))
        self.assertFalse(chart_changes(0))
        self.assertFalse(chart_changes(1, pressure=8))
        self.assertTrue(chart_changes(1, pressure=8, focus="Inference"))

    def test_connected_report_without_model_or_rates_still_displays_ttft(self):
        s = self.report(ttft_ms=125, contextUsed=1024, contextMax=4096)
        self.assertEqual(s["status"], "Connected")
        self.assertEqual(self.picture([s]), self.picture([dict(s, ttft_ms=333)]))
        self.assertNotEqual(self.picture([s], focus="Inference"),
                            self.picture([dict(s, ttft_ms=333)], focus="Inference"))

    def test_offscreen_spike_cannot_rescale_current_history(self):
        recent = [self.sample] * 35
        peak = dict(self.sample, prompt_tps=20000)
        self.assertEqual(self.picture([self.sample] + recent), self.picture([peak] + recent))


if __name__ == "__main__":
    unittest.main()
