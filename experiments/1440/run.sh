#!/usr/bin/env bash
# Experiment #1440: whether the wide-gamut corpus develops to the same samples twice, and how much of
# it lies outside sRGB. record.pkl holds the plan, and RESULTS.md the verdict. No encoder runs.
#
# Regenerates:
#   masters.sha256   -- the SHA-256 of each master's samples
#   raw/masters.csv  -- the digest of each master in both arms
#   raw/images.csv   -- per image and size, its dimensions, the share of pixels outside each colour
#                       space and the digest of every variant (columns in the lab's src/main.rs)
#   run.pkl          -- where and on what this ran
#
# EXPERIMENT_JOBS (default 1) images are described at once, at ~3 GB for the largest. The run takes
# about 10 minutes after the download and needs ~10 GB of disk.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1440
work=$PWD/target/experiments/1440
write_run=tooling/check-experiments/write-run.sh

git diff --quiet HEAD -- crates tooling experiments/schema \
  "$exp"/{corpus.tsv,fetch.sh,develop.sh,run.sh,record.pkl} || {
  echo "refusing: the lab or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start 1440

"$exp/fetch.sh"
# Whatever is there now came from another run.
rm -rf "$work/corpus/masters" "$work/again"
for pass in "4 $work/corpus/masters" "2 $work/again"; do
  read -r threads out <<<"$pass"
  # Unpinned: this run is what the pinned digests come from.
  UNPINNED=1 THREADS=$threads "$exp/develop.sh" "$out"
  cp "$work/masters.new" "$work/$(basename "$out").sha256"
done
mkdir -p "$exp/raw"
{
  echo "master,first,second"
  join -1 2 -2 2 <(sort -k 2 "$work/masters.sha256") <(sort -k 2 "$work/again.sha256") | tr ' ' ','
} >"$exp/raw/masters.csv"
[ "$(wc -l <"$exp/raw/masters.csv")" = 41 ] || { echo "refusing: not 40 masters" >&2; exit 1; }

lab=tooling/meridian-lab/target/release/meridian-lab
for set in tuning held-out; do
  "$lab" describe --dir "$work/corpus/masters/$set" --jobs "${EXPERIMENT_JOBS:-1}" |
    sed "1s/^/set,/; 1!s/^/$set,/" >"$work/$set.csv"
done
{ cat "$work/tuning.csv" && tail -n +2 "$work/held-out.csv"; } >"$exp/raw/images.csv"
cp "$work/masters.sha256" "$exp/masters.sha256"

"$write_run" finish 1440 --lockfile tooling/meridian-lab/Cargo.lock \
  --corpus "$exp/corpus.tsv" --tool "darktable=5.8.0, the project's x86_64 AppImage"

awk -F, 'NR > 1 { same += $2 == $3 } END { print same " of " NR - 1 " masters identical" }' \
  "$exp/raw/masters.csv"
awk -F, '$3 == "full" { n[$1]++; wide[$1] += $7 >= 1 }
  END { for (s in n) print s ": " wide[s] " of " n[s] " images have 1% or more visibly outside sRGB" }' \
  "$exp/raw/images.csv"
