#!/usr/bin/env bash
# Experiment #1462: stage M2 on the held-out photographs. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
export EXPERIMENT_SET=held-out
exec tooling/meridian-lab/experiment.sh 1462 \
  'libjxl-e7' \
  'meridian'
