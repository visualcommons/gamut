#!/usr/bin/env bash
# Experiment #1484: why jixel 0.6.0 pulls ahead of Meridian from its distance 1.4, and what closes the
# gap. record.pkl holds the plan, and RESULTS.md the verdict.
#
# The photographs are the 45 tuning and 21 held-out ones of experiment 1216, 8-bit sRGB and at most
# 576 pixels a side, not those of experiment 1440.
#
# Regenerates run.pkl and, in raw/:
#   rd-{tuning,held-out}.csv       -- every encode with its scores
#   rd-saturated.csv               -- those of saturated.txt with finer steps for fine chroma
#   compare-{tuning,held-out,saturated}.csv -- BD-rates against the settings that ship
#   gaps.csv                       -- how much larger Meridian's files are than jixel's, by jixel's distance
#   parts.csv                      -- the bytes of each part at equal SSIMULACRA 2, on the tuning set
#
# dissect.patch makes the decoder crate jxl 0.8.0 print the parts. EXPERIMENT_JOBS (default 1)
# encodes run at once, at ~0.3 GB each. It takes about half a CPU-hour.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1484
work=$PWD/target/experiments/1484
corpus=target/experiments/1216/corpus
jobs=${EXPERIMENT_JOBS:-1}
write_run=tooling/check-experiments/write-run.sh

git diff --quiet HEAD -- crates tooling experiments/schema experiments/1216/{corpus.tsv,fetch.sh} \
  "$exp"/{run.sh,split.py,dissect.patch,saturated.txt,record.pkl} || {
  echo "refusing: the lab or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start 1484
experiments/1216/fetch.sh
cargo build --release --locked --quiet --manifest-path tooling/meridian-lab/Cargo.toml
# A copy, so that a later build cannot change what runs.
rm -rf "$work/lab" "$work/jxl" "$work/streams"
mkdir -p "$work/lab" "$work/jxl" "$work/streams" "$exp/raw"
cp tooling/meridian-lab/target/release/{meridian-lab,score} "$work/lab/"
lab=$work/lab/meridian-lab

crate=b8379fc83d79477900c9aed78cb8370a556d834081bebcb771c6010381c4e230
curl -sfL --retry 3 -A experiment/1.0 -o "$work/jxl.crate" \
  https://static.crates.io/crates/jxl/jxl-0.8.0.crate
echo "$crate  $work/jxl.crate" | sha256sum --quiet -c -
tar -x -C "$work/jxl" --strip-components 1 -f "$work/jxl.crate"
git apply --directory="${work#"$PWD/"}/jxl" "$exp/dissect.patch"
cargo build --release --quiet --manifest-path "$work/jxl/Cargo.toml" --example dissect
dissect=$work/jxl/target/release/examples/dissect

best=meridian:best
together=$best+small+reach=1.5+b=3
arms=$best,$best+small,$best+reach=1.5,$best+b=3,$together,$together+x=4
# Meridian's curves go on beyond distance 2, for jixel's lower scores.
far=$(printf '%s+all=0.8,%s+all=0.56,' "$best" "$best" "$together" "$together" "$together+x=4" "$together+x=4")
measure() { # OUT ARGS...
  local out=$1
  shift
  "$lab" measure --jobs "$jobs" --size full --variant srgb-8 "$@" >"$out"
}
echo set,arm,metric,jixel_distance,images,larger_pct >"$exp/raw/gaps.csv"
for set in tuning held-out; do
  rd=$exp/raw/rd-$set.csv
  measure "$rd" --dir "$corpus/$set" --arm "$arms,jixel-slow"
  "$lab" compare --anchor "$best" "$rd" >"$exp/raw/compare-$set.csv"
  measure "$work/far.csv" --dir "$corpus/$set" --arm "${far%,}" --distances 2
  measure "$work/more.csv" --dir "$corpus/$set" --arm jixel-slow --distances 1.2,1.3,1.7
  { cat "$rd" && tail -qn +2 "$work/far.csv" "$work/more.csv"; } >"$work/$set.csv"
  python3 -I "$exp/split.py" gaps "$set" "$work/$set.csv" >>"$exp/raw/gaps.csv"
done
measure "$exp/raw/rd-saturated.csv" --dir "$corpus/tuning" --images "$exp/saturated.txt" \
  --arm "$best,$best+s002=-0.524+s003=-0.464+s004=-0.148+s005=0.422+s022=0.283+s023=0.304+s024=0.202+s025=-0.024"
"$lab" compare --anchor "$best" "$exp/raw/rd-saturated.csv" >"$exp/raw/compare-saturated.csv"
{
  echo jixel_distance,images,part,jixel,meridian,difference_pct_of_file
  python3 -I "$exp/split.py" parts "$lab" "$dissect" "$corpus/tuning" "$work/tuning.csv" "$work/streams"
} >"$exp/raw/parts.csv"

"$write_run" finish 1484 --lockfile tooling/meridian-lab/Cargo.lock \
  --corpus experiments/1216/corpus.tsv --tool "jxl=0.8.0, patched by dissect.patch"
column -s, -t "$exp/raw/compare-held-out.csv"
