#!/usr/bin/env bash
# Experiment #1470: a better predictor for the LF image and the list of transforms. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1470 \
  'meridian:best+search=0.05+again' \
  'meridian:best+search=0.05+again+weighted'
