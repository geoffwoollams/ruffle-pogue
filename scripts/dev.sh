#!/bin/bash
# A quick build of build/fast/ruffle-pogue, for trying a change. usage: scripts/dev.sh [CARGO-ARGUMENT...]
set -euo pipefail
cd "$(dirname "$0")/.."
[ $# -gt 0 ] || set -- build --profile fast
exec docker run --rm --init --network none -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME="$PWD/build/cargo-net" -e CARGO_NET_OFFLINE=true \
    -e CARGO_BUILD_JOBS="${JOBS:-6}" -e CARGO_TARGET_DIR="$PWD/build/target" -v "$PWD:$PWD" -w "$PWD/src" ruffle-pogue-build \
    nice /opt/cargo/bin/cargo "$@"
