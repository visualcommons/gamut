#!/usr/bin/env bash
# Experiment #1403: the rate-distortion multiplier λ of gamut-av1, chosen for each effort preset on the
# tuning photographs of experiment #1216 and scored once on its held-out ones. 8-bit SDR only.
#
# Regenerates everything under experiments/1403/ except RESULTS.md, knobs.patch and the scripts:
#   raw/tuning.csv   -- the sweep: every other tuning photograph, every fourth at the slowest preset
#   raw/chosen.csv   -- the multiplier choose.py picks for each preset from it
#   raw/uniform.csv  -- the default preset at the old and the doubled multiplier with every superblock at the
#                       frame's quantizer, to find out why experiment #1217's gain is gone. No choice reads it
#   raw/held-out.csv -- the chosen multipliers on the held-out photographs, screen images and drawings,
#                       for the presets that got one. The anchor is experiment #1402's rows, after a
#                       check that this encoder repeats a sample of them
#   raw/bd-rate.csv  -- the BD-rates of both, per summary
#   raw/time.csv     -- crops of three held-out photographs coded serially, the arms in turn
#   raw/time-summary.csv -- the median ratio of the pairs in it (time.py)
#                       held-out.csv, time.csv and time-summary.csv are absent if no preset leaves 64
#   run.json         -- provenance
# The measured files have the columns of experiment #1216's arm, whose module doc describes them, behind
# a `lambda` column: the multiplier in 1/64 of `q² / 1024`, which knobs.patch reads from LAMBDA. 64 is the
# encoder before this experiment.
#
# The rule that picks a multiplier is choose.py's, and the bar was fixed with it, before the sweep. The bar
# is the issue's, read as experiment #1402 read its own: the held-out means over every preset and chroma
# format, a preset left at 64 counting as 0%, are -1% or better in SSIMULACRA 2 and +2% at most in PSNR; no
# preset or chroma format is worse than 0% in SSIMULACRA 2; no preset's encode time is up more than 5%.
# Screen images and drawings are scored to be reported: the issue sets no bar for them.
#
# EXPERIMENT_JOBS (default: all cores but one) encodes run at once; sizes and scores do not depend on
# it. The timing pass always runs one, and needs an otherwise idle machine. A file already complete in
# target/experiments/1403/run is not made again. A whole run takes about six hours
# at eight jobs.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1403
work=target/experiments/1403/run
photos=target/experiments/1216/corpus
source=target/experiments/1036/source
images=$work/images
jobs=${EXPERIMENT_JOBS:-$(($(nproc) > 1 ? $(nproc) - 1 : 1))}
efforts="Fastest Fast Balanced Thorough"

git diff --quiet HEAD -- crates Cargo.lock tooling "$exp/knobs.patch" "$exp"/*.py "$exp/run.sh" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)

experiments/1216/fetch.sh
experiments/1036/fetch.sh
# Experiment #1402's knobs switch variance delta-q off, and its `prepare` draws the screen images and
# drawings.
git apply experiments/1402/knobs.patch
trap 'git apply -R experiments/1402/knobs.patch' EXIT
git apply "$exp/knobs.patch"
trap 'git apply -R "$exp/knobs.patch"
  git apply -R experiments/1402/knobs.patch' EXIT
cargo build --release --quiet -p gamut-avif --example experiment_1216
mkdir -p "$work" "$exp/raw"
arm=$work/arm
cp target/release/examples/experiment_1216 "$arm"
git apply -R "$exp/knobs.patch"
git apply -R experiments/1402/knobs.patch
trap - EXIT

# The images: every other tuning photograph by name, and of those every other again for the slowest
# preset; the held-out photographs; the held-out screen images and drawings, as experiment #1402 made them.
if [ ! -d "$work/images-ready" ]; then
  mkdir -p "$images"/{tuning,tuning-Thorough,photo,screen,drawing} "$work"/{fonts,overlaid/held-out}
  find "$photos/tuning" -name '*.png' | LC_ALL=C sort | awk 'NR % 2 == 1' |
    xargs -I{} cp {} "$images/tuning/"
  find "$images/tuning" -name '*.png' | LC_ALL=C sort | awk 'NR % 2 == 1' |
    xargs -I{} cp {} "$images/tuning-Thorough/"
  cp "$photos"/held-out/*.png "$images/photo/"
  python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' \
    "$source/font/dejavu-2.37.zip" "$work/fonts"
  mkdir -p "$work/rendered/held-out"
  for file in "$source/held-out"/*.png; do
    "$arm" prepare capture "$file" "$work/rendered/held-out/$(basename "$file")"
  done
  for file in "$source"/photo/held-out-*; do
    name=${file##*held-out-}
    "$arm" prepare photo "$file" "$work/overlaid/held-out/${name%.*}.png"
  done
  mkdir -p "$work/overlaid/tuning" "$work/rendered/tuning"
  for file in "$source"/photo/tuning-*; do
    name=${file##*tuning-}
    "$arm" prepare photo "$file" "$work/overlaid/tuning/${name%.*}.png"
  done
  python3 experiments/1036/render.py "$work/fonts/dejavu-fonts-ttf-2.37/ttf" "$work/overlaid" \
    "$work/rendered"
  cp "$work"/rendered/held-out/*.png "$images/screen/"
  mkdir "$work/images-ready"
fi

# measured OUT LAMBDA ARGS... : measures one arm into OUT, sorted, unless it is already there.
measured() {
  local out=$1 lambda=$2
  shift 2
  [ -s "$out" ] && return
  LAMBDA=$lambda "$arm" measure "$@" --jobs "$jobs" >"$work/unsorted.csv"
  { head -1 "$work/unsorted.csv" && tail -n +2 "$work/unsorted.csv" | LC_ALL=C sort; } >"$out.part"
  mv "$out.part" "$out"
}

# summary SPLIT KIND EFFORT LAMBDA : the bd-rate.csv rows of one measured file against its anchor.
summary() {
  "$arm" compare "$work/$1-$2-$3-64.csv" "$work/$1-$2-$3-$4.csv" |
    awk -F, -v key="$1,$2,$3,$4" 'NR > 1 {
        split($4, at, /[:\/]/); k = at[2] "," $5
        if ($2 ~ /^(mean|median|min|max)$/) v[k, $2] = $6; else if ($6 != "") n[k]++ }
      END { for (k in n) print key "," k "," n[k] "," v[k, "mean"] "," v[k, "median"] "," v[k, "min"] "," v[k, "max"] }' |
    LC_ALL=C sort
}
header="split,kind,effort,lambda,chroma,metric,images,mean,median,min,max"

# Tuning, on the whole ladder: experiment #1217 looked at three of its qualities. Half and three quarters
# are for the presets the larger multiplier lost at; the slowest preset is swept less for its cost.
sweep() { # EFFORT DIR LAMBDAS...
  local effort=$1 dir=$2 lambda
  shift 2
  for lambda in 64 "$@"; do
    measured "$work/tuning-photo-$effort-$lambda.csv" "$lambda" --set photo --dir "$dir" --effort "$effort"
  done
  for lambda in "$@"; do
    summary tuning photo "$effort" "$lambda" >>"$work/bd-rate.csv"
  done
}
echo "$header" >"$work/bd-rate.csv"
sweep Fastest "$images/tuning" 32 48 96 128
sweep Fast "$images/tuning" 32 48 96 128
sweep Balanced "$images/tuning" 48 96 128
sweep Thorough "$images/tuning-Thorough" 96 128
python3 "$exp/choose.py" "$work/bd-rate.csv" >"$exp/raw/chosen.csv"
column -t -s, "$work/bd-rate.csv"
cat "$exp/raw/chosen.csv"

# Afterwards: what the doubled multiplier does without variance delta-q.
for lambda in 64 128; do
  VAQ=off measured "$work/uniform-photo-Balanced-$lambda.csv" "$lambda" --set photo --dir "$images/tuning" \
    --effort Balanced
done
summary uniform photo Balanced 128 >>"$work/bd-rate.csv"

declare -A chosen
while IFS=, read -r effort lambda; do chosen[$effort]=$lambda; done < <(tail -n +2 "$exp/raw/chosen.csv")

# The drawings come from a server that makes a burst of downloads wait, so the sweep does not wait for them.
experiments/1402/fetch.sh
for file in target/experiments/1402/source/*.png; do
  "$arm" prepare drawing "$file" "$images/drawing/$(basename "$file")"
done

# Held-out, once. Experiment #1402's arm `curve` is this encoder before the change.
awk -F, -v OFS=, 'NR == 1 || $1 == "curve" { sub(/^[^,]*,/, ""); print }' \
  experiments/1402/raw/held-out.csv >"$work/anchor.csv"
mkdir -p "$work/sample"/{photo,screen,drawing}
cp "$images"/photo/{dog,night,nyc}.png "$work/sample/photo/"
for kind in screen drawing; do
  find "$images/$kind" -name '*.png' | LC_ALL=C sort | head -2 | xargs -I{} cp {} "$work/sample/$kind/"
done
for kind in photo screen drawing; do
  measured "$work/sample-$kind.csv" 64 --set "$kind" --dir "$work/sample/$kind" --quality 45
done
# All but the CPU time must repeat exactly.
unrepeated=$(tail -q -n +2 "$work"/sample-{photo,screen,drawing}.csv | cut -d, -f1-11 |
  grep -vxFf <(cut -d, -f1-11 "$work/anchor.csv") || true)
[ -z "$unrepeated" ] || {
  echo "refusing: this encoder does not repeat these rows of experiment #1402:" >&2
  echo "$unrepeated" >&2
  exit 1
}
for effort in $efforts; do
  lambda=${chosen[$effort]}
  [ "$lambda" = 64 ] && continue
  for kind in photo screen drawing; do
    quality=25,45,70
    [ "$kind" = photo ] && quality=25,35,45,55,70,88
    awk -F, -v e="$effort" -v k="$kind" 'NR == 1 || ($1 == k && $6 == e)' "$work/anchor.csv" \
      >"$work/held-out-$kind-$effort-64.csv"
    measured "$work/held-out-$kind-$effort-$lambda.csv" "$lambda" --set "$kind" --dir "$images/$kind" \
      --effort "$effort" --quality "$quality"
    summary held-out "$kind" "$effort" "$lambda" >>"$work/bd-rate.csv"
  done
done
cp "$work/bd-rate.csv" "$exp/raw/bd-rate.csv"

collect() { # SPLIT : every measured file of the split behind a `lambda` column, one header
  local file lambda
  echo "lambda,$(head -1 "$work/sample-photo.csv")"
  for file in "$work/$1"-*-*-*.csv; do
    [ -e "$file" ] || continue
    lambda=${file##*-}
    # The held-out anchor is experiment #1402's, and committed there.
    [ "$1/$lambda" = held-out/64.csv ] || tail -n +2 "$file" | sed "s/^/${lambda%.csv},/"
  done
}
collect tuning >"$exp/raw/tuning.csv"
collect uniform >"$exp/raw/uniform.csv"
collect held-out >"$exp/raw/held-out.csv"

# Time: serially, the arms in alternating order, round after round, over small crops, as in experiment
# #1402. Needs an idle machine.
if [ ! -s "$work/time.csv" ]; then
  mkdir -p "$work/serial"
  for image in dog night nyc; do
    python3 experiments/1217/crop.py 128 "$images/photo/$image.png" "$work/serial/$image.png"
  done
  {
    echo "round,lambda,$(head -1 "$work/sample-photo.csv")"
    while read -r effort rounds; do
      lambda=${chosen[$effort]}
      [ "$lambda" = 64 ] && continue
      for ((round = 0; round < rounds; round++)); do
        order="64 $lambda"
        ((round % 2)) && order="$lambda 64"
        for l in $order; do
          LAMBDA=$l "$arm" measure --set photo --dir "$work/serial" --effort "$effort" \
            --chroma 420 --quality 25,70 --jobs 1 | tail -n +2 | sed "s/^/$round,$l,/"
        done
      done
    done <<<$'Fastest 40\nFast 40\nBalanced 40\nThorough 20'
  } >"$work/time.part"
  mv "$work/time.part" "$work/time.csv"
fi
cp "$work/time.csv" "$exp/raw/time.csv"
python3 "$exp/time.py" "$exp/raw/time.csv" >"$exp/raw/time-summary.csv"
# A file of nothing but its header says nothing.
for file in held-out time time-summary; do
  [ "$(wc -l <"$exp/raw/$file.csv")" -gt 1 ] || rm "$exp/raw/$file.csv"
done

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1403,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1216/corpus.tsv)",
  "screen_tsv_sha256": "$(sha experiments/1036/screen.tsv)",
  "drawings_tsv_sha256": "$(sha experiments/1402/drawings.tsv)",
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
[ ! -f "$exp/raw/time-summary.csv" ] || column -t -s, "$exp/raw/time-summary.csv"
