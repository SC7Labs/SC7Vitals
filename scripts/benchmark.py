#!/usr/bin/env python3
"""External process probe for SC7Vitals. Never records the sampled payload."""
import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import random
import re
import resource
import selectors
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
TICKS = os.sysconf("SC_CLK_TCK")


def p95(values):
    return sorted(values)[math.ceil(len(values) * 0.95) - 1] if values else None


def difference(values):
    return [b - a for a, b in zip(values, values[1:])]


def drm(proc):
    """Nanoseconds of work by engine and unique client, where exported."""
    counters = {}
    for path in (proc / "fdinfo").glob("[0-9]*"):
        try:
            rows = dict(line.split(":", 1) for line in path.read_text().splitlines() if ":" in line)
        except OSError:
            continue
        if "drm-client-id" not in rows or "drm-pdev" not in rows:
            continue
        for name, value in rows.items():
            if name.startswith("drm-engine-") and re.fullmatch(r"\s*\d+ ns", value):
                counters[rows["drm-pdev"], rows["drm-client-id"], name] = int(value.split()[0])
    return counters


def probe(pid, offset):
    proc = Path("/proc") / str(pid)
    stat = (proc / "stat").read_text().rsplit(")", 1)[-1].split()
    ticks = int(stat[11]) + int(stat[12])
    rss = int(stat[21]) * os.sysconf("SC_PAGE_SIZE") / 2**20
    hwm = re.search(r"VmHWM:\s+(\d+) kB", (proc / "status").read_text())
    return offset, ticks / TICKS, rss, drm(proc), int(hwm[1]) / 1024 if hwm else rss


def counters():
    """Take independent observations without retaining process information."""
    timestamp = time.time_ns() / 1e6
    with open("/proc/stat") as stat:
        cpu = list(map(int, stat.readline().split()[1:9]))
    mem = dict(line.split(":", 1) for line in Path("/proc/meminfo").read_text().splitlines())
    used = int(mem["MemTotal"].split()[0]) - int(mem["MemAvailable"].split()[0])
    return timestamp, cpu, used


class Reference:
    def __init__(self):
        self.previous = None
        self.cpu_errors = []
        self.ram_errors = []
        self.skew = []

    def compare(self, frame, reading):
        if reading is None:
            self.previous = None
            return
        stamp, cpu, used = reading
        self.skew.append(abs(stamp - frame["epoch_ms"]))
        if self.previous is not None:
            delta = [a - b for a, b in zip(cpu, self.previous)]
            observed = frame["system"]["cpu"]["usage_pct"]
            if min(delta) >= 0 and sum(delta) and observed is not None:
                expected = 100 * (1 - sum(delta[3:5]) / sum(delta))
                self.cpu_errors.append(abs(observed - expected))
        self.previous = cpu
        observed = frame["system"]["memory"]["used_bytes"]
        if observed is not None:
            self.ram_errors.append(abs(observed / 1024 - used) / 1024)


def run(args, home):
    cli = args.mode == "sample"
    cmd = [args.binary, "--source", "", "--interval", "1000", "--dark", "--size", args.size]
    if cli:
        cmd += ["--sample", str(args.seconds + 1)]
    else:
        cmd += ["--dashboard", "--quit-after", str(args.seconds), "--timings"]
    env = dict(os.environ, XDG_CONFIG_HOME=home, GSETTINGS_BACKEND="memory")
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    reads, delivery, elapsed, paints = [], [], [], []
    received, aligned = Reference(), Reference()
    pending_ms, near_start = None, None
    missed, buf = 0, b""
    canvases = set()
    gpu_sources = set()
    process_count = sum(p.name.isdigit() for p in Path("/proc").iterdir())
    errors = []
    start = time.monotonic()
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env) as app:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(app.stdout, selectors.EVENT_READ)
                while True:
                    t = time.monotonic() - start
                    if t > args.seconds + 15:
                        raise TimeoutError("SC7Vitals did not exit on schedule")
                    if not reads or t - reads[-1][0] >= 0.5:
                        try:
                            reads.append(probe(app.pid, t))
                        except OSError:
                            pass
                    # Independently schedule one extra observation at the next
                    # predicted frame start. The normal arrival read is later
                    # because the sampler waits for all device calls.
                    timeout = 0.1
                    if pending_ms is not None:
                        left = (pending_ms - time.time_ns() / 1e6) / 1000
                        if left <= 0:
                            near_start = counters()
                            pending_ms = None
                        else:
                            timeout = min(timeout, left)
                    if not selector.select(timeout):
                        continue
                    data = os.read(app.stdout.fileno(), 65536)
                    if not data:
                        break
                    buf += data
                    while b"\n" in buf:
                        line, buf = buf.split(b"\n", 1)
                        now_ms = (time.monotonic() - start) * 1000
                        if cli and line.startswith(b"{"):
                            frame = json.loads(line)
                            delivery.append(now_ms)
                            elapsed.append(frame["elapsed_ms"])
                            missed += bool(frame["delayed"])
                            gpu_sources.update(gpu["source"] for gpu in frame["gpus"])
                            received.compare(frame, counters())
                            if near_start and abs(near_start[0] - frame["epoch_ms"]) > 20:
                                near_start = None
                            aligned.compare(frame, near_start)
                            near_start = None
                            pending_ms = frame["epoch_ms"] + 1000
                        elif not cli and (m := re.search(rb"paint_us=(\d+)", line)):
                            delivery.append(now_ms)
                            paints.append(int(m.group(1)) / 1000)
                            if size := re.search(rb"width=(\d+) height=(\d+)", line):
                                canvases.add(f"{int(size[1])}x{int(size[2])}")
                        elif len(errors) < 8 and not line.startswith(b"{"):
                            errors.append(line[:200].decode(errors="replace"))
            if app.wait(timeout=3):
                raise RuntimeError(f"SC7Vitals exited with status {app.returncode}: {errors}")
        finally:
            if app.poll() is None:
                app.kill()
    wall = time.monotonic() - start
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime
    useful = [r for r in reads if r[0] >= 5 and r[2] > 0]
    if len(useful) < 2 or not delivery or (cli and len(delivery) != args.seconds + 1):
        raise RuntimeError("Incomplete run. Verify the binary and desktop availability.")
    first, last = useful[0], useful[-1]
    steady = last[0] - first[0]
    engines_ns, covered = 0, 0
    for older, newer in zip(useful, useful[1:]):
        paired = newer[3].keys() & older[3].keys()
        if paired:
            engines_ns += sum(max(newer[3][k] - older[3][k], 0) for k in paired)
            covered += newer[0] - older[0]
    window = min(60, steady / 3)
    warm = [row[2] for row in useful if 0 <= row[0] - first[0] < window]
    end = [row[2] for row in useful if 0 <= last[0] - row[0] < window]
    settled = [row[2] for row in useful if 960 <= row[0] < 1020]
    results = {
        "mode": args.mode,
        "binary_sha256": args.digest,
        "requested_size": None if cli else args.size,
        "canvas_sizes": sorted(canvases),
        "processes_visible": process_count,
        "gpu_collectors": sorted(gpu_sources) if cli else None,
        "wall_s": wall,
        "frames": len(delivery),
        "timeout_frames": missed if cli else None,
        "startup_ms": delivery[0],
        "one_core_pct": 100 * cpu / wall,
        "steady_one_core_pct": 100 * (last[1] - first[1]) / steady,
        "peak_rss_mib": max(row[4] for row in useful),
        "steady_rss_mib": statistics.median(end),
        "growth_mib": statistics.median(end) - statistics.median(warm),
        "post_retention_growth_mib": (statistics.median(end) - statistics.median(settled)
                                     if settled and wall >= 1800 else None),
        "drm_engine_ms_per_s": engines_ns / 1e6 / covered if covered else None,
        "drm_covered_s": covered,
        "sampling_error_ms_p95": p95([abs(x - 1000) for x in difference(elapsed)]),
        "delivery_gap_ms_p95": p95(difference(delivery)),
        "paint_ms_p95": p95(paints),
        "cpu_error_pp_p95": p95(received.cpu_errors),
        "ram_error_mib_p95": p95(received.ram_errors),
        "arrival_skew_ms_p95": p95(received.skew),
        "aligned_cpu_intervals": len(aligned.cpu_errors),
        "aligned_cpu_error_pp_p95": p95(aligned.cpu_errors),
        "aligned_ram_error_mib_p95": p95(aligned.ram_errors),
        "aligned_skew_ms_p95": p95(aligned.skew),
    }
    return {k: round(v, 3) if isinstance(v, float) else v for k, v in results.items()}


def analyze(path):
    """Analyze a separate, authorized benchmark's numeric AB/BA pairs."""
    with path.open(newline="") as stream:
        rows = list(csv.DictReader(stream))
    if len(rows) < 10:
        raise ValueError("Need at least ten independent pairs")
    results = {"pairs": len(rows)}
    for metric in ("prompt", "generation"):
        baseline = [float(row[metric + "_off"]) for row in rows]
        observed = [float(row[metric + "_on"]) for row in rows]
        if not all(math.isfinite(n) and n > 0 for n in baseline + observed):
            raise ValueError("Rates must be finite and positive")
        loss = [100 * (1 - on / off) for off, on in zip(baseline, observed)]
        rng = random.Random(7)
        bootstrap = [statistics.mean(rng.choices(loss, k=len(rows))) for _ in range(2000)]
        results[metric + "_mean_loss_pct"] = round(statistics.mean(loss), 3)
        results[metric + "_upper95_pct"] = round(p95(bootstrap), 3)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/sc7-vitals")
    parser.add_argument("--mode", choices=["sample", "gui"], default="sample")
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--size", default="1480x840")
    parser.add_argument("--pairs", type=Path, help="Analyze an existing paired throughput CSV instead")
    args = parser.parse_args()
    if args.pairs:
        result = analyze(args.pairs)
    else:
        if args.seconds < 10 or (args.mode == "sample" and args.seconds > 900):
            parser.error("Require at least 10 seconds. Sample mode supports up to 900 seconds.")
        args.digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()
        with tempfile.TemporaryDirectory(prefix="vitals-bench-") as home:
            result = run(args, home)
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
