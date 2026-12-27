#!/usr/bin/env bash
# Experiment #1451: the edge-preserving filter at 0 to 3 passes. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1451 \
  'meridian:plain' \
  'meridian:edge=1/4' \
  'meridian:edge=2/4' \
  'meridian:edge=3/4' \
  'meridian:edge=1/2'
