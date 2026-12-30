#!/usr/bin/env python3
"""Measure one release workspace in an isolated, single-output Wayland session."""
import argparse
from collections import Counter
import contextlib
import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/release/sc7-vitals"
TICKS = os.sysconf("SC_CLK_TCK")
PAGE_MIB = os.sysconf("SC_PAGE_SIZE") / 2**20
WARMUP = 5
HOST = "test: outer compositor"
TRANSIENT = {"bwrap", "glycin-svg"}
sys.path.insert(0, str(ROOT / "tests"))
from workspace import check_grid, poll, views  # noqa: E402


def private_environment(tmp, size):
    home, run = tmp / "home", tmp / "run"
    run.mkdir(mode=0o700)
    (home / "Documents").mkdir(parents=True)
    (home / ".config").mkdir()
    (home / ".config/user-dirs.dirs").write_text('XDG_DOCUMENTS_DIR="$HOME/Documents"\n')
    folder = home / "SC7Vitals" / "Reference"
    folder.mkdir(parents=True)
    for name in ("ARCHITECTURE", "GPU", "HARDWARE", "INFERENCE", "PERFORMANCE", "SYSTEM"):
        source = ROOT / "docs" / (name + ".md")
        dest = folder / (name.title() + ".md")
        if source.is_file():
            shutil.copyfile(source, dest)
        else:
            dest.write_text(f"# {name.title()}\n\nSC7Vitals document fixture.\n")
    env = dict(HOME=str(home), XDG_RUNTIME_DIR=str(run), PATH="/usr/bin:/bin", LANG="C.UTF-8",
               XDG_SESSION_TYPE="wayland", GDK_BACKEND="wayland", LIBGL_ALWAYS_SOFTWARE="1",
               GIO_USE_VFS="local", GSETTINGS_BACKEND="memory", NO_AT_BRIDGE="1",
               DBUS_SESSION_BUS_ADDRESS=f"unix:path={tmp}/no-bus", WLR_BACKENDS="headless",
               WLR_RENDERER="pixman", WLR_HEADLESS_OUTPUTS="1", WLR_LIBINPUT_NO_DEVICES="1",
               SC7_VITALS_FILES_PATH=str(folder))
    cfg = tmp / "sway.conf"
    cfg.write_text(f"xwayland disable\ndefault_border none\noutput * mode {size}\n")
    return env, run, cfg


def socket_path(run, pattern):
    return next((str(p) for p in run.glob(pattern) if p.is_socket()), None)


def spawned(host, app):
    # The observer is a subreaper so even helpers that detach from their
    # launcher stay in this private tree. No system-wide process enumeration.
    todo = [os.getpid()]
    roles = {app: "session.py", host: HOST}
    seen = set()
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        proc = Path("/proc") / str(pid)
        try:
            if pid != os.getpid() and pid not in roles:
                role = (proc / "exe").readlink().name
                if os.getsid(pid) == host:
                    role = "test: " + role
                roles[pid] = role
            for path in (proc / "task").glob("*/children"):
                with contextlib.suppress(ProcessLookupError, FileNotFoundError):
                    todo.extend(map(int, path.read_text().split()))
        except (ProcessLookupError, FileNotFoundError):
            continue
    return roles


def snapshot(roles):
    rows = {}
    for pid, name in roles.items():
        with contextlib.suppress(ProcessLookupError, FileNotFoundError):
            stat = (Path("/proc") / str(pid) / "stat").read_text().rsplit(")", 1)[1].split()
            # User + system time for all threads, then waited children separately.
            cpu, waited, rss = rows.get(name, (0, 0, 0))
            rows[name] = (cpu + int(stat[11]) + int(stat[12]),
                          waited + int(stat[13]) + int(stat[14]),
                          rss + int(stat[21]) * PAGE_MIB)
    return rows


def pss(roles):
    data = {}
    for pid, name in roles.items():
        try:
            text = (Path("/proc") / str(pid) / "smaps_rollup").read_text()
            match = re.search(r"^Pss:\s+(\d+) kB", text, re.M)
            if not match or data.get(name, 0) is None:
                data[name] = None
            else:
                data[name] = data.get(name, 0) + int(match[1]) / 1024
        except OSError:
            data[name] = None
    return data


def check(env, nested, roles, size):
    outer, = views(env)
    inner = views(nested)
    with contextlib.redirect_stdout(sys.stderr):
        files = check_grid(inner)
    rect = outer["rect"]
    assert outer["app_id"] == "dev.sc7labs.vitals" and outer["name"] == "SC7Vitals"
    assert f"{rect['width']}x{rect['height']}" == size
    assert roles[outer["pid"]] == "sway" and roles[files["pid"]] == "cosmic-files"
    assert all(roles[v["pid"]] == "sc7-vitals" for v in inner if v != files)
    assert {"swaymsg", "clipboard-bridge", "session.py"} <= set(roles.values())
    return outer["id"]


def activity(roles):
    """Only endpoints of the measurement interval, only our own test processes."""
    from benchmark import drm
    threads, engines, memory = {}, {}, {}
    for pid, role in roles.items():
        if role.startswith("test: "):
            continue
        proc = Path("/proc") / str(pid)
        for task in (proc / "task").glob("[0-9]*"):
            try:
                status = (task / "status").read_text()
                cpu = int((task / "schedstat").read_text().split()[0])
                born = (task / "stat").read_text().rsplit(")", 1)[1].split()[19]
                io = dict(re.findall(r"^(\w+): (\d+)", (task / "io").read_text(), re.M))
                switches = dict(re.findall(r"^(\w+_ctxt_switches):\s+(\d+)", status, re.M))
                name = (task / "comm").read_text().strip()
                identity = "main" if int(task.name) == pid else (
                    name if name in {"vitals-cpu", "vitals-gpu", "vitals-thermal", "vitals-ai",
                                     "vitals-system", "nvml-pcie"} else "worker")
                threads[(role, identity, task.name, born)] = (
                    cpu, int(switches["voluntary_ctxt_switches"]),
                    int(switches["nonvoluntary_ctxt_switches"]),
                    *(int(io[k]) for k in ["syscr", "syscw", "read_bytes", "write_bytes"]))
            except (OSError, IndexError, ValueError, KeyError):
                continue
        engines.update(drm(proc))
        for path in (proc / "fdinfo").glob("[0-9]*"):
            with contextlib.suppress(OSError):
                rows = dict(re.findall(r"^(drm-[\w-]+):\s*([^\n]+)$", path.read_text(), re.M))
                client = (rows.get("drm-pdev"), rows.get("drm-client-id"))
                used = re.fullmatch(r"(\d+) KiB", rows.get("drm-memory-vram", ""))
                if None not in client and used:
                    memory[client] = int(used.group(1))
    return time.monotonic(), threads, engines, memory


def activity_delta(start, finish):
    t0, before, engines, _ = start
    t1, after, current, memory = finish
    seconds = t1 - t0
    rows = []
    fields = ["cpu_one_core_pct", "voluntary_s", "involuntary_s", "read_calls_s",
              "write_calls_s", "read_bytes_s", "write_bytes_s"]
    for key in after.keys() & before.keys():
        delta = [(y-x)/seconds for x, y in zip(before[key], after[key])]
        delta[0] /= 1e7
        rows.append(dict(role=key[0], thread=key[1],
                         **dict(zip(fields, (round(x, 4) for x in delta)))))
    work = [current[k] - engines[k] for k in engines.keys() & current.keys()
            if current[k] >= engines[k]]
    return dict(matched_threads=len(rows), started=len(after.keys() - before.keys()),
                ended=len(before.keys() - after.keys()),
                drm_vram_mib=sum(memory.values())/1024 if memory else None,
                drm_engine_ms_s=sum(work)/1e6/seconds if work else None,
                sums={k: round(sum(row[k] for row in rows), 3) for k in fields},
                by_cost=sorted(rows, key=lambda row: (-row["cpu_one_core_pct"], row["role"])))


def report(samples, final_pss, paint, size, ready, digest, warmup):
    first = next(i for i, (t, _) in enumerate(samples) if t >= warmup)
    t0, warm = samples[first]
    t1, last = samples[-1]
    metrics = {}
    controls = sorted(k for k in last if k.startswith("test: "))
    included = sorted((set(warm) | set(last)) - set(controls))
    for name in [*included, "workspace total", *controls]:
        selected = included if name == "workspace total" else [name]
        live = [key for key in selected if key in last]

        def rss(row):
            return sum(row.get(key, (0, 0, 0))[2] for key in selected)

        def cpu(row):
            return sum(sum(row[key][:2]) for key in selected if key in row) / TICKS

        resident = [rss(row) for _, row in samples[first:]]
        startup = cpu(warm) - (cpu(samples[0][1]) if name in controls else 0)
        # The total uses live + waited ticks at each endpoint. A helper that
        # exits is charged to its parent when reaped. For its individual row
        # we can only report observed work up to the last live sample.
        def minute(start):
            rows = [rss(row) for t, row in samples if start <= t < start + 60]
            return statistics.median(rows) if rows else None

        last_seen, endpoint = next((t, row) for t, row in reversed(samples)
                                   if name == "workspace total" or name in row)
        metrics[name] = dict(warmup_cpu_ms=startup * 1000,
                             warmup_peak_rss_mib=max(rss(row) for _, row in samples[:first + 1]),
                             steady_one_core_pct=100 * (cpu(endpoint) - cpu(warm)) / (t1 - t0),
                             steady_rss_mib=statistics.median(resident),
                             steady_peak_rss_mib=max(resident),
                             rss_after_16_min_mib=minute(960) if t1 >= 1020 else None,
                             rss_last_min_mib=minute(t1 - 60) if t1 >= 120 else None,
                             last_seen_s=last_seen,
                             final_pss_mib=(sum(final_pss[key] for key in live)
                                            if live and all(final_pss[key] is not None for key in live)
                                            else None))
    metrics = {k: {n: round(v, 3) if v is not None else None for n, v in row.items()}
               for k, row in metrics.items()}
    durations = sorted(us for t, us, _, _ in paint if t >= t0)
    panes = {}
    for name in sorted({pane for _, _, pane, _ in paint}):
        readings = [(us, frame) for t, us, pane, frame in paint if t >= t0 and pane == name]
        if not readings:
            continue
        frames = {frame for _, frame in readings}
        panes[name] = dict(unique_frames=len(frames), hz=round(len(frames)/(t1-t0), 2),
                           p95_ms=sorted(us for us, _ in readings)[math.ceil(.95*len(readings))-1] / 1000)
    if not durations:
        raise RuntimeError("No steady paints")
    return dict(binary_sha256=digest, output=size, grid_ms=round(ready * 1000, 1),
                first_paint_ms=round(paint[0][0] * 1000, 1), warmup_s=round(t0, 3),
                steady_s=round(t1 - t0, 3), panes=panes, steady_paints=len(durations),
                steady_paint_p95_ms=durations[math.ceil(.95 * len(durations)) - 1] / 1000,
                process_samples=len(samples), processes=metrics,
                waited_children_ms=round(sum(last[k][1] for k in included if k in last) * 1000 / TICKS, 3))


def measure(args, log, host, env, run):
    digest = hashlib.sha256(BINARY.read_bytes()).hexdigest()
    cmd = [BINARY, "--source", "", "--hide-pids", "--dark", "--timings", "--range", str(args.history)]
    if args.interval:
        cmd += ["--interval", str(args.interval)]
    if args.economy:
        cmd.append("--economy")
    if args.idle_sampling:
        cmd.append("--idle-sampling")
    samples, paint, updates = [], [], []
    delayed = Counter()
    fixed = nested = ready = account = None
    scanned = -1.0
    known = {}
    offset, tail = 0, b""
    start = time.monotonic()
    app = subprocess.Popen(cmd, env=env, stderr=log, stdout=subprocess.DEVNULL, start_new_session=True)
    try:
        while True:
            elapsed = time.monotonic() - start
            if host.poll() is not None or app.poll() is not None:
                raise RuntimeError("Test display or workspace stopped unexpectedly")
            if not nested and (sock := socket_path(run, "sc7-vitals-*/sway-ipc*")):
                nested = dict(env, SWAYSOCK=sock)
            if nested and ready is None and len(views(nested)) == 4:
                ready = time.monotonic() - start
            if not fixed or elapsed - scanned >= 1 or elapsed >= args.seconds:
                known = spawned(host.pid, app.pid)
                scanned = time.monotonic() - start
                persistent = {pid: name for pid, name in known.items() if name not in TRANSIENT}
                if fixed and persistent != fixed:
                    raise RuntimeError(f"Process tree changed from {sorted(fixed.values())} "
                                       f"to {sorted(known.values())} during steady measurement")
            if elapsed >= args.warmup - .5 and fixed is None:
                if ready is None:
                    raise RuntimeError("Four views not mapped before steady interval")
                outer_id = check(env, nested, known, args.size)
                initial = known
                fixed = persistent
            data = os.pread(log.fileno(), 65536, offset)
            offset += len(data)
            *lines, tail = (tail + data).split(b"\n")
            now = time.monotonic() - start
            for line in lines:
                if match := re.search(rb"paint_us=(\d+).* pane=(\w+) frame_ms=(\d+)", line):
                    paint.append((now, int(match[1]), match[2].decode(), int(match[3])))
                if match := re.search(rb"sample_ms=(\d+) refresh=(\w+) timeouts=(\d+) delayed=([A-Za-z,]*)", line):
                    updates.append((int(match[1]), match[2], int(match[3])))
                    if match[4]:
                        delayed.update(match[4].decode().split(","))
            samples.append((now, snapshot(known)))
            if args.details and now >= args.warmup and account is None:
                account = activity(known)
            if now >= args.seconds:
                break
            delay = .01 if ready is None else .1 if now < args.warmup else .25
            boundary = args.warmup if now < args.warmup else args.seconds
            time.sleep(min(delay, boundary - now))
        extra = activity_delta(account, activity(known)) if account is not None else None
        end = pss(known)
        assert check(env, nested, known, args.size) == outer_id
        resumed = None
        if args.resume_check:
            # Only after the measured window, target the authenticated fixture
            # via its own display and IPC, never the caller's desktop.
            private = dict(nested, WAYLAND_DISPLAY=poll(
                lambda: socket_path(run, "sc7-vitals-*/wayland-*"), "private display"))
            subprocess.run(["swaymsg", '[title="^SC7Vitals$"] focus'], env=private,
                           timeout=3, check=True, stdout=subprocess.DEVNULL)
            subprocess.run(["wtype", "-s", "200", "-k", "Shift_L", "-s", "200"],
                           env=private, timeout=5, check=True)
            time.sleep(2.4)
            tail = os.pread(log.fileno(), 65536, offset)
            stamps = [int(value) for value in re.findall(rb"sample_ms=(\d+) refresh=(?:Main|All)", tail)]
            if len(stamps) >= 5:
                recent = stamps[-6:]
                resumed = statistics.median(b-a for a,b in zip(recent, recent[1:]))
        subprocess.run(["swaymsg", f"[con_id={outer_id}] kill"], env=env, check=True,
                       timeout=3, stdout=subprocess.DEVNULL)
        if app.wait(timeout=8) != 0 or list(run.glob("sc7-vitals-*")):
            raise RuntimeError("Unclean session shutdown")
        result = report(samples, end, paint, args.size, ready, digest, args.warmup)
        if extra:
            result["activity"] = extra
        if args.resume_check:
            result["resumed_main_ms"] = resumed
        result["interval"] = args.interval or "default"
        result["history_secs"] = args.history
        result["economy"] = args.economy
        result["idle_sampling"] = args.idle_sampling
        for name, begin, finish in (("initial", 15, 55), ("idle", 65, 125)):
            stamps = [t for t, group, _ in updates if group != b"Other" and begin*1000 <= t < finish*1000]
            if len(stamps) > 2:
                result[name + "_main_median_ms"] = statistics.median(
                    b-a for a,b in zip(stamps, stamps[1:]))
        result["steady_timeout_updates"] = sum(bool(n) for ms, _, n in updates if ms >= args.warmup * 1000)
        result["delayed_collectors"] = dict(delayed)
        result["timeout_updates"] = sum(bool(n) for _, _, n in updates)
        for group in (b"Main", b"Other"):
            stamps = [ms for ms, tag, _ in updates if tag in (group, b"All")]
            intervals = [b - a for a, b in zip(stamps, stamps[1:])]
            if intervals:
                result[group.decode().lower() + "_interval_ms"] = dict(
                    count=len(intervals), median=statistics.median(intervals),
                    shortest=min(intervals), longest=max(intervals))
        result["initial_counts"] = dict(sorted(Counter(initial.values()).items()))
        result["final_counts"] = dict(sorted(Counter(known.values()).items()))
        return result
    finally:
        if app.poll() is None:
            app.terminate()
            app.wait(timeout=8)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--size", choices=["1920x1080", "3440x1440"], default="1920x1080")
    parser.add_argument("--seconds", type=int, default=65)
    parser.add_argument("--warmup", type=int, default=WARMUP,
                        help="Seconds excluded from the total run before measuring (default 5)")
    parser.add_argument("--resume-check", action="store_true",
                        help="After sampling, send a key only to the private test display and check refresh")
    parser.add_argument("--details", action="store_true",
                        help="Measure matched threads, context switches, filesystem and DRM counters")
    parser.add_argument("--economy", action="store_true")
    parser.add_argument("--idle-sampling", action="store_true")
    parser.add_argument("--history", type=int, choices=[30, 60, 300, 900], default=60)
    parser.add_argument("--interval", type=int, choices=[50, 100, 300, 500, 1000, 2000, 5000])
    args = parser.parse_args()
    if args.resume_check and (not args.idle_sampling or args.seconds < 70 or args.interval not in [50,100,300,500]):
        parser.error("Resume check requires --idle-sampling, at least 70 s and an explicit fast rate")
    if args.warmup < 5 or args.seconds < args.warmup + 3 or not __debug__:
        parser.error("Allow at least 5 s of warm-up and 3 s of measurement, with assertions enabled")
    # PR_SET_CHILD_SUBREAPER, Linux only. Scope is this benchmark process.
    if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        raise OSError("Cannot track detached helper processes")
    with tempfile.TemporaryDirectory(prefix="vitals-check-", dir="/tmp") as temp:
        env, run, cfg = private_environment(Path(temp), args.size)
        with tempfile.TemporaryFile(dir=temp) as log:
            host = subprocess.Popen(["sway", "-c", cfg], env=env, stderr=subprocess.DEVNULL,
                                    start_new_session=True)
            try:
                env.update(WAYLAND_DISPLAY=Path(poll(lambda: socket_path(run, "wayland-*"), "display")).name,
                           SWAYSOCK=poll(lambda: socket_path(run, "sway-ipc*"), "host IPC"))
                result = measure(args, log, host, env, run)
                print(json.dumps(result, indent=2))
            finally:
                if host.poll() is None:
                    host.terminate()
                    host.wait(timeout=5)


if __name__ == "__main__":
    main()
