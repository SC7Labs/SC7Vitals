#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
usage() {
    echo 'Usage: ./install.sh [--check | --no-build | --help]'
    echo 'The default installs a prebuilt package or builds from a source tree.'
    echo 'Use --check to inspect prerequisites without installing, or --no-build for an existing build.'
}
if (( $# > 1 )); then usage >&2; exit 2; fi
case ${1-} in
    --help|-h) usage; exit 0 ;;
    ""|--check|--no-build) ;;
    *) usage >&2; exit 2 ;;
esac
if [[ $EUID == 0 ]]; then
    echo "Install as your desktop user without sudo." >&2
    exit 1
fi
if [[ ! -x /usr/bin/python3 ]]; then
    echo "Install Python 3.10 or newer at /usr/bin/python3." >&2
    exit 1
fi
if [[ -f DEPENDENCIES.json ]]; then
    # Prebuilt releases never call Cargo, Git, Meson or a package manager.
    /usr/bin/python3 -I -B scripts/doctor.py
    if [[ ${1-} == --check ]]; then
        exec /usr/bin/python3 -I -B scripts/install_launchers.py verify
    fi
elif [[ ${1-} != --no-build ]]; then
    if [[ ! -f Cargo.toml || ! -x workspace/build.sh ]]; then
        echo "Incomplete release. Extract the entire platform or source package into a fresh folder." >&2
        exit 1
    fi
    /usr/bin/python3 -I -B scripts/doctor.py --source
    pkg-config --exists 'gtk+-3.0 >= 3.22' || {
        echo "Install GTK 3 development files (libgtk-3-dev on Pop!_OS)." >&2
        exit 1
    }
    workspace/build.sh --check
    if [[ ${1-} == --check ]]; then exit 0; fi
    cargo build --release --locked --target-dir target
    workspace/build.sh
fi
exec /usr/bin/python3 -I -B scripts/install_launchers.py install
