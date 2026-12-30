"""Collect notices and protocol sources used by this private compositor build."""

from collections import defaultdict
from hashlib import sha256
import os
from pathlib import Path
import re
import subprocess
import sys
from textwrap import dedent
from xml.etree import ElementTree


HERE = Path(__file__).resolve().parent


# Ubuntu 24.04 ships wayland-protocols revisions without this XML notice.
# Use the upstream 1.49 notice only for these exact files.
GESTURES = "wayland-protocols/unstable/pointer-gestures/pointer-gestures-unstable-v1.xml"
GESTURES_SHA256 = {
    "657ed2fd332704fbdbd1a0818321082a7064de47eaac9912cfe23b0bf43bf594",  # 1.34
    "5cf5adedae4397b8aebf4d41c8c626112daf87aa689e86316b756e095ecda109",  # 1.45
}
GESTURES_NOTICE = """Copyright © 2015, 2021 Red Hat Inc.

Permission to use, copy, modify, distribute, and sell this
software and its documentation for any purpose is hereby granted
without fee, provided that the above copyright notice appear in
all copies and that both that copyright notice and this permission
notice appear in supporting documentation, and that the name of
the copyright holders not be used in advertising or publicity
pertaining to distribution of the software without specific,
written prior permission.  The copyright holders make no
representations about the suitability of this software for any
purpose.  It is provided "as is" without express or implied
warranty.

THE COPYRIGHT HOLDERS DISCLAIM ALL WARRANTIES WITH REGARD TO THIS
SOFTWARE, INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND
FITNESS, IN NO EVENT SHALL THE COPYRIGHT HOLDERS BE LIABLE FOR ANY
SPECIAL, INDIRECT OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN
AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION,
ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF
THIS SOFTWARE."""


def protocol_notice(name: str, xml: bytes) -> str:
    notice = ElementTree.fromstring(xml).findtext("copyright")
    if notice and notice.strip():
        return dedent(notice).strip()
    if name == GESTURES and sha256(xml).hexdigest() in GESTURES_SHA256:
        return GESTURES_NOTICE
    raise ValueError(f"Missing protocol notice for {name}")


def section(name: str, contents: str):
    if not contents.strip():
        raise ValueError(f"Missing notice for {name}")
    print(f"---- {name} ----\n\n{contents.rstrip()}\n")


def notices(work: Path):
    section("SC7Vitals, SC7Labs Rack patches and clipboard bridge",
            (HERE.parent / "LICENSE").read_text())
    for name in ("sway", "wlroots"):
        pin = (HERE / "patches" / f"{name.upper()}_BASE_REVISION").read_text().strip()
        section(f"{name} {pin}", (work / name / "LICENSE").read_text())

    # Separate notices for the cursor implementation and embedded fallback data.
    blocks = defaultdict(list)
    for relative in ("xcursor/wlr_xcursor.c", "xcursor/xcursor.c", "include/wlr/xcursor.h",
                     "include/xcursor/xcursor.h", "include/xcursor/cursor_data.h"):
        comment = (work / "wlroots" / relative).read_text().split("*/", 1)[0]
        if "Copyright" not in comment or "Permission" not in comment:
            raise ValueError(f"Missing cursor notice for {relative}")
        blocks[comment + "*/"].append("wlroots/" + relative)
    for block, sources in blocks.items():
        section(", ".join(sources), block)

    # Include the XML copyright blocks behind the generated bindings. Resolve
    # system protocols from the same pkg-config data and lists as the build.
    pkgdata = Path(subprocess.check_output(
        ["pkg-config", "--variable=pkgdatadir", "wayland-protocols"], text=True).strip())
    inputs = {"bridge/" + p.name: p for p in (HERE / "bridge").glob("*.xml")}
    for relative in ("sway/protocols", "wlroots/protocol"):
        folder = work / relative
        inputs.update({relative + "/" + p.name: p for p in folder.glob("*.xml")})
        system = re.findall(r"wl_protocol_dir / '([^']+\.xml)'", (folder / "meson.build").read_text())
        if not system:
            raise ValueError(f"Missing protocol list for {relative}")
        inputs.update({"wayland-protocols/" + p: pkgdata / p for p in system})

    protocols = defaultdict(list)
    for name, path in sorted(inputs.items()):
        protocols[protocol_notice(name, path.read_bytes())].append(name)
    for text, names in protocols.items():
        section(", ".join(names), text)

    # These two KDE protocol definitions carry their own LGPL-2.1-or-later
    # notice. Supply the unmodified XML used by wayland-scanner as well.
    license_path = Path(os.environ.get("LGPL21_PATH", "/usr/share/common-licenses/LGPL-2.1"))
    section("LGPL 2.1", license_path.read_text())
    for name in ("sway/protocols/idle.xml", "wlroots/protocol/server-decoration.xml"):
        section(name + " (source)", inputs[name].read_text())


if __name__ == "__main__":
    notices(Path(sys.argv[1]))
