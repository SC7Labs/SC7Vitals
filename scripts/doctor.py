#!/usr/bin/env python3
"""Check SC7Vitals installation requirements without opening apps or changing files."""
import argparse
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
FILES = Path("/usr/bin/cosmic-files")
WLROOTS = "libwlroots-0.20.so"
PAYLOAD = ("release/sc7-vitals", "workspace/sway", "workspace/swaymsg",
           "workspace/clipboard-bridge", "workspace/" + WLROOTS)
MACHINES = {"x86_64": 62, "aarch64": 183, "riscv64": 243}


def version(value):
    return tuple(map(int, value.split(".")))


def elf(path, machine):
    """Inspect ELF64 dynamic metadata as data only. Never load or execute the file."""
    with path.open("rb") as stream:
        header = stream.read(64)
        if (header[:6] != b"\x7fELF\x02\x01"
                or int.from_bytes(header[18:20], "little") != machine):
            raise ValueError(f"{path.name} does not match this CPU. Use a matching build.")
        section_offset, = struct.unpack_from("<Q", header, 40)
        size, count = struct.unpack_from("<HH", header, 58)
        if size != 64 or not 1 <= count <= 4096:
            raise ValueError("Invalid ELF section table.")

        def read(offset, length):
            if length > 16 * 1024 * 1024:
                raise ValueError("Unexpected ELF metadata size.")
            stream.seek(offset)
            data = stream.read(length)
            if len(data) != length:
                raise ValueError("Truncated ELF file.")
            return data

        # ELF64 section type, file offset, size and linked string table index.
        sections = list(struct.iter_unpack("<4xI16xQQI20x", read(section_offset, size * count)))

        def table(kind):
            _, offset, length, link = next(s for s in sections if s[0] == kind)
            return read(offset, length), read(*sections[link][1:3])

        dynamic, strings = table(6)  # SHT_DYNAMIC
        symbols, names = table(11)   # SHT_DYNSYM

    def name(data, index):
        end = data.find(b"\0", index, index + 1024)
        if end <= index:
            raise ValueError("Invalid ELF name in a runtime library or package file.")
        return data[index:end].decode("ascii")

    needed = {name(strings, pos) for tag, pos in struct.iter_unpack("<QQ", dynamic) if tag == 1}
    if any(not re.fullmatch(r"[\w.+-]+\.so(?:\.[\w.-]+)?", s) for s in needed):
        raise ValueError("Unexpected shared library name.")
    versions = re.findall(rb"GLIBC_(\d+\.\d+(?:\.\d+)?)\0", strings)
    glibc = max((version(v.decode()) for v in versions), default=())
    imports, exports = set(), set()
    for pos, info, visibility, section in struct.iter_unpack("<IBBH16x", symbols):
        binding = info >> 4
        if section and binding and (visibility & 3) in (0, 3):
            exports.add(name(names, pos))
        elif not section and binding == 1:  # Global imports only. Weak imports are optional.
            imports.add(name(names, pos))
    return needed, glibc, imports, exports


def system_libraries():
    """Use the system cache, ignoring per-shell loader and tool overrides."""
    for path in ("/sbin/ldconfig", "/usr/sbin/ldconfig"):
        if os.access(path, os.X_OK):
            output = subprocess.check_output([path, "-p"], env={"LC_ALL": "C"},
                                             stderr=subprocess.DEVNULL, timeout=5)
            result = {}
            for line in os.fsdecode(output).splitlines():
                left, sep, right = line.partition(" => /")
                if sep and left.split():
                    result.setdefault(left.split()[0], []).append(Path("/" + right))
            return result
    raise ValueError("The system ldconfig tool is missing. Check your glibc installation.")


def check_runtime(target, machine):
    programs = {}
    for entry in PAYLOAD:
        path = target / entry
        if (path.is_symlink() or not path.is_file()
                or path.name != WLROOTS and not os.access(path, os.X_OK)):
            raise ValueError(f"Missing or unusable {path.name}. Extract a fresh platform archive.")
        programs[path.name] = elf(path, machine)
    minimum = max(item[1] for item in programs.values())
    try:
        host = version(os.confstr("CS_GNU_LIBC_VERSION").removeprefix("glibc "))
    except (AttributeError, OSError, ValueError):
        host = ()
    if not minimum:
        raise ValueError("Cannot determine the glibc requirement. Check the platform archive.")
    if not host or host < minimum:
        required = ".".join(map(str, minimum))
        raise ValueError(f"This build needs glibc {required} or newer. "
                         "Use a compatible distribution build or compile from source.")

    cache = system_libraries()
    libraries = {WLROOTS: programs[WLROOTS][3]}
    missing = []
    for soname in sorted(set.union(*(item[0] for item in programs.values())) - {WLROOTS}):
        for path in cache.get(soname, []):
            try:
                libraries[soname] = elf(path, machine)[3]
                break
            except (OSError, ValueError):
                continue  # Multilib caches can list a 32-bit library first.
        else:
            missing.append(soname)
    if missing:
        raise ValueError("Install the system packages providing " + ", ".join(missing) + ".")
    for program, (needed, _, imports, _) in programs.items():
        missing = imports.difference(*(libraries[lib] for lib in needed))
        if missing:
            raise ValueError(f"{program} needs newer runtime libraries "
                             f"(missing {min(missing)!a}). Update system packages or build locally.")
    return ".".join(map(str, minimum))


def wayland_ready():
    runtime = Path(os.environ.get("XDG_RUNTIME_DIR", ""))
    display = os.environ.get("WAYLAND_DISPLAY")
    if not display or not runtime.is_absolute():
        return False
    try:
        meta = runtime.lstat()
        return (stat.S_ISDIR(meta.st_mode) and meta.st_uid == os.getuid()
                and not meta.st_mode & 0o077 and (runtime / display).is_socket())
    except OSError:
        return False


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", action="store_true",
                        help="Check source build tools instead of the compiled package")
    args = parser.parse_args(argv)
    problems = []
    if sys.version_info < (3, 10):
        problems.append("Install Python 3.10 or newer.")
    if os.geteuid() == 0:
        problems.append("Run the installer as your desktop user without sudo.")
    for command, package in (("update-mime-database", "shared-mime-info"),
                             ("update-desktop-database", "desktop-file-utils")):
        if not shutil.which(command):
            problems.append(f"Install {package} for {command}.")
    if not sys.platform.startswith("linux"):
        problems.append("Use Linux for SC7Vitals.")
    elif args.source:
        # workspace/build.sh --check handles the compositor toolchain and headers.
        tools = ("cargo", "rustc", "pkg-config")
        missing = [name for name in tools if not shutil.which(name)]
        if missing:
            problems.append("Missing build tools " + ", ".join(missing) + ". See docs/DEPLOYMENT.md.")
    elif sys.version_info >= (3, 10):
        cpu = os.uname().machine
        if cpu not in MACHINES:
            problems.append("This CPU needs a local source build. See docs/DEPLOYMENT.md.")
        else:
            try:
                minimum = check_runtime(ROOT / "target", MACHINES[cpu])
                print(f"Platform    {cpu}, glibc {minimum}+ and direct library checks passed.")
            except ValueError as exc:
                problems.append(str(exc) or "Invalid platform archive. Extract a fresh copy.")
            except (OSError, IndexError, StopIteration, OverflowError, struct.error,
                    subprocess.SubprocessError):
                problems.append("Cannot read the package or library cache. Check the archive and ldconfig.")
    for message in problems:
        print(f"Required    {message}", file=sys.stderr)
    if not problems:
        print("Setup       Installer tools found." if not args.source else
              "Setup       Installer tools, Cargo, rustc and pkg-config found.")
    if not FILES.is_file() or not os.access(FILES, os.X_OK):
        print("Workspace   Install stock cosmic-files at /usr/bin/cosmic-files for the Files tile.")
        print('            For telemetry only, run "${XDG_BIN_HOME:-$HOME/.local/bin}/sc7-vitals" --dashboard.')
    else:
        print("Workspace   Stock COSMIC Files found.")
    if wayland_ready():
        print("Session     Private Wayland runtime and display socket found.")
    else:
        print("Session     Launch the workspace from your COSMIC Wayland login after installation.")
    return int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
