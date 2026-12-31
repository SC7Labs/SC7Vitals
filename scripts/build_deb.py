#!/usr/bin/env python3
"""Build a native Debian package from a checked SC7Vitals platform archive."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
APP = "dev.sc7labs.vitals"
VERSION = (ROOT / "VERSION").read_text().strip()
# Debian's package name changed after the preview. Keep its executable and
# workspace paths stable for existing desktop and autostart entries.
PACKAGE = "sc7vitals"
LIB = Path("usr/lib/sc7-vitals")
DOC = Path("usr/share/doc") / PACKAGE
CLIENT = LIB / "sc7-vitals"
WORKSPACE = LIB / "workspace"
NATIVE = ("sway", "swaymsg", "clipboard-bridge", "libwlroots.so.12")
EXECUTABLES = {CLIENT, *(WORKSPACE / name for name in NATIVE[:3])}


def stage_archive(dist, stage, target):
    prefix = f"SC7Vitals-{VERSION}-{target}"
    filename = prefix + ".tar.gz"
    data = (dist / filename).read_bytes()
    entries = [line for line in (dist / "SHA256SUMS").read_text().splitlines()
               if line.endswith("  " + filename)]
    if entries != [f"{hashlib.sha256(data).hexdigest()}  {filename}"]:
        raise ValueError(f"Missing, ambiguous or incorrect checksum for {filename}")

    # Only these paths are installed. Neither member paths nor archive modes
    # control the destination, and no installer code from the tarball runs.
    desktop = Path(f"usr/share/applications/{APP}.desktop")
    files = {
        CLIENT: "target/release/sc7-vitals",
        desktop: f"desktop/{APP}.desktop",
        Path(f"usr/share/metainfo/{APP}.metainfo.xml"): f"desktop/{APP}.metainfo.xml",
        Path(f"usr/share/mime/packages/{APP}.xml"): f"desktop/{APP}.xml",
        Path(f"usr/share/icons/hicolor/scalable/apps/{APP}.svg"): f"assets/icons/{APP}.svg",
        DOC / "copyright": "LICENSE",
        DOC / "NOTICES.txt": "target/workspace/NOTICES.txt",
        **{WORKSPACE / name: f"workspace/{name}" for name in ("session.py", "config")},
        **{WORKSPACE / name: f"target/workspace/{name}" for name in (*NATIVE, "NOTICES.txt")},
        **{DOC / name: name for name in (
            "COPYRIGHT-library.html", "THIRD_PARTY_NOTICES.txt", "README.md", "SECURITY.md",
            "DEPENDENCIES.json", "RELEASE_NOTES.md", "docs/USER_GUIDE.md", "docs/DEPLOYMENT.md",
            "docs/INFERENCE.md", "docs/COMPOSITOR_BUILD.md", "docs/COMPATIBILITY.md")},
    }
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        def read(relative):
            entry = archive.getmember(f"{prefix}/{relative}")
            if not entry.isfile() or not entry.size:
                raise ValueError(f"Invalid archive member {relative}")
            return archive.extractfile(entry).read()

        inventory = json.loads(read("DEPENDENCIES.json"))
        if (read("VERSION").decode().strip() != VERSION or inventory["version"] != VERSION
                or inventory["target"] != target):
            raise ValueError("Mismatched archive version or platform")
        for dest, source in files.items():
            contents = read(source)
            expected = inventory["install_sha256"].get(source)
            if expected is not None and hashlib.sha256(contents).hexdigest() != expected:
                raise ValueError(f"Packaged install input differs from inventory: {source}")
            if dest == desktop:
                if contents.count(b"\nExec=sc7-vitals ") != 2:
                    raise ValueError("Expected application and settings desktop commands")
                contents = contents.replace(b"\nExec=sc7-vitals ", b"\nExec=/usr/bin/sc7-vitals ")
            path = stage / dest
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(contents)
            path.chmod(0o755 if dest in EXECUTABLES else 0o644)
    (stage / "usr/bin").mkdir()
    (stage / "usr/bin/sc7-vitals").symlink_to("../lib/sc7-vitals/sc7-vitals")


def dependencies(work, stage):
    # Resolve all five ELF objects against this distribution. Only the private
    # sibling wlroots is provided by Vitals and excluded from external Depends.
    (work / "debian/control").write_text(f"Source: {PACKAGE}\n\nPackage: {PACKAGE}\nArchitecture: any\n")
    (work / "debian/shlibs.local").write_text(f"libwlroots 12 {PACKAGE}\n")
    workspace = stage / WORKSPACE
    output = subprocess.check_output([
        "dpkg-shlibdeps", "-O", f"-x{PACKAGE}", f"-l{workspace}", stage / CLIENT,
        *(workspace / name for name in NATIVE),
    ], text=True, cwd=work)
    deps, = (line.split("=", 1)[1] for line in output.splitlines() if line.startswith("shlibs:Depends="))
    if not deps or "libwlroots" in deps:
        raise ValueError("Check private workspace linkage")
    return "python3 (>= 3.10), cosmic-files, desktop-file-utils, shared-mime-info, " + deps


def build(dist):
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-rc\.\d+)?", VERSION):
        raise ValueError("Expected a release or release candidate VERSION")
    version = VERSION.replace("-", "~")
    arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
    cpu = {"amd64": "x86_64", "arm64": "aarch64", "ppc64el": "powerpc64le", "riscv64": "riscv64"}
    if arch not in cpu:
        raise ValueError(f"No platform archive mapping for {arch}")
    package = dist / f"{PACKAGE}_{version}_{arch}.deb"
    (ROOT / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        work = Path(folder)
        stage = work / "debian" / PACKAGE
        stage_archive(dist, stage, cpu[arch] + "-unknown-linux-gnu")
        (stage / "DEBIAN").mkdir()
        depends = dependencies(work, stage)
        size = sum((p.lstat().st_size + 1023) // 1024 if p.is_file() else 1 for p in stage.rglob("*"))
        control = stage / "DEBIAN/control"
        control.write_text(f"""Package: {PACKAGE}
Version: {version}
Architecture: {arch}
Section: utils
Priority: optional
Maintainer: SC7Labs <286509946+SC7Labs@users.noreply.github.com>
Homepage: https://sc7labs.dev
Installed-Size: {size}
Depends: {depends}
Conflicts: sc7-vitals
Replaces: sc7-vitals
Description: SC7Vitals Linux hardware monitor for COSMIC
 Track per-core CPU load, GPU activity, temperatures and fan speeds.
 Inspect processes, memory and storage alongside COSMIC Files on Wayland.
""")
        control.chmod(0o644)
        for directory in (stage, *stage.rglob("*")):
            if directory.is_dir():
                directory.chmod(0o755)
        result = work / package.name
        subprocess.run(["dpkg-deb", "--root-owner-group", "-Zxz", "-z4", "--build", stage, result],
                       check=True, stdout=sys.stderr, env=dict(os.environ, SOURCE_DATE_EPOCH="0"))
        result.chmod(0o644)
        result.replace(package)
    return package


if __name__ == "__main__":
    try:
        deb = build(ROOT / "dist")
        print(f"{hashlib.sha256(deb.read_bytes()).hexdigest()}  {deb.name}")
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError, tarfile.TarError) as error:
        sys.exit(f"SC7Vitals Debian build failed: {error}")
