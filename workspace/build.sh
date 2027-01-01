#!/usr/bin/env bash
# Build only in a disposable directory. Local upstream repositories are read-only.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
target="${here%/*}/target"
out="$target/workspace"
fail() { echo "SC7Vitals workspace: $*" >&2; exit 1; }
[[ $# == 0 || ( $# == 1 && $1 == --check ) ]] || fail 'Usage: workspace/build.sh [--check]'
export LC_ALL=C.UTF-8 CCACHE_DISABLE=1
meson="${MESON:-meson}"
missing=()
for tool in git tar cc pkg-config ninja "$meson" wayland-scanner nm strip readelf ldd python3; do
    command -v "$tool" >/dev/null || missing+=("$tool")
done
if ((${#missing[@]})); then
    fail "Missing build tools: ${missing[*]}. See docs/COMPOSITOR_BUILD.md."
fi
"$meson" --version >/dev/null || fail 'Cannot run Meson. Set MESON to its executable path.'
jobs="${JOBS:-$(nproc)}"
[[ $jobs =~ ^[1-9][0-9]*$ ]] || fail 'JOBS must be a positive integer'

# Diagnose development packages before fetching either source tree. Show all
# unsatisfied requirements together, including the minimum versions used here.
for module in 'wayland-server >= 1.24' 'wayland-protocols >= 1.47' 'libdrm >= 2.4.129' \
    'pixman-1 >= 0.46' 'xkbcommon >= 1.8' 'gbm >= 21.1' 'json-c >= 0.13' \
    wayland-client wayland-cursor wayland-scanner egl glesv2 libpcre2-8 libevdev \
    cairo pango pangocairo; do
    pkg-config --exists "$module" || missing+=("$module")
done
cc -E -include libinput.h - </dev/null >/dev/null 2>&1 || missing+=("libinput.h")
if ((${#missing[@]})); then
    printf 'Missing or outdated development files:\n' >&2
    printf '  %s\n' "${missing[@]}" >&2
    fail 'Install the development packages in docs/COMPOSITOR_BUILD.md and rerun workspace/build.sh --check.'
fi
license="${LGPL21_PATH-/usr/share/common-licenses/LGPL-2.1}"
[[ -f $license && -s $license && -r $license ]] ||
    fail 'Set LGPL21_PATH to a readable copy of the full LGPL 2.1 text for the protocol notices.'

vendor="${VITALS_VENDOR_DIR:-}"
if [[ -n ${RACK_SOURCE:-} ]]; then
    [[ -z $vendor ]] || fail 'Use either VITALS_VENDOR_DIR or RACK_SOURCE.'
    vendor="$RACK_SOURCE/vendor"
fi
# No implicit network access for an offline build, even from a partial clone.
if [[ -n $vendor ]]; then
    export GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=''
fi

for name in wlroots sway; do
    pin="$(cat "$here/patches/${name^^}_BASE_REVISION")"
    [[ $pin =~ ^[0-9a-f]{40}$ ]] || fail "Invalid $name revision"
    if [[ -n $vendor ]]; then
        repo="$vendor/$name"
        [[ -e $repo/.git || ( -f $repo/HEAD && -d $repo/objects ) ]] ||
            fail "Missing local Git repository at $repo"
        [[ $(git -C "$repo" --no-replace-objects cat-file -t "$pin") == commit ]] ||
            fail "Missing pinned $name commit $pin in $repo"
    fi
done
if [[ ${1-} == --check ]]; then
    echo 'Workspace build prerequisites found. No sources fetched.'
    exit 0
fi

mkdir -p "$target"
work="$(mktemp -d "$target/.workspace.XXXXXXXX")"
work="$(cd "$work" && pwd -P)"
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/release"
export GIT_CEILING_DIRECTORIES="$work"

prepare() {
    local name="$1" url="$2" pin repo
    pin="$(cat "$here/patches/${name^^}_BASE_REVISION")"
    [[ $pin =~ ^[0-9a-f]{40}$ ]] || fail "Invalid $name revision"
    echo "Preparing $name $pin"
    if [[ -n $vendor ]]; then
        repo="$vendor/$name"
    else
        repo="$work/$name.git"
        git init --quiet --bare "$repo"
        git -C "$repo" fetch --quiet --no-tags --depth=1 "$url" "$pin" ||
            fail "Cannot fetch $name $pin. Check access to $url or use VITALS_VENDOR_DIR with local Git repositories."
    fi
    [[ $(git -C "$repo" --no-replace-objects cat-file -t "$pin") == commit ]] ||
        fail "Missing pinned $name commit $pin"
    mkdir "$work/$name"
    git -C "$repo" --no-replace-objects archive --format=tar "$pin" |
        tar -xf - -C "$work/$name"
    git -C "$work/$name" apply "$here/patches/$name-sc7labs-rack.patch"
}

prepare wlroots https://gitlab.freedesktop.org/wlroots/wlroots.git
prepare sway https://github.com/swaywm/sway.git
git -C "$work/sway" apply "$here/patches/sway-runpath.patch"


# Use Sway's native Meson subproject route. A single build graph keeps the
# temporary loader path relative and compiles against the patched headers.
python3 "$here/notices.py" "$work" > "$work/release/NOTICES.txt"
mkdir -p "$work/sway/subprojects"
mv "$work/wlroots" "$work/sway/subprojects/"
echo 'Building Sway and wlroots with Wayland, GLES2, GBM and Pixman'
build="$work/build"
"$meson" setup "$build" "$work/sway" --buildtype=release --wrap-mode=nodownload \
    --prefix=/usr --libdir=lib --strip \
    '-Dwlroots:backends=[]' -Dwlroots:session=disabled -Dwlroots:xwayland=disabled \
    -Dwlroots:examples=false -Dwlroots:renderers=gles2 -Dwlroots:allocators=gbm \
    -Dwlroots:color-management=disabled -Dman-pages=disabled -Dtray=disabled \
    -Dswaybar=false -Dswaynag=false -Dgdk-pixbuf=disabled
if ! ninja -j "$jobs" -C "$build" > "$build/build.log" 2>&1; then
    tail -100 "$build/build.log" >&2
    exit 1
fi
"$meson" install -C "$build" --no-rebuild --destdir "$work/stage" --quiet
# Sway always builds its matching IPC client. Keep both private so the
# desktop user doesn't have to install a second compositor to get swaymsg.
cp "$work/stage/usr/bin/sway" "$work/stage/usr/bin/swaymsg" \
    "$work/stage/usr/lib/libwlroots-0.20.so" "$work/release/"

echo 'Building the clipboard bridge'
xml=wlr-data-control-unstable-v1
wayland-scanner client-header "$here/bridge/$xml.xml" "$work/$xml-client-protocol.h"
wayland-scanner private-code "$here/bridge/$xml.xml" "$work/$xml-protocol.c"
cc -O2 -Wall -Wextra -pthread -I"$work" "$here/bridge/sc7_clipboard_bridge.c" \
    "$work/$xml-protocol.c" $(pkg-config --cflags --libs wayland-client) \
    -o "$work/release/clipboard-bridge"
for binary in sway swaymsg libwlroots-0.20.so clipboard-bridge; do
    strip --strip-unneeded "$work/release/$binary"
done

unset LD_LIBRARY_PATH
linkage="$(ldd "$work/release/sway")"
[[ $linkage == *"$work/release/libwlroots-0.20.so"* && $linkage != *"not found"* ]] ||
    fail "Sway did not resolve its sibling library: $linkage"
readelf -d "$work/release/sway" | grep -F '[$ORIGIN]' >/dev/null ||
    fail 'Wrong Sway library path'
symbols="$(nm -D --defined-only "$work/release/libwlroots-0.20.so")"
for symbol in wlr_wl_backend_find_by_display wlr_wl_backend_create \
    wlr_pixman_renderer_create wlr_egl_create_with_context \
    wlr_gles2_renderer_create wlr_gbm_allocator_create; do
    grep -E "[[:space:]]$symbol$" <<< "$symbols" >/dev/null || fail "Missing $symbol"
done
sway_version="$("$work/release/sway" --version)"
msg_version="$("$work/release/swaymsg" --version)"
[[ $sway_version == 'sway version '* && $msg_version == "swaymsg ${sway_version#sway }" ]] ||
    fail "Sway and its IPC client do not match: $sway_version / $msg_version"
printf '%s\n' "$sway_version" "$msg_version"
"$work/release/clipboard-bridge" --help
mkdir -p "$out"
for file in "$work/release/"*; do mv -f -- "$file" "$out/"; done
echo "Built $out"
