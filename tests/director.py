"""Small Shockwave movies of Director 8's kind for tests/run.sh, made from nothing: scripts, and a stage of one colour."""
import struct


def items(parts):
    """A list with its table of offsets, as Director writes several things"""
    offsets, at = b"", 0
    for part in parts:
        offsets += struct.pack(">I", at)
        at += len(part)
    return struct.pack(">H", len(parts)) + offsets + struct.pack(">I", at) + b"".join(parts)


class Script:
    """Lingo's code: names and values are kept beside it"""

    def __init__(self):
        self.names, self.values, self.handlers = [], [], []

    def name(self, name):
        if name not in self.names:
            self.names.append(name)
        return self.names.index(name)

    def op(self, code, number):
        return bytes([code + 0x40]) + struct.pack(">H", number)

    def push(self, value):
        if isinstance(value, bytes):
            return value
        if isinstance(value, int):
            return bytes([0xEF]) + struct.pack(">i", value)
        if value not in self.values:
            self.values.append(value)
        return self.op(0x44, self.values.index(value) * 8)

    def call(self, name, *values):
        """What the call gives is left on the stack"""
        return b"".join(map(self.push, values)) + self.op(0x43, len(values)) + self.op(0x57, self.name(name))

    def do(self, name, *values):
        return b"".join(map(self.push, values)) + self.op(0x42, len(values)) + self.op(0x57, self.name(name))

    def join(self, a, b):
        return self.push(a) + self.push(b) + b"\x0A"

    def set_of(self, value, name, new):
        return self.push(value) + self.push(new) + self.op(0x62, self.name(name))

    def the(self, name):
        return self.op(0x5F, self.name(name))

    def set_the(self, name, value):
        return self.push(value) + self.op(0x60, self.name(name))

    def get(self, name):
        return self.op(0x49, self.name(name))

    def put(self, name, value):
        return self.push(value) + self.op(0x4F, self.name(name))

    def when(self, condition, then):
        return condition + self.op(0x55, len(then) + 3) + then

    def forever(self, body):
        return body + self.op(0x54, len(body))

    def on(self, name, *body):
        self.handlers.append((self.name(name), b"".join(body) + b"\x01"))

    def chunk(self):
        head = 92
        code, records = b"", b""
        start = head + 42 * len(self.handlers)
        for name, body in self.handlers:
            records += struct.pack(">HHIIHIHIHIIHHI", name, 0, len(body), start + len(code), 0, start, 0, start, 0, start, 0, 0, 0, start)
            code += body
        at = start + len(code)
        table, data = b"", b""
        for value in self.values:
            table += struct.pack(">II", 1, len(data))
            data += struct.pack(">I", len(value) + 1) + value.encode() + b"\0"
        size = at + len(table) + len(data)
        return (struct.pack(">8xIIHHHH14xIHIHHII", size, size, head, 0, 0, 0, 0, 0, 1, 0xFFFF, 0, head, 0) + struct.pack(
            ">HIHIHIHIII", 0, head, 0, head, len(self.handlers), head, len(self.values), at, len(data), at + len(table))
            + records + code + table + data)


def movie(script, size=(320, 240), colour=(64, 0, 0), frames=1, members=(), sprites=()):
    """The members after the script are (type, its data, its text), and for one with a file of its own also its name and that file; the
    sprites are (member, left, top, width, height, flags)"""
    width, height = size
    config = struct.pack(">8H4B3H2BH2BIHH3I2B3H2I", 84, 1600, 0, 0, height, width, 1, 1 + len(members), 0, 0, colour[1], colour[2], 0, 0, 0, 1, colour[0],
                         32, 0, 0, 0, 1600, 0, 0, 0, 0, 0, 0, 30, 0, 0, 0, 0)
    config += bytes(84 - len(config))
    # as many frames as are asked for, each like the one before
    places = b"".join(struct.pack(">BBBBHHIhhHHBB", 1, 0, 255, 0, 1, member, 0, top, left, height, width, flags, 0) + bytes(26)
                      for member, left, top, width, height, flags in sprites)
    first = struct.pack(">HHH", 6 + len(places), len(places), 6 * 48) + places if places else struct.pack(">H", 2)
    first += struct.pack(">H", 2) * (frames - 1)
    score = struct.pack(">IIIHHHH", 20 + len(first), 20, frames, 14, 48, 126, 0) + first
    score = struct.pack(">IIIIII", 0, 0xFFFFFFFD, 12, 1, 1, len(score)) + struct.pack(">I", 0) + score
    names = b"".join(bytes([len(n)]) + n.encode() for n in script.names)
    info = struct.pack(">IIIII", 20, 0, 0, 0, 1) + items([b"", b"\x04main"])
    chunks = {
        3: (b"KEY*", None),
        4: (b"DRCF", config),
        5: (b"MCsL", struct.pack(">IHHHH", 12, 2, 1, 4, 0) + items([b"", b"\x08Internal", b"\0", b"\0\0", struct.pack(">HHI", 1, 1, 1024)])),
        6: (b"CAS*", struct.pack(">I", 7)),
        7: (b"CASt", struct.pack(">III", 11, len(info), 2) + info + b"\0\x03"),
        8: (b"Lctx", struct.pack(">IIIIHHIIIIHHH", 0, 0, 1, 1, 42, 12, 0, 0, 0, 9, 1, 0, 0xFFFF) + struct.pack(">IiHH", 0, 10, 0, 0)),
        9: (b"Lnam", struct.pack(">IIIIHH", 0, 0, len(names), len(names), 20, len(script.names)) + names),
        10: (b"Lscr", script.chunk()),
        11: (b"VWSC", score),
    }
    texts = []
    for data_kind, data, text, *own in members:
        number = max(chunks) + 1
        info = struct.pack(">IIIII", 20, 0, 0, 0, 0) + items([b"", bytes([len(own[0])]) + own[0]]) if own else b""
        chunks[number] = (b"CASt", struct.pack(">III", data_kind, len(info), len(data)) + info + data)
        chunks[6] = (b"CAS*", chunks[6][1] + struct.pack(">I", number))
        if text is not None:
            chunks[number + 1] = (b"STXT", struct.pack(">III", 12, len(text), 22) + text + struct.pack(">HIHHHBBHHHH", 1, 0, 12, 10, 3, 0, 0, 12, 0, 0, 0))
            texts.append((number + 1, number, b"STXT"))
        if own:
            chunks[number + 1] = (b"XMED", own[1])
            texts.append((number + 1, number, b"XMED"))
    keys = [*texts, (5, 1024, b"MCsL"), (6, 1024, b"CAS*"), (8, 1024, b"Lctx"), (11, 1024, b"VWSC"), (4, 1024, b"DRCF")]
    chunks[3] = (b"KEY*", struct.pack(">HHII", 12, 12, len(keys), len(keys)) + b"".join(struct.pack(">II4s", *key) for key in keys))
    # the file: a head, where the map is, the map, and the chunks
    count = max(chunks) + 1
    first = 12 + 8 + 24
    at = first + 8 + 24 + 20 * count
    body, places = b"", {0: (b"RIFX", 0, 0), 1: (b"imap", 24, 12), 2: (b"mmap", 24 + 20 * count, first)}
    for number, (name, data) in sorted(chunks.items()):
        places[number] = (name, len(data), at + len(body))
        body += name + struct.pack(">I", len(data)) + data + bytes(len(data) % 2)
    whole = at + len(body) - 8
    places[0] = (b"RIFX", whole, 0)
    out = b"RIFX" + struct.pack(">I", whole) + b"MV93" + b"imap" + struct.pack(">IIIIIII", 24, 1, first, 1600, 0, 0, 0)
    out += b"mmap" + struct.pack(">IHHIIIII", 24 + 20 * count, 24, 20, count, count, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF)
    out += b"".join(struct.pack(">4sIIHHI", name, size, place, 0, 0, 0) for name, size, place in (places[n] for n in range(count)))
    return out + body


def files():
    # Its colour is another for each time it was started, and green once a key was pressed, whose letter it keeps
    s = Script()
    s.on("startMovie", s.do("setPref", "count", s.join(s.call("getPref", "count"), "x")),
         s.when(s.call("getPref", "count") + s.push("xx") + b"\x0F", s.set_the("stageColor", s.call("rgb", 0, 0, 255))))
    s.on("keyDown", s.do("setPref", "key", s.the("key")), s.set_the("stageColor", s.call("rgb", 0, 255, 0)))
    s.on("mouseDown", s.set_the("stageColor", s.call("rgb", 255, 255, 255)))
    game = movie(s)
    yield "game.dcr", game
    yield "cut.dcr", game[:len(game) // 2]
    yield "projector-dcr.exe", b"MZ" + b"\x90" * 9000 + game + bytes(500)

    # A green shape in its middle, and a text that is only to be written in because its sprite is
    s = Script()
    s.on("exitFrame", s.do("setPref", "typed", s.call("member", 3) + s.op(0x61, s.name("text"))))
    shape = struct.pack(">HhhhhHBBBBB", 1, 0, 0, 100, 100, 1, 255, 0, 1, 1, 5)
    field = struct.pack(">BBBBhHHHHhhhhHBBH", 0, 0, 0, 2, 0, 0xFFFF, 0xFFFF, 0xFFFF, 0, 0, 0, 20, 200, 20, 0, 0, 20)
    yield "draws.dcr", movie(s, frames=2, members=[(8, shape, None), (3, field, b"ab")], sprites=[(2, 110, 70, 100, 100, 0), (3, 10, 10, 200, 20, 0x40)])

    # A text in the font that the movie brings, of which there is no more than its beginning, and one in a font of the computer's
    s = Script()
    looks = [("fontSize", 40), ("fixedLineSpace", 50)]
    s.on("startMovie", *(s.set_of(s.call("member", number), name, value)
                         for number, font in ((3, "Swirl *"), (4, "Arial")) for name, value in [("font", font), *looks]))
    fields = [(3, struct.pack(">BBBBhHHHHhhhhHBBH", 0, 0, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF, 0, 0, 0, high, 300, high, 0, 0, high), text)
              for high, text in ((100, b"Swirl HH\rthe sweets"), (100, b"Swirl HH"))]
    font = (15, struct.pack(">I", 4) + b"font" + bytes(12), None, b"Swirl *", b"PFR1" + bytes(200))
    yield "font.dcr", movie(s, frames=2, members=[font, *fields], sprites=[(3, 10, 10, 300, 100, 0), (4, 10, 130, 300, 100, 0)])

    # Green if its own file is there and nothing else is
    s = Script()
    asked = [("own", "note.txt"), ("web", "http://example.com/x.txt"), ("up", "../outside.txt"), ("root", "file:///etc/passwd"), ("link", "link")]
    s.on("startMovie", *(s.put(name, s.call("getNetText", address)) for name, address in asked), s.do("goToNetPage", "http://example.com/"),
         s.do("open", "/bin/sh"))
    s.on("exitFrame", *(s.when(s.call("netDone", s.get(name)), s.do("setPref", name, s.join("got ", s.call("netTextResult", s.get(name))))) for name, _ in asked))
    yield "reaches.dcr", movie(s, frames=2)
    yield "note.txt", b"a note"

    s = Script()
    s.on("startMovie", s.forever(s.do("random", 5)))
    yield "hangs.dcr", movie(s)
    s = Script()
    s.on("startMovie", s.put("s", "x" * 1000), s.forever(s.put("s", s.join(s.get("s"), s.get("s")))))
    yield "fills.dcr", movie(s)
    s = Script()
    s.on("f", s.do("f"))
    s.on("startMovie", s.do("f"))
    s.on("keyDown", s.set_the("stageColor", s.call("rgb", 0, 255, 0)))  # it lives on
    yield "recurses.dcr", movie(s)
    s = Script()
    s.on("startMovie", s.do("quit"))
    yield "quits.dcr", movie(s)
