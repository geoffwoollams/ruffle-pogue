#!/bin/bash
# Print the licences of SDL and of the parts of others in it, as it is on Linux. usage: scripts/sdl-licences.sh SDL-SOURCE
set -euo pipefail
cd "$1"
show() {
    local text; text=$(cat)
    [ -n "$text" ] || { echo "nothing to show for $1" >&2; exit 1; }
    printf '\n======== %s\n\n%s\n' "$1" "$text"
}
comment() { awk '/\/\*/ {on = 1} on {print} /\*\// {if (on) exit}' "$1"; } # a file's first comment
around() { awk -v what="$2" '/\/\*/ {text = ""; on = 1} on {text = text $0 "\n"} /\*\// {if (on && text ~ what) {printf "%s", text; exit} on = 0}' "$1"; } # the comment with it

show "SDL3: LICENSE.txt" < LICENSE.txt
show "yuv2rgb, in SDL3: LICENSE" < src/video/yuv2rgb/LICENSE
{ cat src/hidapi/LICENSE.txt; echo; cat src/hidapi/LICENSE-bsd.txt; } | show "HIDAPI, in SDL3, here under the second of these: LICENSE.txt, LICENSE-bsd.txt"
comment src/events/imKStoUCS.c | show "imKStoUCS, in SDL3: imKStoUCS.c"
comment src/libm/e_atan2.c | show "the mathematics of uClibc, in SDL3: src/libm"
around src/filesystem/unix/SDL_sysfilesystem.c "Red Hat" | show "xdg-user-dirs, in SDL3: SDL_sysfilesystem.c"
comment src/video/x11/edid-parse.c | show "the reader of displays' data, in SDL3: edid-parse.c"
comment src/video/x11/xsettings-client.c | show "the reader of X settings, in SDL3: xsettings-client.c"
comment src/video/SDL_rotate.c | show "SDL_gfx, in SDL3: SDL_rotate.c"
around src/stdlib/SDL_qsort.c "1998-" | show "the sorting, in SDL3: SDL_qsort.c"
comment src/joystick/controller_type.c | show "the list of controllers, in SDL3: controller_type.c"
comment src/joystick/hidapi/SDL_hidapi_lg4ff.c | show "steering wheels, in SDL3: SDL_hidapi_lg4ff.c"
around include/SDL3/SDL_opengl.h "Brian Paul" | show "Mesa's OpenGL header, in SDL3: SDL_opengl.h"
sed -n '/^This software is available under 2 licenses/,$p' src/video/stb_image.h | show "stb_image, in SDL3: stb_image.h"
sed -n '/This is free and unencumbered software/,$p' src/video/miniz.h | show "miniz, in SDL3: miniz.h"
# each of these is a protocol, with its notice at the start
for each in wayland-protocols/*.xml; do
    ! grep -qi copyright "$each" || awk '/<copyright>|<!--/ && !done {on = 1} on {print} on && /<\/copyright>|-->/ {on = 0; done = 1}' "$each" |
        show "Wayland, in SDL3: $(basename "$each")"
done
