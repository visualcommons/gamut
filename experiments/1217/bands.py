"""Where on the curve a gain lies: `bands.py HELD_OUT.csv` prints, for each arm, effort, chroma format
and rung of the quality ladder, how many more bits the arm needs than its anchor for the score the
anchor reaches there, as

    arm,anchor,effort,chroma,quality,anchor_bpp,images,ssimulacra2_pct,psnr_pct

The change is the mean over the images, in percent, reading the arm's curve piecewise-linearly in log
rate, as `rd_harness::bd_rate` does. An image whose curves share no score there is left out. `images`
is how many the SSIMULACRA 2 column averages.
"""

import csv
import math
import sys
from collections import defaultdict

# What each arm is measured against: the defaults the technique before it left.
ANCHORS = {"qm": "base", "rdoq": "qm", "vaq": "rdoq", "lambda": "rdoq"}


def log_rate_at(curve, score):
    """The log rate at `score` on `curve`, a list of (score, log rate), or None outside it."""
    curve = sorted(curve)
    for (s0, r0), (s1, r1) in zip(curve, curve[1:]):
        if s0 <= score <= s1 and s0 < s1:
            return r0 + (r1 - r0) * (score - s0) / (s1 - s0)
    return None


def main(path):
    points = defaultdict(dict)
    for row in csv.DictReader(open(path)):
        key = (row["arm"], row["effort"], row["chroma"], row["image"])
        points[key][int(row["quality"])] = (
            math.log(float(row["bpp"])),
            float(row["bpp"]),
            {"ssimulacra2": float(row["ssimulacra2"]), "psnr": float(row["psnr_rgb"])},
        )
    print("arm,anchor,effort,chroma,quality,anchor_bpp,images,ssimulacra2_pct,psnr_pct")
    cells = sorted({(arm, effort, chroma) for arm, effort, chroma, _ in points if arm in ANCHORS})
    for arm, effort, chroma in cells:
        anchor = ANCHORS[arm]
        images = [k[3] for k in points if k[:3] == (arm, effort, chroma)]
        qualities = sorted(points[(arm, effort, chroma, images[0])])
        for quality in qualities:
            bpp, changes = [], {"ssimulacra2": [], "psnr": []}
            for image in images:
                log_rate, rate, scores = points[(anchor, effort, chroma, image)][quality]
                bpp.append(rate)
                test = points[(arm, effort, chroma, image)].values()
                for metric, found in changes.items():
                    at = log_rate_at([(p[2][metric], p[0]) for p in test], scores[metric])
                    if at is not None:
                        found.append(at - log_rate)
            means = [
                f"{100 * (math.exp(sum(v) / len(v)) - 1):.2f}" if v else ""
                for v in changes.values()
            ]
            print(
                f"{arm},{anchor},{effort},{chroma},{quality},{sum(bpp) / len(bpp):.3f},"
                f"{len(changes['ssimulacra2'])},{','.join(means)}"
            )


if __name__ == "__main__":
    main(sys.argv[1])
