#!/usr/bin/env python3
"""Per-user SC7Vitals installation, adapted from the SC7Labs Rack launcher."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
APP = "dev.sc7labs.vitals"
WORKSPACE = {
    "workspace/session.py": 0o644,
    "workspace/config": 0o644,
    "target/workspace/sway": 0o755,
    "target/workspace/swaymsg": 0o755,
    "target/workspace/libwlroots-0.20.so": 0o644,
    "target/workspace/clipboard-bridge": 0o755,
    "target/workspace/NOTICES.txt": 0o644,
}
NOTICES = ("THIRD_PARTY_NOTICES.txt", "COPYRIGHT-library.html")
INVENTORY = ROOT / "DEPENDENCIES.json"
# Releases built on wlroots 0.17 recorded this library name in their receipt.
RETIRED_LIBRARY = "libwlroots.so.12"
# Prefix of the staging files beside each managed file.
PARTIAL = ".sc7vitals-partial-"


def desktop_exec(arguments):
    """Encode arguments through both Desktop Entry string and Exec quoting."""
    arguments = list(arguments)
    # '=' is forbidden in an Exec program name. Gio also checks an executable
    # containing '%%' before expanding it. Pass those paths as literal arguments
    # to a fixed shell program; no path text becomes shell code.
    if arguments and any(char in str(arguments[0]) for char in "=%"):
        arguments = ["/bin/sh", "-c", 'exec "$@"', "sc7-vitals", *arguments]
    quoted = []
    for argument in arguments:
        value = str(argument).replace("%", "%%")
        # Exec quoting is decoded after the desktop file's string escapes.
        value = "".join("\\" + char if char in '\\"`$' else char for char in value)
        value = (value.replace("\\", "\\\\").replace("\n", "\\n")
                 .replace("\r", "\\r").replace("\t", "\\t"))
        quoted.append('"' + value + '"')
    return " ".join(quoted)


def directory(key, fallback):
    path = Path(os.environ.get(key) or fallback)
    if not path.is_absolute():
        raise ValueError(f"{key} must be absolute")
    return path


def layout():
    data = directory("XDG_DATA_HOME", Path.home() / ".local/share")
    binary = directory("XDG_BIN_HOME", Path.home() / ".local/bin") / "sc7-vitals"
    desktop_files = (
        binary,
        data / "applications" / f"{APP}.desktop",
        data / "icons/hicolor/scalable/apps" / f"{APP}.svg",
        data / "mime/packages" / f"{APP}.xml",
    )
    base = data / "sc7-vitals"
    workspace = {base / "workspace" / Path(src).name: (ROOT / src, mode)
                 for src, mode in WORKSPACE.items()}
    return base / "install.json", desktop_files, workspace


def payload(files, workspace):
    binary, desktop, icon, mime = files
    built = ROOT / "target/release/sc7-vitals"
    template = (ROOT / "desktop" / desktop.name).read_text(encoding="utf-8")
    if template.count("Exec=sc7-vitals %f\n") != 1:
        raise ValueError("Unexpected Vitals desktop command")
    # Keep the document field code outside the escaped executable argument.
    text = template.replace("Exec=sc7-vitals %f\n", f"Exec={desktop_exec([binary])} %f\n")
    if text.count("Exec=sc7-vitals --settings\n") != 1:
        raise ValueError("Unexpected Settings desktop command")
    text = text.replace("Exec=sc7-vitals --settings\n", f"Exec={desktop_exec([binary])} --settings\n")
    desired = {
        desktop: (text.encode(), 0o644),
        icon: ((ROOT / "assets/icons" / icon.name).read_bytes(), 0o644),
        mime: ((ROOT / "desktop" / mime.name).read_bytes(), 0o644),
    }
    for dest, (src, mode) in {binary: (built, 0o755), **workspace}.items():
        if (src.is_symlink() or not src.is_file() or not src.stat().st_size
                or mode == 0o755 and not os.access(src, os.X_OK)):
            raise ValueError(f"Missing or invalid {src.relative_to(ROOT)}. "
                             "Build the application and its workspace before installing.")
        desired[dest] = (src.read_bytes(), mode)
    return desired


def verify_package():
    """Check the exact packaged inputs before copying. Trust starts with the archive."""
    inventory = json.loads(INVENTORY.read_text())
    hashes = inventory.get("install_sha256") if isinstance(inventory, dict) else None
    expected = {"VERSION", "target/release/sc7-vitals", *WORKSPACE, *NOTICES,
                f"desktop/{APP}.desktop", f"desktop/{APP}.xml", f"assets/icons/{APP}.svg"}
    if not isinstance(hashes, dict) or set(hashes) != expected:
        raise ValueError("Incomplete package inventory. Extract the platform archive again.")
    for name in sorted(expected):
        path = ROOT / name
        if (path.resolve() != path or not path.is_file() or digest(path.read_bytes()) != hashes[name]):
            raise ValueError(f"Package file changed or missing: {name}. Extract a verified archive again.")
        if (name == "target/release/sc7-vitals" or WORKSPACE.get(name) == 0o755) and not os.access(path, os.X_OK):
            raise ValueError(f"Cannot execute {name}. Extract onto a filesystem that allows running programs.")
    print("Package     Install files match the included inventory.")


def existing(path):
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return None
    if not stat.S_ISREG(mode):
        raise ValueError(f"Refusing non-regular destination {path}")
    return path.read_bytes(), stat.S_IMODE(mode)


def owned_autostart(binary):
    """Recognize only the optional login entry generated by Vitals settings."""
    config = Path(os.environ.get("XDG_CONFIG_HOME", ""))
    if not config.is_absolute():
        config = Path.home() / ".config"
    path = config / "autostart" / f"{APP}.desktop"
    expected = (
        "[Desktop Entry]\nType=Application\nName=SC7Vitals\n"
        f"Exec={desktop_exec([binary])}\nIcon={APP}\nTerminal=false\n"
        f"StartupWMClass={APP}\nX-SC7Vitals-Autostart=true\n"
    ).encode()
    try:
        if config.is_symlink() or path.parent.is_symlink():
            return None
        info = path.lstat()
        if not stat.S_ISREG(info.st_mode) or info.st_size != len(expected):
            return None
        flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
        with os.fdopen(os.open(path, flags), "rb") as entry:
            if entry.read(len(expected) + 1) != expected:
                return None
            info = os.fstat(entry.fileno())
        if not os.path.samestat(info, path.lstat()):
            return None
    except OSError:
        return None  # Unreadable entries cannot be identified as ours.
    return path, (expected, stat.S_IMODE(info.st_mode))


def digest(contents):
    return hashlib.sha256(contents).hexdigest()


def write(path, pair, replace):
    path.parent.mkdir(parents=True, exist_ok=True)
    contents, mode = pair
    with tempfile.NamedTemporaryFile(prefix=PARTIAL, dir=path.parent, delete=False) as staged:
        temp = Path(staged.name)
        try:
            staged.write(contents)
            staged.flush()
            os.fchmod(staged.fileno(), mode)
            if replace:
                os.replace(temp, path)
            else:
                os.link(temp, path)
        finally:
            temp.unlink(missing_ok=True)


def refresh(files):
    _, desktop, _, mime = files
    for command, directory in [
        ("update-mime-database", mime.parent.parent),
        ("update-desktop-database", desktop.parent),
    ]:
        if directory.is_dir():
            subprocess.run([command, directory], check=True)


def apply(action):
    if os.geteuid() == 0:
        raise ValueError("Run as your desktop user without sudo")
    if action in ("verify", "install"):
        if INVENTORY.is_symlink():
            raise ValueError("Linked package inventory. Extract a fresh platform archive.")
        if INVENTORY.exists():
            verify_package()
        elif action == "verify" or not (ROOT / "Cargo.toml").is_file():
            raise ValueError("Missing DEPENDENCIES.json. Extract a fresh platform archive.")
        if action == "verify":
            return
    receipt, desktop_files, workspace = layout()
    if receipt.parent.is_symlink():
        raise ValueError(f"Refusing linked installation directory {receipt.parent}")
    previous = existing(receipt)
    if previous is None and action == "uninstall":
        print("No SC7Vitals installation receipt here. Left files unchanged.")
        return

    expected = {}
    workspace_dir = receipt.parent / "workspace"
    # Check the locally computed layouts only. A checkout build has no
    # prebuilt notices, an older release has no private swaymsg.
    built = (*desktop_files, *workspace)
    previous_workspace = tuple(p for p in built if p != workspace_dir / "swaymsg")
    notices = {workspace_dir / name: (ROOT / name, 0o644) for name in NOTICES}
    complete = (*built, *notices)
    files = built
    if action == "install" and INVENTORY.exists():
        workspace.update(notices)
        files = complete
    if previous is not None:
        record = json.loads(previous[0])
        expected = record.get("files") if isinstance(record, dict) else None
        if not isinstance(expected, dict) or record.get("app") != APP:
            raise ValueError("Invalid SC7Vitals installation receipt.")
        layouts = (desktop_files, previous_workspace, built, complete)
        library = workspace_dir / "libwlroots-0.20.so"
        layouts += tuple(tuple(workspace_dir / RETIRED_LIBRARY if p == library else p for p in paths)
                         for paths in layouts[1:])
        old = next((paths for paths in layouts if set(expected) == set(map(str, paths))), None)
        if old is None:
            raise ValueError("Receipt does not match this installation. Check XDG_BIN_HOME and XDG_DATA_HOME.")
        files = old if action == "uninstall" else tuple(dict.fromkeys((*files, *old)))

    manages_workspace = files != desktop_files
    if manages_workspace and workspace_dir.is_symlink():
        raise ValueError(f"Refusing linked workspace directory {workspace_dir}")
    desired = payload(desktop_files, workspace) if action == "install" else {}
    backup = {}
    for path in files:
        current = existing(path)
        # An installation that was ended midway left new files beside the old
        # receipt. A file that already holds exactly the new contents is ours.
        if (current and digest(current[0]) != expected.get(str(path))
                and current[0] != desired.get(path, (None,))[0]):
            raise ValueError(f"Unmanaged or changed file, left installation untouched: {path}")
        backup[path] = current
    backup[receipt] = previous

    for command in ("update-mime-database", "update-desktop-database"):
        if not shutil.which(command):
            raise ValueError(f"Missing {command}. Install shared-mime-info and desktop-file-utils.")

    if action == "install":
        record = {"app": APP, "files": {str(p): digest(v[0]) for p, v in desired.items()}}
        desired[receipt] = ((json.dumps(record, sort_keys=True) + "\n").encode(), 0o600)

    # Staging files that an ended installation could not remove.
    for directory in {path.parent for path in files}:
        for partial in directory.glob(PARTIAL + "*"):
            partial.unlink()

    changed = []
    try:
        for path, old in backup.items():
            new = desired.get(path)
            if old == new:
                continue
            if new is None:
                path.unlink()
            else:
                write(path, new, old is not None)
            changed.append(path)
        # This optional file is managed by Settings outside the install
        # receipt. Never create it on install or alter it during upgrades.
        if action == "uninstall":
            startup = owned_autostart(desktop_files[0])
            if startup:
                path, old = startup
                backup[path] = old
                path.unlink()
                changed.append(path)
        refresh(desktop_files)
    except (OSError, subprocess.CalledProcessError):
        for path in reversed(changed):
            if backup[path] is None:
                path.unlink(missing_ok=True)
            else:
                write(path, backup[path], path in desired)
        try:
            refresh(desktop_files)
        except (OSError, subprocess.CalledProcessError):
            print("Check desktop and MIME caches after rollback.", file=sys.stderr)
        raise

    if desired:
        print(f"Installed SC7Vitals at {files[0]}")
        print("Open SC7Vitals from the App Library. Press Ctrl+, for settings.")
    else:
        directories = (workspace_dir, receipt.parent) if manages_workspace else (receipt.parent,)
        for directory in directories:
            try:
                directory.rmdir()
            except OSError:
                pass  # Preserve any other data in the directory.
        print("Removed SC7Vitals. Settings and captures were preserved.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("install", "uninstall", "verify"))
    try:
        apply(parser.parse_args().action)
    except (OSError, subprocess.CalledProcessError, ValueError) as exc:
        sys.exit(f"SC7Vitals: {exc}")
