"""`ppm.py IN.png OUT.ppm`: an 8-bit RGB PNG as a binary PPM, which the arm reads without a PNG decoder."""

import pathlib
import struct
import sys
import zlib

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "1217"))
from crop import rows  # noqa: E402


def main(source, target):
    png, at, idat = pathlib.Path(source).read_bytes(), 8, b""
    while at < len(png):
        length, kind = struct.unpack(">I4s", png[at : at + 8])
        body = png[at + 8 : at + 8 + length]
        if kind == b"IHDR":
            width, height, *form = struct.unpack(">IIBBBBB", body)
            assert form == [8, 2, 0, 0, 0], f"{source}: not a plain 8-bit RGB PNG"
        elif kind == b"IDAT":
            idat += body
        at += 12 + length
    with open(target, "wb") as out:
        out.write(b"P6\n%d %d\n255\n" % (width, height))
        out.writelines(rows(zlib.decompress(idat), width, height))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
