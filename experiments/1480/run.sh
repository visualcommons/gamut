#!/usr/bin/env bash
# Experiment #1480: whether constants fitted together on squares hold on whole photographs. record.pkl
# holds the plan, and RESULTS.md the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. It takes about 10 minutes with EXPERIMENT_JOBS=8, at ~1.5 GB each.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1480 meridian:gate2 meridian libjxl-e7 jixel-slow
