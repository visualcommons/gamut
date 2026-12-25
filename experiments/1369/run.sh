#!/usr/bin/env bash
# Experiment #1369: near-lossless WebP that quantizes the predictor's residual, against cwebp 1.5.0.
#
# Regenerates everything under experiments/1369/ except RESULTS.md (which reads it):
#   raw/measurements.csv -- one row per image x strength x encoder: bytes, PSNR, largest error
#   raw/summary.csv      -- total bytes and mean PSNR per strength over each corpus set
#   run.json             -- provenance: git SHA, patch and corpus hashes, rustc, CPU, load
#
# The encoders are cwebp, gamut as checked out, and gamut under the other rules for where to quantize
# that rules.patch adds (rules.py names them). The corpus and the measurement are experiment #1210's.
# No time is recorded. EXPERIMENT_JOBS (default 4) sets how many encodes run at once.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1369
work=target/experiments/1210
out=target/experiments/1369
jobs=${EXPERIMENT_JOBS:-4}
git diff --quiet HEAD -- crates "$exp" experiments/1210 || {
  echo "refusing: crates/ or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)
mkdir -p "$out" "$exp/raw"

while IFS=$'\t' read -r set name hash url; do
  [ "$set" = "# set" ] && continue
  file=$work/$set/$name
  mkdir -p "$work/$set"
  [ -f "$file" ] || curl -sfL --retry 3 -o "$file" "$url"
  echo "$hash  $file" | sha256sum --quiet -c -
done <experiments/1210/corpus.tsv

manifest=$(cargo metadata --format-version 1 --all-features --locked |
  python3 -c 'import json, sys
print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"]
           if (p["name"], p["version"]) == ("libwebp-sys2", "0.2.0")))')
off=()
for tool in ANIM_UTILS GIF2WEBP IMG2WEBP VWEBP WEBPINFO LIBWEBPMUX WEBPMUX EXTRAS; do
  off+=("-DWEBP_BUILD_$tool=OFF")
done
env -u CC -u CXX -u CFLAGS -u CXXFLAGS cmake -S "$(dirname "$manifest")/c_src" \
  -B "$work/libwebp" -DCMAKE_BUILD_TYPE=Release "${off[@]}" >"$work/cmake.log"
cmake --build "$work/libwebp" --parallel "$jobs" >>"$work/cmake.log"
[ "$("$work/libwebp/cwebp" -version | head -1)" = 1.5.0 ]

cargo build --release --quiet --jobs "$jobs" -p gamut-cli
cp target/release/gamut "$out/gamut"
trap 'git restore crates/gamut-webp/src/vp8l' EXIT
git apply "$exp/rules.patch"
cargo build --release --quiet --jobs "$jobs" -p gamut-cli
cp target/release/gamut "$out/gamut-rules"
python3 "$exp/rules.py" "$work" "$out" "$jobs"

[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
cp "$out"/{measurements,summary}.csv "$exp/raw/"
sha() { sha256sum "$1" | cut -d' ' -f1; }
cat >"$exp/run.json" <<JSON
{
  "issue": 1369,
  "git_sha": "$head_start",
  "rules_patch_sha256": "$(sha "$exp/rules.patch")",
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1210/corpus.tsv)",
  "cwebp": "1.5.0, built from the source libwebp-sys2 0.2.0 bundles",
  "rustc": "$(rustc -vV | tr '\n' ';')",
  "seeds": "none: encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')",
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
JSON
