#!/usr/bin/env bash
# Experiment #1475: what each of Meridian's techniques saves and costs. record.pkl holds the plan, and
# RESULTS.md the verdict.
#
# Regenerates raw/time.csv, the CPU times, first and alone; raw/rd.csv, every encode with its scores;
# raw/compare.csv, the BD-rates against the baseline; and run.pkl. Start it on an idle machine. The
# times take about 10 minutes, and the rest about 30 with EXPERIMENT_JOBS=8, at ~1.5 GB each.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
arms=(meridian meridian:best+{edge=0/1,no-chroma,longest=1,longest=2,no-orders,no-search,no-again}
  meridian:best+{lf=1,no-weighted} libjxl-e{5,7,9} jixel-slow)
lab=tooling/meridian-lab
masters=target/experiments/1440/corpus/masters/tuning

read -r load _ </proc/loadavg
[[ ${load%.*} -lt 2 ]] || {
  echo "refusing: the load is $load, and the times need an idle machine" >&2
  exit 1
}
experiments/1440/fetch.sh
experiments/1440/develop.sh
cargo build --release --locked --quiet --manifest-path "$lab/Cargo.toml"
mkdir -p experiments/1475/raw
images=("$masters"/*.tif)
for ((i = 0; i < ${#images[@]}; i += 3)); do
  basename "${images[i]}" .tif
done >target/experiments/1475.images
"$lab/target/release/meridian-lab" time --dir "$masters" --images target/experiments/1475.images \
  --size 2048 --variant srgb-8 --arm "$(IFS=,; echo "${arms[*]}")" >experiments/1475/raw/time.csv

exec "$lab/experiment.sh" 1475 "${arms[@]}"
