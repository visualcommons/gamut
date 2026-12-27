"""What the curve costs in encode time: `time.py TIME.csv` prints, for each effort,

    effort,pairs,median_ratio,ci_lo,ci_hi

Each encode with the curve is divided by the encode without it of the same round, image and quality,
which ran within seconds of it. The figure is the median of those ratios, with a 95% bootstrap interval.
"""

import csv
import random
import statistics
import sys

SEED = 1402
RESAMPLES = 2000


def main(path):
    cpu = {}
    for row in csv.DictReader(open(path)):
        key = (row["effort"], row["round"], row["image"], row["quality"])
        cpu.setdefault(key, {})[row["arm"]] = float(row["cpu_ms"])
    ratios = {}
    for (effort, *_), arms in cpu.items():
        ratios.setdefault(effort, []).append(arms["curve"] / arms["off"])
    print("effort,pairs,median_ratio,ci_lo,ci_hi")
    draw = random.Random(SEED)
    for effort, found in ratios.items():
        medians = sorted(
            statistics.median(draw.choices(found, k=len(found))) for _ in range(RESAMPLES)
        )
        lo, hi = medians[RESAMPLES // 40], medians[-RESAMPLES // 40 - 1]
        print(f"{effort},{len(found)},{statistics.median(found):.4f},{lo:.4f},{hi:.4f}")


if __name__ == "__main__":
    main(sys.argv[1])
