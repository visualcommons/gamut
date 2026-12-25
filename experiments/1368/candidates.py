#!/usr/bin/env python3
"""Codes the corpus with one candidate plan at a time; run.sh builds the encoder and calls this.

Writes one CSV row per image and candidate: the bytes and the CPU time of the whole process.
libwebp's dwebp decodes every file, which must give back the input.
"""

import csv
import itertools
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

WORK, OUT, JOBS = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])

# Transforms, `subtract green/predictor bits`: what the ladder's plans were picked from.
CANDIDATES = [
    f"{transforms}/{cache}/{search}"
    for transforms in ("1/0", "0/0", "1/2", "1/4", "1/5", "1/6", "0/5")
    for cache in ("0", "1", "off")
    for search in ("32/1", "128/3")
]
# The search alone: the chain length and the cost-model passes.
CANDIDATES += [
    f"{transforms}/0/{chain}/{passes}"
    for transforms in ("1/0", "1/4")
    for chain in (32, 128)
    for passes in (0, 1, 2, 3, 6)
]
# A palette codes only `windows95`.
PALETTES = [
    f"{order}/0/{cache}/{search}"
    for order in ("first", "ascending")
    for cache in ("0", "1", "off")
    for search in ("32/0", "32/1", "128/3")
]


def measure(job):
    pnm, candidate = job
    stem = OUT / f"{pnm.parent.name}-{pnm.stem}-{candidate.replace('/', '_')}"
    webp, back = stem.with_suffix(".webp"), stem.with_suffix(".pnm")
    # gamut reads no PAM, so an image with transparency goes in as the PNG it came from.
    source = pnm if pnm.suffix == ".ppm" else pnm.with_suffix(".png")
    command = [OUT / "gamut", "convert", source, webp, "-f", "-q", "--strip-metadata"]
    env = os.environ | {"GAMUT_CANDIDATE": candidate}
    if candidate == "spine":
        command += ["--webp-effort", "0"]
        env = os.environ
    child = subprocess.Popen(command, env=env)
    _, status, usage = os.wait4(child.pid, 0)
    child.returncode = os.waitstatus_to_exitcode(status)
    if child.returncode:
        sys.exit(f"{candidate} on {source} failed")
    layout = "-ppm" if pnm.suffix == ".ppm" else "-pam"
    dwebp = WORK / "libwebp" / "dwebp"
    subprocess.run([dwebp, "-quiet", webp, layout, "-o", back], check=True)
    if back.read_bytes() != pnm.read_bytes():
        sys.exit(f"{candidate} on {source}: the output does not decode to its input")
    size = webp.stat().st_size
    webp.unlink()
    back.unlink()
    cpu_ms = round((usage.ru_utime + usage.ru_stime) * 1000)
    return pnm.parent.name, pnm.stem, candidate, size, cpu_ms


images = sorted(itertools.chain(WORK.glob("kodak/*.p[pa]m"), WORK.glob("screen/*.p[pa]m")))
jobs = list(itertools.product(images, sorted({"spine", *CANDIDATES})))
jobs += itertools.product([WORK / "screen" / "windows95.ppm"], PALETTES)
with ThreadPoolExecutor(JOBS) as pool:
    rows = list(pool.map(measure, jobs))
with open(OUT / "candidates.csv", "w", newline="") as file:
    writer = csv.writer(file, lineterminator="\n")
    writer.writerow(["set", "image", "candidate", "bytes", "cpu_ms"])
    writer.writerows(sorted(rows))
