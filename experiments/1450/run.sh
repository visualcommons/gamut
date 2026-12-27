#!/usr/bin/env bash
# Experiment #1450: whether Gaborish lowers the rate at distances 0.5 to 2. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1450 \
  'meridian:plain' \
  'meridian:smoothing'
