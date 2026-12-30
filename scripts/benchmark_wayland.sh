#!/usr/bin/env bash
# Separate a stable native Wayland client from host pointer and window activity.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
runtime=$(mktemp -d)
trap 'rm -rf -- "$runtime"' EXIT
env -i PATH=/usr/bin:/bin HOME="$runtime" XDG_RUNTIME_DIR="$runtime" \
    XDG_SESSION_TYPE=wayland NO_AT_BRIDGE=1 GIO_USE_VFS=local \
    DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/no-bus" LANG=C.UTF-8 \
    GDK_BACKEND=wayland WLR_BACKENDS=headless WLR_RENDERER=pixman \
    WLR_HEADLESS_OUTPUTS=1 WLR_LIBINPUT_NO_DEVICES=1 \
    bash -s -- "${1:-60}" "${2:-1480x840}" <<'BENCH'
set -euo pipefail
[[ "$1" =~ ^[0-9]+$ && "$2" =~ ^[0-9]+x[0-9]+$ ]] || exit 2
# A floating window keeps the requested canvas dimensions.
printf 'xwayland disable\noutput * mode 3840x1800\nfor_window [app_id="dev.sc7labs.vitals"] floating enable\n' >"$HOME/benchmark.conf"
sway -c "$HOME/benchmark.conf" >"$HOME/sway.log" 2>&1 &
server=$!
trap 'kill -TERM "$server" 2>/dev/null || true; wait "$server" 2>/dev/null || true' EXIT
for _ in {1..100}; do
    displays=("$XDG_RUNTIME_DIR"/wayland-*)
    if [[ -S ${displays[0]} ]]; then break; fi
    sleep 0.05
done
if [[ ! -S ${displays[0]} ]]; then cat "$HOME/sway.log" >&2; exit 1; fi
export WAYLAND_DISPLAY="${displays[0]##*/}"
python3 scripts/benchmark.py --mode gui --seconds "$1" --size "$2"
BENCH
