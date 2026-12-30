#!/usr/bin/env bash
# Produce local review archives only.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
if (( $# > 1 )) || [[ ${1-} != "" && ${1-} != --deb ]]; then echo "Usage: ./scripts/release.sh [--deb]" >&2; exit 2; fi
./install.sh --check
desktop-file-validate desktop/dev.sc7labs.vitals.desktop
appstreamcli validate --no-net desktop/dev.sc7labs.vitals.metainfo.xml
# Dependency panic locations can otherwise reveal the builder's home directory.
# Cargo's argument separator also keeps paths containing spaces intact.
flags=${RUSTFLAGS:-}
flags=${CARGO_ENCODED_RUSTFLAGS:-${flags// /$'\x1f'}}
flags="${flags:+$flags$'\x1f'}--remap-path-prefix=$HOME=/build/home"
flags+=$'\x1f'"--remap-path-prefix=$PWD=/build/SC7Vitals"
CARGO_ENCODED_RUSTFLAGS="$flags" cargo build --locked --release --target-dir target
if grep -aFq -- "$HOME/" target/release/sc7-vitals; then
    echo "Release binary contains a local home path. Check Rust build flags." >&2
    exit 1
fi
workspace/build.sh
cargo test --locked
python3 tests/doctor_tests.py
python3 tests/source_build_tests.py
python3 tests/install_launcher_tests.py
tests/cosmic_files_parity_tests.sh
python3 scripts/package.py
(cd dist && sha256sum -c SHA256SUMS)
python3 tests/package_tests.py
if [[ ${1-} == --deb ]]; then
    python3 scripts/build_deb.py > dist/SHA256SUMS.deb
    (cd dist && sha256sum -c SHA256SUMS.deb)
    python3 tests/deb_tests.py
fi
python3 scripts/stage_release.py "$@"
