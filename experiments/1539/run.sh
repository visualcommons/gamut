#!/usr/bin/env bash
# Experiment #1539: why Meridian's search for coefficients loses to fixed thresholds, and whether one constant
# mends it. record.pkl holds the plan, and RESULTS.md the verdict.
#
# Two sets, neither of them experiment 1440's, whose raw files could not be downloaded:
#   small -- the 22 photographs of second.txt, the second of every two tuning photographs of experiment 1216.
#            The constant was chosen on the other 23.
#   large -- the 5 photographs of corpus.tsv, developed as in experiment 1440, at 2048 pixels
#
# Regenerates run.pkl and, in raw/, rd-{small,large}.csv with every encode and its scores, and
# compare-{small,large}.csv with the BD-rates against the settings that ship. EXPERIMENT_JOBS (default 1)
# encodes run at once, at up to ~1.5 GB each. `cpu_ms` is a timing only with 1 and an idle machine.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1539
work=$PWD/target/experiments/1539
jobs=${EXPERIMENT_JOBS:-1}
write_run=tooling/check-experiments/write-run.sh

git diff --quiet HEAD -- crates tooling experiments/schema experiments/1216/{corpus.tsv,fetch.sh} \
  experiments/1440/{fetch.sh,develop.sh} "$exp"/{run.sh,record.pkl,corpus.tsv,masters.sha256,second.txt} || {
  echo "refusing: the lab or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start 1539
experiments/1216/fetch.sh
EXPERIMENT=1539 experiments/1440/fetch.sh
# There is no held-out photograph, and without nullglob the script takes the pattern for a file's name.
env EXPERIMENT=1539 BASHOPTS=nullglob experiments/1440/develop.sh
# A copy, so that a later build cannot change what runs.
rm -rf "$work/lab"
mkdir -p "$work/lab" "$exp/raw"
cp tooling/meridian-lab/target/release/{meridian-lab,score} "$work/lab/"
lab=$work/lab/meridian-lab

arms=$(pkl eval -x 'plan.arms.keys.join(",")' "$exp/record.pkl")
anchor=$(pkl eval -x plan.baseline "$exp/record.pkl")
measure() { # SET ARGS...
  local set=$1
  shift
  "$lab" measure --jobs "$jobs" --variant srgb-8 --arm "$arms" "$@" >"$exp/raw/rd-$set.csv"
  "$lab" compare --anchor "$anchor" "$exp/raw/rd-$set.csv" >"$exp/raw/compare-$set.csv"
}
measure small --dir target/experiments/1216/corpus/tuning --images "$exp/second.txt" --size full
measure large --dir "$work/corpus/masters/tuning" --size 2048

"$write_run" finish 1539 --lockfile tooling/meridian-lab/Cargo.lock \
  --corpus experiments/1216/corpus.tsv --corpus "$exp/corpus.tsv" \
  --tool "darktable=5.8.0, the project's x86_64 AppImage"
column -s, -t "$exp/raw/compare-small.csv"
column -s, -t "$exp/raw/compare-large.csv"
