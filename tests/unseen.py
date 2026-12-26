"""The game's window while nobody can see it, and after that: unseen.py PROGRAM GAME FOLDER SLOWER
To be run on a hidden X11 display of its own."""
import ctypes as c
import os
import re
import subprocess
import sys
import time

program, game, work, slower = sys.argv[1:]
slower = float(slower)
passed = failed = 0
X = c.CDLL("libX11.so.6")
W, P, I, U = c.c_ulong, c.c_void_p, c.c_int, c.c_uint
for name, result, *takes in (
        ("XOpenDisplay", P, c.c_char_p), ("XDefaultRootWindow", W, P), ("XMapWindow", I, P, W), ("XResizeWindow", I, P, W, U, U), ("XUnmapWindow", I, P, W), ("XSync", I, P, I),
        ("XFree", I, P), ("XQueryTree", I, P, W, P, P, P, P), ("XGetGeometry", I, P, W, P, P, P, P, P, P, P),
        ("XGetImage", P, P, W, I, I, U, U, W, I), ("XGetPixel", W, P, I, I), ("XDestroyImage", I, P)):
    getattr(X, name).restype, getattr(X, name).argtypes = result, takes
# (a window can be gone by the time it is asked about)
handler = c.CFUNCTYPE(I, P, P)(lambda display, error: 0)
X.XSetErrorHandler(handler)
display = X.XOpenDisplay(None)
root = X.XDefaultRootWindow(display)


def check(good, what):
    global passed, failed
    if good:
        passed += 1
    else:
        failed += 1
        print("FAILED: a window that isn't seen:", what, flush=True)


def place(window):
    a, x, y, width, height, border, depth = W(), I(), I(), U(), U(), U(), U()
    X.XGetGeometry(display, window, *map(c.byref, (a, x, y, width, height, border, depth)))
    return x.value, y.value, width.value, height.value


def windows():
    a, b, found, count = W(), W(), c.POINTER(W)(), U()
    X.XQueryTree(display, root, c.byref(a), c.byref(b), c.byref(found), c.byref(count))
    each = [found[i] for i in range(count.value)]
    if found: X.XFree(found)
    return [w for w in each if place(w)[2] >= 100]


def middle():
    x, y, width, height = place(window)
    image = X.XGetImage(display, root, x + width // 2, y + height // 2, 1, 1, 0xFFFFFFFF, 2)
    pixel = X.XGetPixel(image, 0, 0)
    X.XDestroyImage(image)
    return pixel & 0xFFFFFF


def shown():
    """How many pictures the window had shown, each time it was asked"""
    try:
        with open(f"{work}/data/log.txt", errors="replace") as file: return [int(n) for n in re.findall(r"report: .*?(\d+) shown", file.read())]
    except FileNotFoundError: return []


def worked():
    with open(f"/proc/{copy.pid}/stat") as file: return sum(map(int, file.read().rsplit(")", 1)[1].split()[11:13])) / os.sysconf("SC_CLK_TCK")


def until(true, seconds=30):
    end = time.time() + seconds * slower
    while not true():
        if time.time() > end: return False
        time.sleep(0.02)
    return True


with open(f"{work}/script", "w") as file: file.write("120 report\n400 key Space 450\n600 report\n900 report\n930 quit\n")
env = dict(os.environ, SDL_AUDIO_DRIVER="dummy", HOME=work, RUFFLE_POGUE_DATA=f"{work}/data", RUFFLE_POGUE_SCRIPT=f"{work}/script")
copy = subprocess.Popen([program, "launch", game, "--windowed"], env=env, stdout=open(f"{work}/out", "w"), stderr=open(f"{work}/err", "w"))
until(lambda: len(shown()) == 1)
window = (windows() or [root])[0]
check(window != root and until(lambda: middle() == 0x400000, 5), f"the game is seen at first: {middle():06x}")
X.XUnmapWindow(display, window)
# there is something to draw, which has to wait
X.XResizeWindow(display, window, 900, 710)
X.XSync(display, 0)
time.sleep(0.5)
before = worked()
time.sleep(2)
check(worked() - before < 1, f"it rests meanwhile: {worked() - before:.2f} s of work in 2 s")
until(lambda: len(shown()) == 2)
X.XMapWindow(display, window)
X.XSync(display, 0)
check(until(lambda: middle() == 0x00FF00, 5), f"what the game drew meanwhile is seen after it: {middle():06x}")
check(until(lambda: len(shown()) == 3) and shown()[0] == shown()[1] < shown()[2], f"no pictures are shown meanwhile: {shown()}")
until(lambda: copy.poll() is not None)
check(copy.poll() == 0, f"ends in order: {copy.poll()}")
if copy.poll() is None: copy.kill()
print(passed, failed)
