#!/usr/bin/env bash
# Experiment #1036: the deblocking sharpness, per-superblock CDEF, three kinds of loop restoration, a
# screen-content detector and more block shapes in gamut-av1, each against the defaults the one before
# it left, on the photographs of experiment #1216 and a screen-content corpus. 8-bit SDR only.
#
# Regenerates everything under experiments/1036/ except RESULTS.md, knobs.patch, screen.tsv, the scripts
# and arms/:
#   raw/tuning-*.csv     -- the sweeps each choice was made on: every fourth tuning photograph
#   raw/screen-blocks.csv -- what the detector counts, for the tuning photographs and screen images
#   raw/screen-blocks-held-out.csv -- the same for the held-out ones
#   raw/held-out.csv     -- the arms scored on the whole held-out set
#   raw/screen-bytes.csv -- the held-out screen images coded with the tools on and as detected: the
#                           SHA-256 of each pair of files, and whether they are the same bytes
#   raw/bd-rate.csv      -- the BD-rates of the held-out arms, per summary
#   raw/time.csv         -- crops of three held-out photographs coded serially, the arms in turn
#   run.json             -- provenance
# The measured files have the columns of experiment #1216's arm, whose module doc describes them, behind
# an `arm` column. arms/ has a line per arm: its name and its knobs.
#
# knobs.patch turns the binary into every arm. Its knobs:
#   SHARP=s                 loop_filter_sharpness
#   CDEF=bits,rate          up to 1 << bits strength sets, picked per superblock; rate/64 bits a bit
#   LR=y,uv,unit,shift,rate restoration tools for luma and chroma: 1 default Wiener taps, 2 fitted taps,
#                           4 self-guided, >> 3 the rounds a fit is refined for; the unit's side, the
#                           chroma unit's halvings, and rate/64 bits a bit
#   SCREEN=0|1|2            the screen-content tools off, on, or as the detector says
#   TILE=ab,four,split,modes  masks of the sides offering A and B, and 4-way partitions; rectangles'
#                           transforms split (1) and typed (2); their modes besides the smooth ones: 1
#                           DC, 2 the directional too
#
# EXPERIMENT_JOBS (default: all cores but one) encodes run at once; sizes and scores do not depend on
# it. The timing pass always runs one, and needs an otherwise idle machine. A file already complete in
# target/experiments/1036/run is not made again. A whole run takes about 40 CPU hours.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1036
work=target/experiments/1036/run
photos=target/experiments/1216/corpus
source=target/experiments/1036/source
screen=$work/screen
jobs=${EXPERIMENT_JOBS:-$(($(nproc) > 1 ? $(nproc) - 1 : 1))}
rounds=20

git diff --quiet HEAD -- crates Cargo.lock tooling "$exp/knobs.patch" "$exp/arms" "$exp/run.sh" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)
mkdir -p "$work/subset" "$work/crops" "$work/serial" "$screen"/{tuning,held-out} "$work"/{fonts,photos}

experiments/1216/fetch.sh
"$exp/fetch.sh"
git apply "$exp/knobs.patch"
trap 'git apply -R "$exp/knobs.patch"' EXIT
cargo build --release --quiet -p gamut-avif --example experiment_1216
arm=$work/arm
cp target/release/examples/experiment_1216 "$arm"
git apply -R "$exp/knobs.patch"
trap - EXIT

# measured OUT ARMS ARGS... : measures every arm of ARMS into OUT, sorted, unless it is already there.
# REPLAY reuses one arm's block decisions in the next where only the in-loop filters differ, which
# changes no byte.
measured() {
  local out=$1 arms=$2
  shift 2
  [ -s "$out" ] && return
  REPLAY=1 ARMS=$arms "$arm" measure "$@" --jobs "$jobs" >"$work/unsorted.csv"
  { head -1 "$work/unsorted.csv" && tail -n +2 "$work/unsorted.csv" | LC_ALL=C sort; } >"$out"
}

# The screen corpus: the captures cropped, the photographs squared, and what render.py draws.
if [ ! -d "$work/corpus-ready" ]; then
  python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' \
    "$source/font/dejavu-2.37.zip" "$work/fonts"
  for set in tuning held-out; do
    mkdir -p "$work/photos/$set"
    for file in "$source/$set"/*.png; do
      "$arm" prepare capture "$file" "$screen/$set/$(basename "$file")"
    done
    for file in "$source/photo/$set"-*; do
      name=${file##*"$set"-}
      "$arm" prepare photo "$file" "$work/photos/$set/${name%.*}.png"
    done
  done
  python3 "$exp/render.py" "$work/fonts/dejavu-fonts-ttf-2.37/ttf" "$work/photos" "$screen"
  mkdir "$work/corpus-ready"
fi

# Tuning: every fourth photograph by name; the block shapes, at the slowest preset, on their centres.
find "$photos/tuning" -name '*.png' | LC_ALL=C sort | awk 'NR % 4 == 1' | xargs -I{} cp {} "$work/subset/"
for image in "$work"/subset/*.png; do
  python3 experiments/1217/crop.py 256 "$image" "$work/crops/${image##*/}"
done
mkdir -p "$exp/raw"
tuned() { # NAME DIR EFFORTS
  measured "$work/tuning-$1.csv" "$exp/arms/tuning-$1.txt" --set tuning --dir "$2" --effort "$3" \
    --quality 25,45,70
  cp "$work/tuning-$1.csv" "$exp/raw/"
}
tuned sharpness "$work/subset" Balanced
tuned filters "$work/subset" Balanced
tuned screen "$work/subset" Balanced,Fastest
tuned blocks "$work/crops" Thorough
counted() { # SET OUT
  "$arm" stats "$photos/$1" "$screen/$1" | sed "s,^$photos/$1,photo,; s,^$screen/$1,screen," >"$exp/raw/$2"
}
counted tuning screen-blocks.csv

# Held-out: each technique's one chosen setting, once.
held_out() { # NAME ARMS EFFORTS
  measured "$work/held-out-$1.csv" "$exp/arms/held-out-$2.txt" --set held-out --dir "$photos/held-out" \
    --effort "$3"
}
held_out Balanced Balanced Balanced
held_out fast fast Fastest,Fast
held_out Thorough Thorough Thorough
held_out screen screen Fastest,Fast,Balanced
held_out blocks blocks Thorough
{
  head -1 "$work/held-out-Balanced.csv"
  tail -q -n +2 "$work"/held-out-*.csv | LC_ALL=C sort
} >"$exp/raw/held-out.csv"
counted held-out screen-blocks-held-out.csv

# The held-out screen images, byte for byte: every quality at the fastest preset, one at the others.
bytes=$work/screen-bytes
if [ ! -d "$bytes/ready" ]; then
  for run in "Fastest 25,35,45,55,70,88" "Fast,Balanced,Thorough 45"; do
    ARMS=$exp/arms/screen-bytes.txt "$arm" code "$bytes" --set held-out --dir "$screen/held-out" \
      --effort "${run% *}" --quality "${run#* }" --jobs "$jobs"
  done
  mkdir "$bytes/ready"
fi
{
  echo "file,tools_on_sha256,detected_sha256,same"
  for file in "$bytes"/all/*.avif; do
    name=${file##*/}
    same=no
    cmp -s "$file" "$bytes/detected/$name" && same=yes
    echo "${name%.avif},$(sha256sum <"$file" | cut -c1-64),$(sha256sum <"$bytes/detected/$name" | cut -c1-64),$same"
  done
} >"$exp/raw/screen-bytes.csv"

{
  echo "arm,against,effort,chroma,metric,mean,min,max"
  while read -r name against; do
    for key in {420,444},{Fastest,Fast,Balanced,Thorough}; do
      chroma=${key%,*} effort=${key#*,}
      for side in "$name" "$against"; do
        awk -F, -v OFS=, -v a="$side" -v c="$chroma" -v e="$effort" \
          'NR == 1 || ($1 == a && $6 == c && $7 == e) { sub(/^[^,]*,/, ""); print }' \
          "$exp/raw/held-out.csv" >"$work/side-$side.csv"
      done
      [ "$(wc -l <"$work/side-$name.csv")" -gt 1 ] || continue
      "$arm" compare "$work/side-$against.csv" "$work/side-$name.csv" |
        awk -F, -v key="$name,$against,$effort,$chroma" \
          'NR > 1 { v[$5, $2] = $6; m[$5] } END { for (i in m) print key "," i "," v[i, "mean"] "," v[i, "min"] "," v[i, "max"] }'
    done
  done <<<$'sharp base\ncdef sharp\nwiener sharp\nself-guided sharp\nchroma-wiener sharp\nscreen sharp\nblocks sharp\nblocks base'
} >"$exp/raw/bd-rate.csv"

# Time: serially, the arms in alternating order, round after round. Needs an idle machine. Many rounds
# over small crops, as in experiment #1217 and for its reason.
for image in dog night nyc; do
  python3 experiments/1217/crop.py 128 "$photos/held-out/$image.png" "$work/serial/$image.png"
done
{
  echo "round,$(head -1 "$exp/raw/held-out.csv")"
  while read -r effort arms; do
    grep -h . "$exp"/arms/held-out-{"$effort",blocks}.txt | grep -E "^(${arms/ /|}) " >"$work/time.txt"
    for ((round = 0; round < rounds; round++)); do
      if ((round % 2)); then tac "$work/time.txt"; else cat "$work/time.txt"; fi >"$work/time-round.txt"
      ARMS=$work/time-round.txt "$arm" measure --set held-out --dir "$work/serial" --effort "$effort" \
        --chroma 420 --quality 25,70 --jobs 1 | tail -n +2 | sed "s/^/$round,/"
    done
  done <<<$'Balanced base sharp\nThorough sharp blocks'
} >"$exp/raw/time.csv"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1036,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1216/corpus.tsv)",
  "screen_tsv_sha256": "$(sha "$exp/screen.tsv")",
  "knobs_patch_sha256": "$(sha "$exp/knobs.patch")",
  "decoder": "libavif $(git rev-parse HEAD:third_party/libavif), dav1d $(git rev-parse HEAD:third_party/dav1d)",
  "seeds": "render.py's are in its source; encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF

column -t -s, "$exp/raw/bd-rate.csv"
