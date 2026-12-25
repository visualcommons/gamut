#!/usr/bin/env bash
# Experiment #1367: VP8L plans that group blocks by estimated cost, one by one and in the ladder.
#
# Regenerates everything under experiments/1367/ except RESULTS.md (which reads it):
#   raw/{measurements,ratios,summary}.csv -- experiment #1210's comparison with cwebp 1.5.0, run on
#                                            this tree; experiments/1210/ keeps its own record
#   raw/candidates.csv -- gamut's bytes per image with one candidate plan beside the rung-0 one
#                         (candidates.patch), `spine` being the rung-0 plan alone
#   raw/tuning.csv     -- total bytes and CPU time per corpus set for other values of the clustering's
#                         BINS_PER_CHANNEL and ROUNDS, on the candidate 1/4/0/clustered/0/0
#   run.json           -- provenance: git SHA, patch and corpus hashes, rustc, CPU, load
#
# A candidate is subtract-green/predictor bits/colour bits/grouping/cache delta/lazy chain length.
# libwebp's dwebp decodes every file that raw/candidates.csv counts, and it must match the input.
# EXPERIMENT_JOBS (default 4) sets how many encodes run at once.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1367
work=target/experiments/1210
out=target/experiments/1367
export EXPERIMENT_JOBS=${EXPERIMENT_JOBS:-4}
git diff --quiet HEAD -- crates "$exp" experiments/1210 || {
  echo "refusing: crates/ or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)
mkdir -p "$out" "$exp/raw"

experiments/1210/run.sh
cp experiments/1210/raw/{measurements,ratios,summary}.csv "$exp/raw/"
git restore experiments/1210

trap 'git restore crates/gamut-webp/src/vp8l' EXIT
git apply "$exp/candidates.patch"
cargo build --release --quiet -p gamut-cli
cp target/release/gamut "$out/gamut"
export work out
# One image x candidate: encodes it, checks that dwebp returns the input, and prints the CSV row.
encode() {
  local pnm=$1 candidate=$2 name file layout=-ppm source=$1
  name=$(basename "$(dirname "$pnm")"),$(basename "${pnm%.*}")
  file=$out/${name/,/-}-${candidate//\//_}
  # gamut reads no PAM, so an image with transparency goes in as the PNG it came from.
  case $pnm in *.pam) layout=-pam source=${pnm%.pam}.png ;; esac
  if [ "$candidate" = spine ]; then
    "$out/gamut" convert "$source" "$file.webp" -f -q --strip-metadata --webp-effort 0
  else
    GAMUT_CANDIDATE=$candidate "$out/gamut" convert "$source" "$file.webp" -f -q --strip-metadata
  fi
  "$work/libwebp/dwebp" -quiet "$file.webp" "$layout" -o "$file.pnm"
  cmp "$pnm" "$file.pnm"
  echo "$name,$candidate,$(stat -c %s "$file.webp")"
  rm "$file.webp" "$file.pnm"
}
export -f encode
candidates=(spine)
# The grouping alone, with and without the colour transform.
for color in 4 0; do
  for grouping in single signature clustered; do
    candidates+=("1/4/$color/$grouping/0/0")
  done
done
# The knobs around the clustered plan.
for predictor in 2 3 4 5 6; do
  for lz77 in 0/0 0/16 0/64 1/16 1/128 1/256 off/16; do
    candidates+=("1/$predictor/0/clustered/$lz77")
  done
done
candidates+=(0/4/0/clustered/0/0 0/4/0/clustered/0/64 1/2/4/clustered/1/16)
{
  echo "set,image,candidate,bytes"
  for pnm in "$work"/{kodak,screen}/*.p[pa]m; do
    printf '%s\n' "${candidates[@]}" | sort -u | while read -r candidate; do
      printf '%s\0%s\0' "$pnm" "$candidate"
    done
  done | xargs -0 -n 2 -P "$EXPERIMENT_JOBS" bash -euo pipefail -c 'encode "$@"' _ | LC_ALL=C sort
} >"$out/candidates.csv"

{
  echo "bins_per_channel,rounds,set,bytes,cpu_seconds"
  for tuning in 4,2 5,2 6,1 6,2 6,4; do
    sed -i "s/^const BINS_PER_CHANNEL: u64 = .*/const BINS_PER_CHANNEL: u64 = ${tuning%,*};/
      s/^const ROUNDS: usize = .*/const ROUNDS: usize = ${tuning#*,};/" \
      crates/gamut-webp/src/vp8l/cluster.rs
    cargo build --release --quiet -p gamut-cli
    for set in kodak screen; do
      rm -rf "$out/tuning"
      mkdir "$out/tuning"
      TIMEFORMAT=%U
      seconds=$({ time for png in "$work/$set"/*.png; do
        GAMUT_CANDIDATE=1/4/0/clustered/0/0 target/release/gamut convert "$png" \
          "$out/tuning/$(basename "$png").webp" -f -q --strip-metadata
      done; } 2>&1)
      echo "$tuning,$set,$(cat "$out"/tuning/*.webp | wc -c),$seconds"
    done
  done
} >"$out/tuning.csv"

[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
cp "$out"/{candidates,tuning}.csv "$exp/raw/"
sha() { sha256sum "$1" | cut -d' ' -f1; }
cat >"$exp/run.json" <<JSON
{
  "issue": 1367,
  "git_sha": "$head_start",
  "candidates_patch_sha256": "$(sha "$exp/candidates.patch")",
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1210/corpus.tsv)",
  "cwebp": "1.5.0, built by experiments/1210/run.sh",
  "rustc": "$(rustc -vV | tr '\n' ';')",
  "seeds": "none: encodes are deterministic",
  "jobs": $EXPERIMENT_JOBS,
  "cpu_model": "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')",
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
JSON
