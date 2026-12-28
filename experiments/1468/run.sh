#!/usr/bin/env bash
# Experiment #1468: the balance of LF, X and B. record.pkl holds the plan, and RESULTS.md
# the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exec tooling/meridian-lab/experiment.sh 1468 \
  'meridian:best+search=0.05+again' \
  'meridian:best+search=0.05+again+lf=1.2' \
  'meridian:best+search=0.05+again+lf=1.4' \
  'meridian:best+search=0.05+again+lf=1.8' \
  'meridian:best+search=0.05+again+lf=1.4+x=2' \
  'meridian:best+search=0.05+again+lf=1.4+b=1' \
  'meridian:best+search=0.05+again+lf=1.8+x=2+b=1'
