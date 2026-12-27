#!/usr/bin/env bash
# Experiment #1401: what reading a TIFF page's strips straight into the page, and widening samples
# without taking pixels apart, buys gamut-tiff, and where that leaves it beside the `tiff` crate.
#
# Regenerates everything under experiments/1401/ except RESULTS.md (which reads it):
#   raw/times.csv -- one row per benchmark x variant x round: the median of SAMPLES decodes
#   raw/quiet.csv -- per turn (one variant in one round): its length, and how many CPUs every other
#                    process on the machine used, on average, while it ran
#   run.json      -- provenance: git SHA, the base SHA, rustc, lockfile hash, CPU, load averages
#
# The timer is the crate's own benchmark, crates/gamut-tiff/benches/codec.rs, whose images are
# generated. `head` is the tree as checked out. `before` is the same tree with the three changed
# crates' src/ swapped back to BEFORE_SHA for one build, so both run the same benchmark. The two
# binaries are built first and then alternate, and which opens a round alternates too.
#
# Every benchmark runs in a process of its own: one decoder reading one file. The `tiff` crate is the
# same code in both variants, so its times there are the control.
#
# The quiet rule is experiment #1396's: a run counts only if, in every turn, all other processes
# together used at most MAX_OTHER_CPUS of CPU time per second of the turn, from /proc/stat less this
# script's own and its children's. The first turn over the limit ends the run: nothing is recorded
# and no timing is printed, so a run cannot be judged by its result, or kept for its good rounds.
#
# `run.sh --check` builds both binaries and runs every benchmark once, records and prints no timing,
# and ignores the quiet rule: it proves the script works on a machine that is busy.
#
# EXPERIMENT_ROUNDS (default 10) and EXPERIMENT_SAMPLES (default 50) size a run.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1401
raw=$exp/raw
work=target/experiments/1401
sites=(crates/gamut-core/src crates/gamut-deflate/src crates/gamut-tiff/src)
before_sha=82c7726d2b0760a13b86bc59b19569a59983a731
rounds=${EXPERIMENT_ROUNDS:-10}
samples=${EXPERIMENT_SAMPLES:-50}
max_other_cpus=0.5
check=false
if [ "${1:-}" = --check ]; then
  check=true
  rounds=1
  samples=1
fi

groups=(
  decode_uncompressed_rgb16::gamut decode_uncompressed_rgb16::tiff_crate
  decode_deflate_rgb8::gamut decode_deflate_rgb8::tiff_crate
  decode_deflate_rgb8::gamut_to_rgb16 decode_deflate_rgb8::tiff_crate_to_rgb16
  decode_lzw_rgb16::gamut decode_lzw_rgb16::tiff_crate
)
benches=(decode_lzw)
for group in "${groups[@]}"; do benches+=("$group::gamut" "$group::tiff"); done

git diff --quiet HEAD -- "${sites[@]}" crates/gamut-tiff Cargo.lock || {
  echo "refusing: what is measured has uncommitted changes; commit them first" >&2
  exit 1
}
git cat-file -e "$before_sha^{commit}" || {
  echo "refusing: the base commit is not in this clone; fetch the default branch first" >&2
  exit 1
}
mkdir -p "$work"
rm -f "$work"/*
git diff --binary HEAD "$before_sha" -- "${sites[@]}" >"$work/before.patch"
[ -s "$work/before.patch" ] || {
  echo "refusing: the sources are the same at HEAD and at the base, so there is nothing to compare" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)

build_arm() {
  local binary
  binary=$(cargo bench -p gamut-tiff --bench codec --no-run --message-format json 2>"$work/build.log" |
    jq -r 'select(.target.name? == "codec" and .executable != null) | .executable') || {
    cat "$work/build.log" >&2
    return 1
  }
  cp "$binary" "$work/arm-$1"
}

git apply "$work/before.patch"
trap 'git apply -R "$work/before.patch"' EXIT
build_arm before
git apply -R "$work/before.patch"
trap - EXIT
build_arm head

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

# Runs one benchmark in its own process and prints its median in nanoseconds. Divan's row for a
# leaf is "<name> <fastest> <unit> │ <slowest> │ <median> <unit> │ <mean> │ <samples> │ <iters>".
median_ns() {
  "$1" --bench "^codec::$2\$" --sample-count "$samples" --sample-size 1 2>>"$work/bench.log" |
    awk -F'│' -v want="$samples" '
      BEGIN { scale["ns"] = 1; scale["µs"] = 1e3; scale["ms"] = 1e6; scale["s"] = 1e9 }
      # From the right, because the tree drawing puts a variable number of bars on the left.
      NF >= 6 && $(NF - 1) + 0 == want && $NF + 0 > 0 {
        split($(NF - 3), median, " ")
        if (median[2] in scale) { rows++; ns = median[1] * scale[median[2]] }
      }
      END { if (rows != 1) exit 1; printf "%.0f\n", ns }'
}

load_start=$(cut -d' ' -f1-3 /proc/loadavg)
echo "round,variant,benchmark,file,median_ns" >"$work/times.csv"
echo "round,variant,seconds,other_cpus" >"$work/quiet.csv"
for ((r = 0; r < rounds; r++)); do
  order=(before head)
  [ $((r % 2)) -eq 0 ] || order=(head before)
  for v in "${order[@]}"; do
    turn_start=$(clock)
    for bench in "${benches[@]}"; do
      ns=$(median_ns "$work/arm-$v" "$bench") || {
        echo "refusing: $bench did not print exactly one median; see $work/bench.log" >&2
        exit 1
      }
      case $bench in
        *::*) echo "$r,$v,${bench%::*},${bench##*::},$ns" ;;
        *) echo "$r,$v,$bench,gamut,$ns" ;;
      esac >>"$work/times.csv"
    done
    echo "$turn_start $(clock)" | awk -v hz="$(getconf CLK_TCK)" -v turn="$r,$v" '
      { s = $4 - $1; printf "%s,%.1f,%.3f\n", turn, s, (($5 - $2) - ($6 - $3)) / hz / s }
    ' >>"$work/quiet.csv"
    $check || tail -n 1 "$work/quiet.csv" | awk -F, -v max="$max_other_cpus" '{ exit !($4 <= max) }' || {
      echo "refusing to record: other processes were busy in turn $(tail -n 1 "$work/quiet.csv")" >&2
      exit 1
    }
  done
done
load_end=$(cut -d' ' -f1-3 /proc/loadavg)

if $check; then
  echo "check passed: $(($(wc -l <"$work/times.csv") - 1)) medians read, none recorded"
  exit 0
fi

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
mkdir -p "$raw"
cp "$work/times.csv" "$work/quiet.csv" "$raw/"

cat >"$exp/run.json" <<JSON
{
  "issue": 1401,
  "git_sha": "$head_start",
  "before_sha": "$before_sha",
  "rustc": "$(rustc -vV | tr '\n' ';')",
  "cargo_lock_sha256": "$(sha256sum Cargo.lock | cut -d' ' -f1)",
  "rounds": $rounds,
  "samples_per_benchmark_variant_and_round": $samples,
  "max_other_cpus_per_turn": $max_other_cpus,
  "cpu_model": "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')",
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$load_end"
}
JSON

# Summary on stdout: the median over rounds, before and after, and the change.
awk -F, '
  NR == 1 { next }
  {
    k = $3 " " $4
    t[k, $2, ++n[k, $2]] = $5
    if (!(k in seen)) { seen[k] = 1; order[++rows] = k }
  }
  function median(k, v,   m, i, j, a, tmp) {
    m = n[k, v]
    for (i = 1; i <= m; i++) a[i] = t[k, v, i]
    for (i = 1; i <= m; i++) for (j = i + 1; j <= m; j++) if (a[j] < a[i]) { tmp = a[i]; a[i] = a[j]; a[j] = tmp }
    return m % 2 ? a[(m + 1) / 2] : (a[m / 2] + a[m / 2 + 1]) / 2
  }
  END {
    printf "%-48s %10s %10s %8s\n", "benchmark, file", "before_ms", "head_ms", "change"
    for (r = 1; r <= rows; r++) {
      b = median(order[r], "before"); h = median(order[r], "head")
      printf "%-48s %10.3f %10.3f %+7.1f%%\n", order[r], b / 1e6, h / 1e6, (h / b - 1) * 100
    }
  }
' "$raw/times.csv"
