"""The multiplier each effort preset gets, by a rule fixed before the sweep: `choose.py BD-RATE.csv`
reads the tuning rows and prints, for each effort,

    effort,lambda

with `lambda` in 1/64 of `q² / 1024`. A preset leaves 64 only for a multiplier that gains at least
MARGIN by SSIMULACRA 2 at both chroma formats and costs at most PSNR_LIMIT by PSNR at both. Of those it
takes the one with the lowest SSIMULACRA 2 BD-rate, averaged over the two formats. The margin is there
because the bar on the held-out set lets no preset or chroma format lose, and a mean over the tuning
photographs is uncertain by about that much.
"""

import csv
import sys

MARGIN = 0.5
PSNR_LIMIT = 2.0
DEFAULT = 64


def main(path):
    rates = {}
    for row in csv.DictReader(open(path)):
        if row["split"] == "tuning":
            arms = rates.setdefault(row["effort"], {})
            scores = arms.setdefault(int(row["lambda"]), {"ssimulacra2": [], "psnr_rgb": []})
            scores[row["metric"]].append(float(row["mean"]))
    print("effort,lambda")
    for effort, arms in rates.items():
        passing = {
            arm: sum(scores["ssimulacra2"])
            for arm, scores in arms.items()
            if max(scores["ssimulacra2"]) <= -MARGIN and max(scores["psnr_rgb"]) <= PSNR_LIMIT
        }
        print(f"{effort},{min(passing, key=passing.get, default=DEFAULT)}")


if __name__ == "__main__":
    main(sys.argv[1])
