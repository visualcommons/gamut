#!/usr/bin/env bash
# Experiment #1216: gamut-avif's own rate–distortion and encode-time curves on real photographs,
# the baseline the tuning experiments of epic #1213 are measured against. 8-bit SDR only.
#
# Regenerates everything under experiments/1216/ except corpus.tsv and RESULTS.md:
#   raw/rd.csv       -- one row per set x image x chroma x effort x quality, from
#                       crates/gamut-avif/examples/experiment_1216.rs (columns in its module doc)
#   raw/curves.csv   -- those rows averaged over each set's images
#   raw/efforts.csv  -- BD-rate of each effort against the default, per image and summarised
#   raw/chroma.csv   -- BD-rate of 4:4:4 against 4:2:0, the same way
#   raw/serial.csv   -- three held-out images coded again, one at a time, to show what coding
#                       several at once did to the CPU times
#   run.json         -- provenance: git SHA, rustc, lockfile and corpus hashes, CPU, load average
#
# The held-out set is coded at every effort, the tuning set at the default one only: the held-out set
# is what is reported, and a full Thorough pass over the tuning set would cost as much as everything
# else together. An experiment that tunes another effort codes it with the arm's --effort.
#
# EXPERIMENT_JOBS (default: all cores but one) encodes run at once, each on one thread. Sizes and
# scores do not depend on it. The run takes about 10 CPU hours.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1216
work=target/experiments/1216
corpus=$work/corpus
jobs=${EXPERIMENT_JOBS:-$(($(nproc) > 1 ? $(nproc) - 1 : 1))}

git diff --quiet HEAD -- crates Cargo.lock tooling "$exp/corpus.tsv" "$exp/fetch.sh" "$exp/run.sh" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)

"$exp/fetch.sh"
cargo build --release --quiet -p gamut-avif --example experiment_1216
arm=$work/arm
cp target/release/examples/experiment_1216 "$arm"

# Rows come in the order the encodes finish; the sorted file is the same on every run but for the
# CPU times.
measure() { # OUT ARGS...
  local out=$1
  shift
  "$arm" measure "$@" >"$work/unsorted.csv"
  { head -1 "$work/unsorted.csv" && tail -n +2 "$work/unsorted.csv" | LC_ALL=C sort; } >"$out"
}
measure "$work/held-out.csv" --set held-out --dir "$corpus/held-out" --jobs "$jobs"
measure "$work/tuning.csv" --set tuning --dir "$corpus/tuning" --jobs "$jobs" --effort Balanced
{ cat "$work/held-out.csv" && tail -n +2 "$work/tuning.csv"; } >"$work/rd.csv"

rm -rf "$work/serial"
mkdir -p "$work/serial"
cp "$corpus"/held-out/{dog,night,nyc}.png "$work/serial/"
measure "$work/serial.csv" --set held-out --dir "$work/serial" --chroma 420 --quality 45
# All but the CPU time must repeat exactly.
unrepeated=$(cut -d, -f1-11 "$work/serial.csv" | grep -vxFf <(cut -d, -f1-11 "$work/rd.csv") || true)
[ -z "$unrepeated" ] || {
  echo "refusing to record: these rows did not repeat:" >&2
  echo "$unrepeated" >&2
  exit 1
}
"$arm" curves "$work/rd.csv" >"$work/curves.csv"
"$arm" efforts "$work/rd.csv" >"$work/efforts.csv"
"$arm" chroma "$work/rd.csv" >"$work/chroma.csv"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
mkdir -p "$exp/raw"
cp "$work"/{rd,curves,efforts,chroma,serial}.csv "$exp/raw/"

sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1216,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha "$exp/corpus.tsv")",
  "decoder": "libavif $(git rev-parse HEAD:third_party/libavif), dav1d $(git rev-parse HEAD:third_party/dav1d)",
  "seeds": "none: encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF

column -t -s, "$exp/raw/curves.csv"
grep -h ',mean,' "$exp/raw/efforts.csv" "$exp/raw/chroma.csv" | column -t -s,
