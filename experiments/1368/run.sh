#!/usr/bin/env bash
# Experiment #1368: VP8L plans without the predictor, and with a cost-model LZ77 parse.
#
# Regenerates everything under experiments/1368/ except RESULTS.md (which reads it):
#   raw/{measurements,ratios,summary}.csv -- experiment #1210's comparison with cwebp 1.5.0, run on
#                                            this tree; experiments/1210/ keeps its own record
#   raw/candidates.csv -- gamut's bytes and CPU time per image with one candidate plan beside the
#                         rung-0 one (candidates.patch, candidates.py), `spine` being that one alone
#   run.json           -- provenance: git SHA, patch and corpus hashes, rustc, CPU, load
#
# A candidate is subtract-green/predictor bits/cache delta/chain length/cost-model passes, or a
# palette order in place of subtract-green. Its blocks are always clustered.
# EXPERIMENT_JOBS (default 4) sets how many encodes run at once.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1368
work=target/experiments/1210
out=target/experiments/1368
export EXPERIMENT_JOBS=${EXPERIMENT_JOBS:-4}
git diff --quiet HEAD -- crates "$exp" experiments/1210 || {
  echo "refusing: crates/ or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)
mkdir -p "$out" "$exp/raw"

experiments/1210/run.sh
cp experiments/1210/raw/{measurements,ratios,summary}.csv "$out/"
git restore experiments/1210

trap 'git restore crates/gamut-webp/src/vp8l' EXIT
git apply "$exp/candidates.patch"
cargo build --release --quiet -p gamut-cli
cp target/release/gamut "$out/gamut"
python3 "$exp/candidates.py" "$work" "$out" "$EXPERIMENT_JOBS"

[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
cp "$out"/{measurements,ratios,summary,candidates}.csv "$exp/raw/"
sha() { sha256sum "$1" | cut -d' ' -f1; }
cat >"$exp/run.json" <<JSON
{
  "issue": 1368,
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
