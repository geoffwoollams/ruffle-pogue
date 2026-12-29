"""Several copies side by side, and whose the controllers are: players.py PROGRAM GAME FOLDER PADS-LIBRARY
To be run by hidden-desktop.sh x11, where the newest window is in front. The controllers are made up (pads.c) and nothing else sees them."""
import ctypes
import json
import os
import re
import shutil
import socket
import struct
import subprocess
import sys
import threading
import time

NAME = "RUFFLE_POGUE"  # of its variables
HELD = r"held: \{\} \{(.*)\}, "  # a line of `held`, with what is held
program, game, work, library = sys.argv[1:]
passed = failed = 0
KEY, SOUTH = 1, 0x130


def check(good, what):
    global passed, failed
    if good:
        passed += 1
    else:
        failed += 1
        print("FAILED: players:", what, flush=True)


def until(true, seconds=30):
    end = time.time() + seconds
    while not true():
        if time.time() > end: return False
        time.sleep(0.05)
    return True


class Pad:
    def __init__(self, number, port): self.plug(number, port)

    def plug(self, number, port):
        self.node, self.open = f"event{number}", []
        self.place = f"{work}/sys/usb1/{port}/{port}:1.0/input/input{number}"
        os.makedirs(self.place)
        for name, text in ("uniq", ""), ("phys", f"usb-{port}/input0"):
            with open(f"{self.place}/{name}", "w") as file: file.write(text + "\n")
        os.makedirs(f"/sys/class/input/{self.node}")
        os.symlink(self.place, f"/sys/class/input/{self.node}/device")
        self.door = socket.socket(socket.AF_UNIX)
        self.door.bind(f"/dev/input/{self.node}")
        self.door.listen(50)
        threading.Thread(target=self.serve, args=(self.door,), daemon=True).start()
        os.chmod(f"/dev/input/{self.node}", 0o600)  # programs look again when a node's rights change, as udev does

    def unplug(self):
        os.unlink(f"/dev/input/{self.node}")
        os.unlink(f"/sys/class/input/{self.node}/device")
        os.rmdir(f"/sys/class/input/{self.node}")
        self.door.shutdown(socket.SHUT_RDWR)
        for each in list(self.open): each.shutdown(socket.SHUT_RDWR)
        shutil.rmtree(self.place)

    def serve(self, door):
        while True:
            try: caller, _ = door.accept()
            except OSError: return
            self.open.append(caller)
            threading.Thread(target=self.hear, args=(caller,), daemon=True).start()

    def hear(self, caller):
        try:
            while caller.recv(24): pass
        except ConnectionResetError: pass  # (its program ended with something unread)
        self.open.remove(caller)
        caller.close()

    def button(self, down):
        data = struct.pack("qqHHi", 0, 0, KEY, SOUTH, down) + struct.pack("qqHHi", 0, 0, 0, 0, 0)
        for each in list(self.open):
            try: each.sendall(data)
            except OSError: pass  # (its program is just ending)


class Copy:
    def __init__(self, name, *options):
        self.name, folder = name, f"{work}/{name}"
        os.makedirs(folder)
        with open(f"{folder}/script", "w") as file:
            file.write("pads 0\n" + "+6 held\n" * 10000)
        # (one that was given a controller would else open its menu when that is unplugged)
        env = dict(os.environ, HOME=folder, SDL_AUDIO_DRIVER="dummy", XDG_CACHE_HOME=f"{work}/cache", XDG_CONFIG_HOME=folder,
                   SDL_JOYSTICK_DISABLE_UDEV="1", LD_PRELOAD=library, POGUE_OVERLAY_DISCONNECT="0" if options else "1")
        env |= {f"{NAME}_DATA": f"{folder}/data", f"{NAME}_SCRIPT": f"{folder}/script"}
        env.pop("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", None)
        self.log = f"{folder}/data/log.txt"
        with open(f"{folder}/out", "w") as out:
            self.process = subprocess.Popen([program, "launch", game, "--windowed", *options], env=env, stdout=out, stderr=out)
        check(until(lambda: self.held() is not None, 60), f"{name} starts")

    def lines(self):
        try:
            with open(self.log, errors="replace") as file: return file.read().split("\n")[:-1]
        except FileNotFoundError: return []

    def held(self):
        """What is held now, or None before the game runs"""
        found = [m for line in self.lines()[-40:] if (m := re.search(HELD, line))]
        return found[-1][1] != "" if found else None

    def quit(self):
        self.process.terminate()
        check(self.process.wait(30) == 0, f"{self.name} ends well")


def heard(copies, what, expected):
    """Which copies have a button held, which may take a moment"""
    time.sleep(0.5)
    now = lambda: [copy.name for copy in copies if copy.held()]
    until(lambda: now() == expected, 5)
    time.sleep(0.3)
    check(now() == expected, f"{what}: {now()}, not {expected}")


def press(pad, copies, what, expected):
    pad.button(1)
    heard(copies, what, expected)
    pad.button(0)
    heard(copies, what + ", let go", [])


ULONG, INT = ctypes.c_ulong, ctypes.c_int
X = ctypes.CDLL("libX11.so.6")
X.XOpenDisplay.restype = X.XDefaultRootWindow.restype = X.XCreateSimpleWindow.restype = X.XInternAtom.restype = ULONG
X.XDefaultRootWindow.argtypes = [ULONG]
X.XCreateSimpleWindow.argtypes = [ULONG, ULONG, INT, INT, INT, INT, INT, ULONG, ULONG]
X.XInternAtom.argtypes = [ULONG, ctypes.c_char_p, INT]
X.XMapRaised.argtypes = [ULONG, ULONG]
X.XSetInputFocus.argtypes = [ULONG, ULONG, INT, ULONG]
X.XSync.argtypes = [ULONG, INT]
X.XQueryTree.argtypes = [ULONG, ULONG] + [ctypes.POINTER(ULONG)] * 3 + [ctypes.POINTER(ctypes.c_uint)]
X.XGetWindowProperty.argtypes = [ULONG, ULONG, ULONG, ctypes.c_long, ctypes.c_long, INT, ULONG] + [ctypes.POINTER(ULONG), ctypes.POINTER(INT)] + [ctypes.POINTER(ULONG)] * 3
display = X.XOpenDisplay(None)
root = X.XDefaultRootWindow(display)


def pid_of(window):
    kind, count, left, data, form = ULONG(), ULONG(), ULONG(), ULONG(), INT()
    X.XGetWindowProperty(display, window, X.XInternAtom(display, b"_NET_WM_PID", 0), 0, 1, 0, 0, kind, form, count, left, data)
    return ctypes.cast(data.value, ctypes.POINTER(ULONG))[0] if data.value and count.value else None


def front(copy):
    """This copy's window, or that of another program"""
    above, over, all, count = ULONG(), ULONG(), ULONG(), ctypes.c_uint()
    X.XQueryTree(display, root, above, over, all, count)
    windows = ctypes.cast(all.value, ctypes.POINTER(ULONG))[:count.value]
    window = next(w for w in windows if pid_of(w) == copy.process.pid) if copy else other_window
    X.XMapRaised(display, window)
    X.XSync(display, 0)
    time.sleep(0.2)
    X.XSetInputFocus(display, window, 1, 0)
    X.XSync(display, 0)
    time.sleep(0.5)


other_window = X.XCreateSimpleWindow(display, root, 0, 0, 200, 200, 0, 0, 0)
subprocess.run(["mount", "-t", "tmpfs", "none", "/sys/class/input"], check=True)
one, two, other = Pad(20, "1-1"), Pad(30, "1-2"), Pad(55, "1-3")
env = dict(os.environ, SDL_JOYSTICK_DISABLE_UDEV="1", LD_PRELOAD=library)
env.pop("SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT", None)
ids = [c["id"] for c in json.loads(subprocess.run([program, "controllers"], env=env, capture_output=True, text=True).stdout)]
check(len(ids) == 3 and ids[1] == ids[0] + "#2" and ids[2][:32] != ids[0], f"controllers: {ids}")

behind = Copy("behind")
given = [Copy(name, "--only-players", "--player", id + "=1") for name, id in (("first", ids[0]), ("second", ids[1]))]
last = Copy("last")
copies = [behind, *given, last]
press(one, copies, "given to the first", ["first"])
press(two, copies, "given to the second", ["second"])
press(other, copies, "given to none", ["last"])
front(None)
press(other, copies, "another program's window in front", ["last"])
front(given[0])
press(other, copies, "one with its own in front", ["last"])
other.button(1)
heard(copies, "held", ["last"])
front(behind)
heard(copies, "held while another copy comes to the front", [])
other.button(0)
press(other, copies, "the other copy in front", ["behind"])
press(one, copies, "still the first's", ["first"])
one.unplug()
time.sleep(1.5)
press(two, copies, "the second's while the first's is away", ["second"])
press(other, copies, "given to none, while the first's is away", ["behind"])
one.plug(21, "1-1")
time.sleep(1.5)
press(one, copies, "the first's, plugged in again", ["first"])
press(two, copies, "the second's after that", ["second"])
given[0].quit()
copies.remove(given[0])
time.sleep(0.5)
press(one, copies, "free again", ["behind"])
check(not any(line.endswith("menu") for copy in (behind, last) for line in copy.lines() if "held" in line), "a controller that went to another copy isn't lost")
for copy in copies: copy.quit()
print(passed, failed, flush=True)
os._exit(0)
