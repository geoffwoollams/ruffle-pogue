#!/bin/bash
# Runs a command on an invisible desktop, never on the real one and not with a nested KWin, which isn't cut off from it.
# usage: tests/hidden-desktop.sh x11|wayland COMMAND...
#   x11      Xvfb. NVIDIA's Vulkan draws there, Mesa's doesn't: with VK_DRIVER_FILES naming another it is wayland after all
#   wayland  headless gamescope, for any graphics card
# SCREEN is its size (1280x800).
set -u
# Without the computer's controllers, which the player may be using, and in a network of its own with nothing in it, so that no
# game speaks to the real one (NETWORK=same: the caller has made one). gamescope wants a folder of its own there
if [ "${1:-}" = --alone ]; then
  shift; [ "${NETWORK:-}" = same ] || ip link set lo up
  mount -t tmpfs -o mode=1777 none /tmp/.X11-unix && mount -t tmpfs none /dev/input || exit 125
  for each in /dev/hidraw*; do [ ! -e "$each" ] || { mount --bind /dev/null "$each" && mount -o remount,bind,nodev "$each"; } || exit 125; done
else
  net=-n; [ "${NETWORK:-}" = same ] && net=
  unshare --map-current-user --keep-caps -m $net true || { echo "no namespace of its own for the hidden desktop" >&2; exit 125; }
  exec unshare --map-current-user --keep-caps -m $net "$0" --alone "$@"
fi
kind=$1; shift
size=${SCREEN:-1280x800}
if [ "$kind" = x11 ] && [[ ${VK_DRIVER_FILES:-nvidia} != *nvidia* && ${VK_DRIVER_FILES:-} != /nonexistent ]]; then kind=wayland; fi
dir=$(mktemp -d)
mkdir -m 700 "$dir/run"
# A folder of its own for sockets, and no way to the real desktop: clearing WAYLAND_DISPLAY isn't enough, as libwayland then
# takes wayland-0. Nor to its D-Bus, nor the real speakers, whatever sound driver is asked for
export XDG_RUNTIME_DIR=$dir/run WAYLAND_DISPLAY=/nonexistent DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
export PIPEWIRE_REMOTE=none PULSE_SERVER=unix:/nonexistent ALSA_CONFIG_PATH=/nonexistent
unset DISPLAY XAUTHORITY
child=
over() {
  if [ -n "$child" ] && kill -- -"$child" 2> /dev/null; then
    for _ in {1..40}; do kill -0 -- -"$child" 2> /dev/null || break; sleep 0.1; done
    kill -9 -- -"$child" 2> /dev/null
  fi
  rm -rf "$dir"
}
trap over EXIT
trap 'exit 143' TERM INT
run() { # in a process group of its own, so that nothing is left when this is cut short
  setsid "$@" & child=$!
  wait $child; status=$?
}
case $kind in
  x11) run xvfb-run -a -s "-screen 0 ${size}x24" env SDL_VIDEO_DRIVER=x11 "$@" ;;
  wayland)
    # gamescope ends with a status of its own and has messages of its own, so the command's are kept apart
    printf '#!/bin/bash\n"$@" >> /proc/%s/fd/3 2>> /proc/%s/fd/4\necho $? > "%s/status"\n' $$ $$ "$dir" > "$dir/run-it"
    chmod +x "$dir/run-it"
    exec 3>&1 4>&2
    run env -u WAYLAND_DISPLAY gamescope --backend headless -W "${size%x*}" -H "${size#*x}" -w "${size%x*}" -h "${size#*x}" \
      --expose-wayland -- "$dir/run-it" env -u DISPLAY SDL_VIDEO_DRIVER=wayland "$@" > "$dir/gamescope.log" 2>&1
    status=$(cat "$dir/status" 2> /dev/null) || { echo "the hidden desktop did not start:" >&2; tail -5 "$dir/gamescope.log" >&2; status=125; } ;;
  *) echo "x11 or wayland, not $kind" >&2; exit 2 ;;
esac
exit "$status"
