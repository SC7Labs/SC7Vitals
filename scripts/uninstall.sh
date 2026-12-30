#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
if [[ $# != 0 ]]; then
    echo "Usage: ./uninstall.sh" >&2
    exit 2
fi
exec /usr/bin/python3 -I -B scripts/install_launchers.py uninstall
