#!/usr/bin/env python3
"""Measures gamut against cwebp for experiment #1210; run.sh builds the tools and calls this.

Both encoders read the same file: a binary PPM made from the corpus PNG by the decoder below, or,
for an image with transparency, a PAM for cwebp and the PNG itself for gamut, which reads no PAM.
libwebp's dwebp decodes every output. A lossless one must come back byte for byte, or the run stops;
a near-lossless one is scored by PSNR and by its largest error over the colour samples.
"""

import argparse
import collections
import csv
import itertools
import math
import os
import subprocess
import sys
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

# Setting -> the flags of `gamut convert` and of `cwebp`. `-exact` matches gamut's lossless default,
# which keeps the colour under transparent pixels; cwebp drops it unless told not to. The
# near-lossless settings leave it out, because under it cwebp codes a predicted image exactly.
SETTINGS = {
    **{
        f"m{m}": (["--webp-effort", str(m)], ["-lossless", "-m", str(m), "-exact"])
        for m in range(7)
    },
    "z9": (["--webp-lossless-preset", "9"], ["-lossless", "-z", "9", "-exact"]),
    **{
        f"nl{n}": (["--webp-near-lossless", str(n)], ["-near_lossless", str(n)])
        for n in (80, 60, 40, 20)
    },
}


def paeth(a, b, c):
    pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
    return a if pa <= pb and pa <= pc else b if pb <= pc else c


def read_png(path):
    """(width, height, channels, samples) of a non-interlaced PNG of 8-bit RGB(A) or a palette."""
    data = path.read_bytes()
    pos, idat, palette = 8, b"", None
    while pos < len(data):
        length = int.from_bytes(data[pos : pos + 4], "big")
        kind, body = data[pos + 4 : pos + 8], data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height = (int.from_bytes(body[i : i + 4], "big") for i in (0, 4))
            depth, colour, interlace = body[8], body[9], body[12]
        elif kind == b"PLTE":
            palette = [body[i : i + 3] for i in range(0, length, 3)]
        elif kind == b"tRNS":
            sys.exit(f"{path}: tRNS is not supported")
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    if interlace or (depth, colour) not in {(8, 2), (8, 6), (1, 3), (2, 3), (4, 3), (8, 3)}:
        sys.exit(f"{path}: unsupported PNG layout")
    bits = depth * {2: 3, 3: 1, 6: 4}[colour]
    stride, bpp = (width * bits + 7) // 8, max(bits // 8, 1)
    raw, out, prior = zlib.decompress(idat), bytearray(), bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        method, row = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride if method else 0):
            a = row[i - bpp] if i >= bpp else 0
            b = prior[i]
            c = prior[i - bpp] if i >= bpp else 0
            row[i] = (row[i] + (a, b, (a + b) // 2, paeth(a, b, c))[method - 1]) & 255
        prior = row
        if palette:
            mask = (1 << depth) - 1
            for x in range(width):
                shift = 8 - depth - x * depth % 8
                out += palette[row[x * depth // 8] >> shift & mask]
        else:
            out += row
    return width, height, 4 if colour == 6 else 3, bytes(out)


def write_pnm(path, width, height, channels, samples):
    if channels == 3:
        header = f"P6\n{width} {height}\n255\n"
    else:
        header = (
            f"P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\n"
            "TUPLTYPE RGB_ALPHA\nENDHDR\n"
        )
    path.write_bytes(header.encode() + samples)


def prepare(work, group, name):
    """Converts one corpus PNG and returns its record."""
    png = work / group / name
    width, height, channels, samples = read_png(png)
    if channels == 4 and samples[3::4].count(255) == width * height:
        opaque = bytearray(width * height * 3)
        for c in range(3):
            opaque[c::3] = samples[c::4]
        channels, samples = 3, bytes(opaque)
    pnm = png.with_suffix(".ppm" if channels == 3 else ".pam")
    write_pnm(pnm, width, height, channels, samples)
    return {
        "set": group,
        "image": png.stem,
        "width": width,
        "height": height,
        "colours": len(set(zip(*(samples[c::channels] for c in range(channels))))),
        "transparent": channels == 4,
        "png": png,
        "pnm": pnm,
        "channels": channels,
        "samples": samples,
    }


def cpu_seconds(command):
    """Runs `command` and returns the user and system CPU time it took."""
    child = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    errors = child.stderr.read()
    child.stderr.close()
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode:
        sys.exit(f"{command}: {errors.decode(errors='replace')}")
    return usage.ru_utime + usage.ru_stime


def distortion(reference, decoded, channels):
    """PSNR in dB and the largest error over the visible colour samples, and whether alpha is exact."""
    alpha = reference[3::4] if channels == 4 else None
    alpha_exact = alpha is None or alpha == decoded[3::4]
    pairs = collections.Counter()
    for c in range(3):
        samples = zip(reference[c::channels], decoded[c::channels])
        pairs.update(samples if alpha is None else itertools.compress(samples, alpha))
    squared = sum(n * (a - b) ** 2 for (a, b), n in pairs.items())
    largest = max(abs(a - b) for a, b in pairs)
    count = pairs.total()
    psnr = 10 * math.log10(255**2 * count / squared) if squared else math.inf
    return psnr, largest, alpha_exact


def measure(args, image, setting, encoder):
    gamut_flags, cwebp_flags = SETTINGS[setting]
    stem = args.work / f"{image['set']}-{image['image']}-{setting}-{encoder}"
    webp, back = stem.with_suffix(".webp"), stem.with_suffix(".pnm")
    if encoder == "gamut":
        source = image["png"] if image["transparent"] else image["pnm"]
        command = [args.gamut, "convert", source, webp, "-f", "-q", "--strip-metadata"]
        command += gamut_flags
    else:
        command = [args.cwebp, "-quiet", *cwebp_flags, image["pnm"], "-o", webp]
    seconds = cpu_seconds(command)
    layout = "-pam" if image["transparent"] else "-ppm"
    subprocess.run([args.dwebp, "-quiet", webp, layout, "-o", back], check=True)
    size, decoded = webp.stat().st_size, back.read_bytes()
    decoded = decoded[len(decoded) - len(image["samples"]) :]
    webp.unlink()
    back.unlink()
    psnr, largest, alpha_exact = math.inf, 0, True
    if decoded != image["samples"]:
        if not setting.startswith("nl"):
            sys.exit(f"{command}: the lossless output does not decode to its input")
        psnr, largest, alpha_exact = distortion(image["samples"], decoded, image["channels"])
    return {
        "set": image["set"],
        "image": image["image"],
        "setting": setting,
        "encoder": encoder,
        "bytes": size,
        "cpu_ms": round(seconds * 1000),
        "psnr_db": f"{psnr:.2f}",
        "max_error": largest,
        "alpha_exact": alpha_exact,
    }


def write_csv(path, rows):
    with open(path, "w", newline="") as file:
        writer = csv.DictWriter(file, rows[0].keys(), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("corpus", "work", "out", "gamut", "cwebp", "dwebp"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--jobs", type=int, required=True)
    args = parser.parse_args()

    corpus = [
        line.split("\t")[:2]
        for line in args.corpus.read_text().splitlines()
        if not line.startswith("#")
    ]
    images = [prepare(args.work, group, name) for group, name in corpus]
    fields = ("set", "image", "width", "height", "colours", "transparent")
    write_csv(args.out / "images.csv", [{f: i[f] for f in fields} for i in images])

    work = [
        (args, image, setting, encoder)
        for image in images
        for setting in SETTINGS
        for encoder in ("gamut", "cwebp")
    ]
    with ThreadPoolExecutor(args.jobs) as pool:
        rows = list(pool.map(lambda job: measure(*job), work))
    write_csv(args.out / "measurements.csv", rows)

    by_key = {(r["set"], r["image"], r["setting"], r["encoder"]): r for r in rows}
    ratios = []
    for image in images:
        row = {"set": image["set"], "image": image["image"]}
        for setting in SETTINGS:
            gamut, cwebp = (
                by_key[image["set"], image["image"], setting, e]["bytes"]
                for e in ("gamut", "cwebp")
            )
            row[setting] = f"{gamut / cwebp:.4f}"
        ratios.append(row)
    write_csv(args.out / "ratios.csv", ratios)

    summary = []
    for group in dict.fromkeys(i["set"] for i in images):
        names = [i["image"] for i in images if i["set"] == group]
        for setting in SETTINGS:
            gamut, cwebp = (
                [by_key[group, n, setting, e] for n in names] for e in ("gamut", "cwebp")
            )
            each = [g["bytes"] / c["bytes"] for g, c in zip(gamut, cwebp)]
            summary.append(
                {
                    "set": group,
                    "setting": setting,
                    "gamut_bytes": sum(g["bytes"] for g in gamut),
                    "cwebp_bytes": sum(c["bytes"] for c in cwebp),
                    "total_ratio": f"{sum(g['bytes'] for g in gamut) / sum(c['bytes'] for c in cwebp):.4f}",
                    "geomean_ratio": f"{math.exp(sum(map(math.log, each)) / len(each)):.4f}",
                    "min_ratio": f"{min(each):.4f}",
                    "max_ratio": f"{max(each):.4f}",
                    "gamut_cpu_ms": sum(g["cpu_ms"] for g in gamut),
                    "cwebp_cpu_ms": sum(c["cpu_ms"] for c in cwebp),
                }
            )
    write_csv(args.out / "summary.csv", summary)
    for row in summary:
        print(*row.values(), sep="\t")


if __name__ == "__main__":
    main()
