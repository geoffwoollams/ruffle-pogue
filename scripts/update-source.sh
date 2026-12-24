#!/bin/bash
# Write upstream/ from upstream.txt, without what that says is left out. Building needs none of this: the source is here.
# usage: scripts/update-source.sh [--check] [NAME [COMMIT]]
#   NAME         only this one, or everything
#   NAME COMMIT  at another commit, branch or tag, which goes into upstream.txt. Then: scripts/prepare.sh, which says
#                whether patches/ still fit
#   --check      changes nothing, and says what in upstream/ isn't as it is there
# This is the one script that downloads source. It needs docker for the crates.
set -euo pipefail
cd "$(dirname "$0")/.."
check=
if [ "${1:-}" = --check ]; then check=1; shift; fi
only=${1:-} wanted=${2:-}
[ -z "$check" ] || [ -z "$wanted" ] || { echo "--check goes by upstream.txt's commits" >&2; exit 2; }
[ -z "$only" ] || grep -q "^$only " upstream.txt || { echo "upstream.txt has no $only" >&2; exit 2; }
mkdir -p build
all=$(mktemp -d "$PWD/build/source.XXXXXX")
trap 'rm -rf "${all:?}"' EXIT
mapfile -t names < <(grep -oP '^[^#\s]\S*' upstream.txt)
differs=0

left_out() { # NAME: its patterns
    echo '.git*'
    awk -v name="$1" '/^[^#[:space:]]/ { on = $1 == name; next } on && /^[[:space:]]/ { sub(/^[[:space:]]+/, ""); print }' upstream.txt
}
record() { # NAME COMMIT
    [ -n "$check" ] || sed -i -E "s|^($1 [^ ]+) .*|\1 $2|" upstream.txt
}
cut() { # FILE FROM TO: from the one line that starts with FROM up to the next that starts with TO, or to the end
    local file=$work/new/vm-rust/src/$1
    from=$2 to=$3 awk 'BEGIN { from = ENVIRON["from"]; to = ENVIRON["to"] }
        !in_it && index($0, from) == 1 { in_it = 1; begun++; next }
        in_it && to != "" && index($0, to) == 1 { in_it = 0 }
        !in_it { print }
        END { exit begun != 1 || (to != "" && in_it) }' "$file" > "$work/cut" || { echo "$1 is another now: $2" >&2; exit 1; }
    cat "$work/cut" > "$file"
}
put() { # NAME: $work/new becomes upstream/NAME, or is compared with it
    local inside=() n changes
    for n in "${names[@]}"; do [[ $n == "$1"/* ]] && inside+=("--exclude=/${n#"$1"/}"); done
    if [ -z "$check" ]; then
        mkdir -p "upstream/$1"
        rsync -rlEc --delete "${inside[@]}" "$work/new/" "upstream/$1/"
        echo "  $(find "$work/new" ! -type d | wc -l) files, $(wc -l < "$work/out") left out"
    elif changes=$(rsync -rlEcni --delete "${inside[@]}" "$work/new/" "upstream/$1/" | grep -v '^\.d') && [ -n "$changes" ]; then
        echo "  DIFFERS:"; sed 's/^/    /' <<< "$changes"; differs=1
    else
        echo "  the same: $(find "$work/new" ! -type d | wc -l) files, $(wc -l < "$work/out") left out"
    fi
}

while read -r name url commit; do
    [ -z "$only" ] || [ "$only" = "$name" ] || continue
    [ -z "$wanted" ] || commit=$wanted
    echo "== $name $commit"
    work=$(mktemp -d "$all/XXXXXX"); mkdir "$work/new"; : > "$work/out"
    case $name in
        crates)
            image=$(docker build -q docker)
            scripts/prepare.sh > /dev/null
            docker run --rm --init -u "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/tmp/cargo -v "$PWD:$PWD:ro" -v "$work:/work" -w "$PWD/${commit%/*}" "$image" sh -ec "
                cargo vendor -q --locked --versioned-dirs /work/new > /dev/null
                cargo tree --locked -e all --target x86_64-unknown-linux-gnu --target aarch64-unknown-linux-gnu --prefix none -f '{p}' > /work/used" < /dev/null
            python3 -I scripts/thin-crates.py "$work/new" "$work/used" > "$work/out"
            [ -n "$check" ] || python3 -I scripts/thin-crates.py --sources "$commit" > docker/crates.toml ;;
        *)
            git init -q --bare "$work/git"
            # the files as they are in the commit, whatever attributes they or this computer have
            echo '* -text !eol -ident -filter -working-tree-encoding' > "$work/git/info/attributes"
            g() { git --git-dir="$work/git" --work-tree="$work/new" -c core.autocrlf=false -c core.symlinks=true -c core.fileMode=true "$@"; }
            g fetch -q --depth 1 "$url" "$commit"
            commit=$(g rev-parse 'FETCH_HEAD^{commit}')
            g read-tree "$commit"
            left_out "$name" > "$work/exclude"
            g ls-files -z -c -i -X "$work/exclude" > "$work/out0"
            tr '\0' '\n' < "$work/out0" > "$work/out"
            g update-index -z --force-remove --stdin < "$work/out0"
            g checkout-index -a
            # (where a submodule goes, which is listed by itself if it is needed)
            find "${work:?}/new" -mindepth 1 -type d -empty -delete
            if [ "$name" = dirplayer ]; then
                cut player/cast_member.rs '// ---- Havok Physics Member' '/// A 3D Groove'
                each=player/handlers/datum_handlers/cast_member_ref.rs
                cut $each '    /// Async handler for Havok step' '    pub fn call_async'
                cut $each '            // Run the full physics step' '        })'
                cut player/cast_member.rs '    fn render_pfr_to_bitmap(' '    fn log_ole_start('
                cut director/chunks/xmedia.rs '    /// Parse PFR font using' ''
                each=director/chunks/w3d/primitives.rs
                cut $each '// ─── 3D Text extrusion from PFR' '/// Extrude a rasterised text alpha mask into a SMOOTH'
                cut $each '/// Extrude text string into a 3D mesh using PFR' ''
                each=player/font/mod.rs
                cut $each '        // Walk the loop again only when' '    pub fn new() -> FontManager'
                cut $each '    /// Rasterize a specific font member' 'pub async fn player_load_system_font'
                cut $each '/// Paige auto leading as the OUTLINE renderer' '/// Extra rows a PFR text'
                each=player/handlers/datum_handlers/cast_member/font.rs
                cut $each '/// Per-character style for the PFR outline' 'pub struct FontMemberHandlers'
                cut $each '    /// Sub-pixel outline composition' '    /// Word wrap helper for native text'
                each=player/handlers/datum_handlers/cast_member/text.rs
                cut $each '                // For SMOOTH PFR OUTLINE fonts' '                // Compute the authored box width'
                cut $each '                    // Sub-pixel outline composition' '                    if !rendered_via_outline {'
            fi
            record "$name" "$commit" ;;
    esac
    put "$name"
done < <(grep '^[^#[:space:]]' upstream.txt)
exit "$differs"
