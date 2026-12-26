#!/bin/bash
# SDL3 from build/SDL3 (scripts/prepare.sh) into build/sdl, to be linked in. Runs in the build image. usage: scripts/sdl.sh FOLDER [CMAKE-OPTION...]
set -euo pipefail
cd "$(dirname "$0")/.."
out=$1; shift
[ ! -e "$out/done" ] || exit 0
mkdir -p "$out"
{ cmake -S build/SDL3 -B "$out/build" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_FLAGS="-ffile-prefix-map=$PWD/= -ffunction-sections -fdata-sections" -DSDL_SHARED=OFF -DSDL_STATIC=ON \
    -DSDL_TESTS=OFF -DSDL_EXAMPLES=OFF -DSDL_CAMERA=OFF -DSDL_GPU=OFF -DSDL_RENDER=ON -DSDL_DIALOG=OFF -DSDL_TRAY=OFF -DCMAKE_INSTALL_PREFIX="$PWD/$out" "$@" &&
    nice ninja -j "${JOBS:-6}" -C "$out/build" install; } > "$out/log" 2>&1 || { tail -40 "$out/log"; exit 1; }
rm -r "$out/build"; touch "$out/done"
