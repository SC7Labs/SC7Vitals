#!/usr/bin/env python3
"""Rehearse an actual Vitals archive upgrade and downgrade in a disposable prefix."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile


def unpack(directory, destination):
    archive, = directory.glob("SC7Vitals-*-linux-gnu.tar.gz")
    checks = {name: sha for sha, name in
              (line.split() for line in (directory / "SHA256SUMS").read_text().splitlines())}
    assert hashlib.sha256(archive.read_bytes()).hexdigest() == checks[archive.name]
    with tarfile.open(archive) as tar:
        tar.extractall(destination, filter="data")
    return destination / archive.name.removesuffix(".tar.gz")


def check(directory, prior, current):
    home = directory / "Workstation Δ"
    env = dict(HOME=str(home), PATH="/usr/bin:/bin", LANG="C.UTF-8")
    exe = home / ".local/bin/sc7-vitals"
    entry = home / ".config/autostart/dev.sc7labs.vitals.desktop"
    receipt = home / ".local/share/sc7-vitals/install.json"
    files = {
        home / ".config/sc7-vitals/settings.json": b'{"interval_ms":100,"history_secs":30}',
        home / ".config/sc7-rack/settings.json": b'{"share_clipboard":false}',
        home / ".config/sc7-vitals/bookmarks/example.json": b'[0,100]',
        home / "Documents/SC7Vitals/fixture.sc7vitals": b'document',
    }
    for path, data in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    def verify():
        for path, data in files.items():
            assert path.read_bytes() == data

    def run(*cmd):
        return subprocess.check_output(cmd, env=env, text=True, timeout=25)

    def install(tree):
        run(tree / "install.sh", "--no-build")
        version = (tree / "VERSION").read_text().strip()
        assert run(exe, "--version").strip() == "SC7Vitals " + version
        assert exe.read_bytes() == (tree / "target/release/sc7-vitals").read_bytes()
        for name, digest in json.loads(receipt.read_text())["files"].items():
            assert Path(name).is_relative_to(home)
            assert hashlib.sha256(Path(name).read_bytes()).hexdigest() == digest
        verify()
        print("Verified", version, hashlib.sha256(exe.read_bytes()).hexdigest()[:16])
        return receipt.read_bytes()

    before = install(prior)
    run(exe, "--autostart", "on")
    login = entry.read_bytes()
    assert install(current) != before and entry.read_bytes() == login
    # Older releases reject a receipt with bundled swaymsg or a newer wlroots
    # library. Rehearse the documented recovery route without weakening ownership.
    def native(tree):
        return {p.name for p in (tree / "target/workspace").iterdir()}
    if native(current) - native(prior):
        upgraded = receipt.read_bytes()
        refused = subprocess.run([prior / "install.sh", "--no-build"], env=env,
                                 text=True, capture_output=True, timeout=25)
        assert refused.returncode and "Receipt does not match" in refused.stderr
        assert receipt.read_bytes() == upgraded and entry.read_bytes() == login
        run(current / "uninstall.sh")
        assert not entry.exists() and not exe.exists() and not receipt.exists()
        verify()
        assert install(prior) == before
        run(exe, "--autostart", "on")
        assert entry.read_bytes() == login
    else:
        assert install(prior) == before and entry.read_bytes() == login
    run(prior / "uninstall.sh")
    assert not any(p.exists() for p in [exe, entry, receipt])
    verify()
    print("Upgrade, downgrade, login preservation, uninstall and data preservation passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prior", type=Path)
    parser.add_argument("current", type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Enable assertions")
    with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[1]/"target") as temp:
        root = Path(temp)
        check(root, unpack(args.prior, root/"old"), unpack(args.current, root/"new"))
