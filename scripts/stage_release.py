#!/usr/bin/env python3
"""Stage just this build for private review. No network or publishing steps."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
VERSION = (ROOT / "VERSION").read_text().strip()


def stage(with_deb):
    target = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
    names = [f"SC7Vitals-{VERSION}-{suffix}.tar.gz" for suffix in ("source", target)]
    lines = (DIST / "SHA256SUMS").read_text().splitlines()
    if with_deb:
        arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
        names.append(f"sc7vitals_{VERSION.replace('-', '~')}_{arch}.deb")
        lines.extend((DIST / "SHA256SUMS.deb").read_text().splitlines())
    if len(lines) != len(names):
        raise SystemExit("Unexpected review files. Rebuild the release.")
    ready = DIST / "ready"
    ready.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ready) as tmp:
        bundle = Path(tmp) / "bundle"
        bundle.mkdir()
        for filename, line in zip(names, lines):
            src = DIST / filename
            if src.is_symlink() or not src.is_file() or src.parent != DIST:
                raise SystemExit(f"Invalid release input {filename}")
            data = src.read_bytes()
            if line != f"{hashlib.sha256(data).hexdigest()}  {filename}":
                raise SystemExit(f"Checksum mismatch for {filename}")
            (bundle / filename).write_bytes(data)
        checks = ("\n".join(lines) + "\n").encode()
        (bundle / "SHA256SUMS").write_bytes(checks)
        destination = ready / f"SC7Vitals-{VERSION}-{hashlib.sha256(checks).hexdigest()[:12]}"
        if destination.exists():
            if (destination.is_symlink() or {p.name for p in destination.iterdir()} != {*names, "SHA256SUMS"}
                    or any((destination / p.name).is_symlink() or (destination / p.name).read_bytes() != p.read_bytes()
                           for p in bundle.iterdir())):
                raise SystemExit("Existing review directory changed. Inspect before staging again.")
        else:
            bundle.rename(destination)
    print(f"Local review files in {destination}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deb", action="store_true", help="Include the tested native package")
    stage(parser.parse_args().deb)
