#!/bin/bash
# Build dist/ruffle-pogue (x86-64) and dist/aarch64/ruffle-pogue (ARM64) in containers (docker/), so they run on glibc 2.35 and later.
# The source is all here (upstream.txt): only the containers' own packages are downloaded, once.
# usage: scripts/build.sh [--x86_64 | --aarch64] [--fast] [--escape]
#   --fast    leaves out link-time optimisation, for trying a change
#   --escape  builds build/ruffle-pogue-escape and build/aarch64/ruffle-pogue-escape instead, which tries to get out from within, for tests/run.sh
# JOBS=4 for a computer that is busy.
set -euo pipefail
cd "$(dirname "$0")/.."
profile=release machines='x86_64 aarch64' escape=
for option; do
    case $option in
        --fast) profile=fast ;;
        --escape) escape=1 profile=fast ;;
        --x86_64 | --aarch64) machines=${option#--} ;;
        *) sed -n 2,8p "$0" >&2; exit 2 ;;
    esac
done
jobs=${JOBS:-$(nproc)}
version=$(cat VERSION 2>/dev/null || git describe --tags --always --dirty 2>/dev/null || echo dev)
sdl3=$(cat <(awk '$1 == "SDL3" {print $3}' upstream.txt) patches/SDL3/*.patch scripts/sdl.sh | sha256sum | cut -c1-12)
[ -e build/prepared ] && [ -z "$(find patches upstream.txt -newer build/prepared)" ] || scripts/prepare.sh
# an image is made again when its Dockerfile, or the image it starts from, is newer
image() { # NAME FOLDER STAMP OLDER-THAN...
    local name=$1 folder=$2 stamp=$3 each; shift 3
    if docker image inspect "$name" > /dev/null 2>&1 && [ -e "$stamp" ]; then
        for each; do [ "$each" -nt "$stamp" ] && break; each=; done
        [ -n "$each" ] || return 0
    fi
    docker build -q -t "$name" "$folder" > /dev/null && touch "$stamp"
}
image ruffle-pogue-build docker build/image docker/Dockerfile
mkdir -p dist build/cargo
sed "s|FOLDER|$PWD/upstream/crates|" docker/crates.toml > build/cargo/config.toml
for machine in $machines; do
    name=ruffle-pogue-build program=dist/ruffle-pogue sdl=build/sdl-$machine-$sdl3 options= tool=
    if [ "$machine" = aarch64 ]; then
        name=ruffle-pogue-build-aarch64 program=dist/aarch64/ruffle-pogue options=-DCMAKE_TOOLCHAIN_FILE=$PWD/docker/aarch64/toolchain.cmake tool=aarch64-linux-gnu-
        image $name docker/aarch64 build/image-aarch64 docker/aarch64/Dockerfile build/image
    fi
    [ -z "$escape" ] || program=build/${program#dist/}-escape
    mkdir -p "$(dirname "$program")"
    docker run --rm --init --network none -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME="$PWD/build/cargo" -e CARGO_NET_OFFLINE=true -e JOBS="$jobs" \
        -e CARGO_BUILD_JOBS="$jobs" -e CARGO_TARGET_DIR="$PWD/build/target${escape:+-escape}" -e RUSTFLAGS="--remap-path-prefix=$PWD/=" -e SDL3="$PWD/$sdl" \
        -e CFLAGS="-ffile-prefix-map=$PWD/=" -e CXXFLAGS="-ffile-prefix-map=$PWD/=" -e RUFFLE_POGUE_VERSION="$version" \
        -e CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
        -v "$PWD:$PWD" -v "$PWD/upstream:$PWD/upstream:ro" -w "$PWD" "$name" bash -euo pipefail -c "
        scripts/sdl.sh $sdl $options
        cd src; nice cargo build --locked --profile $profile --target $machine-unknown-linux-gnu ${escape:+--features escape}; cd ..
        ${tool}strip -o $program \$CARGO_TARGET_DIR/$machine-unknown-linux-gnu/$profile/ruffle-pogue"
    ls -l "$program"
done
