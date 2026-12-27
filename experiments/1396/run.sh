#!/usr/bin/env bash
# Experiment #1396: what walking a block's non-zero history as one word buys gamut-jpeg's
# progressive refinement scans.
#
# Regenerates everything under experiments/1396/ except RESULTS.md (which reads it):
#   raw/before.csv, raw/head.csv
#                -- one row per input x decoder x sample, from the arm experiment #305 owns
#                   (crates/gamut-jpeg/examples/experiment_305.rs, columns in its module doc)
#   raw/quiet.csv
#                -- per turn (one binary in one round): the load average as it starts, its length, and
#                   how many CPUs every other process on the machine used, on average, while it ran
#   run.json     -- provenance: git SHA, the base SHA, rustc, lockfile hash, corpus SHA-256s, CPU,
#                   load average at start and end
#
# The method is experiment #305's: `head` is the tree as checked out, `before` is the same tree with
# crates/gamut-jpeg/src swapped back to BEFORE_SHA (the default branch this work started from) for
# one build. Both binaries are built first, then run in alternating rounds, so a change in the
# machine's load lands on both variants. Every round also times zune-jpeg and libjpeg-turbo, but in
# gamut's process, which moves zune-jpeg's time on the progressive stream: isolated.sh times each
# decoder alone, and is the source for any ratio to zune-jpeg.
# Which variant opens a round alternates too, so neither always runs on the warmer machine.
#
# The quiet rule: a run counts only if, in every turn, all other processes together used at most
# MAX_OTHER_CPUS of CPU time per second of the turn. That is the machine's busy time from /proc/stat
# less this script's own and its children's, so unlike a load average it does not count the arm
# itself, lag behind a build that starts mid-round, or carry the script's own builds. The first turn
# over the limit ends the run: nothing is recorded and no timing is printed, so a run cannot be
# judged by its result, or kept for its good rounds.
#
# EXPERIMENT_SAMPLES (default 100) sets the timed decodes per input x decoder x variant;
# EXPERIMENT_ROUNDS (default 10, must divide it) the number of alternations. Each round also gets
# one untimed warm-up decode per input x decoder. EXPERIMENT_WIDTH x EXPERIMENT_HEIGHT (default
# 6000 x 4000) sets the image size.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1396
raw=$exp/raw
work=target/experiments/1396
site=crates/gamut-jpeg/src
before_sha=847e2d6f
samples=${EXPERIMENT_SAMPLES:-100}
rounds=${EXPERIMENT_ROUNDS:-10}
width=${EXPERIMENT_WIDTH:-6000}
height=${EXPERIMENT_HEIGHT:-4000}
[ $((samples % rounds)) -eq 0 ] || {
  echo "refusing: EXPERIMENT_ROUNDS ($rounds) must divide EXPERIMENT_SAMPLES ($samples)" >&2
  exit 1
}
per_round=$((samples / rounds))
max_other_cpus=0.5

git diff --quiet HEAD -- "$site" || {
  echo "refusing: $site has uncommitted changes; commit or set them aside first" >&2
  exit 1
}
before_sha=$(git rev-parse --verify "$before_sha^{commit}") || {
  echo "refusing: the base commit is not in this clone; fetch the default branch first" >&2
  exit 1
}

mkdir -p "$work/corpus"
rm -f "$work"/corpus/*.jpg "$work"/*.csv "$work"/before.patch "$work"/arm-*
git diff --binary HEAD "$before_sha" -- "$site" >"$work/before.patch"
[ -s "$work/before.patch" ] || {
  echo "refusing: $site is the same at HEAD and at the base, so there is nothing to compare" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)

build_arm() {
  cargo build --release --quiet -p gamut-jpeg --example experiment_305
  cp target/release/examples/experiment_305 "$work/arm-$1"
}

git apply "$work/before.patch"
trap 'git apply -R "$work/before.patch"' EXIT
build_arm before
git apply -R "$work/before.patch"
trap - EXIT
build_arm head

load_start=$(cut -d' ' -f1-3 /proc/loadavg)
# "WALL MACHINE OWN": uptime in seconds, then CPU ticks the whole machine has been busy (all but idle
# and iowait) and those this script and its finished children used.
clock() {
  local up cpu self
  read -r up _ </proc/uptime
  read -r -a cpu </proc/stat
  self=$(<"/proc/$$/stat")
  read -r -a self <<<"${self##*) }"
  echo "$up $((cpu[1] + cpu[2] + cpu[3] + cpu[6] + cpu[7] + cpu[8]))" \
    "$((self[11] + self[12] + self[13] + self[14]))"
}

echo "round,variant,load_1min,seconds,other_cpus" >"$work/quiet.csv"
for ((r = 0; r < rounds; r++)); do
  order=(before head)
  [ $((r % 2)) -eq 0 ] || order=(head before)
  for v in "${order[@]}"; do
    load=$(cut -d' ' -f1 /proc/loadavg)
    turn_start=$(clock)
    "$work/arm-$v" --variant "$v" --samples "$per_round" --first-sample $((r * per_round)) \
      --header "$([ "$r" -eq 0 ] && echo true || echo false)" \
      --width "$width" --height "$height" --corpus-dir "$work/corpus" >>"$work/$v.csv"
    echo "$turn_start $(clock)" | awk -v hz="$(getconf CLK_TCK)" -v turn="$r,$v,$load" '
      { s = $4 - $1; printf "%s,%.1f,%.3f\n", turn, s, (($5 - $2) - ($6 - $3)) / hz / s }
    ' >>"$work/quiet.csv"
    tail -n 1 "$work/quiet.csv" | awk -F, -v max="$max_other_cpus" '{ exit !($5 <= max) }' || {
      echo "refusing to record: other processes were busy in turn $(tail -n 1 "$work/quiet.csv")" >&2
      exit 1
    }
  done
done
load_end=$(cut -d' ' -f1-3 /proc/loadavg)

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
mkdir -p "$raw"
cp "$work/before.csv" "$work/head.csv" "$work/quiet.csv" "$raw/"

sha() { sha256sum "$1" | cut -d' ' -f1; }
corpus_json=$(
  first=1
  for f in "$work"/corpus/*.jpg; do
    [ $first -eq 1 ] || printf ','
    first=0
    printf '\n    "%s": "%s"' "$(basename "$f")" "$(sha "$f")"
  done
)

cat >"$exp/run.json" <<EOF
{
  "issue": 1396,
  "git_sha": "$head_start",
  "before_sha": "$before_sha",
  "rustc": "$(rustc -vV | tr '\n' ';')",
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "width": $width,
  "height": $height,
  "samples_per_input_decoder_and_variant": $samples,
  "rounds": $rounds,
  "max_other_cpus_per_turn": $max_other_cpus,
  "corpus_sha256": {$corpus_json
  },
  "cpu_model": "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')",
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$load_end"
}
EOF

# Summary on stdout, per input: median decode times in milliseconds, head's change against before,
# head's ratio to zune-jpeg, and whether the two variants' output fingerprints are one value.
awk -F, '
  FNR == 1 { next }
  {
    run = FILENAME; sub(/.*\//, "", run); sub(/\.csv$/, "", run)
    d = run "/" $6
    t[$1, d, ++n[$1, d]] = $8
    if ($6 == "gamut" && !(($1, $9) in print_seen)) { print_seen[$1, $9] = 1; prints[$1]++ }
    if (!($1 in seen)) { seen[$1] = 1; order[++rows] = $1 }
  }
  function median(k, d,   m, i, j, a, tmp) {
    m = n[k, d]
    for (i = 1; i <= m; i++) a[i] = t[k, d, i]
    for (i = 1; i <= m; i++) for (j = i + 1; j <= m; j++) if (a[j] < a[i]) { tmp = a[i]; a[i] = a[j]; a[j] = tmp }
    return m % 2 ? a[(m + 1) / 2] : (a[m / 2] + a[m / 2 + 1]) / 2
  }
  END {
    printf "%-16s %10s %10s %8s %8s %8s %8s %7s\n", "input", "before_ms", "head_ms", "change", "zune_ms", "turbo_ms", "head_x", "output"
    for (r = 1; r <= rows; r++) {
      k = order[r]
      b = median(k, "before/gamut"); h = median(k, "head/gamut"); z = median(k, "head/zune-jpeg")
      printf "%-16s %10.1f %10.1f %+7.1f%% %8.1f %8.1f %8.2f %7s\n", k, b / 1e6, h / 1e6,
        (h / b - 1) * 100, z / 1e6, median(k, "head/libjpeg-turbo") / 1e6, h / z,
        prints[k] == 1 ? "same" : "DIFFERS"
    }
  }
' "$raw/before.csv" "$raw/head.csv"
