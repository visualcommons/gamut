#!/usr/bin/env bash
# Experiment #1453: how to fit chroma from luma. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1453 \
  'meridian:edge=3/4' \
  'meridian:edge=3/4+chroma=squares' \
  'meridian:edge=3/4+chroma=search'
