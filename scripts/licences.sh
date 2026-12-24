#!/bin/bash
# Print the licences of everything linked into ruffle-pogue: a release's THIRD-PARTY. Fails if one is missing.
# usage: scripts/licences.sh TAG    after scripts/build.sh
set -euo pipefail
cd "$(dirname "$0")/.."
tag=$1
show() { printf '\n======== %s\n\n' "$1"; cat "${@:2}"; }
crates=$(docker run --rm --init --network none -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME="$PWD/build/cargo" -v "$PWD:$PWD:ro" -w "$PWD/src" \
    ruffle-pogue-build cargo tree --locked --offline -e normal --target x86_64-unknown-linux-gnu --target aarch64-unknown-linux-gnu --prefix none -f '{p}|{l}' |
    sed 's/ (\*)|/|/; s/ (\*)$//; s/ (proc-macro)//' | sort -u | grep -v '^$')
[ -n "$crates" ]

echo "What is in ruffle-pogue besides its own code, and the licences it comes under. The program as a whole is under the GNU General
Public License, version 3 (LICENSE), as DirPlayer is, which plays Shockwave games in it. ruffle-pogue's own work has an attribution
that must be kept (NOTICE). The source of all of it, as it is built here, is ruffle-pogue-source.tar.xz in the same release, and
https://github.com/geoffwoollams/ruffle-pogue at $tag."
printf '\n======== DirPlayer\n\nBy Igor Lira and its other authors. https://github.com/igorlira/dirplayer-rs, under the GNU General Public License,
version 3 (LICENSE), with changes (patches/dirplayer/ in the source) and without some parts (upstream.txt there lists them).\n'
printf '\n======== ScummVM, parts of it in DirPlayer (its tiles and patterns)\n\nScummVM is the legal property of its developers, whom its COPYRIGHT file names. https://www.scummvm.org, under the GNU General
Public License, version 3 or later (LICENSE).\n'
show "ProjectorRays, in DirPlayer (director/lingo/decompiler). https://github.com/ProjectorRays/ProjectorRays, under the Mozilla Public License 2.0" scripts/licences/projectorrays
show "SpiderMonkey (JavaScript-C) 1.5, in DirPlayer (its table of operations and what goes by it, player/js_lingo). https://archive.mozilla.org/pub/js/, under the GNU General Public License, version 2 or later, of the licences it offers" scripts/licences/spidermonkey
show "Ruffle, with changes (patches/ruffle/ in the source): LICENSE.md" upstream/ruffle/LICENSE.md
printf '\n======== Noto Sans, a part of it (upstream/ruffle/core/assets/)\n\nCopyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic)\n\n'
sed -n '/^This Font Software is licensed under/,$p' upstream/pogue-overlay/core/fonts/OFL.txt
scripts/sdl-licences.sh upstream/SDL3
show "pogue-overlay: THIRD-PARTY.md" upstream/pogue-overlay/THIRD-PARTY.md
show "pogue-overlay: core/fonts/OFL.txt" upstream/pogue-overlay/core/fonts/OFL.txt
show "pogue-overlay: COPYING.LIB" upstream/pogue-overlay/COPYING.LIB
show "pogue-overlay: NOTICE" upstream/pogue-overlay/NOTICE
found() { find "$1" -maxdepth 2 "${@:2}" -type f -size +0 | sort | head -1; }
while IFS='|' read -r crate licence; do
    name=${crate%% v*} number=${crate#* v}; where=${number#* } number=${number%% *}
    case $where in
        *"$PWD"/upstream/pogue-overlay/* | *"$PWD"/build/ruffle/* | *"$PWD"/build/dirplayer/* | *"$PWD"/src*) continue ;; # shown above, or its own
    esac
    ! grep -qF "| $name | $number |" upstream/pogue-overlay/THIRD-PARTY.md || continue
    folder=upstream/crates/$name-$number; texts=()
    [ -d "$folder" ] || { echo "no folder $folder" >&2; exit 1; }
    if [ -z "$licence" ] && [[ $where == *ruffle-rs/nihav-vp6* ]]; then licence=MIT; fi
    [ -n "$licence" ] || { echo "$crate says no licence" >&2; exit 1; }
    # of a choice of licences MIT is taken, where it is one of them
    case $licence in
        *" AND "*) mapfile -t texts < <(find "$folder" -maxdepth 1 -type f \( -iname 'licen*' -o -iname 'copying*' \) | sort) ;;
        *MIT*) texts=("$(found "$folder" -iname '*licen*mit*')"); [ -n "${texts[0]}" ] || texts=("$(found "$folder" \( -iname 'licen*' -o -iname 'copying*' \) ! -iname '*apache*')") ;;
        *BSD-3-Clause* | *BSD-2-Clause*) texts=("$(found "$folder" -iname 'licen*bsd*')"); [ -n "${texts[0]}" ] || texts=("$(found "$folder" -iname 'licen*')") ;;
        *Apache-2.0*) texts=("$(found "$folder" -iname 'licen*apache*')"); [ -n "${texts[0]}" ] || texts=("$(found "$folder" -iname 'licen*')") ;;
        Zlib | ISC | MPL-2.0 | Unicode-3.0) texts=("$(found "$folder" -iname 'licen*')") ;;
        *) echo "$crate: $licence isn't known" >&2; exit 1 ;;
    esac
    if [ ! -s "${texts[0]:-}" ]; then
        # some crates only name their licence, and have it in the repository they come from
        texts=("scripts/licences/$name")
        [ -s "${texts[0]}" ] || { echo "no licence text for $crate ($licence)" >&2; missing=1; continue; }
    fi
    show "$name $number ($licence)" "${texts[@]}"
done <<< "$crates"
[ -z "${missing:-}" ] || exit 1
docker run --rm --init --network none ruffle-pogue-build sh -c "cat /opt/rustup/toolchains/*/share/doc/rust/licenses/MIT.txt" | show "Rust's standard library (MIT OR Apache-2.0)" -
if grep -rIlE 'CC[- ]BY-NC|NonCommercial' upstream/*/ --include='LICEN*' --include='COPYING*' >&2; then echo "code under a licence the GPL doesn't allow" >&2; exit 1; fi
