#!/bin/bash
# The quick build, showing only what is wrong. usage: scripts/check.sh [CARGO-ARGUMENT...]
cd "$(dirname "$0")/.."
[ $# -gt 0 ] || set -- build --profile fast
scripts/dev.sh "$@" > build/dev.log 2>&1; status=$?
grep -E '^error' -A9 build/dev.log | head -${LINES_SHOWN:-90}
[ $status != 0 ] || echo built
exit $status
