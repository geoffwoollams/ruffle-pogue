#!/bin/bash
# Build what a ruffle-pogue release publishes into dist/<tag>/, and write downloads_ruffle.txt for it.
# usage: scripts/release.sh [--no-arm64] <tag>    on a clean checkout, tagged <tag>
# Then publish dist/<tag>/* as the GitHub release <tag> and commit downloads_ruffle.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
arm64=1; [ "${1:-}" != --no-arm64 ] || { arm64=; shift; }
tag=$1 out=dist/$1
[ "$(git describe --tags --always --dirty)" = "$tag" ] || { echo "not a clean checkout of $tag" >&2; exit 1; }
[ -x upstream/pogue-overlay/update/release_deltas.py ] || { echo "upstream/pogue-overlay is too old: it has no update/release_deltas.py" >&2; exit 1; }
upstream/pogue-overlay/update/release_deltas.py --check || exit 1
scripts/prepare.sh
scripts/build.sh $([ -n "$arm64" ] || echo --x86_64)
# for resolving crash reports later
scripts/keep-unstripped.sh "$tag" build/target/x86_64-unknown-linux-gnu/release/ruffle-pogue=ruffle-pogue=dist/ruffle-pogue \
    ${arm64:+build/target/aarch64-unknown-linux-gnu/release/ruffle-pogue=aarch64/ruffle-pogue=dist/aarch64/ruffle-pogue}
scripts/build.sh --escape $([ -n "$arm64" ] || echo --x86_64)
tests/run.sh
[ -z "$arm64" ] || tests/aarch64.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out" "$work/ruffle-pogue"
cp LICENSE NOTICE "$work/ruffle-pogue/"
scripts/licences.sh "$tag" > "$work/ruffle-pogue/THIRD-PARTY"
pack() { tar --owner=0 --group=0 --mtime=@0 --sort=name -cJf "$@"; }
# the source as it was built, all of it: the repository has everything but the container's packages
mkdir "$work/source"
git archive --prefix="ruffle-pogue-$tag/" "$tag" | tar -C "$work/source" -xf -
echo "$tag" > "$work/source/ruffle-pogue-$tag/VERSION"
pack "$out/ruffle-pogue-source.tar.xz" -C "$work/source" "ruffle-pogue-$tag"
cp dist/ruffle-pogue "$work/ruffle-pogue/"
pack "$out/ruffle-pogue-x86_64.tar.xz" -C "$work/ruffle-pogue" .
[ -z "$arm64" ] || cp dist/aarch64/ruffle-pogue "$work/ruffle-pogue/"
[ -z "$arm64" ] || pack "$out/ruffle-pogue-aarch64.tar.xz" -C "$work/ruffle-pogue" .
entry() { echo "$1 $tag $(sha256sum "$out/$2" | cut -d' ' -f1) 0 https://github.com/geoffwoollams/ruffle-pogue/releases/download/$tag/$2"; }
{
    sed -n '1,/^# ---- entries/p' downloads_ruffle.txt
    echo
    entry runtime ruffle-pogue-x86_64.tar.xz
    [ -z "$arm64" ] || entry runtime/arm64 ruffle-pogue-aarch64.tar.xz
} > "$work/list"
# the deltas from the release before, SHA256SUMS, and the list's lines about what is in each .xz
upstream/pogue-overlay/update/release_deltas.py ruffle-pogue "$tag" "$out" ruffle-pogue-x86_64.tar.xz ${arm64:+ruffle-pogue-aarch64.tar.xz} --list "$work/list"
cp "$work/list" downloads_ruffle.txt
ls -l "$out"
