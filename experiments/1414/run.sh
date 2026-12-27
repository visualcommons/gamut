#!/usr/bin/env bash
# Experiment #1414: how many more bytes gamut-jpeg spends than jpegli and mozjpeg at equal
# SSIMULACRA 2 and at equal Butteraugli, on experiment #1216's photographs. 8-bit SDR only.
#
# Regenerates everything under experiments/1414/ except RESULTS.md:
#   raw/tuning.csv      -- the reference encoders on the tuning set, one row per image x layout x
#                          configuration x quality (tooling/jpeg-gap/src/main.rs has the columns)
#   raw/references.csv  -- each encoder's best configuration and the better encoder, per layout and
#                          metric, chosen from tuning.csv alone
#   raw/held-out.csv    -- gamut-jpeg and the reference encoders on the held-out set
#   raw/gaps.csv        -- BD-rate of every gamut-jpeg configuration against those choices
#   run.json            -- provenance: git SHA, rustc, lockfile and corpus hashes, encoders, CPU
#
# What is compared is written down in tooling/jpeg-gap/src/settings.rs. Nothing is timed, so the
# machine need not be quiet. EXPERIMENT_JOBS (default: half the cores) images run at once; the rows do
# not depend on it. The run takes about two CPU hours.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1414
work=target/experiments/1414
corpus=target/experiments/1216/corpus
crate=tooling/jpeg-gap
jobs=${EXPERIMENT_JOBS:-$((($(nproc) + 1) / 2))}

[ -f third_party/mozjpeg/jpeglib.h ] || {
  echo "refusing: third_party/mozjpeg is not checked out; run \`mise run fetch-mozjpeg\`" >&2
  exit 1
}
[ -f third_party/libjpeg-turbo/src/jpeglib.h ] || {
  echo "refusing: run \`git submodule update --init third_party/libjpeg-turbo\`" >&2
  exit 1
}
git diff --quiet HEAD -- crates Cargo.toml tooling third_party experiments/1216 "$exp/run.sh" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)

experiments/1216/fetch.sh
cargo build --release --quiet --manifest-path "$crate/Cargo.toml"
# Copied, so a rebuild during the run changes nothing. The arm starts the scorer beside it.
mkdir -p "$work"
cp "$crate"/target/release/{jpeg-gap,butteraugli-score} "$work/"
arm=$work/jpeg-gap

"$arm" measure --set tuning --dir "$corpus/tuning" --only jpegli:,mozjpeg: --jobs "$jobs" >"$work/tuning.csv"
"$arm" references "$work/tuning.csv" >"$work/references.csv"
"$arm" measure --set held-out --dir "$corpus/held-out" --jobs "$jobs" >"$work/held-out.csv"
"$arm" gaps "$work/references.csv" "$work/held-out.csv" >"$work/gaps.csv"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
mkdir -p "$exp/raw"
cp "$work"/{tuning,references,held-out,gaps}.csv "$exp/raw/"

sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1414,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cc": $(json_str "$(cc --version | head -1)"),
  "cargo_lock_sha256": "$(sha "$crate/Cargo.lock")",
  "corpus_tsv_sha256": "$(sha experiments/1216/corpus.tsv)",
  "mozjpeg": "$(git rev-parse HEAD:third_party/mozjpeg)",
  "jpegli": "libjxl v0.11.2, from jpegxl-src 0.11.4",
  "butteraugli": "iqa 1.2.1, 3-norm, 80 nits",
  "ssimulacra2": "tooling/perceptual-oracle",
  "seeds": "none: encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc)
}
EOF

grep ',yes$' "$exp/raw/references.csv" | column -t -s,
awk -F, 'NR == 1 || $5 == "yes"' "$exp/raw/gaps.csv" | column -t -s,
