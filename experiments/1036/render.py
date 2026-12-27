"""The rendered half of experiment #1036's screen corpus: text, code, tables, forms, charts, and
photographs with text over them.

`render.py FONTS PHOTOS OUT` draws the 14 images of each split into OUT/tuning and OUT/held-out, from
the TrueType files in FONTS and the 512x512 photographs PHOTOS/{tuning,held-out}/[0-3].png. Standard
library only, and the same bytes on every run. The splits share the kinds of picture and nothing else:
each has its own fonts, colours, sizes, seeds and photographs.
"""

import math
import os
import random
import struct
import sys
import zlib

SIDE = 512
WORDS = (
    "the of and to in is that for it as was with be by on not he his but at are this have from or had an "
    "they which one you were her all she there would their we him been has when who will more no if out so "
    "said what up its about into than them can only other new some could time these two may then do first "
    "any my now such like our over man me even most made after also did many before must through years "
    "where much your way well down should because each just those people how too little state good very "
    "make world still own see men work long get here between both life being under never day same another"
).split()


class Font:
    """A TrueType font's outlines (`glyf`), character map (format 4) and advances."""

    def __init__(self, path):
        self.data = data = open(path, "rb").read()
        count = struct.unpack(">H", data[4:6])[0]
        tables = {}
        for i in range(count):
            tag, _, at, _ = struct.unpack(">4sIII", data[12 + 16 * i : 28 + 16 * i])
            tables[tag] = at
        self.tables = tables
        head, hhea = tables[b"head"], tables[b"hhea"]
        self.em = self.u16(head + 18)
        self.long_loca = self.u16(head + 50)
        self.metrics = self.u16(hhea + 34)
        cmap = tables[b"cmap"]
        for i in range(self.u16(cmap + 2)):
            platform, _, at = struct.unpack(">HHI", data[cmap + 4 + 8 * i : cmap + 12 + 8 * i])
            if platform in (0, 3) and self.u16(cmap + at) == 4:
                self.map = cmap + at
        self.cache = {}

    def u16(self, at):
        return struct.unpack(">H", self.data[at : at + 2])[0]

    def i16(self, at):
        return struct.unpack(">h", self.data[at : at + 2])[0]

    def index(self, char):
        code, at = ord(char), self.map
        double = self.u16(at + 6)
        for i in range(0, double, 2):
            if code <= self.u16(at + 14 + i):
                start = self.u16(at + 16 + double + i)
                if code < start:
                    return 0
                delta = self.u16(at + 16 + 2 * double + i)
                offset_at = at + 16 + 3 * double + i
                offset = self.u16(offset_at)
                if offset == 0:
                    return (code + delta) & 0xFFFF
                glyph = self.u16(offset_at + offset + 2 * (code - start))
                return (glyph + delta) & 0xFFFF if glyph else 0
        return 0

    def outline(self, glyph):
        """The contours of `glyph` in font units: lists of (x, y, on curve)."""
        loca, glyf = self.tables[b"loca"], self.tables[b"glyf"]
        if self.long_loca:
            start, end = struct.unpack(">II", self.data[loca + 4 * glyph : loca + 4 * glyph + 8])
        else:
            start, end = 2 * self.u16(loca + 2 * glyph), 2 * self.u16(loca + 2 * glyph + 2)
        if start == end:
            return []
        at = glyf + start
        contours = self.i16(at)
        at += 10
        if contours < 0:
            out = []
            while True:
                flags, part = self.u16(at), self.u16(at + 2)
                at += 4
                if flags & 1:
                    dx, dy = self.i16(at), self.i16(at + 2)
                    at += 4
                else:
                    dx, dy = struct.unpack(">bb", self.data[at : at + 2])
                    at += 2
                at += 2 * bool(flags & 8) + 4 * bool(flags & 64) + 8 * bool(flags & 128)
                out += [[(x + dx, y + dy, on) for x, y, on in c] for c in self.outline(part)]
                if not flags & 32:
                    return out
        ends = [self.u16(at + 2 * i) for i in range(contours)]
        at += 2 * contours
        at += 2 + self.u16(at)
        points, flags = ends[-1] + 1, []
        while len(flags) < points:
            flag = self.data[at]
            at += 1
            repeat = 1
            if flag & 8:
                repeat += self.data[at]
                at += 1
            flags += [flag] * repeat
        axes = []
        for short, same in ((2, 16), (4, 32)):
            value, axis = 0, []
            for flag in flags:
                if flag & short:
                    value += self.data[at] if flag & same else -self.data[at]
                    at += 1
                elif not flag & same:
                    value += self.i16(at)
                    at += 2
                axis.append(value)
            axes.append(axis)
        points = [(x, y, flag & 1) for x, y, flag in zip(*axes, flags)]
        return [points[a:b] for a, b in zip([0] + [e + 1 for e in ends], [e + 1 for e in ends])]

    def glyph(self, char, size):
        """`char` at `size` pixels an em: its advance, and polygons about its origin."""
        key = (char, size)
        if key not in self.cache:
            index, scale = self.index(char), size / self.em
            hmtx = self.tables[b"hmtx"]
            advance = self.u16(hmtx + 4 * min(index, self.metrics - 1)) * scale
            polygons = [flat(c, scale) for c in self.outline(index) if len(c) > 2]
            self.cache[key] = advance, polygons
        return self.cache[key]

    def width(self, text, size):
        return sum(self.glyph(c, size)[0] for c in text)


def flat(contour, scale):
    """A contour of quadratic curves as a polygon, y down."""
    points = []
    for (x0, y0, on0), (x1, y1, on1) in zip(contour, contour[1:] + contour[:1]):
        points.append((x0, y0, on0))
        if not on0 and not on1:
            points.append(((x0 + x1) / 2, (y0 + y1) / 2, 1))
    first = next(i for i, p in enumerate(points) if p[2])
    points = points[first:] + points[: first + 1]
    out, i = [], 0
    while i + 1 < len(points):
        (x0, y0, _), (x1, y1, on) = points[i], points[i + 1]
        if on:
            out.append((x1 * scale, -y1 * scale))
            i += 1
            continue
        x2, y2, _ = points[i + 2]
        for step in (0.25, 0.5, 0.75, 1.0):
            a, b, c = (1 - step) ** 2, 2 * step * (1 - step), step**2
            out.append(((a * x0 + b * x1 + c * x2) * scale, -(a * y0 + b * y1 + c * y2) * scale))
        i += 2
    return out


class Canvas:
    def __init__(self, colour=None, rows=None):
        self.rows = rows or [bytearray(bytes(colour) * SIDE) for _ in range(SIDE)]

    def blend(self, x, y, colour, alpha):
        row = self.rows[y]
        for c in range(3):
            at = 3 * x + c
            row[at] = round(row[at] + (colour[c] - row[at]) * alpha)

    def rect(self, x, y, w, h, colour, alpha=1.0):
        for row in range(max(0, y), min(SIDE, y + h)):
            for col in range(max(0, x), min(SIDE, x + w)):
                self.blend(col, row, colour, alpha)

    def frame(self, x, y, w, h, colour):
        for box in ((x, y, w, 1), (x, y + h - 1, w, 1), (x, y, 1, h), (x + w - 1, y, 1, h)):
            self.rect(*box, colour)

    def fill(self, polygons, colour, dx=0.0, dy=0.0):
        """Fills by the non-zero rule, each pixel by its exact width on four lines."""
        ys = [y + dy for p in polygons for _, y in p]
        if not ys:
            return
        for row in range(max(0, math.floor(min(ys))), min(SIDE, math.ceil(max(ys)))):
            cover = {}
            for sub in range(4):
                line = row + (sub + 0.5) / 4 - dy
                cross = []
                for p in polygons:
                    for (x0, y0), (x1, y1) in zip(p, p[1:] + p[:1]):
                        if (y0 <= line) != (y1 <= line):
                            x = x0 + (line - y0) * (x1 - x0) / (y1 - y0) + dx
                            cross.append((x, 1 if y0 < y1 else -1))
                cross.sort()
                wind = 0
                for (a, turn), (b, _) in zip(cross, cross[1:]):
                    wind += turn
                    if wind == 0:
                        continue
                    for x in range(max(0, math.floor(a)), min(SIDE, math.ceil(b))):
                        part = min(b, x + 1) - max(a, x)
                        if part > 0:
                            cover[x] = cover.get(x, 0.0) + part / 4
            for x, alpha in cover.items():
                self.blend(x, row, colour, min(1.0, alpha))

    def text(self, font, size, x, y, text, colour):
        """Draws `text` with its baseline at `y`, and returns where it ends."""
        for char in text:
            advance, polygons = font.glyph(char, size)
            self.fill(polygons, colour, x, y)
            x += advance
        return x

    def line(self, x0, y0, x1, y1, width, colour):
        length = math.hypot(x1 - x0, y1 - y0) or 1.0
        nx, ny = -(y1 - y0) / length * width / 2, (x1 - x0) / length * width / 2
        ends = [(x0 + nx, y0 + ny), (x1 + nx, y1 + ny), (x1 - nx, y1 - ny), (x0 - nx, y0 - ny)]
        self.fill([ends], colour)

    def disc(self, x, y, r, colour, start=0.0, end=2 * math.pi):
        steps = max(8, int(r * (end - start)))
        arc = [start + (end - start) * i / steps for i in range(steps + 1)]
        points = [(x + r * math.cos(a), y + r * math.sin(a)) for a in arc]
        self.fill([[(x, y)] + points if end - start < 6.28 else points[:-1]], colour)

    def save(self, path):
        def chunk(kind, body):
            crc = zlib.crc32(kind + body)
            return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", crc)

        raw = b"".join(b"\0" + bytes(row) for row in self.rows)
        with open(path, "wb") as out:
            out.write(b"\x89PNG\r\n\x1a\n")
            out.write(chunk(b"IHDR", struct.pack(">IIBBBBB", SIDE, SIDE, 8, 2, 0, 0, 0)))
            out.write(chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def photograph(path):
    """The rows of a 512x512 non-interlaced 8-bit RGB PNG."""
    png, at, idat = open(path, "rb").read(), 8, b""
    while at < len(png):
        length, kind = struct.unpack(">I4s", png[at : at + 8])
        body = png[at + 8 : at + 8 + length]
        if kind == b"IHDR":
            assert struct.unpack(">IIBBBBB", body) == (SIDE, SIDE, 8, 2, 0, 0, 0), path
        elif kind == b"IDAT":
            idat += body
        at += 12 + length
    data, stride, above, rows = zlib.decompress(idat), SIDE * 3, bytearray(SIDE * 3), []
    for y in range(SIDE):
        start = y * (stride + 1)
        kind, row = data[start], bytearray(data[start + 1 : start + 1 + stride])
        for i in range(stride):
            a, c = (row[i - 3], above[i - 3]) if i >= 3 else (0, 0)
            b = above[i]
            paeth = min((abs(b - c), 0, a), (abs(a - c), 1, b), (abs(a + b - 2 * c), 2, c))[2]
            row[i] = (row[i] + (0, a, b, (a + b) // 2, paeth)[kind]) & 255
        rows.append(row)
        above = row
    return rows


def sentence(rng, words):
    return " ".join(rng.choice(WORDS) for _ in range(words)).capitalize() + "."


def page(rng, font, look):
    c = Canvas(look["back"])
    size, y = look["size"], 24 + look["size"] * 2
    c.text(font, size * 1.8, 28, y, sentence(rng, 3)[:-1], look["ink"])
    y += size * 2
    while y < SIDE - 16:
        x = 28.0
        for word in sentence(rng, rng.randint(25, 60)).split():
            if x + font.width(word, size) > SIDE - 28:
                x, y = 28.0, y + size * 1.45
                if y > SIDE - 16:
                    break
            x = c.text(font, size, x, y, word + " ", look["ink"])
        y += size * 2.3
    return c


def code(rng, mono, look):
    c = Canvas(look["back"])
    size = look["size"]
    c.rect(0, 0, 40, SIDE, look["panel"])
    for n in range(int((SIDE - 8) / (size * 1.5))):
        y = 8 + (n + 1) * size * 1.5
        c.text(mono, size, 10, y, f"{n + 1:3}"[-3:], look["dim"])
        x = 48 + size * 0.6 * 4 * rng.choice((0, 1, 1, 2, 2, 3))
        for token in rng.sample(WORDS, rng.randint(0, 6)):
            text = rng.choice((token, token + "()", '"' + token + '"', "{", "= " + token, token + ";"))
            x = c.text(mono, size, x, y, text + " ", rng.choice(look["accents"]))
    return c


def table(rng, font, look):
    c = Canvas(look["back"])
    size, row, columns = look["size"], int(look["size"] * 1.9), 5
    wide = SIDE // columns
    c.rect(0, 0, SIDE, row, look["panel"])
    for r in range(SIDE // row + 1):
        if r % 2 == 0 and r:
            c.rect(0, r * row, SIDE, row, look["stripe"])
        c.rect(0, r * row, SIDE, 1, look["dim"])
        for col in range(columns):
            number = f"{rng.uniform(0, 9999):.2f}"
            text = rng.choice(WORDS).capitalize() if r == 0 or col == 0 else number
            left = col * wide + (8 if col == 0 else wide - 8 - font.width(text, size))
            c.text(font, size, left, r * row + row * 0.7, text, look["ink"])
    for col in range(1, columns):
        c.rect(col * wide, 0, 1, SIDE, look["dim"])
    return c


def form(rng, font, look):
    c = Canvas(look["stripe"])
    size = look["size"]
    for y in range(36):
        shade = [round(v * (1 - y / 120)) for v in look["accents"][0]]
        c.rect(0, y, SIDE, 1, shade)
    c.text(font, size * 1.2, 14, 24, sentence(rng, 3)[:-1], (255, 255, 255))
    c.rect(0, 36, 130, SIDE - 36, look["panel"])
    for i in range(9):
        y = 56 + i * 34
        if i == 2:
            c.rect(6, y - 6, 118, 28, look["accents"][0])
        ink = (255, 255, 255) if i == 2 else look["ink"]
        c.text(font, size, 34, y + 13, rng.choice(WORDS).capitalize(), ink)
        c.disc(20, y + 8, 6, look["accents"][i % len(look["accents"])])
    for i in range(6):
        y = 60 + i * 62
        c.text(font, size, 150, y, sentence(rng, 2)[:-1], look["ink"])
        c.rect(150, y + 8, 330, 26, look["back"])
        c.frame(150, y + 8, 330, 26, look["dim"])
        c.text(font, size, 158, y + 26, sentence(rng, 4), look["dim"])
    for i, x in enumerate((290, 390)):
        c.rect(x, SIDE - 50, 90, 30, look["accents"][i])
        c.text(font, size, x + 22, SIDE - 30, rng.choice(("Apply", "Close", "Save")), (255, 255, 255))
    return c


def axes(rng, font, look):
    c = Canvas(look["back"])
    c.text(font, look["size"] * 1.4, 60, 32, sentence(rng, 4)[:-1], look["ink"])
    for i in range(7):
        y = 60 + i * 65
        c.rect(50, y, 440, 1, look["dim"] if i == 6 else look["stripe"])
        c.text(font, look["size"], 14, y + 5, str((6 - i) * 20), look["ink"])
    return c


def bars(rng, font, look):
    c = axes(rng, font, look)
    groups = rng.randint(5, 8)
    step = 430 // groups
    for g in range(groups):
        for s in range(2):
            height = rng.randint(40, 370)
            wide = (step - 12) // 2
            c.rect(58 + g * step + s * wide, 450 - height, wide - 2, height, look["accents"][s])
        c.text(font, look["size"], 62 + g * step, 470, rng.choice(WORDS)[:5], look["ink"])
    return c


def lines(rng, font, look):
    c = axes(rng, font, look)
    for colour in look["accents"][:3]:
        value, last = rng.uniform(100, 400), None
        for x in range(50, 491, 11):
            value = min(440, max(70, value + rng.gauss(0, 24)))
            if last:
                c.line(*last, x, value, 2.2, colour)
            last = x, value
    return c


def pie(rng, font, look):
    c = Canvas(look["back"])
    c.text(font, look["size"] * 1.4, 40, 36, sentence(rng, 4)[:-1], look["ink"])
    shares = [rng.uniform(0.5, 2) for _ in range(5)]
    angle = 0.0
    for i, share in enumerate(shares):
        turn = share / sum(shares) * 2 * math.pi
        colour = look["accents"][i % len(look["accents"])]
        c.disc(200, 270, 150, colour, angle, angle + turn)
        c.rect(390, 150 + i * 30, 16, 16, colour)
        c.text(font, look["size"], 414, 163 + i * 30, rng.choice(WORDS), look["ink"])
        angle += turn
    return c


def scatter(rng, font, look):
    c = axes(rng, font, look)
    for i in range(140):
        x = rng.uniform(56, 484)
        y = min(444, max(66, 440 - (x - 50) * 0.7 + rng.gauss(0, 50)))
        c.disc(x, y, 3.5, look["accents"][i % 3])
    return c


def caption(rng, font, look, photo):
    c = Canvas(rows=photo)
    c.rect(0, 400, SIDE, 112, look["back"], 0.85)
    c.text(font, 26, 20, 438, sentence(rng, 4)[:-1], look["ink"])
    c.text(font, 14, 20, 466, sentence(rng, 9), look["ink"])
    c.text(font, 14, 20, 488, sentence(rng, 9), look["ink"])
    return c


def outlined(rng, font, _look, photo):
    c = Canvas(rows=photo)
    for y in (62, 490):
        text = sentence(rng, 3)[:-1].upper()
        size = min(46, 46 * 470 / font.width(text, 46))
        x = (SIDE - font.width(text, size)) / 2
        for dx, dy in ((-2, 0), (2, 0), (0, -2), (0, 2), (-1.5, -1.5), (1.5, 1.5), (1.5, -1.5), (-1.5, 1.5)):
            c.text(font, size, x + dx, y + dy, text, (0, 0, 0))
        c.text(font, size, x, y, text, (255, 255, 255))
    return c


def player(rng, font, look, photo):
    c = Canvas(rows=photo)
    c.rect(0, 0, SIDE, 40, (0, 0, 0), 0.6)
    c.text(font, 16, 16, 26, sentence(rng, 4)[:-1], (255, 255, 255))
    c.rect(16, 468, 480, 4, (255, 255, 255), 0.5)
    c.rect(16, 468, 170, 4, look["accents"][0])
    c.disc(186, 470, 7, look["accents"][0])
    c.disc(256, 256, 34, (0, 0, 0))
    c.fill([[(246, 238), (246, 274), (276, 256)]], (255, 255, 255))
    c.text(font, 13, 16, 494, "3:07 / 9:42", (255, 255, 255))
    return c


def post(rng, font, look, photo):
    c = Canvas(rows=photo)
    c.rect(0, 0, SIDE, 64, look["back"])
    c.disc(32, 32, 20, look["accents"][1])
    c.text(font, 15, 62, 28, sentence(rng, 2)[:-1], look["ink"])
    c.text(font, 12, 62, 46, sentence(rng, 3), look["dim"])
    c.rect(0, 430, SIDE, 82, look["back"])
    for i, colour in enumerate(look["accents"][:3]):
        c.disc(30 + i * 40, 452, 11, colour)
    c.text(font, 13, 20, 482, sentence(rng, 10), look["ink"])
    c.text(font, 13, 20, 501, sentence(rng, 8), look["ink"])
    return c


LIGHT = dict(
    back=(255, 255, 255), ink=(33, 37, 41), dim=(134, 142, 150), panel=(233, 236, 239),
    stripe=(248, 249, 250), size=13,
    accents=[(28, 126, 214), (240, 62, 62), (55, 178, 77), (245, 159, 0), (112, 72, 232)],
)
DARK = dict(
    back=(30, 30, 46), ink=(205, 214, 244), dim=(127, 132, 156), panel=(24, 24, 37),
    stripe=(49, 50, 68), size=14,
    accents=[(137, 180, 250), (243, 139, 168), (166, 227, 161), (249, 226, 175), (203, 166, 247)],
)
SEPIA = dict(
    back=(253, 246, 227), ink=(88, 110, 117), dim=(147, 161, 161), panel=(238, 232, 213),
    stripe=(247, 240, 221), size=15,
    accents=[(38, 139, 210), (220, 50, 47), (133, 153, 0), (203, 75, 22), (108, 113, 196)],
)
BLACK = dict(
    back=(0, 0, 0), ink=(255, 255, 255), dim=(150, 150, 150), panel=(28, 28, 30),
    stripe=(18, 18, 20), size=12,
    accents=[(10, 132, 255), (255, 69, 58), (48, 209, 88), (255, 214, 10), (191, 90, 242)],
)

# kind, font, look: three pages of text, then one each.
SPLITS = {
    "tuning": ("DejaVuSans", "DejaVuSansMono", (LIGHT, DARK), 1036),
    "held-out": ("DejaVuSerif", "DejaVuSansMono-Bold", (SEPIA, BLACK), 6301),
}


def main(fonts, photos, out):
    for split, (sans, mono, looks, seed) in SPLITS.items():
        face, mono = (Font(os.path.join(fonts, name + ".ttf")) for name in (sans, mono))
        os.makedirs(os.path.join(out, split), exist_ok=True)
        big = dict(looks[0], size=looks[0]["size"] + 7)
        plain = [
            ("text-a", page, face, looks[0]),
            ("text-b", page, face, looks[1]),
            ("text-c", page, face, big),
            ("code", code, mono, looks[1]),
            ("table", table, face, looks[0]),
            ("form", form, face, looks[0]),
            ("bars", bars, face, looks[0]),
            ("lines", lines, face, looks[1]),
            ("pie", pie, face, looks[0]),
            ("scatter", scatter, face, looks[0]),
        ]
        for i, (name, draw, font, look) in enumerate(plain):
            draw(random.Random(seed + i), font, look).save(f"{out}/{split}/render-{name}.png")
        over = [("caption", caption), ("outlined", outlined), ("player", player), ("post", post)]
        for i, (name, draw) in enumerate(over):
            photo = photograph(f"{photos}/{split}/{i}.png")
            image = draw(random.Random(seed + 50 + i), face, looks[i % 2], photo)
            image.save(f"{out}/{split}/render-{name}.png")


if __name__ == "__main__":
    main(*sys.argv[1:])
