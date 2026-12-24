"""The game inside another program's window (POGUE_WINDOW_PARENT): part.py PROGRAM GAME FOLDER SLOWER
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
        ("XOpenDisplay", P, c.c_char_p), ("XDefaultRootWindow", W, P), ("XCreateSimpleWindow", W, P, W, I, I, U, U, U, W, W),
        ("XSelectInput", I, P, W, c.c_long), ("XMapWindow", I, P, W), ("XSync", I, P, I), ("XPending", I, P), ("XNextEvent", I, P, P),
        ("XMoveResizeWindow", I, P, W, I, I, U, U), ("XSetInputFocus", I, P, W, I, W), ("XGetInputFocus", I, P, P, P), ("XFree", I, P),
        ("XQueryTree", I, P, W, P, P, P, P), ("XGetGeometry", I, P, W, P, P, P, P, P, P, P), ("XDestroyWindow", I, P, W),
        ("XGetImage", P, P, W, I, I, U, U, W, I), ("XGetPixel", W, P, I, I), ("XDestroyImage", I, P)):
    getattr(X, name).restype, getattr(X, name).argtypes = result, takes
X.XInternAtom.restype, X.XInternAtom.argtypes = W, [P, c.c_char_p, I]
X.XChangeProperty.argtypes = [P, W, W, W, I, I, P, I]
MAP_REQUEST, CONFIGURE_REQUEST, SUBSTRUCTURE_REDIRECT = 20, 23, 1 << 20
display = X.XOpenDisplay(None)
root = X.XDefaultRootWindow(display)


def check(good, what):
    global passed, failed
    if good:
        passed += 1
    else:
        failed += 1
        print("FAILED: part of a screen:", what, flush=True)


def children(window):
    a, b, found, count = W(), W(), c.POINTER(W)(), U()
    X.XQueryTree(display, window, c.byref(a), c.byref(b), c.byref(found), c.byref(count))
    each = [found[i] for i in range(count.value)]
    if found: X.XFree(found)
    return each


def place(window):
    a, x, y, width, height, border, depth = W(), I(), I(), U(), U(), U(), U()
    X.XGetGeometry(display, window, *map(c.byref, (a, x, y, width, height, border, depth)))
    return x.value, y.value, width.value, height.value


def focus():
    window, how = W(), I()
    X.XGetInputFocus(display, c.byref(window), c.byref(how))
    return window.value


def light(across, down):
    """How bright the desktop is there, as shares of the part: 0 to 255"""
    image = X.XGetImage(display, part, int(across * size[0]), int(down * size[1]), 1, 1, 0xFFFFFFFF, 2)
    if not image: return -1
    pixel = X.XGetPixel(image, 0, 0)
    X.XDestroyImage(image)
    return max(pixel >> 16 & 255, pixel >> 8 & 255, pixel & 255)


def work_off():
    """The part's owner shows the window and gives it its size, and does nothing else that it asks for"""
    global asked
    event = (c.c_long * 24)()
    while X.XPending(display):
        X.XNextEvent(display, event)
        kind = c.cast(event, c.POINTER(I))[0]
        if kind == MAP_REQUEST:
            for window in children(part):
                X.XMoveResizeWindow(display, window, 0, 0, *size)
                X.XMapWindow(display, window)
        elif kind == CONFIGURE_REQUEST: asked += 1
    X.XSync(display, 0)


def until(true, seconds=30):
    end = time.time() + seconds * slower
    while not true():
        if time.time() > end: return False
        work_off()
        time.sleep(0.02)
    return True


def resize(width, height):
    global size
    size = width, height
    X.XMoveResizeWindow(display, part, 100, 50, width, height)
    for window in children(part): X.XMoveResizeWindow(display, window, 0, 0, width, height)
    work_off()


def make(width, height):
    global part, size, asked
    size, asked = (width, height), 0
    part = X.XCreateSimpleWindow(display, root, 100, 50, width, height, 0, 0, 0)
    X.XSelectInput(display, part, SUBSTRUCTURE_REDIRECT)
    X.XMapWindow(display, part)
    X.XSync(display, 0)


def start(name, script, parent, *options):
    folder = f"{work}/{name}"
    os.makedirs(folder)
    with open(f"{folder}/script", "w") as file: file.write(script.replace("@", folder + "/"))
    env = dict(os.environ, POGUE_WINDOW_PARENT=str(parent), SDL_WINDOW_ACTIVATE_WHEN_SHOWN="0", SDL_AUDIO_DRIVER="dummy", HOME=folder,
               XDG_CONFIG_HOME=folder, XDG_CACHE_HOME=f"{work}/cache", RUFFLE_POGUE_DATA=f"{folder}/data", RUFFLE_POGUE_SCRIPT=f"{folder}/script")
    return subprocess.Popen([program, "launch", game, *options], env=env, stdout=open(f"{folder}/out", "w"), stderr=open(f"{folder}/err", "w"))


def log(name):
    try:
        with open(f"{work}/{name}/data/log.txt", errors="replace") as file: return file.read()
    except FileNotFoundError: return ""


def saved(name):
    return any(file.endswith(".sol") for _, _, files in os.walk(f"{work}/{name}/data/saves") for file in files)


def over(copy):
    since = time.time()
    copy.terminate()
    until(lambda: copy.poll() is not None, 25)
    return copy.poll(), time.time() - since


# a desktop with a window manager: without one SDL takes the keyboard for every window it shows
manager = W(X.XCreateSimpleWindow(display, root, -10, -10, 1, 1, 0, 0, 0))
for window in root, manager.value:
    X.XChangeProperty(display, window, X.XInternAtom(display, b"_NET_SUPPORTING_WM_CHECK", 0), 33, 32, 0, c.byref(manager), 1)
# another program's window has the keyboard, and keeps it
other = X.XCreateSimpleWindow(display, root, 1500, 700, 100, 100, 0, 0, 0)
X.XMapWindow(display, other)
X.XSync(display, 0)
X.XSetInputFocus(display, other, 1, 0)
before = set(children(root))
for how, options in ("window", ["--windowed"]), ("full", []):
    make(960, 540)
    copy = start(how, "40 keydown Space\n100 key F11\n240 menu\n300 window @menu.png\n330 key Escape\n360 report\n", part, *options)
    check(until(lambda: light(0.5, 0.5) > 100), f"{how}: the game is seen")
    inside = children(part)
    check(len(inside) == 1 and place(inside[0]) == (0, 0, 960, 540), f"{how}: fills it: {[place(w) for w in inside]}")
    check({w for w in set(children(root)) - before if place(w)[2] >= 20} <= {part}, f"{how}: no window beside it")
    check(re.search(r"window: in \d+, 960x540", log(how)), f"{how}: the size it starts with")
    check(until(lambda: "report:" in log(how)), f"{how}: goes on after F11 and the menu")
    for width, height in (480, 270), (1000, 300), (600, 800):
        resize(width, height)
        check(place(inside[0]) == (0, 0, width, height), f"{how}: follows to {width}x{height}: {place(inside[0])}")
        # 4:3 in the middle, black beside it
        wide = min(1, height * 4 / 3 / width)
        high = min(1, width * 3 / 4 / height)
        picture = lambda: [light(0.5, 0.5), light(0.5 - wide * 0.45, 0.5), light(0.5, 0.5 + high * 0.45)]
        beside = lambda: [light(0.5 - wide * 0.55, 0.5)] if wide < 0.9 else [light(0.5, 0.5 + high * 0.55)] if high < 0.9 else [0]
        # it stays right, too
        good = until(lambda: min(picture()) > 50 and max(beside()) < 10, 10)
        time.sleep(0.3)
        check(good and until(lambda: min(picture()) > 50 and max(beside()) < 10, 2), f"{how}: the picture at {width}x{height}: {picture()}, beside it {beside()}")
    check(focus() == other, f"{how}: the keyboard stays where it was")
    status, took = over(copy)
    check(status == 0 and took < 5 * slower, f"{how}: told to end: {status} after {took:.1f} s")
    check(saved(how), f"{how}: the save is written")
    check(asked < 2, f"{how}: asks for a size or place once at most, not {asked} times")
    X.XDestroyWindow(display, part)

# a small one
make(480, 270)
copy = start("small", "300 menu\n360 window @menu.png\n390 quit\n", part)
until(lambda: copy.poll() is not None, 60)
check(copy.poll() == 0 and os.path.exists(f"{work}/small/menu.png"), f"small: {copy.poll()}")
X.XDestroyWindow(display, part)

# the window it is in goes away first
make(640, 480)
copy = start("gone", "40 keydown Space\n101 report\n", part)
check(until(lambda: light(0.5, 0.5) > 100), "gone: the game is seen")
until(lambda: "report:" in log("gone"))
X.XDestroyWindow(display, part)
X.XSync(display, 0)
until(lambda: copy.poll() is not None, 15)
check(copy.poll() == 0, f"gone: ends by itself and in order: {copy.poll()}")
check(saved("gone") and "by force" not in log("gone"), "gone: the save is written")
if copy.poll() is None: over(copy)

for name, parent in ("wrong", "0x12"), ("missing", "99999999"):
    copy = start(name, "", parent)
    until(lambda: copy.poll() is not None, 25)
    with open(f"{work}/{name}/out") as file: said = file.read()
    check(copy.poll() == 1 and "no-window" in said, f"{name}: {copy.poll()}, {said}")
print(passed, failed)
