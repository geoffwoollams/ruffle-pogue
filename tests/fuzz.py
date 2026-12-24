"""Damages movies in many ways, and tries whether the program stays whole: python3 -I tests/fuzz.py PROGRAM WORK SECONDS SEED MOVIE...
Without a window, a sound or a graphics card. Each movie is looked at (info), and some are played for a second. The process that reads a
game may end, and says so: what mustn't happen is that the program itself does, that it takes longer than it should, or that it says nothing.
What went wrong is listed by its kind, with a movie for each in WORK/found."""
import collections, concurrent.futures, json, os, pathlib, random, re, shutil, struct, subprocess, sys, time, zlib

program, work, seconds, seed = sys.argv[1], pathlib.Path(sys.argv[2]).resolve(), float(sys.argv[3]), int(sys.argv[4])
chance = random.Random(seed)
seeds = [pathlib.Path(p) for p in sys.argv[5:]]
shutil.rmtree(work / "try", ignore_errors=True)
(work / "found").mkdir(parents=True, exist_ok=True)
(work / "run").mkdir(mode=0o700, exist_ok=True)
gone = "/nonexistent"
lavapipe = sorted(pathlib.Path("/usr/share/vulkan/icd.d").glob("lvp_icd*.json"))
clean = {
    "PATH": os.environ["PATH"], "XDG_RUNTIME_DIR": str(work / "run"), "WAYLAND_DISPLAY": gone, "DBUS_SESSION_BUS_ADDRESS": "unix:path=" + gone,
    "PIPEWIRE_REMOTE": "none", "PULSE_SERVER": "unix:" + gone, "ALSA_CONFIG_PATH": gone, "SDL_VIDEO_DRIVER": "offscreen", "SDL_AUDIO_DRIVER": "dummy",
    "SDL_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT": "0xffff/0xffff", "LIBGL_ALWAYS_SOFTWARE": "1", "LP_NUM_THREADS": "1",
    "__EGL_VENDOR_LIBRARY_FILENAMES": "/usr/share/glvnd/egl_vendor.d/50_mesa.json", "VK_DRIVER_FILES": str(lavapipe[0]) if lavapipe else gone,
}
EDGES = [0, 1, 0x7F, 0x80, 0xFF, 0x7FFF, 0x8000, 0xFFFF, 0x7FFFFFFF, 0x80000000, 0xFFFFFFFF, 0xFFFFFFFE, 0x10000, 0x40000000]


def plain(movie):
    if movie[:3] == b"CWS":
        try:
            return b"FWS" + movie[3:8] + zlib.decompressobj().decompress(movie[8:], 32 << 20)
        except zlib.error:
            pass
    return movie


def damage(movie):
    out = bytearray(movie)
    for _ in range(chance.choice([1, 1, 2, 4, 8, 30])):
        at = chance.randrange(4, len(out)) if chance.random() < 0.7 else chance.randrange(4, min(len(out), 600))
        how = chance.randrange(6)
        if how == 0:
            out[at] ^= 1 << chance.randrange(8)
        elif how == 1:
            out[at] = chance.randrange(256)
        elif how == 2 and at + 4 <= len(out):
            struct.pack_into(chance.choice("<>") + "I", out, at, chance.choice(EDGES))
        elif how == 3 and at + 2 <= len(out):
            struct.pack_into(chance.choice("<>") + "H", out, at, chance.choice(EDGES) & 0xFFFF)
        elif how == 4:
            size, source = chance.randrange(1, 64), chance.randrange(4, len(out))
            out[at:at + size] = out[source:source + size]
        elif chance.random() < 0.1:
            del out[max(at, 16):]
        if len(out) < 32:
            break
    if out[:3] == b"FWS" and chance.random() < 0.9:
        struct.pack_into("<I", out, 4, len(out))
    return bytes(out)


whole = [(p.suffix.lower(), plain(p.read_bytes())) for p in seeds]
found, counts = collections.Counter(), collections.Counter()
end = time.monotonic() + seconds


def note(kind, file):
    kind = re.sub(r"\d+", "N", kind)[:200]
    found[kind] += 1
    if found[kind] == 1:
        shutil.copy(file, work / "found" / f"{len(found):03}{file.suffix}")
        (work / "found" / f"{len(found):03}.txt").write_text(kind + "\n")


def run(arguments, folder, limit):
    began = time.monotonic()
    try:
        done = subprocess.run([program, *arguments], capture_output=True, timeout=limit, cwd=folder,
                              env=clean | {"HOME": str(folder), "RUFFLE_POGUE_DATA": str(folder / "data"), "RUFFLE_POGUE_SCRIPT": str(folder / "script")})
        return done.returncode, done.stdout, done.stderr.decode("utf-8", "replace"), time.monotonic() - began
    except subprocess.TimeoutExpired:
        return None, b"", "", limit


def round_(number):
    folder = work / "try" / str(number)
    (folder / "movies").mkdir(parents=True)
    (folder / "script").write_text("60 quit\n")
    files = []
    for each in range(40):
        ending, movie = chance.choice(whole)
        file = folder / "movies" / f"{each:02}{ending}"
        file.write_bytes(damage(movie))
        files.append(file)
    status, out, errors, took = run(["info", str(folder / "movies")], folder, 120)
    counts["looked at"] += len(files)
    try:
        json.loads(out)
        if status != 0:
            raise ValueError
    except ValueError:
        for file in files:
            status, out, errors, took = run(["info", str(file)], folder, 60)
            if status not in (0, 1) or not out.strip():
                note(f"info: status {status}: {errors[-300:]}", file)
    if took > 60:
        note("info: slow", files[0])
    for file in files[:4]:
        status, out, errors, took = run(["launch", str(file), "--windowed"], folder, 60)
        counts["played"] += 1
        if status is None:
            note("launch: never ended", file)
        elif status < 0:
            note(f"launch: signal {-status}", file)
        elif status > 0:
            try:
                error = json.loads(out)["error"]
            except (ValueError, KeyError):
                note(f"launch: status {status} without an error: {errors[-200:]}", file)
                continue
            counts[error["code"]] += 1
            if error["code"] not in ("damaged", "not-a-movie"):
                log = (folder / "data" / "log.txt")
                lines = log.read_text("utf-8", "replace").splitlines() if log.exists() else []
                panics = [line for line in lines if "panicked at" in line]
                note(f"{file.suffix} {error['code']}: {panics[-1][-160:] if panics else error['message'][:160]}", file)
        else:
            counts["ended well"] += 1
    shutil.rmtree(folder)


with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("JOBS", "4"))) as pool:
    number, going = 0, set()
    while time.monotonic() < end:
        while len(going) < pool._max_workers:
            going.add(pool.submit(round_, number))
            number += 1
        done, going = concurrent.futures.wait(going, timeout=1, return_when=concurrent.futures.FIRST_COMPLETED)
        for each in done:
            each.result()
print(dict(counts))
for kind, count in found.most_common():
    print(count, kind)
sys.exit(any(kind.startswith(("info", "launch")) for kind in found))
