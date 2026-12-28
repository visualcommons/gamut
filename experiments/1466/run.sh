#!/usr/bin/env bash
# Experiment #1466: 64 × 64 and the small transforms. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1466 \
  'meridian:best+search=0.05+again+weighted' \
  'meridian:best+search=0.05+again+weighted+longest=8' \
  'meridian:best+search=0.05+again+weighted+small' \
  'meridian:best+search=0.05+again+weighted+small+longest=8'
