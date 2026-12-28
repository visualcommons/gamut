#!/usr/bin/env bash
# Experiment #1461: the finished stage M2 against libjxl, with the filters tried again. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1461 \
  'meridian:edge=3/4+chroma=search+longest=4+orders' \
  'meridian:smoothing+edge=3/4+chroma=search+longest=4+orders' \
  'meridian:edge=3/5+chroma=search+longest=4+orders' \
  'meridian:edge=3/7+chroma=search+longest=4+orders' \
  'libjxl-e7'
