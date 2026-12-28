#!/usr/bin/env bash
# Experiment #1452: which masking model sets the quantisation of each block. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1452 \
  'meridian:edge=3/4' \
  'meridian:edge=3/4+masking=libjxl' \
  'meridian:edge=3/4+masking=0.1' \
  'meridian:edge=3/4+masking=0.2' \
  'meridian:edge=3/4+masking=-0.1'
