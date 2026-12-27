"""`crop.py SIDE IN.png OUT.png`: the centre SIDE x SIDE samples of an 8-bit RGB PNG, for the arms that
measure what per-superblock syntax costs a small image."""

import struct
import sys
import zlib


def rows(data, width, height):
    """The unfiltered rows of a non-interlaced 8-bit RGB image."""
    stride, above = width * 3, bytearray(width * 3)
    for y in range(height):
        start = y * (stride + 1)
        kind, row = data[start], bytearray(data[start + 1 : start + 1 + stride])
        for i in range(stride):
            a = row[i - 3] if i >= 3 else 0
            b, c = above[i], above[i - 3] if i >= 3 else 0
            if kind == 1:
                row[i] = (row[i] + a) & 255
            elif kind == 2:
                row[i] = (row[i] + b) & 255
            elif kind == 3:
                row[i] = (row[i] + (a + b) // 2) & 255
            elif kind == 4:
                near = min((abs(b - c), 0, a), (abs(a - c), 1, b), (abs(a + b - 2 * c), 2, c))
                row[i] = (row[i] + near[2]) & 255
        yield row
        above = row


def main(side, source, target):
    png, at, idat = open(source, "rb").read(), 8, b""
    while at < len(png):
        length, kind = struct.unpack(">I4s", png[at : at + 8])
        body = png[at + 8 : at + 8 + length]
        if kind == b"IHDR":
            width, height, *form = struct.unpack(">IIBBBBB", body)
            assert form == [8, 2, 0, 0, 0], f"{source}: not a plain 8-bit RGB PNG"
        elif kind == b"IDAT":
            idat += body
        at += 12 + length
    x, y = (width - side) // 2, (height - side) // 2
    kept = list(rows(zlib.decompress(idat), width, height))[y : y + side]
    raw = b"".join(b"\0" + bytes(row[x * 3 : (x + side) * 3]) for row in kept)

    def chunk(kind, body):
        crc = zlib.crc32(kind + body)
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", crc)

    header = struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)
    with open(target, "wb") as out:
        out.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header))
        out.write(chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


if __name__ == "__main__":
    main(int(sys.argv[1]), sys.argv[2], sys.argv[3])
