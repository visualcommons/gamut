#!/usr/bin/env bash
# Experiment #1217: quantizer matrices, rate-distortion coefficient selection, variance delta-q and
# λ modulation in gamut-av1, each against the defaults the one before it left, on the photographs of
# experiment #1216. 8-bit SDR only.
#
# Regenerates everything under experiments/1217/ except RESULTS.md, bands.py, crop.py, knobs.patch and
# tuning-arms.txt:
#   raw/tuning.csv    -- the sweeps each choice was made on: every fourth tuning photograph
#   raw/held-out.csv  -- the arms scored on the whole held-out set
#   raw/small.csv     -- 64- and 128-pixel crops of the tuning photographs, for what delta-q signals
#   raw/bd-rate.csv   -- their BD-rates against the arm each names, per image and summarised
#   raw/bands.csv     -- where on the quality ladder each gain lies (bands.py)
#   raw/time.csv      -- crops of three held-out photographs coded serially, the arms in turn
#   raw/time-delta-q.csv -- the same for the variance curve alone, over more rounds
#   run.json          -- provenance
# The first three have the columns of experiment #1216's arm, whose module doc describes them, behind an
# `arm` column.
#
# knobs.patch lets environment variables replace each default, so that one binary is every arm:
#   QM=y,uv | off     constant matrix levels, or none      IDTX=1  tries IDTX under matrices
#   RDOQ=l,d | off    coefficient selection at l/64 of the mode decisions' λ, scaled down in blocks
#                     with fewer than 1/d of their coefficients non-zero (d = 0: in none)
#   VAQ=strength,octile,res   the variance curve, strength in hundredths
#   LAMBDA=block,m... λ in 1/64 of the default: one m, or one for each of base_q_idx up to 30, 76, 114,
#                     140, 165 and 255; block=1 takes q from the superblock's own quantizer
#
# EXPERIMENT_JOBS (default: all cores but one) encodes run at once; sizes and scores do not depend on
# it. The timing pass always runs one, and needs an otherwise idle machine. An arm already complete in
# target/experiments/1217/run is not coded again. A whole run takes about 40 CPU hours.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1217
work=target/experiments/1217/run
corpus=target/experiments/1216/corpus
jobs=${EXPERIMENT_JOBS:-$(($(nproc) > 1 ? $(nproc) - 1 : 1))}
rounds=20

git diff --quiet HEAD -- crates Cargo.lock tooling "$exp/knobs.patch" "$exp/run.sh" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)
mkdir -p "$work/subset" "$work/serial"

experiments/1216/fetch.sh
trap 'git restore crates/gamut-av1/src' EXIT
git apply "$exp/knobs.patch"
cargo build --release --quiet -p gamut-avif --example experiment_1216
arm=$work/arm
cp target/release/examples/experiment_1216 "$arm"
git restore crates/gamut-av1/src

# coded OUT ENV ARGS... : measures one arm into OUT, sorted, unless it is already there.
coded() {
  local out=$1 env=$2
  shift 2
  [ -s "$out" ] && return
  # shellcheck disable=SC2086 # ENV is a list of assignments
  env $env "$arm" measure "$@" --jobs "$jobs" >"$work/unsorted.csv"
  { head -1 "$work/unsorted.csv" && tail -n +2 "$work/unsorted.csv" | LC_ALL=C sort; } >"$out"
}
# with_arm NAME FILE : the rows of FILE behind an `arm` column.
with_arm() { tail -n +2 "$2" | sed "s/^/$1,/"; }
header() { head -1 "$1" | sed 's/^/arm,/'; }

# Tuning: every fourth photograph by name. tuning-arms.txt has a line per arm and chroma format: its
# name, format, qualities and knobs.
find "$corpus/tuning" -name '*.png' | LC_ALL=C sort | awk 'NR % 4 == 1' | xargs -I{} cp {} "$work/subset/"
while read -r name chroma qualities env; do
  coded "$work/tuning-$name-$chroma.csv" "$env" --set tuning --dir "$work/subset" \
    --effort Balanced --chroma "$chroma" --quality "$qualities"
done <"$exp/tuning-arms.txt"

# What `delta_q` costs a small image: centre crops of the same photographs, with no `delta_q`, with
# every delta zero (strength 0), and with the curve.
for size in 64 128; do
  mkdir -p "$work/crops-$size"
  for image in "$work"/subset/*.png; do
    python3 "$exp/crop.py" "$size" "$image" "$work/crops-$size/${image##*/}"
  done
  while read -r name env; do
    coded "$work/small-$name-$size.csv" "$env" --set "crop-$size" --dir "$work/crops-$size" \
      --effort Balanced --chroma 420
  done <<<$'none\nzero VAQ=0,5,2\nvaq VAQ=150,5,2'
done

# Held-out: each technique once, on top of the defaults the one before it left.
declare -A arms=(
  [base]="QM=off RDOQ=off"
  [qm]="RDOQ=off"
  [rdoq]=""
  [vaq]="VAQ=150,5,2"
  [lambda]="LAMBDA=0,128"
)
for effort in Balanced Fastest Fast Thorough; do
  for chroma in 420 444; do
    for name in base qm rdoq vaq lambda; do
      # The variance curve is not a default, so it was scored at the default preset only. The
      # multiplier had failed at the faster presets before the slowest one was scored.
      [ "$name" = vaq ] && [ "$effort" != Balanced ] && continue
      [ "$name" = lambda ] && [ "$effort" = Thorough ] && continue
      # The two faster presets select no levels, so there `rdoq` is `qm`.
      if [ "$name" = rdoq ] && [[ "$effort" == Fast* ]]; then
        cp "$work/held-out-qm-$effort-$chroma.csv" "$work/held-out-rdoq-$effort-$chroma.csv"
        continue
      fi
      coded "$work/held-out-$name-$effort-$chroma.csv" "${arms[$name]}" --set held-out \
        --dir "$corpus/held-out" --effort "$effort" --chroma "$chroma"
    done
  done
done

mkdir -p "$exp/raw"
collect() { # KIND: every KIND-NAME-... file, one header
  local files=("$work/$1"-*.csv) file name
  header "${files[0]}"
  for file in "${files[@]}"; do
    name=$(basename "$file" .csv)
    name=${name#"$1-"}
    name=${name%-4[24][04]}
    [ "$1" = held-out ] && name=${name%-*}
    with_arm "$name" "$file"
  done
}
collect tuning >"$exp/raw/tuning.csv"
collect held-out >"$exp/raw/held-out.csv"
{
  header "$work/small-none-64.csv"
  for file in "$work"/small-*.csv; do
    name=$(basename "$file" .csv)
    name=${name#small-}
    with_arm "${name%-*}" "$file"
  done
} >"$exp/raw/small.csv"
python3 "$exp/bands.py" "$exp/raw/held-out.csv" >"$exp/raw/bands.csv"
printf '%s\n' "qm base" "rdoq qm" "vaq rdoq" "lambda rdoq" "rdoq base" >"$work/pairs.txt"
{
  echo "arm,against,effort,chroma,metric,mean,min,max"
  while read -r name against; do
    for effort in Fastest Fast Balanced Thorough; do
      for chroma in 420 444; do
        [ -s "$work/held-out-$name-$effort-$chroma.csv" ] || continue
        "$arm" compare "$work/held-out-$against-$effort-$chroma.csv" \
          "$work/held-out-$name-$effort-$chroma.csv" |
          awk -F, -v key="$name,$against,$effort,$chroma" \
            'NR > 1 { v[$5, $2] = $6; m[$5] } END { for (i in m) print key "," i "," v[i, "mean"] "," v[i, "min"] "," v[i, "max"] }'
      done
    done
  done <"$work/pairs.txt"
} >"$exp/raw/bd-rate.csv"

# Time: serially, every arm of a preset in turn at each quality, round after round. Needs an idle
# machine. Many rounds over small crops, because on a shared host two rounds over whole photographs
# differed by up to 72%.
for image in dog night nyc; do
  python3 "$exp/crop.py" 128 "$corpus/held-out/$image.png" "$work/serial/$image.png"
done
{
  echo "round,arm,$(head -1 "$work/held-out-base-Balanced-420.csv")"
  while read -r effort names; do
    for ((round = 0; round < rounds; round++)); do
      for quality in 25 70; do
        for name in $names; do
          # shellcheck disable=SC2086 # a list of assignments
          env ${arms[$name]} "$arm" measure --set held-out --dir "$work/serial" --effort "$effort" \
            --chroma 420 --quality "$quality" --jobs 1 | tail -n +2 | sed "s/^/$round,$name,/"
        done
      done
    done
  done <<<$'Balanced base qm rdoq vaq lambda\nThorough qm rdoq'
} >"$exp/raw/time.csv"
# The curve again, on its own: the pass above left its cost unresolved (RESULTS.md). The order of the
# two arms alternates.
{
  echo "round,arm,$(head -1 "$work/held-out-base-Balanced-420.csv")"
  for ((round = 0; round < 40; round++)); do
    names="rdoq vaq"
    ((round % 2)) && names="vaq rdoq"
    for name in $names; do
      # shellcheck disable=SC2086 # a list of assignments
      env ${arms[$name]} "$arm" measure --set held-out --dir "$work/serial" --effort Balanced \
        --chroma 420 --quality 25,70 --jobs 1 | tail -n +2 | sed "s/^/$round,$name,/"
    done
  done
} >"$exp/raw/time-delta-q.csv"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1217,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1216/corpus.tsv)",
  "knobs_patch_sha256": "$(sha "$exp/knobs.patch")",
  "decoder": "libavif $(git rev-parse HEAD:third_party/libavif), dav1d $(git rev-parse HEAD:third_party/dav1d)",
  "seeds": "none: encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF

grep -v ,min, "$exp/raw/bd-rate.csv" | column -t -s,
