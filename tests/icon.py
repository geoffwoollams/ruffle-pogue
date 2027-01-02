#!/usr/bin/python3
"""The window's picture and what the desktop knows it by (POGUE_OVERLAY_ICON, POGUE_OVERLAY_APP_ID).
usage: tests/icon.py PROGRAM [ARG...], what starts a game in a window; to be run by hidden-desktop.sh x11.
Ends with 77 without an X server or xprop and xwininfo."""
import os
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import time
import zlib

if os.environ.get('SDL_VIDEO_DRIVER') != 'x11' or not shutil.which('xprop') or not shutil.which('xwininfo'):
    sys.exit(77)
command, failed = sys.argv[1:], []
work = tempfile.mkdtemp()
slower = int(os.environ.get('SLOWER', '1'))


def chunk(kind, data):
    return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))


# As Pogue's pictures are: 64x64, without transparency
picture = f'{work}/picture.png'
with open(picture, 'wb') as file:
    file.write(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 64, 64, 8, 2, 0, 0, 0)) +
               chunk(b'IDAT', zlib.compress((b'\0' + b'\x12\x34\x56' * 64) * 64)) + chunk(b'IEND', b''))


def check(name, good, *more):
    if not good:
        failed.append(name)
        print('FAILED: the window:', name, *more, file=sys.stderr)


def said(*of):
    return subprocess.run(of, capture_output=True, text=True, errors='replace').stdout


for given, known in ((None, 'pogue-game'), ('pogue-win.Some_game-2', 'pogue-win.Some_game-2'), ('two words', 'pogue-game'),
                     ('a' * 201, 'pogue-game')):
    env = {key: value for key, value in os.environ.items() if key not in ('POGUE_OVERLAY_APP_ID', 'POGUE_WINDOW_PARENT')}
    env |= {'POGUE_OVERLAY_ICON': picture} | ({} if given is None else {'POGUE_OVERLAY_APP_ID': given})
    with open(f'{work}/out', 'w') as out:
        program = subprocess.Popen(command, stdout=out, stderr=out, env=env, start_new_session=True)
    icon, names, end = '', [], time.time() + 60 * slower
    while time.time() < end and program.poll() is None and 'CARDINAL' not in icon:
        time.sleep(0.2)
        tree = said('xwininfo', '-root', '-tree')
        # (a window's line: its number, its title, then its name and class)
        for window, name in re.findall(r'^ +(0x[0-9a-f]+) .*?\("[^"]*" "([^"]*)"\)', tree, re.M):
            names.append(name)
            if name == known:
                icon = said('xprop', '-id', window, '-f', '_NET_WM_ICON', '32c', '_NET_WM_ICON')
    try:
        os.killpg(program.pid, signal.SIGTERM)
        program.wait(30 * slower)
    except ProcessLookupError:
        program.wait()
    except subprocess.TimeoutExpired:
        os.killpg(program.pid, signal.SIGKILL)
        program.wait()
    check(f'is known as {known[:30]}', known in names, sorted(set(names)), open(f'{work}/out', errors='replace').read()[-600:])
    check('has the picture it was given', f'_NET_WM_ICON(CARDINAL) = 64, 64, {0xff123456}, ' in icon, icon[:120])
shutil.rmtree(work, True)
print('the window:', f'{len(failed)} failed' if failed else 'all passed')
sys.exit(bool(failed))
