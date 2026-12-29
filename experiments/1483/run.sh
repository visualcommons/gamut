#!/usr/bin/env bash
# Experiment #1483: Meridian with fitted constants on the held-out photographs, in every colour space. record.pkl
# holds the plan, and RESULTS.md the verdict.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS (default 1) encodes at 2048 pixels run at once, at ~1.5 GB each.
# Those at full size run after them: FULL_JOBS (default 1) at up to ~9 GB each, and the largest alone at
# ~16 GB. Each waits until that much memory is free and 4 GB besides. The `cpu_ms` is no timing.
#
# A run that was stopped goes on where it was, if HEAD is the same.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1483
work=$PWD/target/experiments/1483
write_run=tooling/check-experiments/write-run.sh

git diff --quiet HEAD -- crates tooling experiments/schema experiments/1440/{corpus.tsv,fetch.sh,develop.sh} \
  experiments/1447/{corpus.tsv,wide-gamut.tsv,raw/reach.csv} "$exp"/{run.sh,record.pkl} || {
  echo "refusing: the lab or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start 1483
for experiment in 1440 1447; do
  EXPERIMENT=$experiment experiments/1440/fetch.sh
  EXPERIMENT=$experiment experiments/1440/develop.sh
done
cargo build --release --locked --quiet --manifest-path tooling/meridian-lab/Cargo.toml

# One directory for each set: #1440's held-out images, those of the wide set, and those of them of which
# 1% of the pixels reach halfway to the edge of Adobe RGB.
rm -rf "${work:?}"/{srgb,p3,adobe}
[[ $(cat "$work/parts/.head" 2>/dev/null) == "$(git rev-parse HEAD)" ]] || rm -rf "${work:?}/parts"
mkdir -p "$work"/{srgb,p3,adobe,parts} "$exp/raw"
git rev-parse HEAD >"$work/parts/.head"
masters=$PWD/target/experiments
ln -s "$masters"/1440/corpus/masters/held-out/*.tif "$work/srgb/"
while IFS=$'\t' read -r set experiment image; do
  [[ $set == held-out ]] || continue
  ln -s "$masters/$experiment/corpus/masters/held-out/$image.tif" "$work/p3/"
done <experiments/1447/wide-gamut.tsv
awk -F, 'NR == 1 { for (i = 1; i <= NF; i++) if ($i == "adobe_halfway_pct") c = i; next }
  $1 == "held-out" && $c >= 1 { print $2 }' experiments/1447/raw/reach.csv |
  while read -r image; do ln -s "$(readlink -e "$work/p3/$image.tif")" "$work/adobe/"; done

export lab=$PWD/tooling/meridian-lab/target/release/meridian-lab work
measure() {
  local part="$work/parts/$2,$3,$4,${5//\//-}.csv" need=1500 free
  [[ ! -e $part ]] || return 0
  # A pixel is 6 bytes of the master and takes ~370 to score, in MB here.
  [[ $3 != full ]] || need=$(($(stat -Lc %s "$work/$1/$2.tif") * 370 / 6000000))
  while free=$(awk '/^MemAvailable/ { print int($2 / 1000) }' /proc/meminfo) && ((free < need + 4000)); do
    sleep "$((2 + RANDOM % 5))"
  done
  "$lab" measure --dir "$work/$1" --images <(echo "$2") --size "$3" --variant "$4" --arm "$5" >"$part.new"
  mv "$part.new" "$part"
}
export -f measure
# The encodes of a set, a size and a variant, the smallest images first, with one more arm if named.
cells() {
  find -L "$work/$1" -name '*.tif' -printf '%s %f\n' | sort -n | while read -r _ image; do
    for arm in libjxl-e7 meridian ${4:-}; do
      echo "$1 ${image%.tif} $2 $3 $arm"
    done
  done
}
run() { xargs -P "$1" -L 1 bash -euc 'measure "$@"' measure; }
{
  cells srgb 2048 srgb-8 jixel-slow
  for bits in 8 16; do
    cells p3 2048 "p3-$bits"
    cells adobe 2048 "adobe-$bits"
  done
} | run "${EXPERIMENT_JOBS:-1}"
cells srgb full srgb-8 | head -n -3 | run "${FULL_JOBS:-1}"
cells srgb full srgb-8 | tail -n 3 | run 1

{
  head -qn 1 "$work"/parts/*.csv | sort -u
  tail -qn +2 "$work"/parts/*.csv
} >"$exp/raw/rd.csv"
"$lab" compare --anchor libjxl-e7 "$exp/raw/rd.csv" >"$exp/raw/compare.csv"
"$write_run" finish 1483 --lockfile tooling/meridian-lab/Cargo.lock --corpus experiments/1440/corpus.tsv \
  --corpus experiments/1447/corpus.tsv --corpus experiments/1447/wide-gamut.tsv \
  --tool "darktable=5.8.0, the project's x86_64 AppImage"
column -s, -t "$exp/raw/compare.csv"
