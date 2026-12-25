#!/usr/bin/env python3
"""Measures cwebp and each near-lossless rule for experiment #1369; run.sh calls this with the work
directory of experiment #1210, the output directory and the number of jobs."""

import argparse
import csv
import math
import os
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).parent.parent / "1210"))
import measure  # noqa: E402

STRENGTHS = [s for s in measure.SETTINGS if s.startswith("nl")]
# What rules.patch reads from GAMUT_NEAR_LOSSLESS_RULE. The first two change the step of a predicted
# pixel, `three` too, and the last also rounds the image by that step where there is no predictor.
RULES = {
    "uniform": "2^bits for every pixel",
    "flat": "as shipped, without the step of 2 at 2 bits",
    "three": "as shipped, with the step of 2 at every strength",
    "contrast": "libwebp's: 2^bits, halved until under the largest difference",
    "contrast-all": "`contrast`, with or without a predictor",
}


def main():
    work, out, jobs = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
    corpus = Path("experiments/1210/corpus.tsv").read_text().splitlines()
    images = [
        measure.prepare(work, *line.split("\t")[:2]) for line in corpus if line[0] != "#"
    ]
    rows = []
    for encoder in ("cwebp", "gamut", *RULES):
        os.environ["GAMUT_NEAR_LOSSLESS_RULE"] = encoder
        args = argparse.Namespace(
            work=out,
            cwebp=work / "libwebp/cwebp",
            dwebp=work / "libwebp/dwebp",
            gamut=out / ("gamut-rules" if encoder in RULES else "gamut"),
        )
        kind = "cwebp" if encoder == "cwebp" else "gamut"
        cases = [(args, image, s, kind) for image in images for s in STRENGTHS]
        with ThreadPoolExecutor(jobs) as pool:
            measured = list(pool.map(lambda case: measure.measure(*case), cases))
        for row in measured:
            del row["cpu_ms"]
            row["encoder"] = encoder
        rows += measured
    measure.write_csv(out / "measurements.csv", rows)

    summary = []
    for group in dict.fromkeys(i["set"] for i in images):
        for strength in STRENGTHS:
            cell = [r for r in rows if (r["set"], r["setting"]) == (group, strength)]
            cwebp = sum(r["bytes"] for r in cell if r["encoder"] == "cwebp")
            for encoder in dict.fromkeys(r["encoder"] for r in cell):
                mine = [r for r in cell if r["encoder"] == encoder]
                changed = [p for p in (float(r["psnr_db"]) for r in mine) if p < math.inf]
                total = sum(r["bytes"] for r in mine)
                summary.append(
                    {
                        "set": group,
                        "setting": strength,
                        "encoder": encoder,
                        "bytes": total,
                        "ratio": f"{total / cwebp:.4f}",
                        "psnr_db": f"{sum(changed) / len(changed):.2f}",
                        "images_changed": len(changed),
                        "max_error": max(r["max_error"] for r in mine),
                        "alpha_exact": all(r["alpha_exact"] for r in mine),
                    }
                )
    measure.write_csv(out / "summary.csv", summary)
    with open(out / "summary.csv", newline="") as file:
        for row in csv.reader(file):
            print(*row, sep="\t")


if __name__ == "__main__":
    main()
