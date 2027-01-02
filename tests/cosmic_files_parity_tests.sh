#!/usr/bin/env bash
# SC7Vitals document round trip in a throwaway desktop profile. No session,
# display, clipboard, compositor config or user MIME associations are inherited.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
case "${1-}" in
    ""|--wayland|--cosmic|--drag) ;;
    *) echo "Usage: tests/cosmic_files_parity_tests.sh [--wayland|--cosmic|--drag]" >&2; exit 2 ;;
esac
binary="$root/target/release/sc7-vitals"
if [[ ! -x $binary ]]; then binary="$root/target/debug/sc7-vitals"; fi
if [[ ! -x $binary ]]; then
    echo "Build sc7-vitals first with cargo build --locked" >&2
    exit 1
fi
workspace_files=("$root"/target/workspace/{sway,swaymsg,libwlroots-0.20.so,clipboard-bridge,NOTICES.txt})
for part in "${workspace_files[@]}"; do
    if [[ ! -s $part ]]; then
        echo "Missing $part. Build the Wayland workspace first with workspace/build.sh" >&2
        exit 1
    fi
done

work="$(mktemp -d "$root/target/SC7Vitals parity Δ.XXXXXXXX")"
runtime="$(mktemp -d)"
trap 'rm -rf -- "$work" "$runtime"' EXIT
# Use the same layout as a built release, including when CI built a debug binary.
mkdir -p "$work/stage"/{target/release,target/workspace,workspace,scripts,assets/icons} "$work/Home Δ"
cp "$binary" "$work/stage/target/release/sc7-vitals"
cp "${workspace_files[@]}" "$work/stage/target/workspace/"
cp "$root"/workspace/{session.py,config} "$work/stage/workspace/"
cp "$root"/{install,uninstall}.sh "$root/Cargo.toml" "$work/stage/"
cp "$root"/scripts/{install.sh,uninstall.sh,install_launchers.py} "$work/stage/scripts/"
cp -R "$root/desktop" "$work/stage/"
cp "$root/assets/icons/dev.sc7labs.vitals.svg" "$work/stage/assets/icons/"

if [[ ${1-} == --drag ]]; then
    xml=${SC7_WLR_POINTER_XML:-/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml}
    if [[ ! -f $xml ]]; then
        echo "Set SC7_WLR_POINTER_XML to the wlr-virtual-pointer-unstable-v1.xml protocol description" >&2
        exit 2
    fi
    wayland-scanner client-header "$xml" "$work/virtual-pointer.h"
    wayland-scanner private-code "$xml" "$work/virtual-pointer.c"
    cc -Wall -Wextra -Werror -I"$work" -o "$work/stage/private-pointer" \
        "$root/tests/private_pointer.c" "$work/virtual-pointer.c" $(pkg-config --cflags --libs wayland-client)
fi

env -i HOME="$work/Home Δ" XDG_RUNTIME_DIR="$runtime" PATH=/usr/bin:/bin \
    XDG_CURRENT_DESKTOP=COSMIC XDG_SESSION_TYPE=wayland LANG=C.UTF-8 \
    SC7_VITALS_DASHBOARD=1 \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/no-session-bus" \
    GSETTINGS_BACKEND=memory GIO_USE_VFS=local NO_AT_BRIDGE=1 \
    bash -s -- "$work/stage" "${1-}" <<'PROFILE'
set -euo pipefail
cd "$1"
app="$HOME/.local/bin/sc7-vitals"
data="$HOME/.local/share"
desktop="$data/applications/dev.sc7labs.vitals.desktop"
docs="$HOME/Documents/Prévisions & tests 25% #2"
mkdir -p "$HOME/.config/sc7-rack" "$docs"
printf 'pixman\n' > "$HOME/.config/sc7-rack/renderer"
./install.sh --no-build
cmp target/release/sc7-vitals "$app"
for part in workspace/* target/workspace/*; do
    cmp "$part" "$data/sc7-vitals/workspace/${part##*/}"
done
desktop-file-validate "$desktop"
"$app" --dashboard --sample 2 --record "$docs" > "$HOME/frames.jsonl"
captures=("$docs"/*.sc7vitals)
[[ ${#captures[@]} == 1 && -s ${captures[0]} ]]
file="$docs/Cold start Δ #1 50% & clocks.sc7vitals"
gio move "${captures[0]}" "$file"
uri="$(python3 -c 'import pathlib, sys; print(pathlib.Path(sys.argv[1]).as_uri())' "$file")"
gio info -a standard::content-type "$uri" | grep -F 'standard::content-type: application/x-sc7vitals'
gio mime application/x-sc7vitals | grep -F 'dev.sc7labs.vitals.desktop'
gio copy "$uri" "$HOME/Copy.sc7vitals"
cmp "$file" "$HOME/Copy.sc7vitals"
python3 - "$file" "$HOME/frames.jsonl" <<'PY'
import json
from pathlib import Path
import sys
capture, stream = map(Path, sys.argv[1:])
assert capture.stat().st_mode & 0o777 == 0o600
data = json.loads(capture.read_text())
frames = list(map(json.loads, stream.read_text().splitlines()))
assert data == {"sc7vitals": 1, "frames": frames}
assert len(frames) == 2 and frames[1]["elapsed_ms"] > frames[0]["elapsed_ms"]
assert all("inference" not in frame for frame in frames)
PY
"$app" --dashboard "$file" --render "$HOME/source.png" --dark
"$app" --dashboard "$HOME/Copy.sc7vitals" --render "$HOME/copy.png" --dark
cmp "$HOME/source.png" "$HOME/copy.png"
[[ $(stat -c %a "$HOME/source.png") == 600 ]]
if "$app" --dashboard "$file" --render "$HOME/copy.png" 2>/dev/null; then exit 1; fi

if [[ -n $2 ]]; then
    # Only this optional test uses Sway. Its virtual output has no host socket.
    ulimit -c 0
    "$app" --dashboard --sample 1 --record "$HOME/incoming" >/dev/null
    other=("$HOME/incoming"/*.sc7vitals)
    export GDK_BACKEND=wayland WLR_BACKENDS=headless WLR_RENDERER=pixman
    export WLR_HEADLESS_OUTPUTS=1 WLR_LIBINPUT_NO_DEVICES=1
    export LIBGL_ALWAYS_SOFTWARE=1
    printf 'XDG_DOCUMENTS_DIR="$HOME/Documents/Prévisions & tests 25%% #2"\n' > "$HOME/.config/user-dirs.dirs"
    printf 'xwayland disable\noutput * mode 1480x900\n' > "$HOME/empty.conf"
    sway -c "$HOME/empty.conf" >"$HOME/sway.log" 2>&1 &
    server=$!
    trap 'kill -TERM "$server" 2>/dev/null || true; wait "$server" || true' EXIT
    for _ in {1..300}; do
        sockets=("$XDG_RUNTIME_DIR"/sway-ipc.*.sock)
        displays=("$XDG_RUNTIME_DIR"/wayland-*)
        if [[ -S ${sockets[0]} && -S ${displays[0]} ]]; then break; fi
        sleep 0.05
    done
    if [[ ! -S ${sockets[0]} || ! -S ${displays[0]} ]]; then
        cat "$HOME/sway.log" >&2
        exit 1
    fi
    export SWAYSOCK="${sockets[0]}" WAYLAND_DISPLAY="${displays[0]##*/}"
    if [[ $2 == --drag ]]; then
        # Keep a virtual seat present from startup. Nothing below can target a
        # host session. The pointer also verifies its peer PID and parent.
        wtype -s 30000 &
        keyboard=$!
        "$1/private-pointer" "$server" seat &
        pointer=$!
        trap 'kill -TERM "$server" "$keyboard" "$pointer" 2>/dev/null || true; wait || true' EXIT
    fi
    gio open "$uri"
    # The private desktop may need longer than the three seconds that swaymsg waits for an answer.
    for _ in {1..300}; do
        swaymsg -t get_tree -r > "$HOME/tree.json" || continue
        if grep -Eq '"app_id" *: *"dev.sc7labs.vitals"' "$HOME/tree.json"; then break; fi
        sleep 0.05
    done
    python3 - "$HOME/tree.json" <<'PY'
import json
from pathlib import Path
import sys
def windows(node):
    if node.get("app_id") == "dev.sc7labs.vitals":
        yield node
    for child in node.get("nodes", []) + node.get("floating_nodes", []):
        yield from windows(child)
window, = windows(json.loads(Path(sys.argv[1]).read_text()))
assert window["name"] == "SC7Vitals" and window["shell"] == "xdg_shell"
print("GIO opened one native Wayland window using the registered capture handler")
PY
    # Ctrl+S in this private session must re-export the two captured frames,
    # demonstrating that the handler actually loaded the selected recording.
    wtype -s 200 -M ctrl -k s -m ctrl
    for _ in {1..300}; do
        saved=("$docs/SC7Vitals"/*.sc7vitals)
        if [[ -s ${saved[0]} ]]; then break; fi
        sleep 0.05
    done
    python3 - "$file" "${saved[0]}" <<'PY'
import json
from pathlib import Path
import sys
original, saved = map(Path, sys.argv[1:])
assert saved.stat().st_mode & 0o777 == 0o600
assert json.loads(original.read_text()) == json.loads(saved.read_text())
print("Ctrl+S exported the same recording under the private XDG Documents folder")
PY
    # Request Copy file in the focused save dialog.
    wtype -s 200 -M ctrl -k c -m ctrl -s 150
    timeout 3 wl-paste --list-types | grep -E "text/uri-list|x-special/gnome-copied-files"
    timeout 3 wl-paste -n -t text/uri-list > "$HOME/uri"
    timeout 3 wl-paste -n -t x-special/gnome-copied-files > "$HOME/gnome"
    python3 - "${saved[0]}" "$HOME/uri" "$HOME/gnome" <<'PY'
from pathlib import Path
import sys
from urllib.parse import unquote, urlsplit
saved, uri, gnome = map(Path, sys.argv[1:])
def check(value):
    url = urlsplit(value)
    assert url.scheme == "file" and not url.netloc
    assert Path(unquote(url.path)) == saved
check(uri.read_text().strip())
tag, line = gnome.read_text().splitlines()
assert tag == "copy"
check(line)
print("Copy file offered matching local URIs in both clipboard formats")
PY
    if [[ $2 != --drag ]]; then
        swaymsg '[title="^Capture saved$"] kill' >/dev/null
        sleep 0.15
    fi
    if [[ $2 == --cosmic || $2 == --drag ]]; then
        # Use the actual Files executable, private desktop, private clipboard.
        /usr/bin/cosmic-files "$HOME/incoming" >"$HOME/files.log" 2>&1 &
        files_pid=$!
        for _ in {1..120}; do
            swaymsg -t get_tree -r > "$HOME/tree.json"
            if grep -Fq 'com.system76.CosmicFiles' "$HOME/tree.json"; then break; fi
            sleep 0.05
        done
        if ! grep -Fq 'com.system76.CosmicFiles' "$HOME/tree.json"; then
            tail -8 "$HOME/files.log"
            exit 1
        fi
        if [[ $2 == --drag ]]; then
            sleep 1
            wtype -s 250 -M ctrl -k a -m ctrl -s 150 -M ctrl -k c -m ctrl -s 150 -k Escape
            swaymsg '[title="^Capture saved$"] move position 100 250,focus' >/dev/null
            sleep 0.1
            "$1/private-pointer" "$server" outgoing
        else
            wtype -s 500 -M ctrl -k v -m ctrl -s 300
        fi
        received="$HOME/incoming/${saved[0]##*/}"
        for _ in {1..300}; do
            if [[ -s $received ]]; then break; fi
            sleep 0.05
        done
        cmp "${saved[0]}" "$received"
        if [[ $2 == --drag ]]; then
            echo "COSMIC Files received the dragged file byte for byte"
            swaymsg '[title="^Capture saved$"] kill' >/dev/null
            swaymsg '[app_id="^com\.system76\.CosmicFiles$"] focus' >/dev/null
        else
            echo "COSMIC Files received the capture byte for byte via Ctrl+V"
        fi
        gio move "$received" "$HOME/from-vitals.sc7vitals"
        wtype -s 600 -M ctrl -k a -m ctrl -s 150 -M ctrl -k c -m ctrl -s 200
        timeout 3 wl-paste -n -t text/uri-list > "$HOME/selected-uri"
        python3 - "${other[0]}" "$HOME/selected-uri" <<'PY'
from pathlib import Path
from urllib.parse import unquote, urlsplit
import sys
expected, selection = map(Path, sys.argv[1:])
uri, = selection.read_text().splitlines()
assert Path(unquote(urlsplit(uri).path)) == expected
PY
        if [[ $2 == --drag ]]; then
            "$1/private-pointer" "$server" incoming
            sleep 0.4
        fi
        swaymsg '[app_id="^dev\.sc7labs\.vitals$"] focus' >/dev/null
    else
        python3 -c 'import pathlib,sys; print(pathlib.Path(sys.argv[1]).as_uri(),end="\r\n")' "${other[0]}" |
            wl-copy -t text/uri-list
    fi
    if [[ $2 != --drag ]]; then
        wtype -s 200 -M ctrl -k v -m ctrl -s 600
    fi
    wtype -s 100 -M ctrl -k s -m ctrl -s 300
    for _ in {1..300}; do
        pasted="$docs/SC7Vitals/${other[0]##*/}"
        if [[ -s $pasted ]]; then break; fi
        sleep 0.05
    done
    cmp "${other[0]}" "$pasted"
    if [[ $2 == --drag ]]; then
        echo "SC7Vitals opened a different one-frame document dragged from COSMIC Files"
    else
        echo "Ctrl+V loaded a different one-frame capture from a local URI"
    fi
    swaymsg '[title="^Capture saved$"] kill' >/dev/null
    sleep 0.15
    swaymsg '[app_id="^dev\.sc7labs\.vitals$"] kill' >/dev/null
    for _ in {1..40}; do
        swaymsg -t get_tree -r > "$HOME/tree.json"
        if ! grep -Eq '"app_id" *: *"dev.sc7labs.vitals"' "$HOME/tree.json"; then break; fi
        sleep 0.05
    done
    if [[ $2 == --cosmic ]]; then
        # Open the selected file through Files itself and prove the same
        # contents were loaded via a new save with a collision-safe suffix.
        swaymsg '[app_id="^com\.system76\.CosmicFiles$"] focus' >/dev/null
        wtype -s 150 -M ctrl -k a -m ctrl -s 100 -k Return
        for _ in {1..100}; do
            swaymsg -t get_tree -r > "$HOME/tree.json"
            if grep -Fq 'dev.sc7labs.vitals' "$HOME/tree.json"; then break; fi
            sleep 0.05
        done
        grep -Fq 'dev.sc7labs.vitals' "$HOME/tree.json"
        wtype -s 250 -M ctrl -k s -m ctrl -s 300
        cmp "${other[0]}" "${pasted%.sc7vitals}-1.sc7vitals"
        echo "COSMIC Files opened its selected capture via the SC7Vitals handler"
        swaymsg '[title="^Capture saved$"] kill' >/dev/null
        sleep 0.15
        kill -TERM "$files_pid"
        wait "$files_pid" || true
        wtype -s 150 -M ctrl -k f -m ctrl
        for _ in {1..120}; do
            swaymsg -t get_tree -r > "$HOME/tree.json"
            if grep -Fq 'com.system76.CosmicFiles' "$HOME/tree.json"; then break; fi
            sleep 0.05
        done
        grep -Fq 'com.system76.CosmicFiles' "$HOME/tree.json"
        wtype -s 600 -M ctrl -k a -m ctrl -s 150 -M ctrl -k c -m ctrl -s 200
        timeout 3 wl-paste -n -t text/uri-list > "$HOME/folder-selection"
        python3 - "$docs/SC7Vitals" "$HOME/folder-selection" <<'PY'
from pathlib import Path
from urllib.parse import unquote, urlsplit
import sys
folder, selection = map(Path, sys.argv[1:])
files = {Path(unquote(urlsplit(uri).path)) for uri in selection.read_text().splitlines()}
assert len(files) == 3 and files == set(folder.glob("*.sc7vitals"))
print("Ctrl+F opened the correct XDG Documents subfolder in COSMIC Files")
PY
        swaymsg '[app_id="^com\.system76\.CosmicFiles$"] kill' >/dev/null
        swaymsg '[app_id="^dev\.sc7labs\.vitals$"] kill' >/dev/null
        sleep 0.25
    elif [[ $2 == --drag ]]; then
        kill -TERM "$files_pid" "$pointer" "$keyboard"
        wait "$pointer" "$keyboard" "$files_pid" || true
    else
        wl-copy --clear
    fi
    kill -TERM "$server"
    wait "$server"
    trap - EXIT
fi

./uninstall.sh
[[ ! -e $app && ! -e $desktop && ! -e $data/sc7-vitals/workspace && -s $file ]]
cmp "$file" "$HOME/Copy.sc7vitals"
[[ $(cat "$HOME/.config/sc7-rack/renderer") == pixman ]]
if grep -Fq 'application/x-sc7vitals' "$data/mime/globs2"; then exit 1; fi
echo "Private capture, URI round trip, MIME registration, replay and uninstall passed"
PROFILE
