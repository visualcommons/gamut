"""What the chosen multipliers cost in encode time: `time.py TIME.csv` prints, for each effort,

    effort,lambda,pairs,median_ratio,ci_lo,ci_hi

Each encode at the chosen multiplier is divided by the encode at the old one, 64, of the same round, image
and quality, which ran within seconds of it. The figure is the median of those ratios, with a 95% bootstrap
interval.
"""

import csv
import random
import statistics
import sys

SEED = 1403
RESAMPLES = 2000
OLD = "64"


def main(path):
    cpu = {}
    for row in csv.DictReader(open(path)):
        key = (row["effort"], row["round"], row["image"], row["quality"])
        cpu.setdefault(key, {})[row["lambda"]] = float(row["cpu_ms"])
    ratios = {}
    for (effort, *_), arms in cpu.items():
        (new,) = arms.keys() - {OLD}
        ratios.setdefault((effort, new), []).append(arms[new] / arms[OLD])
    print("effort,lambda,pairs,median_ratio,ci_lo,ci_hi")
    draw = random.Random(SEED)
    for (effort, new), found in ratios.items():
        medians = sorted(
            statistics.median(draw.choices(found, k=len(found))) for _ in range(RESAMPLES)
        )
        lo, hi = medians[RESAMPLES // 40], medians[-RESAMPLES // 40 - 1]
        middle = statistics.median(found)
        print(f"{effort},{new},{len(found)},{middle:.4f},{lo:.4f},{hi:.4f}")


if __name__ == "__main__":
    main(sys.argv[1])
