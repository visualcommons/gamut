"""Where files of jixel and of Meridian differ at equal SSIMULACRA 2, and how the gap grows with distance.

`split.py gaps SET RD.csv` prints how much larger the files of each arm of Meridian are than jixel's at
the score of each of jixel's distances: per image, then the geometric mean. `split.py parts LAB DISSECT DIR
RD.csv WORK` codes each image with both encoders at such a score and splits the files. Standard library only.

An arm is also measured at `+all=A`, which makes its steps coarser than distance 2 allows; its curve takes
those as further distances.
"""

import bisect
import collections
import concurrent.futures
import csv
import math
import os
import subprocess
import sys

JIXEL = "jixel-slow"
BEST = "meridian:best"
# `Balance::all` of the constants that ship.
ALL = 1.12
METRICS = {"ssimulacra2": 1.0, "butteraugli": -1.0, "cvvdp": 1.0}


def curves(path):
    """For each arm and image the points of its curve: distance, log of bytes, and each metric, higher better."""
    found = collections.defaultdict(list)
    with open(path) as file:
        for row in csv.DictReader(file):
            arm, _, coarser = row["arm"].partition("+all=")
            distance = float(row["distance"]) * (ALL / float(coarser) if coarser else 1.0)
            scores = {metric: sign * float(row[metric]) for metric, sign in METRICS.items()}
            found[arm, row["image"]].append((distance, math.log(int(row["bytes"])), scores))
    return {key: sorted(points, key=lambda p: p[0]) for key, points in found.items()}


def at_score(points, metric, score):
    """The distance and the log of bytes at which a curve has `score`, or None if it never has."""
    points = sorted(points, key=lambda p: p[2][metric])
    place = bisect.bisect_left([p[2][metric] for p in points], score)
    if place == 0 or place == len(points):
        return None
    (d0, b0, s0), (d1, b1, s1) = points[place - 1], points[place]
    part = (score - s0[metric]) / (s1[metric] - s0[metric])
    return d0 + part * (d1 - d0), b0 + part * (b1 - b0)


def gaps(name, path):
    found = curves(path)
    for arm in sorted({arm for arm, _ in found if arm != JIXEL}):
        for metric in METRICS:
            logs = collections.defaultdict(list)
            for (of, image), points in found.items():
                if of != JIXEL:
                    continue
                for distance, size, scores in points:
                    equal = at_score(found[arm, image], metric, scores[metric])
                    logs[distance] += [equal[1] - size] if equal else []
            # A distance at which no curve reaches the score has no gap to state.
            for distance, all_logs in sorted((d, known) for d, known in logs.items() if known):
                gap = 100 * (math.exp(sum(all_logs) / len(all_logs)) - 1)
                print(f"{name},{arm},{metric},{distance:g},{len(all_logs)},{gap:.2f}")


def dissect(lab, tool, images, work, image, arm, distance):
    """Codes the image and returns the bytes of each part, and the blocks in each kind of transform."""
    wanted = f"{work}/{image},{arm}.list"
    with open(wanted, "w") as file:
        file.write(image)
    command = [lab, "encode", "--dir", images, "--out", work, "--images", wanted, "--arm", arm]
    command += ["--distances", f"{distance:.5f}", "--size", "full", "--variant", "srgb-8"]
    stream = subprocess.run(command, capture_output=True, text=True, check=True).stdout.split(" ", 1)[1].strip()
    lines = subprocess.run([tool, stream], capture_output=True, text=True, check=True).stdout.splitlines()
    parts, kinds = collections.Counter(), collections.Counter()
    for name, *values in (line.split(",") for line in lines):
        if name == "bytes":
            parts["all"] += int(values[0])
        elif name == "hf":
            kind, channel, blocks, bits, nonzero = map(int, values)
            parts["hf_" + "xyb"[channel]] += bits / 8
            parts["nonzero_" + "xyb"[channel]] += nonzero
            kinds[kind] += blocks if channel == 1 else 0
        elif name != "x_factor":
            parts[name] += int(values[0]) / 8
    return parts, kinds


def parts(lab, tool, images, path, work):
    found = curves(path)
    for wanted in (0.5, 1.0, 1.4, 2.0):
        jobs = []
        for (arm, image), points in sorted(found.items()):
            scores = [s for d, _, s in points if d == wanted]
            if arm == JIXEL and scores:
                equal = at_score(found[BEST, image], "ssimulacra2", scores[0]["ssimulacra2"])
                if equal:
                    jobs.append((image, equal[0]))

        def both(job):
            image, distance = job
            # Beyond the encoder's range the steps grow in its place.
            within = min(distance, 2.0)
            mine = f"{BEST}+all={ALL * within / distance:.5f}"
            return [
                dissect(lab, tool, images, work, image, arm, at)
                for arm, at in ((JIXEL, wanted), (mine, within))
            ]

        with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("EXPERIMENT_JOBS", "1"))) as pool:
            pairs = list(pool.map(both, jobs))
        sums = [sum((pair[side][0] for pair in pairs), collections.Counter()) for side in (0, 1)]
        kinds = [sum((pair[side][1] for pair in pairs), collections.Counter()) for side in (0, 1)]
        for part in sorted(sums[0] | sums[1]):
            a, b = (side[part] for side in sums)
            share = "" if part.startswith("nonzero") else f"{100 * (b - a) / sums[0]['all']:.2f}"
            print(f"{wanted:g},{len(pairs)},{part},{a / len(pairs):.0f},{b / len(pairs):.0f},{share}")
        for kind in sorted(kinds[0] | kinds[1]):
            a, b = (100 * side[kind] / side.total() for side in kinds)
            print(f"{wanted:g},{len(pairs)},blocks_pct_kind_{kind},{a:.2f},{b:.2f},")


if __name__ == "__main__":
    {"gaps": gaps, "parts": parts}[sys.argv[1]](*sys.argv[2:])
