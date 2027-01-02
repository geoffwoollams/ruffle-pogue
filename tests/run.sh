#!/bin/bash
# Tests dist/ruffle-pogue with small movies of its own (tests/movies.py): no games, no window, no sound. About a minute.
# usage: tests/run.sh    SLOWER=N gives everything N times as long. What it made stays in build/tests/ to look at.
# ONLY="looks plays" does only those parts. ESCAPE_POGUE names a build with the feature `escape`, which tries to get out from within.
cd "$(dirname "$0")/.." || exit 1
work=$PWD/build/tests program=${RUFFLE_POGUE:-$PWD/dist/ruffle-pogue} escape=${ESCAPE_POGUE:-$PWD/build/ruffle-pogue-escape} slower=${SLOWER:-1}
[ -x "$program" ] || { echo "there is no $program"; exit 1; }
rm -rf "$work"; mkdir -p "$work/movies" "$work/outside"
# no way to the real desktop, its D-Bus or its speakers, whatever a driver tries
export XDG_RUNTIME_DIR=$work/run; mkdir -m 700 "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=/nonexistent DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent PIPEWIRE_REMOTE=none PULSE_SERVER=unix:/nonexistent ALSA_CONFIG_PATH=/nonexistent
unset DISPLAY XAUTHORITY
# nor to a real controller: only the scripts' own
export SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT=0xffff/0xffff
python3 tests/movies.py "$work/movies"
movies=$work/movies
echo secret > "$work/outside/secret"; ln -s ../outside/secret "$movies/link"; cp "$movies/child.swf" "$work/outside.swf"
before=$(cd "$movies" && find . | sort | xargs -d '\n' stat -c '%n %s %Y' | sha256sum)
# (kept in a file, so that those of a check in the background count too)
ok() { echo ok >> "$count"; }
bad() { echo bad >> "$count"; echo "FAILED: $1"; }
# a value in JSON: json FILE EXPRESSION
json() { python3 -I -c 'import json, sys
d = json.load(open(sys.argv[1]))
print(eval(sys.argv[2]))' "$1" "$2" 2>&1 | tail -1; }
info() { # PATH EXPRESSION EXPECTED
    local out=$work/info-$BASHPID.json
    timeout $((60 * slower)) "$program" info "$movies/$1" > "$out" 2> /dev/null
    local got; got=$(json "$out" "$2")
    [ "$got" = "$3" ] && ok || bad "info $1: $2 is $got, not $3"
}
# play NAME PATH EXPECTED-STATUS [OPTION...] < SCRIPT, whose @ is the test's own folder
play() {
    local name=$1 path=$2 status=$3 start=$SECONDS; shift 3
    local dir=$work/$name; mkdir -p "$dir"; sed "s#@#$dir/#g" > "$dir/script"
    env SDL_VIDEO_DRIVER=offscreen SDL_AUDIO_DRIVER=dummy HOME="$dir" RUFFLE_POGUE_DATA="${DATA:-$dir/data}" \
        RUFFLE_POGUE_SCRIPT="$dir/script" LATE_FILE="$dir/late" ${DESKTOP:-} timeout -k 5 $((60 * slower)) env ${PRELOAD:+LD_PRELOAD="$PRELOAD"} "$program" launch "$path" --windowed "$@" > "$dir/out" 2> "$dir/err"
    local got=$?
    [ $got = "$status" ] && ok || bad "$name: exit status $got, not $status: $(head -3 "$dir/err")"
    echo "$name: $((SECONDS - start)) s" >> "$work/times"
}
code() { local got; got=$(json "$work/$1/out" 'd["error"]["code"]'); [ "$got" = "$2" ] && ok || bad "$1: code $got, not $2"; }
# the colour in the middle of a PNG, as red green blue; and whether it is another, more or less. With LEFT TOP RIGHT BOTTOM: how many
# points in there have it
colour() { python3 -I - "$@" <<'P'
import struct, sys, zlib
try:
    data = open(sys.argv[1], "rb").read()
except OSError:
    print("no picture"); sys.exit()
width, height, depth, kind = struct.unpack(">IIBB", data[16:26])
at, packed = 8, b""
while at < len(data):
    size, name = struct.unpack(">I4s", data[at:at + 8])
    if name == b"IDAT": packed += data[at + 8:at + 8 + size]
    at += size + 12
each = {2: 3, 6: 4}[kind]
rows, before = zlib.decompress(packed), bytes(width * each)
wanted, place = bytes.fromhex(sys.argv[2]), [int(n) for n in sys.argv[3:]]
near_it = lambda got: all(abs(a - b) < 6 for a, b in zip(got, wanted))
count = 0
for y in range(place[3] if place else height // 2 + 1):
    how, row = rows[y * (width * each + 1)], bytearray(rows[y * (width * each + 1) + 1:(y + 1) * (width * each + 1)])
    for i in range(len(row)):
        a, b, c = row[i - each] if i >= each else 0, before[i], before[i - each] if i >= each else 0
        p = a + b - c
        near = min((abs(p - a), 0, a), (abs(p - b), 1, b), (abs(p - c), 2, c))[2]
        row[i] = row[i] + [0, a, b, (a + b) // 2, near][how] & 255
    before = row
    if place and y >= place[1]:
        count += sum(near_it(row[x * each:x * each + 3]) for x in range(place[0], place[2]))
got = before[width // 2 * each:width // 2 * each + 3]
print(count if place else "same" if near_it(got) else got.hex())
P
}
shows() { local got; got=$(colour "$work/$1/$2.png" "$3"); [ "$got" = same ] && ok || bad "$1: picture $2 is $got, not $3"; }
writes() { local got; got=$(colour "$work/$1/$2.png" 000000 "${@:5}"); [ "$got" -ge "$3" ] && [ "$got" -le "$4" ] && ok || bad "$1: a text in picture $2 has $got black points, not $3 to $4"; }
logged() { grep -q -- "$2" "${DATA:-$work/$1/data}/log.txt" && ok || bad "$1: no \"$2\" in log.txt"; }
unlogged() { grep -q -- "$2" "${DATA:-$work/$1/data}/log.txt" && bad "$1: \"$2\" in log.txt" || ok; }
part() { local n=$1; shift; [[ " ${ONLY:-$1} " == *" $1 "* ]] || return; { count=$work/$n.count; "$@"; echo end >> "$count"; } > "$work/$n.log" 2>&1 & }
game=$movies/game.swf

looks() {
    info game.swf 'd[0]["name"], d[0]["kind"], d[0]["width"], d[0]["height"], d[0]["projector"], len(d)' "('Game', 'flash', 320, 240, False, 1)"
    info game.swf 'd[0]["system"]' flash; info game.dcr 'd[0]["system"]' shockwave
    mkdir -p "$work/nothing"; [ "$("$program" info "$work/nothing" 2> /dev/null)" = "[]" ] && ok || bad "a folder without games"
    [ "$(RUFFLE_POGUE_DATA=$work/never "$program" saves "$movies/game.swf" 2> /dev/null | grep -c '"saves/SWF-')" = 1 ] && ok || bad "saves before the first start"
    info projector.exe 'd[0]["projector"], d[0]["id"].startswith("SWF-")' "(True, True)"
    info . 'len(d) > 10 and "text.swf" not in str(d)' True
    for each in text.swf:not-a-movie empty.swf:not-a-movie no-game.exe:not-a-movie bad-projector.exe:damaged nothing.swf:missing; do
        info "${each%:*}" 'd["error"]["code"]' "${each#*:}"
    done
    info bomb.swf 'd["error"]["code"]' damaged
    "$program" saves "$game" > "$work/saves.json"; [[ $(json "$work/saves.json" 'd["saves"][0], d["shared"]') = "('saves/SWF-"*"', False)" ]] && ok || bad "saves"
    "$program" update now 2> /dev/null; [ $? = 2 ] && ok || bad "update takes nothing else"
    mkdir -p "$work/pogue/a/runtime"; cp "$program" "$work/pogue/a/runtime/ruffle-pogue"
    got=$("$work/pogue/a/runtime/ruffle-pogue" update 2>&1); [ "$? $got" = "1 ruffle-pogue: this one belongs to Pogue, which updates it" ] && ok || bad "update of Pogue's own copy: $got"
    "$program" settings > "$work/settings.json"; [ "$(json "$work/settings.json" 'len(d) > 20')" = True ] && ok || bad "settings"
    "$program" controllers > "$work/controllers.json"; [ "$(json "$work/controllers.json" 'd')" = "[]" ] && ok || bad "controllers"
    "$program" > /dev/null 2>&1; [ $? = 2 ] && ok || bad "no arguments"
}
plays() {
    play starts "$game" 0 --title "A Game" <<'S'
60 shot @1.png
70 key Space 40
90 shot @2.png
130 press up 40
150 shot @3.png
190 click 100 100
191 shot @4.png
200 menu
230 window @menu.png
235 report
260 press b 2
290 key Space 40
310 shot @5.png
340 screenshot
350 quit
S
    shows starts 1 400000; shows starts 2 00ff00; shows starts 3 0000ff; shows starts 5 00ff00
    logged starts paused; logged starts "namespaces of its own"; unlogged starts "no namespaces"
    [ "$(find "$work/starts" -name 'A Game *.png' | wc -l)" = 1 ] && ok || bad "the screenshot"
    # it was saved, and is there the next time, and one that is told to end saves too
    cp -r "$work/starts/data" "$work/again-data"
    DATA=$work/again-data play again "$game" 0 <<< "60 shot @1.png
61 term"; shows again 1 800000; DATA=$work/again-data logged again "told to end"
    cp "$game" "$work/Renamed Game.swf"
    DATA=$work/again-data play renamed "$work/Renamed Game.swf" 0 <<< "60 shot @1.png
61 quit"; shows renamed 1 c00000
}
stopped() { # NAME PATH SECONDS
    local log=$work/$1/data/log.txt
    (
        for ((i = 0; i < 300 * slower; i++)); do grep -qs "^ready" "$log" && break; sleep 0.1; done
        sleep 1
        for each in $(pgrep -f -- "launch $2 "); do
            grep -qzx "RUFFLE_POGUE_DATA=$work/$1/data" /proc/"$each"/environ && [ "$(cat /proc/"$each"/comm)" != timeout ] || continue
            both="$each $(cat /proc/"$each"/task/*/children)"
            kill -STOP $both && echo "$both" > "$work/$1/stopped"; sleep "$3"; kill -CONT $both
        done
    ) &
    play "$1" "$2" 0; wait $!
    [ "$(wc -w < "$work/$1/stopped")" = 2 ] && ok || bad "$1: not both were stopped"
}
sizes() {
    play sizes "$movies/packed.swf" 0 --set quality=low --set scale=stretch --set show_fps=on <<'S'
30 size 900 400
80 shot @1.png
90 size 300 700
140 shot @2.png
150 full on
200 shot @3.png
210 window @w.png
220 quit
S
    shows sizes 1 400000; shows sizes 2 400000; shows sizes 3 400000
    play projector "$movies/projector.exe" 0 <<< "60 shot @1.png
61 quit"; shows projector 1 400000
    play loads "$movies/loads.swf" 0 <<< "90 shot @1.png
91 quit"; shows loads 1 0000ff
    play quits "$movies/quits.swf" 0 <<< "3000 term"; unlogged quits "told to end"
    play pads "$game" 0 --set button_a=up --set right_stick=pointer <<'S'
30 press a 30
50 shot @1.png
70 axis rx 0.5
80 held
100 axis rx 0
110 press rt 30
130 shot @2.png
150 unplug
160 plug
200 press a 30
220 shot @3.png
240 quit
S
    shows pads 1 0000ff; shows pads 2 ffffff; shows pads 3 0000ff
    play others "$game" 0 --only-players --player keyboard=1 <<< "30 press a 30
50 shot @1.png
70 quit"; shows others 1 400000; logged others "not for this copy"
}
harms() { # each ends when it is told to, and the menu's process lives through all of it
    play reaches "$movies/reaches.swf" 0 <<< "90 shot @1.png
91 quit"; shows reaches 1 00ff00
    for each in "would open http://example.com/: not done" "http://example.com/x.swf: not there" "loads ../outside.swf: not there" \
        "loads file:///etc/passwd: not there" "loads link: not there" "loads http://example.com/post: not there" "connect to a server: not done"; do logged reaches "$each"; done
    play asks "$movies/asks.swf" 0 <<< "90 shot @1.png
91 quit"; shows asks 1 00ff00; unlogged asks "by force"
    play hangs "$movies/hangs.swf" 0 <<'S'
0 report
60 menu
90 window @menu.png
100 quit
S
    logged hangs "ended by force"
}
fills() {
    for each in fills arrays; do play "$each" "$movies/$each.swf" 1 --set memory=1 <<< "3000 quit"; code "$each" out-of-memory; done
    play recurses "$movies/recurses.swf" 0 <<< "120 shot @1.png
121 quit"
}
floods() {
    play traces "$movies/traces.swf" 0 <<< "200 quit"
    [ "$(stat -c %s "$work/traces/data/log.txt")" -lt 1000000 ] && ok || bad "a log of $(stat -c %s "$work/traces/data/log.txt") bytes"
    grep -q $'\x1b' "$work/traces/data/log.txt" && bad "control characters in the log" || ok
    play saves "$movies/saves.swf" 0 <<< "600 quit"
    local size; size=$(du -sb "$work/saves/data/saves" | cut -f 1); [ "$size" -lt 80000000 ] && ok || bad "saves of $size bytes"
    play bomb "$movies/bomb.swf" 1 <<< "60 quit"; code bomb damaged
    play wide "$movies/wide.swf" 0 <<< "60 shot @1.png
61 quit"; shows wide 1 00ff00
    play cut "$movies/cut.swf" 0 <<< "60 quit"
}
wrongs() {
    play text "$movies/text.swf" 1 <<< "1 quit"; code text not-a-movie
    play missing "$movies/nothing.swf" 1 <<< "1 quit"; code missing missing
    play several "$movies" 1 <<< "1 quit"; code several several-games
    play setting "$game" 1 --set quality=99 <<< "1 quit"; code setting bad-setting
    play player "$game" 1 --player keyboard=9 <<< "1 quit"; code player bad-player
    play option "$game" 2 --nonsense x <<< "1 quit"
    DATA=/proc/nothing play folder "$game" 1 <<< "1 quit"; code folder data-folder
    mkdir -p "$work/window"
    env SDL_VIDEO_DRIVER=nonsense RUFFLE_POGUE_DATA="$work/window/data" timeout $((20 * slower)) "$program" launch "$game" > "$work/window/out" 2> /dev/null; code window no-window
    # the same game twice, with the same saves
    DATA=$work/twice play twice-1 "$game" 0 <<< "150 quit" &
    local first=$! half
    for ((i = 0; i < 300 * slower; i++)); do grep -qs "^ready" "$work/twice/log.txt" && break; sleep 0.1; done
    # what the first is in the middle of writing stays
    half=$(echo "$work"/twice/saves/SWF-*)/half.sol.new; echo half > "$half"
    DATA=$work/twice play twice-2 "$game" 1 <<< "1 quit"; code twice-2 already-running
    [ -e "$half" ] && ok || bad "a second copy removes what the first is writing"
    wait $first
    # both of its processes are stopped, one in the middle of a script and for longer than one may take, and go on
    stopped works "$movies/works.swf" 23 <<< "60 shot @1.png
61 quit"; shows works 1 00ff00
    stopped goes-on "$game" 5 <<< "30 key Space 2
31 menu
32 press b 2
500 key Space 40
520 shot @1.png
530 quit"; shows goes-on 1 00ff00
    # a player that is frozen, and one that is gone
    play frozen "$game" 0 <<< "60 stop
90 menu
120 quit"
    # the window's process is killed: the player goes with it
    mkdir -p "$work/killed"
    env SDL_VIDEO_DRIVER=offscreen SDL_AUDIO_DRIVER=dummy HOME="$work/killed" RUFFLE_POGUE_DATA="$work/killed/data" "$program" launch "$game" --windowed > /dev/null 2>&1 &
    local pid=$! child
    for ((i = 0; i < 300 * slower; i++)); do grep -qs "^ready" "$work/killed/data/log.txt" && break; sleep 0.1; done
    child=$(cat /proc/$pid/task/$pid/children); kill -9 $pid
    # (one that is dead can be listed for a while, as a Z without threads)
    lives() { [[ $(ps -o stat= -p $child) =~ ^([^Z]|Z.*l) ]]; }
    for ((i = 0; i < 10 * slower; i++)); do sleep 0.1; lives || break; done
    [ -n "$child" ] && ! lives && ok || bad "the player ($child) outlives the window"
}
escapes() {
    [ -x "$escape" ] || { echo "(no build that tries to get out)"; return; }
    mkdir -p "$work/escape/data"
    local id; id=$("$program" saves "$game" | sed -n 's#.*saves/\(SWF[^"]*\).*#\1#p')
    program=$escape LP_FOLDER=$movies LP_SAVES=$work/escape/data/saves/$id RUFFLE_POGUE_TEST=escape play escape "$game" 1 <<< "3000 quit"
    logged escape "tried"; logged escape "noise sent"
    grep "GOT OUT" "$work/escape/data/log.txt" && bad "something got out" || ok
    # one that never stops talking can't keep the window from what it is told, nor one that holds who wakes its sound
    program=$escape RUFFLE_POGUE_TEST=flood play flood "$game" 0 <<< "10 quit"; logged flood "^ended"
    program=$escape RUFFLE_POGUE_TEST=bell play bell "$game" 0 <<< "30 menu
90 quit"; logged bell "^ended"
    [ "$(find "$work/escape/data/saves" -type f ! -name '*.sol' ! -name .lock | wc -l)" = 0 ] && [ ! -e "$work/escape/escape" ] && ok || bad "files where there should be none"
}
# how often a thread of the program's has gone to sleep, by its name
slept() { # PROCESS THREAD
    local each
    for each in /proc/"$1"/task/*; do [ "$(cat "$each/comm")" = "$2" ] && awk '/^voluntary/ { print $2 }' "$each/status"; done
}
stills() {
    # a picture that is the same as the last isn't shown again, and the number of them is what was drawn
    for each in game.swf game.dcr; do
        play "still-$each" "$movies/$each" 0 <<< "120 report
300 report
301 quit"
        python3 -I - "$work/still-$each/data/log.txt" <<'P' && ok || bad "still-$each: a still picture is shown again"
import re, sys
said = re.findall(r"report: (\d+) pictures a second, (\d+) shown", open(sys.argv[1]).read())
(_, before), (rate, after) = said
sys.exit(not (int(rate) >= 3 and 1 <= int(before) and int(after) - int(before) <= 1))
P
    done
}
# starts one that goes on beside the test, whose script it reads, and waits until it is there: sets pid and child
begin() { # NAME PATH SOUND-DRIVER
    mkdir -p "$work/$1"; cat > "$work/$1/script"
    env SDL_VIDEO_DRIVER=offscreen SDL_AUDIO_DRIVER="$3" HOME="$work/$1" RUFFLE_POGUE_DATA="$work/$1/data" RUFFLE_POGUE_SCRIPT="$work/$1/script" \
        "$program" launch "$2" --windowed > /dev/null 2>&1 &
    pid=$!
    for ((i = 0; i < 300 * slower; i++)); do grep -qs "^ready" "$work/$1/data/log.txt" && break; sleep 0.1; done
    child=$(cat /proc/$pid/task/$pid/children); child=${child%% *}
}
rests() {
    # while the menu holds the game nothing asks again and again whether there is something to do; and after it the sound goes on
    local pid child before after start
    begin paused "$game" dummy <<< "60 menu
90 report
120 report
$((60 * (3 * slower + 6))) press b 2"
    for ((i = 0; i < 100 * slower; i++)); do grep -q "report:.*, paused" "$work/paused/data/log.txt" && break; sleep 0.1; done
    sleep 1
    before="$(slept "$child" sound) $(slept $pid signals)"; sleep 2; after="$(slept "$child" sound) $(slept $pid signals)"
    [ "$(wc -w <<< "$before")" = 2 ] && [ "$before" = "$after" ] && ok || bad "paused: threads that wake: $before, then $after"
    for ((i = 0; i < 100 * slower; i++)); do [ "$(slept "$child" sound)" -gt $((${before% *} + 20)) ] && break; sleep 0.1; done
    [ "$(slept "$child" sound)" -gt $((${before% *} + 20)) ] && ok || bad "paused: no sound after it"
    start=$SECONDS; kill -TERM $pid; wait $pid
    [ $? = 0 ] && [ $((SECONDS - start)) -lt $((3 * slower)) ] && ok || bad "paused: told to end"
    DATA=$work/paused/data logged paused "told to end"; DATA=$work/paused/data unlogged paused "by force"
}
calm() {
    # a Shockwave game waits for its time, and doesn't look for it again and again
    local pid child before after busy
    begin calm "$movies/game.dcr" dummy < /dev/null; sleep 2
    wakes() { echo $(($(awk '/^voluntary/ { print $2 }' "/proc/$child/status") + $(slept "$child" async-io))); }
    # (its first thread's, in hundredths of a second)
    worked() { awk '{ print $14 + $15 }' "/proc/$child/task/$child/stat"; }
    before=$(wakes) busy=$(worked); sleep 3; after=$(wakes) busy=$(($(worked) - busy))
    [ $busy -lt 60 ] && ok || bad "calm: works $busy hundredths of a second in 3 s"
    [ $((after - before)) -gt 30 ] && [ $((after - before)) -lt 1500 ] && ok || bad "calm: wakes $((after - before)) times in 3 s"
    kill -TERM $pid; wait $pid; [ $? = 0 ] && ok || bad "calm: told to end"
}
silent() {
    # without anything to play it on, the sound goes on all the same, as a game can wait for its end
    local pid child before
    begin silent "$game" nonsense < /dev/null
    logged silent "warning no sound"
    before=$(slept "$child" sound)
    for ((i = 0; i < 50 * slower; i++)); do [ "$(slept "$child" sound)" -gt $((before + 50)) ] && break; sleep 0.1; done
    [ "$(slept "$child" sound)" -gt $((before + 50)) ] && ok || bad "silent: the sound stands still"
    kill -TERM $pid; wait $pid; [ $? = 0 ] && ok || bad "silent: told to end"
}
shockwave() {
    info game.dcr 'd[0]["kind"], d[0]["width"], d[0]["height"], d[0]["version"], d[0]["projector"], d[0]["id"][:4]' "('shockwave', 320, 240, 8, False, 'DCR-')"
    info projector-dcr.exe 'd[0]["kind"], d[0]["projector"]' "('shockwave', True)"
    info cut.dcr 'd["error"]["code"]' damaged
    play first "$movies/game.dcr" 0 <<'S'
60 shot @1.png
70 key a 10
100 shot @2.png
130 click 100 100
150 shot @3.png
180 size 900 400
220 shot @4.png
230 quit
S
    shows first 1 400000; shows first 2 00ff00; shows first 3 ffffff; shows first 4 ffffff
    [ "$(cat "$work"/first/data/saves/DCR-*/key.sol)" = a ] && ok || bad "a preference is saved"
    cp -r "$work/first/data" "$work/second-data"
    DATA=$work/second-data play second "$movies/game.dcr" 0 <<< "60 shot @1.png
61 term"; shows second 1 0000ff
    # a save that can't be written at first is written in the end
    local kept; kept=$work/unwritten/data/$("$program" saves "$movies/game.dcr" | sed -n 's#.*\(saves/DCR[^"]*\).*#\1#p')
    mkdir -p "$kept/key.sol.new/in-the-way"
    (
        for ((i = 0; i < 300 * slower; i++)); do grep -qs "a save can't be written" "$work/unwritten/data/log.txt" && break; sleep 0.1; done
        rm -r "$kept/key.sol.new"
    ) &
    play unwritten "$movies/game.dcr" 0 <<< "70 key a 10
600 quit"; wait $!
    [ "$(cat "$kept/key.sol")" = a ] && ok || bad "a save that couldn't be written at first is gone"
    play draws "$movies/draws.dcr" 0 <<'S'
60 shot @1.png
70 click 100 20
90 key c 5
130 quit
S
    shows draws 1 000000
    local typed; typed=$(cat "$work"/draws/data/saves/DCR-*/typed.sol)
    [ "${#typed}" = 3 ] && [[ $typed == *c* ]] && ok || bad "typed in a text: $typed"
    # both texts are as large as they are said to be, also the one whose font is the movie's own
    play font "$movies/font.dcr" 0 <<< "60 shot @1.png
61 quit"
    writes font 1 700 2500 10 10 310 60; writes font 1 700 2500 10 60 310 110; writes font 1 700 2500 10 130 310 180; writes font 1 0 0 10 190 310 230
    play dcr-reaches "$movies/reaches.dcr" 0 <<< "120 quit"
    kept=$(cd "$work"/dcr-reaches/data/saves/DCR-*/ && grep . ./*.sol | tr '\n' ' ')
    [ "$kept" = "./link.sol:got  ./own.sol:got a note ./root.sol:got  ./up.sol:got  ./web.sol:got  " ] && ok || bad "what a Shockwave game reaches: $kept"
    play dcr-hangs "$movies/hangs.dcr" 0 <<< "60 quit"; logged dcr-hangs "ended by force"
    play dcr-fills "$movies/fills.dcr" 1 --set memory=1 <<< "3000 quit"; code dcr-fills out-of-memory
    play dcr-recurses "$movies/recurses.dcr" 0 <<< "30 key Space 10
60 shot @1.png
61 quit"; shows dcr-recurses 1 00ff00
    play dcr-quits "$movies/quits.dcr" 0 <<< "3000 term"; unlogged dcr-quits "told to end"
    play dcr-cut "$movies/cut.dcr" 1 <<< "60 quit"; code dcr-cut damaged
}
late() { # the window's first event is read by another thread before libdecor, which draws the frame on some desktops, looks for it
    command -v gamescope > /dev/null || { echo "(no gamescope for a Wayland desktop)"; return; }
    cc -shared -fPIC tests/late.c -o "$work/late.so" -ldl || { bad "tests/late.c doesn't compile"; return; }
    DESKTOP="tests/hidden-desktop.sh wayland" PRELOAD=$work/late.so play late "$game" 0 <<< "60 shot @1.png
61 quit"; shows late 1 400000
    [ -s "$work/late/late" ] && ok || bad "nothing was late"
}
slow() { # told to end while a slow disk still has a save to write
    cc -shared -fPIC tests/slow.c -o "$work/slow.so" || { bad "tests/slow.c doesn't compile"; return; }
    PRELOAD=$work/slow.so play slow "$movies/game.dcr" 0 <<< "70 key a 10
120 term"
    [ "$(cat "$work"/slow/data/saves/DCR-*/key.sol)" = a ] && ok || bad "a save is lost on a slow disk"
}
on_x11() { # TEST FOLDER: one in Python, on a hidden display, whose last line is how many were right and how many wrong
    command -v xvfb-run > /dev/null || { echo "(no xvfb-run for a window on X11)"; return; }
    mkdir -m 700 "$work/$2"
    local said; said=$(env WAYLAND_DISPLAY=/nonexistent SDL_VIDEO_DRIVER=x11 XDG_RUNTIME_DIR="$work/$2" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent \
        xvfb-run -a -s "-screen 0 1600x1000x24" python3 -I "tests/$1" "$program" "$game" "$work/$2" "$slower")
    grep -v '^[0-9]* [0-9]*$' <<< "$said"
    local right wrong; read -r right wrong <<< "$(tail -1 <<< "$said")"
    for ((i = 0; i < ${right:-0}; i++)); do ok; done
    for ((i = 0; i < ${wrong:-1}; i++)); do echo bad >> "$count"; done
}
stuck() { # its window can be closed, and it can be told to end, while the graphics driver doesn't answer; and what it has saved is there
    local each start
    for each in close button term; do
        [ $each = term ] && set -- "later 60 close" || set -- "later 2 $each"
        mkdir -p "$work/stuck-$each"; start=$SECONDS
        [ $each != term ] || (
            for ((i = 0; i < 300 * slower; i++)); do grep -qs "^hang" "$work/stuck-term/data/log.txt" && break; sleep 0.1; done
            sleep 1; pkill -TERM -f "^$program launch .*--title stuck-term$"
        ) &
        play stuck-$each "$movies/game.dcr" 0 --title stuck-$each <<< "70 key a 10
100 $1
102 hang"
        logged stuck-$each "^hang"; logged stuck-$each "by force"
        [ $((SECONDS - start)) -lt $((12 * slower)) ] && ok || bad "stuck-$each: ends after $((SECONDS - start)) s"
        [ "$(cat "$work"/stuck-$each/data/saves/DCR-*/key.sol)" = a ] && ok || bad "stuck-$each: a save is lost"
    done
}
players() { # several copies side by side: each made-up controller (pads.c) is for one of them
    cc -shared -fPIC -O1 tests/pads.c -o "$work/pads.so" || { bad "tests/pads.c doesn't compile"; return; }
    mkdir "$work/players"
    SCREEN=1920x1080 timeout -k 5 $((300 * slower)) tests/hidden-desktop.sh x11 \
        python3 -I tests/players.py "$program" "$game" "$work/players" "$work/pads.so" > "$work/players.log" 2>&1
    grep -v '^[0-9]* [0-9]*$' "$work/players.log"
    local right wrong; read -r right wrong <<< "$(grep '^[0-9]* [0-9]*$' "$work/players.log" || echo "0 1")"
    for ((i = 0; i < right; i++)); do ok; done
    for ((i = 0; i < wrong; i++)); do echo bad >> "$count"; done
}
within() { on_x11 part.py part; }
unseen() { on_x11 unseen.py unseen; }
part 1 looks; part 2 plays; part 3 sizes; part 4 harms; part 5 fills; part 6 floods; part 7 wrongs; part 8 escapes; part 9 shockwave
part 0 within; part 10 late; part 11 stills; part 12 rests; part 13 calm; part 14 silent; part 15 unseen; part 16 slow; part 17 stuck; part 18 players
wait
count=$work/all.count
for log in "$work"/{?,1?}.log; do
    [ -e "$log" ] || continue
    cat "$log"
    [ "$(tail -1 "${log%.log}.count")" = end ] || bad "$(basename "$log") has no end"
done
[ "$before" = "$(cd "$movies" && find . | sort | xargs -d '\n' stat -c '%n %s %Y' | sha256sum)" ] && ok || bad "the games' folder was changed"
count=$work/icon.count
# The picture of the window and what the desktop knows it by
mkdir -p "$work/icon"
env -u VK_DRIVER_FILES HOME="$work/icon" XDG_CONFIG_HOME="$work/icon" XDG_CACHE_HOME="$work/icon/cache" SDL_AUDIO_DRIVER=dummy RUFFLE_POGUE_DATA="$work/icon/data" \
    timeout -k 5 $((400 * ${slower:-1})) tests/hidden-desktop.sh x11 python3 -I tests/icon.py "$program" launch "$game" --windowed
case $? in 0) ok ;; 77) echo "(not tried: the window's picture or what the desktop knows it by, which needs an X server with xprop and xwininfo)" ;; *) bad "the window's picture or what the desktop knows it by" ;; esac
passed=$(cat "$work"/*.count | grep -cx ok) failed=$(cat "$work"/*.count | grep -cx bad)
echo "$passed passed, $failed failed"
[ $failed = 0 ]
