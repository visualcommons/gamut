#!/usr/bin/env bash
# Experiment #1447: how far the wide-gamut photographs reach, and whether the source's colour space
# changes how encoders compare on them. record.pkl holds the plan, and RESULTS.md the verdict.
#
# Regenerates:
#   raw/reach.csv  -- how far every image of wide-gamut.tsv and of #1440 reaches (the lab's src/reach.rs)
#   raw/rd.csv     -- every encode of the tuning images, with its scores
#   raw/shift.csv  -- how far each BD-rate moves from sRGB to a wider space
#   run.pkl        -- where and on what this ran
#
# No encoder sees a held-out image. EXPERIMENT_JOBS (default 1) encodes run at once, at ~1.5 GB each.
# With 6 the run takes about 10 minutes once the masters of #1440 and #1447 are there. The `cpu_ms`
# of raw/rd.csv is not a timing: other work shares the machine.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1447
work=$PWD/target/experiments/1447
write_run=tooling/check-experiments/write-run.sh
export jobs="${EXPERIMENT_JOBS:-1}"

git diff --quiet HEAD -- crates tooling experiments/schema experiments/1440/{corpus.tsv,fetch.sh,develop.sh} \
  "$exp"/{corpus.tsv,wide-gamut.tsv,run.sh,record.pkl} || {
  echo "refusing: the lab or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start 1447

for experiment in 1440 1447; do
  EXPERIMENT=$experiment experiments/1440/fetch.sh
  EXPERIMENT=$experiment experiments/1440/develop.sh
done

# The images of both corpora, by set, and the wide ones among them.
rm -rf "$work/all" "$work/wide"
mkdir -p "$work"/{all,wide}/{tuning,held-out} "$work/parts" "$exp/raw"
for experiment in 1440 1447; do
  for set in tuning held-out; do
    ln -s "$PWD/target/experiments/$experiment/corpus/masters/$set"/*.tif "$work/all/$set/"
  done
done
grep -v '^#' "$exp/wide-gamut.tsv" | while IFS=$'\t' read -r set _ image; do
  ln -s "$(readlink -e "$work/all/$set/$image.tif")" "$work/wide/$set/"
done

export lab=$PWD/tooling/meridian-lab/target/release/meridian-lab work
{
  "$lab" reach --dir "$work/all/tuning" --jobs "$jobs" | sed '1s/^/set,/; 1!s/^/tuning,/'
  "$lab" reach --dir "$work/all/held-out" --jobs "$jobs" | sed '1d; s/^/held-out,/'
} >"$exp/raw/reach.csv"

measure() {
  "$lab" measure --dir "$work/wide/tuning" --images <(echo "$1") --size 2048 --variant "$2" \
    --arm "$3" >"$work/parts/$1,$2,$3.csv"
}
export -f measure
rm -f "$work"/parts/*.csv
for image in "$work"/wide/tuning/*.tif; do
  for part in {srgb-8,p3-8,adobe-8}\ libjxl-e{7,5} {srgb-8,p3-8}\ jixel-slow; do
    echo "$(basename "$image" .tif) $part"
  done
done | xargs -P "$jobs" -L 1 bash -euc 'measure "$@"' measure
{
  head -qn 1 "$work"/parts/*.csv | sort -u
  tail -qn +2 "$work"/parts/*.csv
} >"$exp/raw/rd.csv"
"$lab" shift --anchor libjxl-e7 --from srgb-8 "$exp/raw/rd.csv" >"$exp/raw/shift.csv"

"$write_run" finish 1447 --lockfile tooling/meridian-lab/Cargo.lock --corpus experiments/1440/corpus.tsv \
  --corpus "$exp/corpus.tsv" --corpus "$exp/wide-gamut.tsv" \
  --tool "darktable=5.8.0, the project's x86_64 AppImage"
column -s, -t "$exp/raw/shift.csv"
