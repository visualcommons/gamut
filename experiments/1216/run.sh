#!/usr/bin/env bash
# Experiment #1216: gamut-avif's own rate-distortion baseline on real photographs, per Effort preset,
# at 4:2:0 and 4:4:4, on disjoint tuning and held-out sets.
#
# Regenerates everything under experiments/1216/ except RESULTS.md (which reads it) and corpus.tsv
# (the corpus and its split, fixed before the first measurement), in two independent steps:
#
#   run.sh quality   raw/measurements.csv -- one row per image x configuration x quality: size,
#                                            SSIMULACRA 2 and PSNR
#                    raw/presets.csv      -- BD-rate of every configuration against balanced-420,
#                                            per image and mean
#                    raw/matched.csv      -- bits per pixel at equal score
#                    quality.json         -- provenance
#   run.sh time      raw/times.csv        -- encode time of the same points, one encode at a time
#                    time.json            -- provenance, with the load average before and after
#   run.sh           both
#
# Columns and definitions: the module doc of crates/gamut-avif/examples/experiment_1216.rs.
#
# The quality step is deterministic, so machine load does not change its output. It scores every
# held-out image and the first EXPERIMENT_TUNING_IMAGES (default 12) of the tuning set, in
# corpus.tsv's order; EXPERIMENT_JOBS (default 4) sets how many images it works on at once. A
# finished image is kept under target/ and reused by a later run of the same binary, so an
# interrupted sweep resumes. The time step refuses to run while the
# one-minute load average is above 1.5; EXPERIMENT_REPEATS (default 3) sets its passes, and
# EXPERIMENT_TIME_IMAGES (default 3) how many images of each set, in corpus.tsv's order, it times:
# a pass over all 45 takes hours.
#
# Needs the corpus (`mise run fetch-cid22`) and the AV1 oracles (`mise run fetch-av1-oracles`, plus
# `git submodule update --init third_party/libavif`).
set -euo pipefail

step=${1:-all}
case $step in
  quality | time | all) ;;
  *)
    echo "usage: run.sh [quality|time]" >&2
    exit 2
    ;;
esac

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1216
raw=$exp/raw
work=target/experiments/1216
corpus=${GAMUT_CID22_DIR:-target/corpora/cid22}
arm=target/release/examples/experiment_1216

time_images=${EXPERIMENT_TIME_IMAGES:-3}
tuning_images=${EXPERIMENT_TUNING_IMAGES:-12}

sha() { sha256sum "$1" | cut -d' ' -f1; }
load() { cut -d' ' -f1 /proc/loadavg; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }

inputs=()
timed=()
declare -A seen=([tuning]=0 [heldout]=0)
while IFS=$'\t' read -r set file want _; do
  case $set in set | excluded) continue ;; esac
  [ -f "$corpus/$file" ] || {
    echo "refusing: $corpus/$file is missing; run \`mise run fetch-cid22\`" >&2
    exit 1
  }
  [ "$(sha "$corpus/$file")" = "$want" ] || {
    echo "refusing: $corpus/$file is not the file corpus.tsv names" >&2
    exit 1
  }
  rank=$((seen[$set] += 1))
  if [ "$set" = heldout ] || [ "$rank" -le "$tuning_images" ]; then
    inputs+=("$set=$corpus/$file")
  fi
  if [ "$rank" -le "$time_images" ]; then timed+=("$set=$corpus/$file"); fi
done <"$exp/corpus.tsv"

mkdir -p "$work" "$raw"
head_start=$(git rev-parse HEAD)
dirty_start=$(git diff --quiet HEAD -- crates tooling Cargo.lock Cargo.toml && echo false || echo true)
cargo build --release --quiet -p gamut-avif --example experiment_1216

# The SHA names what was built, so a commit landing mid-run would make it name something else.
head_unmoved() {
  [ "$(git rev-parse HEAD)" = "$head_start" ] || {
    echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
    exit 1
  }
}

# provenance FILE EXTRA-JSON-LINE...
provenance() {
  local file=$1
  shift
  {
    echo '{'
    echo '  "issue": 1216,'
    echo "  \"git_sha\": \"$head_start\","
    echo "  \"git_dirty\": $dirty_start,"
    printf '  %s,\n' "$@"
    echo "  \"rustc\": $(json_str "$(rustc -vV | tr '\n' ';')"),"
    echo "  \"cargo_lock_sha256\": \"$(sha Cargo.lock)\","
    echo "  \"rust_toolchain_toml_sha256\": \"$(sha rust-toolchain.toml)\","
    echo "  \"corpus_tsv_sha256\": \"$(sha $exp/corpus.tsv)\","
    echo "  \"cpu_model\": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),"
    echo "  \"cpu_cores\": $(nproc)"
    echo '}'
  } >"$file"
}

if [ "$step" != time ]; then
  # One file per image, written whole or not at all, keyed by the binary that measured it.
  rows=$work/rows-$(sha "$arm" | cut -c1-16)
  mkdir -p "$rows"
  # shellcheck disable=SC2016 # expanded by the inner shell
  printf '%s\0' "${inputs[@]}" | xargs -0 -P "${EXPERIMENT_JOBS:-4}" -I{} bash -euc '
    out=$2/$(basename "$3" .png).csv
    [ -f "$out" ] && exit 0
    "$1" measure "$3" >"$out.$$"
    mv "$out.$$" "$out"
    echo "measured $3" >&2
  ' _ "$arm" "$rows" {}
  files=()
  for i in "${inputs[@]}"; do files+=("$rows/$(basename "$i" .png).csv"); done
  awk 'NR == 1 || FNR > 1' "${files[@]}" >"$work/measurements.csv"
  "$arm" bdrate --anchor-config balanced-420 "$work/measurements.csv" "$work/measurements.csv" \
    >"$work/presets.csv"
  "$arm" matched "$work/measurements.csv" >"$work/matched.csv"
  head_unmoved
  cp "$work"/{measurements,presets,matched}.csv "$raw/"
  provenance "$exp/quality.json" \
    "\"libavif_submodule\": \"$(git rev-parse HEAD:third_party/libavif)\"" \
    "\"dav1d_submodule\": \"$(git rev-parse HEAD:third_party/dav1d)\"" \
    "\"tuning_images\": $tuning_images" \
    '"seeds": "none: encodes and scores are deterministic"'
  echo "mean BD-rate % against balanced-420, negative is smaller at equal score"
  awk -F, '$2 == "mean" { printf "  %-8s %-14s %-12s %8s\n", $1, $3, $5, $6 }' "$raw/presets.csv"
fi

if [ "$step" != quality ]; then
  load_before=$(load)
  awk -v l="$load_before" 'BEGIN { exit !(l > 1.5) }' && {
    echo "refusing to time: the one-minute load average is $load_before, above 1.5" >&2
    exit 1
  }
  repeats=${EXPERIMENT_REPEATS:-3}
  "$arm" time --repeats "$repeats" "${timed[@]}" >"$work/times.csv"
  head_unmoved
  cp "$work/times.csv" "$raw/"
  provenance "$exp/time.json" "\"repeats\": $repeats" "\"images_per_set\": $time_images" \
    "\"load_average_before\": $load_before" "\"load_average_after\": $(load)"
  echo "mean encode ms per image"
  awk -F, 'NR > 1 { s[$3] += $5; n[$3]++ } END { for (c in s) printf "  %-14s %8.1f\n", c, s[c] / n[c] }' \
    "$raw/times.csv" | sort
fi
