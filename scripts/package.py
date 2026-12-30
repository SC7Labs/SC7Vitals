#!/usr/bin/env python3
"""Prepare deterministic local archives from approved distribution inputs."""
from io import BytesIO
from pathlib import Path
import gzip
import hashlib
import json
import os
import re
import subprocess
import tarfile
import tempfile

if __package__:
    from .install_launchers import WORKSPACE, NOTICES
else:
    from install_launchers import WORKSPACE, NOTICES

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "dist"
VERSION = (ROOT / "VERSION").read_text().strip()
TARGET = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
APP = "target/release/sc7-vitals"
CORE = (
    "LICENSE", "VERSION", "RELEASE_NOTES.md", "install.sh", "uninstall.sh",
    "docs/DEPLOYMENT.md", "docs/COMPATIBILITY.md", "docs/USER_GUIDE.md",
    "desktop/dev.sc7labs.vitals.desktop", "desktop/dev.sc7labs.vitals.xml",
    "desktop/dev.sc7labs.vitals.metainfo.xml", "scripts/doctor.py",
    "assets/icons/dev.sc7labs.vitals.svg",
    "scripts/install.sh", "scripts/uninstall.sh", "scripts/install_launchers.py",
    *(path for path in WORKSPACE if path.startswith("workspace/")),
)
SOURCE = (
    "Cargo.toml", "Cargo.lock", ".gitignore", "CONTRIBUTING.md",
    ".github/dependabot.yml", ".github/workflows/ci.yml", ".github/pull_request_template.md",
    ".github/ISSUE_TEMPLATE/config.yml", ".github/ISSUE_TEMPLATE/bug_report.md",
    ".github/ISSUE_TEMPLATE/feature_request.md",
    "workspace/build.sh", "workspace/notices.py",
    "workspace/patches/SWAY_BASE_REVISION", "workspace/patches/WLROOTS_BASE_REVISION",
    "workspace/patches/sway-runpath.patch", "workspace/patches/sway-sc7labs-rack.patch",
    "workspace/patches/wlroots-sc7labs-rack.patch",
    "workspace/bridge/sc7_clipboard_bridge.c", "workspace/bridge/wlr-data-control-unstable-v1.xml",
    "scripts/benchmark.py", "scripts/benchmark_decoder.py", "scripts/benchmark_nvml.c",
    "scripts/benchmark_wayland.sh", "scripts/benchmark_workspace.py", "scripts/package.py",
    "scripts/release.sh", "tests/collector_cost.rs", "tests/history_retention.rs",
    "tests/cosmic_files_parity_tests.sh", "tests/inference_ui.py", "tests/install_launcher_tests.py",
    "tests/llama_runtime.py", "tests/login.py", "tests/package_tests.py", "tests/private_pointer.c",
    "tests/window_tests.py", "tests/workspace.py", "tests/workspace_documents.py",
    "tests/workspace_drag.py", "tests/upgrade_rollback.py", "tests/doctor_tests.py",
    "tests/source_build_tests.py", "tests/deb_tests.py", "scripts/build_deb.py", "scripts/stage_release.py",
)
RUNTIME = (APP, *(path for path in WORKSPACE if path.startswith("target/")))
# The Rust dependency paths embedded by Cargo are deliberately remapped to /build/home.
PERSONAL = re.compile(rb"(?<!/build)/(?:home|Users|media|mnt)/[^/\x00\s]+/|/(?:run|tmp)/user/\d+/")
NATIVE = {
    "sway": (rb"sway version (\d+\.\d+(?:\.\d+)?)", "sway"),
    "wlroots": (rb"wlroots version (\d+\.\d+(?:\.\d+)?)", "libwlroots.so.12"),
}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def rust_dependencies():
    graph = json.loads(subprocess.check_output([
        "cargo", "metadata", "--offline", "--locked", "--format-version", "1",
        "--filter-platform", TARGET], cwd=ROOT))
    texts = ["SC7Vitals build dependencies and license texts\n"]
    crates = []
    for p in sorted(graph["packages"], key=lambda item: (item["name"], item["version"])):
        if p["name"] == "sc7-vitals":
            if p["version"] != VERSION:
                raise SystemExit("Cargo package version does not match VERSION")
            continue
        directory = Path(p["manifest_path"]).parent
        files = sorted(x for x in directory.iterdir() if x.is_file() and
                       x.name.startswith(("LICENSE", "COPYRIGHT", "NOTICE", "COPYING")))
        if not files or not p["license"]:
            raise SystemExit(f"Missing license or notices for {p['name']}")
        crates.append({key: p[key] for key in ("name", "version", "license")})
        texts.append(f"\n{p['name']} {p['version']}    {p['license']}\n")
        for file in files:
            texts.extend([file.name + "\n", file.read_text(), "\n"])
    return crates, "".join(texts).encode()


def members(names):
    result = {}
    for name in names:
        file = ROOT / name
        if (Path(name).is_absolute() or ".." in file.parts or not file.is_file()
                or any(p.startswith(".") and p not in (".github", ".gitignore")
                       for p in Path(name).parts)
                or file.resolve() != file or ROOT not in file.parents):
            raise SystemExit(f"Refusing unexpected input {name}")
        result[name] = file.read_bytes()
    return result


def check_content(files):
    private = tuple(os.fsencode(path) + b"/" for path in (ROOT, Path.home()) if path != Path("/"))
    for name, data in files.items():
        if PERSONAL.search(data) or any(p in data for p in private):
            raise SystemExit(f"Local filesystem path in {name}. Check build remapping and distribution inputs.")
        if data.startswith((b"\x89PNG", b"\xff\xd8\xff")):
            raise SystemExit(f"Unexpected image data in {name}")


def product_docs(guide):
    # Only the distribution guide supplies the public overview and policy.
    # Never pull screenshots, host test results or agent notes from the checkout.
    overview = guide
    for name in (b"DEPLOYMENT.md", b"COMPATIBILITY.md"):
        overview = overview.replace(b"](" + name, b"](docs/" + name)
    policy = overview.split(b"## Permissions and privacy\n", 1)
    if len(policy) != 2:
        raise SystemExit("Missing privacy section in docs/USER_GUIDE.md")
    return {
        "README.md": overview,
        "SECURITY.md": b"# SC7Vitals security and privacy\n" + policy[1],
        "docs/INFERENCE.md": b"# Inference\n\nSee [Local inference](USER_GUIDE.md#local-inference).\n",
        "docs/COMPOSITOR_BUILD.md": b"# Workspace build\n\nSee [Build from source](DEPLOYMENT.md#build-from-source).\n",
    }


def inventory(crates, sources, runtime, shared, source_digest):
    native = []
    for component, (pattern, filename) in NATIVE.items():
        # Sway records its own and its build-time wlroots versions. Bind the
        # exact sibling library too. The ABI soname is not a release number.
        version = re.search(pattern, runtime["target/workspace/sway"])
        pin = sources[f"workspace/patches/{component.upper()}_BASE_REVISION"].decode().strip()
        if not version or not re.fullmatch("[a-f0-9]{40}", pin):
            raise SystemExit(f"No confirmed {component} version and source revision")
        native.append(dict(name=component, version=version[1].decode(), revision=pin,
                           file=filename, sha256=digest(runtime["target/workspace/" + filename])))
    install = {"VERSION", APP, *WORKSPACE, *NOTICES, "desktop/dev.sc7labs.vitals.desktop",
               "desktop/dev.sc7labs.vitals.xml", "assets/icons/dev.sc7labs.vitals.svg"}
    package = shared | runtime
    record = {
        "name": "sc7-vitals", "version": VERSION, "target": TARGET, "license": "MIT",
        "source_archive_sha256": source_digest,
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "install_sha256": {name: digest(package[name]) for name in install},
        "cargo_lock_sha256": digest(sources["Cargo.lock"]), "rust_build_dependencies": crates,
        "native": native,
        "patches_sha256": {name: digest(data) for name, data in sources.items()
                           if name.endswith(".patch")},
        "runtime_sha256": {name: digest(data) for name, data in runtime.items()},
    }
    return (json.dumps(record, sort_keys=True, indent=2) + "\n").encode()


def archive(suffix, files, out):
    prefix = f"SC7Vitals-{VERSION}-{suffix}"
    path = out / (prefix + ".tar.gz")
    with path.open("wb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as gz:
        with tarfile.open(mode="w", fileobj=gz, format=tarfile.GNU_FORMAT) as tar:
            for name, data in sorted(files.items()):
                entry = tarfile.TarInfo(prefix + "/" + name)
                entry.mode = WORKSPACE.get(name, 0o644)
                if name.endswith(".sh") or name == APP:
                    entry.mode = 0o755
                entry.size = len(data)
                tar.addfile(entry, BytesIO(data))
    return f"{digest(path.read_bytes())}  {path.name}\n"


def main(out=OUT):
    shared = members(CORE)
    shared.update(product_docs(shared["docs/USER_GUIDE.md"]))
    rust = sorted(str(p.relative_to(ROOT)) for p in (ROOT / "src").rglob("*.rs"))
    if not {"src/main.rs", "src/lib.rs"} <= set(rust):
        raise SystemExit("Missing Rust sources")
    sources = members((*SOURCE, *rust))
    runtime = members(RUNTIME)
    for path, mode in WORKSPACE.items():
        if not (shared.get(path) or runtime.get(path)):
            raise SystemExit(f"Missing or empty workspace payload {path}")
        if mode == 0o755 and not (ROOT / path).stat().st_mode & 0o111:
            raise SystemExit(f"Expected an executable at {path}")
    if subprocess.check_output([ROOT / APP, "--version"], text=True).strip() != f"SC7Vitals {VERSION}":
        raise SystemExit("Release executable version does not match VERSION")
    crates, shared["THIRD_PARTY_NOTICES.txt"] = rust_dependencies()
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    library = sysroot / "share/doc/rust/COPYRIGHT-library.html"
    if not library.is_file():
        raise SystemExit("Install rust-docs for the release toolchain to include its library notices.")
    runtime["COPYRIGHT-library.html"] = library.read_bytes()
    check_content(shared | sources | runtime)
    out.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        stage = Path(tmp)
        hashes = archive("source", shared | sources, stage)
        runtime["DEPENDENCIES.json"] = inventory(crates, sources, runtime, shared, hashes.split()[0])
        check_content({"DEPENDENCIES.json": runtime["DEPENDENCIES.json"]})
        hashes += archive(TARGET, shared | runtime, stage)
        (stage / "SHA256SUMS").write_text(hashes)
        for path in sorted(stage.iterdir()):
            os.replace(path, out / path.name)
    print(hashes, end="")


if __name__ == "__main__":
    main()
