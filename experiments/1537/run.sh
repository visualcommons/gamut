#!/usr/bin/env bash
# Experiment #1537: what shorter context maps save in Meridian's files. record.pkl holds the plan, and
# RESULTS.md the verdict.
#
# Regenerates raw/sizes.csv, the bytes of every file before and after the change; raw/summary.csv, their
# means; and run.pkl. Fails if any pair decodes to different pixels. EXPERIMENT_JOBS (default 1) images
# are coded at once. Takes about ten minutes with 8, most of them to build.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
# The commit of master the change is measured against.
before=5099e51f31a17a6bbd71dc009ac3069996ecf75a
exp=experiments/1537
work=$PWD/target/experiments/1537
jobs=${EXPERIMENT_JOBS:-1}
write_run=tooling/check-experiments/write-run.sh

git diff --quiet HEAD -- crates Cargo.lock tooling experiments/schema experiments/1216/{corpus.tsv,fetch.sh} \
  "$exp"/{run.sh,record.pkl,corpus.tsv} || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
"$write_run" start 1537
experiments/1216/fetch.sh
mkdir -p "$work/large" "$exp/raw"
cargo build --release --locked --quiet -p gamut-cli
gamut=$PWD/target/release/gamut
grep -v '^#' "$exp/corpus.tsv" | while IFS=$'\t' read -r _ name hash url; do
  file=$work/$name
  [ -f "$file" ] || curl -sfL --retry 3 -A corpus-fetch/1.0 -o "$file" "$url"
  echo "$hash  $file" | sha256sum --quiet -c -
  [ -f "$work/large/${name%.*}.png" ] || "$gamut" convert "$file" "$work/large/${name%.*}.png" >/dev/null
done

# The same lab, built from both commits.
rm -rf "${work:?}"/{before,after,streams}
# `git archive` would leave out tooling/.
GIT_INDEX_FILE=$work/index git read-tree "$before"
GIT_INDEX_FILE=$work/index git checkout-index --all --prefix="$work/before/"
build() { cargo build --release --locked --quiet --manifest-path "$1/tooling/meridian-lab/Cargo.toml" --target-dir "$2"; }
build "$work/before" "$work/build-before"
build . "$work/build-after"

corpus=$PWD/target/experiments/1216/corpus
for set in tuning held-out large; do
  dir=$corpus/$set
  [ "$set" != large ] || dir=$work/large
  for arm in before after; do
    mkdir -p "$work/streams/$set/$arm"
    "$work/build-$arm/release/meridian-lab" encode --dir "$dir" --out "$work/streams/$set/$arm" \
      --jobs "$jobs" --size full --variant srgb-8 --arm meridian >/dev/null
  done
done

export gamut streams=$work/streams
# The bytes of a stream by both encoders, which must decode to the same pixels.
pair() {
  local set=$1 stream=$2 image distance pixels
  pixels=$(mktemp -d)
  for arm in before after; do
    "$gamut" convert "$streams/$set/$arm/$stream" "$pixels/$arm.tiff" >/dev/null
  done
  cmp "$pixels"/{before,after}.tiff
  rm -r "$pixels"
  IFS=, read -r image _ _ _ distance <<<"${stream%.jxl}"
  echo "$set,$image,$distance,$(stat -c %s "$streams/$set/before/$stream"),$(stat -c %s "$streams/$set/after/$stream")"
}
export -f pair
{
  echo "set,image,distance,before_bytes,after_bytes"
  for set in tuning held-out large; do
    find "$work/streams/$set/before" -name '*.jxl' -printf "$set %f\n"
  done | xargs -P "$jobs" -L 1 bash -euc 'pair "$@"' pair | LC_ALL=C sort
} >"$exp/raw/sizes.csv"
# The change of each file in percent: its mean and the least and most saved, by set and distance.
awk -F, -v OFS=, '
  NR == 1 { print "set,distance,files,mean_bytes_before,mean_bytes_saved,mean_pct,least_saved_pct,most_saved_pct"; next }
  {
    change = 100 * ($5 / $4 - 1)
    split($3 ",all", distances, ",")
    for (i in distances) {
      key = $1 OFS distances[i]
      if (!(key in n) || change > high[key]) high[key] = change
      if (!(key in n) || change < low[key]) low[key] = change
      n[key]++; sum[key] += change; bytes[key] += $4; saved[key] += $4 - $5
    }
  }
  END {
    for (key in n) printf "%s,%d,%.0f,%.0f,%.3f,%.3f,%.3f\n", key, n[key], bytes[key] / n[key],
      saved[key] / n[key], sum[key] / n[key], high[key], low[key]
  }' "$exp/raw/sizes.csv" | { read -r header && echo "$header" && LC_ALL=C sort; } >"$exp/raw/summary.csv"
"$write_run" finish 1537 --lockfile Cargo.lock --lockfile tooling/meridian-lab/Cargo.lock \
  --corpus experiments/1216/corpus.tsv --corpus "$exp/corpus.tsv" --tool "before=$before"
column -s, -t "$exp/raw/summary.csv"
