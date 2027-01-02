#!/usr/bin/env bash
# Experiment #1553: what vectorised chroma upsampling and a 16-bit colour conversion buy the JPEG
# decoder. record.pkl holds the plan, and RESULTS.md the verdict.
#
# The streams are experiment #305's, 6000x4000, written by libjpeg-turbo, and corpus.tsv pins them. The
# arm is experiment #1396's: one decoder alone in its process, on one stream. The older sources are
# patched in for one build each and taken out again. Arms alternate within a round, and every other
# round runs them backwards, so that a change in the machine's load reaches all of them.
#
# Regenerates run.pkl and, in raw/, samples.csv with every decode, load.csv with the CPUs that all other
# processes used in each round, and summary.csv. Needs the third_party/libjpeg-turbo submodule.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1553
work=$PWD/target/experiments/1553
before=f952be3a
sites=(crates/gamut-dsp/src crates/gamut-color/src)
streams=(baseline-420 baseline-422 baseline-444 progressive-420)
rounds=10
per_round=5
write_run=tooling/check-experiments/write-run.sh

git diff --quiet HEAD -- crates tooling experiments/schema "$exp"/{run.sh,record.pkl,corpus.tsv} || {
  echo "refusing: the code or the experiment's inputs have uncommitted changes" >&2
  exit 1
}
"$write_run" start 1553
rm -rf "$work/corpus" "$work"/*.patch "$work"/arm-*
mkdir -p "$work/corpus" "$exp/raw"

build() { # NAME [SITE...], the sites taken from before
  local name=$1
  shift
  if [ $# -gt 0 ]; then
    git diff --binary HEAD "$before" -- "$@" >"$work/$name.patch"
    git apply "$work/$name.patch"
    trap 'git apply -R "$work/'"$name"'.patch"' EXIT
  fi
  cargo build --release --quiet -p gamut-jpeg --example experiment_305 --example experiment_1396_alone
  cp "${CARGO_TARGET_DIR:-target}/release/examples/experiment_1396_alone" "$work/arm-$name"
  if [ $# -gt 0 ]; then
    git apply -R "$work/$name.patch"
    trap - EXIT
  fi
}
build before "${sites[@]}"
build upsample crates/gamut-color/src
build head
"${CARGO_TARGET_DIR:-target}/release/examples/experiment_305" --samples 0 --corpus-dir "$work/corpus" >/dev/null
tail -n +2 "$exp/corpus.tsv" | awk -F'\t' '{ print $2 "  " $1 }' | (cd "$work/corpus" && sha256sum --check --quiet)

# The machine's busy CPU ticks and uptime, then this script's own ticks with its finished children's.
clock() {
  awk '/^cpu /{ print $2 + $3 + $4 + $7 + $8 + $9 }' /proc/stat
  cut -d' ' -f1 /proc/uptime
  sed 's/.*) //' "/proc/$$/stat" | awk '{ print $12 + $13 + $14 + $15 }'
}
arms=(before upsample head zune-before zune-head)
echo "stream,arm,round,sample,decode_ns,output_fnv64" >"$exp/raw/samples.csv"
echo "round,seconds,other_cpus" >"$exp/raw/load.csv"
for ((r = 0; r < rounds; r++)); do
  mapfile -t order < <(printf '%s\n' "${arms[@]}" | if ((r % 2)); then tac; else cat; fi)
  start=$(clock | xargs)
  for s in "${streams[@]}"; do
    for a in "${order[@]}"; do
      decoder=gamut
      [[ $a != zune-* ]] || decoder=zune-jpeg
      "$work/arm-${a#zune-}" "$decoder" "$work/corpus/$s.jpg" "$per_round" "$s,$a,$r"
    done
  done >>"$exp/raw/samples.csv"
  echo "$start $(clock | xargs)" | awk -v hz="$(getconf CLK_TCK)" -v r="$r" '
    { s = $5 - $2; printf "%d,%.1f,%.2f\n", r, s, (($4 - $1) - ($6 - $3)) / hz / s }' >>"$exp/raw/load.csv"
done

{
  echo "stream,arm,median_ms,p10_ms,p90_ms,change_pct,outputs"
  for s in "${streams[@]}"; do
    base=
    for a in "${arms[@]}"; do
      line=$(grep "^$s,$a," "$exp/raw/samples.csv" | sort -t, -k5,5n | awk -F, '
        { t[NR] = $5 / 1e6; seen[$6] }
        END { printf "%.2f,%.2f,%.2f,%d", (t[NR / 2] + t[NR / 2 + 1]) / 2, t[int(NR * .1) + 1], t[int(NR * .9)], length(seen) }')
      [[ $a != before && $a != zune-before ]] || base=${line%%,*}
      echo "$s,$a,$line" | awk -F, -v base="$base" '{ printf "%s,%s,%s,%s,%s,%+.1f,%s\n", $1, $2, $3, $4, $5, ($3 / base - 1) * 100, $6 }'
    done
  done
} >"$exp/raw/summary.csv"
"$write_run" finish 1553 --lockfile Cargo.lock --corpus "$exp/corpus.tsv"
column -s, -t "$exp/raw/summary.csv"
