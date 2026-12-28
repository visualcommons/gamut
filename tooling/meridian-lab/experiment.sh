#!/usr/bin/env bash
# What the run.sh of an experiment on Meridian does: measures arms on the 24 tuning photographs of
# experiment 1440, at 2048 pixels in 8-bit sRGB, and compares them with the first. With
# EXPERIMENT_SET=held-out it is the 16 held-out ones, which a stage may look at once.
#
#   tooling/meridian-lab/experiment.sh ISSUE BASELINE ARM...
#
# EXPERIMENT_LAB is another copy of this directory to measure with, for an experiment that patches it.
#
# Writes raw/rd.csv, raw/compare.csv and run.pkl of experiments/ISSUE. EXPERIMENT_JOBS (default 1)
# encodes run at once, at ~1.5 GB each. The `cpu_ms` is a timing only with 1 and an idle machine.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
issue=$1
shift
exp=experiments/$issue
work=$PWD/target/experiments/$issue
write_run=tooling/check-experiments/write-run.sh
lab_dir=${EXPERIMENT_LAB:-$PWD/tooling/meridian-lab}

git diff --quiet HEAD -- crates tooling experiments/schema experiments/1440/{corpus.tsv,fetch.sh,develop.sh} \
  "$exp"/{run.sh,record.pkl} || {
  echo "refusing: the lab or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start "$issue"
experiments/1440/fetch.sh
experiments/1440/develop.sh
cargo build --release --locked --quiet --manifest-path "$lab_dir/Cargo.toml"

export lab=$lab_dir/target/release/meridian-lab parts=$work/parts
export masters=$PWD/target/experiments/1440/corpus/masters/${EXPERIMENT_SET:-tuning}
rm -rf "$parts"
mkdir -p "$parts" "$exp/raw"
measure() {
  "$lab" measure --dir "$masters" --images <(echo "$1") --size 2048 --variant srgb-8 --arm "$2" \
    >"$parts/$1,${2//\//-}.csv"
}
export -f measure
for image in "$masters"/*.tif; do
  for arm in "$@"; do
    echo "$(basename "$image" .tif) $arm"
  done
done | xargs -P "${EXPERIMENT_JOBS:-1}" -L 1 bash -euc 'measure "$@"' measure
{
  head -qn 1 "$parts"/*.csv | sort -u
  tail -qn +2 "$parts"/*.csv
} >"$exp/raw/rd.csv"
"$lab" compare --anchor "$1" "$exp/raw/rd.csv" >"$exp/raw/compare.csv"

"$write_run" finish "$issue" --lockfile tooling/meridian-lab/Cargo.lock \
  --corpus experiments/1440/corpus.tsv --tool "darktable=5.8.0, the project's x86_64 AppImage"
column -s, -t "$exp/raw/compare.csv"
