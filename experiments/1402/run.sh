#!/usr/bin/env bash
# Experiment #1402: variance delta-q in gamut-av1 at every effort preset, on photographs, drawings and
# screen images, against the encoder without it. 8-bit SDR only.
#
# Regenerates everything under experiments/1402/ except RESULTS.md, knobs.patch, drawings.tsv and the
# scripts:
#   raw/tuning.csv   -- the curve with and without constant blocks counted, on tuning photographs,
#                       screen images and drawings
#   raw/held-out.csv -- the chosen curve on the held-out ones. The photographs' anchor is experiment
#                       #1036's rows, after a check that this encoder repeats a sample of them
#   raw/bd-rate.csv  -- the BD-rates of both, per summary
#   raw/time.csv     -- crops of three held-out photographs coded serially, the arms in turn
#   raw/time-summary.csv -- the median ratio of the pairs in it (time.py)
#   run.json         -- provenance
# The measured files have the columns of experiment #1216's arm, whose module doc describes them, behind
# an `arm` column.
#
# knobs.patch turns the binary into every arm. Its knobs:
#   VAQ=strength,octile,res | off   the variance curve, strength in hundredths, or none
#   CONSTANT=1                      the curve counts 8x8 blocks of no variance, as in experiment #1217
#
# The bar was fixed before anything was held out. On the photographs it is the issue's: SSIMULACRA 2 at -1%
# or better and PSNR at +5% or better over the presets and chroma formats, none of them worse than 0% in
# SSIMULACRA 2, and encode time up 10% at most. On the drawings and on the screen images, each on its own,
# no preset or chroma format may be worse than 0% in SSIMULACRA 2 either.
#
# EXPERIMENT_JOBS (default: all cores but one) encodes run at once; sizes and scores do not depend on
# it. The timing pass always runs one, and needs an otherwise idle machine. A file already complete in
# target/experiments/1402/run is not made again. A whole run takes about 14 CPU hours.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1402
work=target/experiments/1402/run
photos=target/experiments/1216/corpus
source=target/experiments/1036/source
images=$work/images
jobs=${EXPERIMENT_JOBS:-$(($(nproc) > 1 ? $(nproc) - 1 : 1))}
efforts="Fastest Fast Balanced Thorough"

git diff --quiet HEAD -- crates Cargo.lock tooling "$exp/knobs.patch" "$exp/run.sh" "$exp/drawings.tsv" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)

experiments/1216/fetch.sh
experiments/1036/fetch.sh
"$exp/fetch.sh"
git apply "$exp/knobs.patch"
trap 'git apply -R "$exp/knobs.patch"' EXIT
cargo build --release --quiet -p gamut-avif --example experiment_1216
mkdir -p "$work" "$exp/raw"
arm=$work/arm
cp target/release/examples/experiment_1216 "$arm"
git apply -R "$exp/knobs.patch"
trap - EXIT

# The images: every fourth tuning photograph by name; experiment #1036's screen images, drawn again;
# the two drawings experiment #1216 left out, to tune on, and those of drawings.tsv, held out.
if [ ! -d "$work/images-ready" ]; then
  mkdir -p "$images"/{photo,screen,drawing}/{tuning,held-out} "$work"/{fonts,archive,overlaid/{tuning,held-out}}
  find "$photos/tuning" -name '*.png' | LC_ALL=C sort | awk 'NR % 4 == 1' |
    xargs -I{} cp {} "$images/photo/tuning/"
  cp "$photos"/held-out/*.png "$images/photo/held-out/"
  python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' \
    "$source/font/dejavu-2.37.zip" "$work/fonts"
  for set in tuning held-out; do
    for file in "$source/$set"/*.png; do
      "$arm" prepare capture "$file" "$images/screen/$set/$(basename "$file")"
    done
    for file in "$source/photo/$set"-*; do
      name=${file##*"$set"-}
      "$arm" prepare photo "$file" "$work/overlaid/$set/${name%.*}.png"
    done
  done
  python3 experiments/1036/render.py "$work/fonts/dejavu-fonts-ttf-2.37/ttf" "$work/overlaid" \
    "$images/screen"
  for name in adriankierman-report-page ularapi_Semarang_City_Logo; do
    unzip -p "$photos/archive/cid22-validation.zip" "CID22_validation_set/original/$name.png" \
      >"$work/archive/$name.png"
    "$arm" prepare drawing "$work/archive/$name.png" "$images/drawing/tuning/$name.png"
  done
  for file in target/experiments/1402/source/*.png; do
    "$arm" prepare drawing "$file" "$images/drawing/held-out/$(basename "$file")"
  done
  mkdir "$work/images-ready"
fi

# An arm's knobs. The curve is SVT-AV1's still-picture one, as experiment #1217 chose it.
declare -A arms=([off]="VAQ=off" [curve]="VAQ=150,5,2" [constant]="VAQ=150,5,2 CONSTANT=1")

# measured OUT ARM ARGS... : measures one arm into OUT, sorted, unless it is already there.
measured() {
  local out=$1 name=$2
  shift 2
  [ -s "$out" ] && return
  # shellcheck disable=SC2086 # a list of assignments
  env ${arms[$name]} "$arm" measure "$@" --jobs "$jobs" >"$work/unsorted.csv"
  { head -1 "$work/unsorted.csv" && tail -n +2 "$work/unsorted.csv" | LC_ALL=C sort; } >"$out"
}

# Tuning: at three qualities. The slowest preset is left out for its cost.
for effort in Fastest Fast Balanced; do
  for kind in photo screen drawing; do
    for name in off constant curve; do
      measured "$work/tuning-$name-$kind-$effort.csv" "$name" --set "$kind" \
        --dir "$images/$kind/tuning" --effort "$effort" --quality 25,45,70
    done
  done
done

# Held-out, once. Experiment #1036 scored the encoder without the curve on the photographs: as its arm
# `blocks` at the slowest preset and `sharp` at the others.
awk -F, -v OFS=, 'NR == 1 || (($7 == "Thorough") ? $1 == "blocks" : $1 == "sharp") {
  sub(/^[^,]*,/, ""); if (NR > 1) sub(/^[^,]*/, "photo"); print }' \
  experiments/1036/raw/held-out.csv >"$work/anchor.csv"
mkdir -p "$work/sample"
cp "$images"/photo/held-out/{dog,night,nyc}.png "$work/sample/"
measured "$work/sample.csv" off --set photo --dir "$work/sample" --quality 45
# All but the CPU time must repeat exactly.
unrepeated=$(tail -n +2 "$work/sample.csv" | cut -d, -f1-11 |
  grep -vxFf <(cut -d, -f1-11 "$work/anchor.csv") || true)
[ -z "$unrepeated" ] || {
  echo "refusing: this encoder does not repeat these rows of experiment #1036:" >&2
  echo "$unrepeated" >&2
  exit 1
}
for effort in $efforts; do
  awk -F, -v e="$effort" 'NR == 1 || $6 == e' "$work/anchor.csv" >"$work/held-out-off-photo-$effort.csv"
  measured "$work/held-out-curve-photo-$effort.csv" curve --set photo --dir "$images/photo/held-out" \
    --effort "$effort"
  for kind in screen drawing; do
    for name in off curve; do
      measured "$work/held-out-$name-$kind-$effort.csv" "$name" --set "$kind" \
        --dir "$images/$kind/held-out" --effort "$effort" --quality 25,45,70
    done
  done
done

collect() { # SPLIT ARMS... : every file of the split behind an `arm` column, one header
  local split=$1 name
  shift
  echo "arm,$(head -1 "$work/sample.csv")"
  for name in "$@"; do
    tail -q -n +2 "$work/$split-$name"-*.csv | LC_ALL=C sort | sed "s/^/$name,/"
  done
}
collect tuning off constant curve >"$exp/raw/tuning.csv"
collect held-out off curve >"$exp/raw/held-out.csv"
{
  echo "split,arm,kind,effort,chroma,metric,images,mean,median,min,max"
  for split in tuning held-out; do
    for name in constant curve; do
      for kind in photo screen drawing; do
        for effort in $efforts; do
          [ -s "$work/$split-$name-$kind-$effort.csv" ] || continue
          "$arm" compare "$work/$split-off-$kind-$effort.csv" "$work/$split-$name-$kind-$effort.csv" |
            awk -F, -v key="$split,$name,$kind,$effort" 'NR > 1 {
                split($4, at, /[:\/]/); k = at[2] "," $5
                if ($2 ~ /^(mean|median|min|max)$/) v[k, $2] = $6; else if ($6 != "") n[k]++ }
              END { for (k in n) print key "," k "," n[k] "," v[k, "mean"] "," v[k, "median"] "," v[k, "min"] "," v[k, "max"] }' |
            LC_ALL=C sort
        done
      done
    done
  done
} >"$exp/raw/bd-rate.csv"

# Time: serially, the arms in alternating order, round after round. Needs an idle machine. Many rounds
# over small crops, as in experiment #1217 and for its reason.
if [ ! -s "$work/time.csv" ]; then
  mkdir -p "$work/serial"
  for image in dog night nyc; do
    python3 experiments/1217/crop.py 128 "$images/photo/held-out/$image.png" "$work/serial/$image.png"
  done
  {
    echo "round,arm,$(head -1 "$work/sample.csv")"
    while read -r effort rounds; do
      for ((round = 0; round < rounds; round++)); do
        order="off curve"
        ((round % 2)) && order="curve off"
        for name in $order; do
          # shellcheck disable=SC2086 # a list of assignments
          env ${arms[$name]} "$arm" measure --set photo --dir "$work/serial" --effort "$effort" \
            --chroma 420 --quality 25,70 --jobs 1 | tail -n +2 | sed "s/^/$round,$name,/"
        done
      done
    done <<<$'Fastest 40\nFast 40\nBalanced 40\nThorough 20'
  } >"$work/time.part"
  mv "$work/time.part" "$work/time.csv"
fi
cp "$work/time.csv" "$exp/raw/time.csv"
python3 "$exp/time.py" "$exp/raw/time.csv" >"$exp/raw/time-summary.csv"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1402,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1216/corpus.tsv)",
  "screen_tsv_sha256": "$(sha experiments/1036/screen.tsv)",
  "drawings_tsv_sha256": "$(sha "$exp/drawings.tsv")",
  "knobs_patch_sha256": "$(sha "$exp/knobs.patch")",
  "decoder": "libavif $(git rev-parse HEAD:third_party/libavif), dav1d $(git rev-parse HEAD:third_party/dav1d)",
  "seeds": "render.py's and time.py's are in their source; encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF

column -t -s, "$exp/raw/bd-rate.csv"
column -t -s, "$exp/raw/time-summary.csv"
