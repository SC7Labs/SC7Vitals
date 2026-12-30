#!/usr/bin/env python3
"""Generate paired timings for a tiny deterministic CPU decoder, entirely local."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def decoder():
    for key in ("OPENBLAS_NUM_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS", "BLIS_NUM_THREADS"):
        os.environ[key] = "1"
    import numpy as np

    rng = np.random.default_rng(7)
    prompt, output, width, vocab = 128, 64, 256, 1024

    def weights(rows, cols):
        return rng.standard_normal((rows, cols), dtype=np.float32) / np.float32(rows**0.5)

    embedding = weights(vocab, width)
    position = weights(prompt + output, width)
    qkv, project = weights(width, 3 * width), weights(width, width)
    up, down = weights(width, 4 * width), weights(4 * width, width)
    lm_head = weights(width, vocab)
    keys = np.empty((prompt + output, width), dtype=np.float32)
    values = np.empty_like(keys)
    causal = np.triu(np.full((prompt, prompt), -np.inf, dtype=np.float32), 1)
    tokens = rng.integers(vocab, size=prompt)
    scale = np.float32(width**-0.5)

    def step(ids, start):
        stop = start + len(ids)
        x = embedding[ids] + position[start:stop]
        q, k, v = np.split(x @ qkv, 3, axis=1)
        keys[start:stop], values[start:stop] = k, v
        scores = (q @ keys[:stop].T) * scale
        if start == 0:
            scores += causal
        scores -= scores.max(axis=1, keepdims=True)
        probs = np.exp(scores)
        probs /= probs.sum(axis=1, keepdims=True)
        x += (probs @ values[:stop]) @ project
        x += np.maximum(x @ up, 0) @ down
        return np.argmax(x[-1:] @ lm_head, axis=1)

    def prefill():
        return step(tokens, 0)

    first = prefill()

    def generate():
        current = first
        for i in range(output):
            current = step(current, prompt + i)
        return current

    generate()
    if len(list(Path("/proc/self/task").iterdir())) != 1:
        raise RuntimeError("The decoder requires a single-threaded NumPy build")
    print(f"NumPy {np.__version__}, single-threaded", file=sys.stderr)
    return [(prefill, prompt), (generate, output)]


def timed(step, tokens):
    start = time.perf_counter()
    count = 0
    while True:
        step()
        count += tokens
        duration = time.perf_counter() - start
        if duration >= 1.5:
            return round(count / duration, 3)


def arm(binary, directory, jobs, enabled):
    # Use the same producer and timings in both arms. No matter which arm is
    # running, the model and the native application have no external endpoint.
    summary = directory / "cpu.json"
    summary.write_text(json.dumps({"model": "Synthetic decoder", "sessions": 1, "backend": "CPU"}))
    summary.chmod(0o600)
    app = None
    if enabled:
        app = subprocess.Popen([binary, "--sample", "5", "--interval", "1000",
                                "--source", summary], stdout=subprocess.DEVNULL,
                               env=dict(os.environ, XDG_CONFIG_HOME=str(directory)))
    try:
        time.sleep(0.25)
        rates = [timed(*job) for job in jobs]
        if app is not None and app.poll() is not None:
            raise RuntimeError("Sampler exited before the decoder finished")
        return rates
    finally:
        if app is not None:
            try:
                if app.wait(timeout=5):
                    raise RuntimeError("Sampler failed")
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait()
                raise
        else:
            time.sleep(0.75)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path,
                        default=Path(__file__).resolve().parents[1] / "target/release/sc7-vitals")
    parser.add_argument("--pairs", type=int, default=10)
    args = parser.parse_args()
    if args.pairs < 2 or args.pairs % 2:
        parser.error("Use a positive even number of pairs")
    digest = hashlib.sha256(args.binary.read_bytes()).hexdigest()
    print(f"Sampler SHA-256 {digest}", file=sys.stderr)
    jobs = decoder()
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["order", "prompt_off", "prompt_on", "generation_off", "generation_on"])
    with tempfile.TemporaryDirectory(prefix="vitals-decoder-") as temp:
        for i in range(args.pairs):
            order = [False, True] if i % 2 == 0 else [True, False]
            rates = {mode: arm(args.binary, Path(temp), jobs, mode) for mode in order}
            if hashlib.sha256(args.binary.read_bytes()).hexdigest() != digest:
                raise RuntimeError("Sampler changed during the benchmark. Discard this run.")
            writer.writerow(["BA" if order[0] else "AB", rates[False][0], rates[True][0],
                             rates[False][1], rates[True][1]])
            sys.stdout.flush()


if __name__ == "__main__":
    main()
