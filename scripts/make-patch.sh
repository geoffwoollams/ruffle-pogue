#!/bin/bash
# Write what was changed in build/SOURCE since scripts/prepare.sh as a patch. usage: scripts/make-patch.sh SOURCE NAME "What it does"
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d "$PWD/build/patch.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
mkdir -p "patches/$1"
cp -r "upstream/$1" "$work/a"
for p in patches/"$1"/*.patch; do
    [ ! -e "$p" ] || [ "$p" = "patches/$1/$2.patch" ] || GIT_CEILING_DIRECTORIES=$PWD/build git -C "$work/a" apply --whitespace=nowarn "$PWD/$p"
done
rsync -rlE --exclude=asc.jar "build/$1/" "$work/b/"
( printf '%s\n\n' "$3"; cd "$work"; diff -ruN a b | sed -E '/^diff -ruN/d; s/^(---|\+\+\+) ([^\t]+)\t.*/\1 \2/' || true ) > "$work/out"
mv "$work/out" "patches/$1/$2.patch"
grep '^+++' "patches/$1/$2.patch"
