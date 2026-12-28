#!/usr/bin/env bash
# Experiment #1257: the libaom cpu-used, and libavif speed, each gamut-av1 effort preset compares with,
# by single-threaded encode time at a matched quantizer. 8-bit 4:2:0 photographs only.
#
# Regenerates everything under experiments/1257/ except RESULTS.md and ppm.py:
#   raw/run-1.csv, raw/run-2.csv
#                    -- one row per image x cq-level x encoder setting, the whole measurement made twice,
#                       from crates/gamut-av1/examples/experiment_1257.rs (columns in its module doc)
#   raw/times.csv    -- per run, preset time over libaom time at every cpu-used, geometric mean
#   raw/nearest.csv  -- per run, the cpu-used whose ratio is nearest to 1 on a log scale
#   raw/bd-rate.csv  -- BD-rate of every preset against every cpu-used
#   run.json         -- provenance: git SHA, rustc, lockfile and corpus hashes, CPU, load average
#
# The images are a fixed subset of experiment #1216's held-out photographs, IMAGES below. Encodes run one
# at a time and every setting codes one image at one quantizer before the next, so a slow spell of
# the machine falls on all of them. Needs an otherwise idle machine.
#
# An image already complete in target/experiments/1257/ at this commit is not measured again, so an
# interrupted run resumes.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1257
photos=target/experiments/1216/corpus/held-out
images=(dog night nyc)

git diff --quiet HEAD -- crates Cargo.lock tooling "$exp/run.sh" "$exp/ppm.py" || {
  echo "refusing: the encoder or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
work=target/experiments/1257/$head_start
mkdir -p "$work" "$exp/raw"
exec 9>"$work/lock"
flock -n 9 || {
  echo "refusing: another run of this commit is under way" >&2
  exit 1
}
[ -f "$work/load" ] || cut -d' ' -f1-3 /proc/loadavg >"$work/load"

experiments/1216/fetch.sh
cargo build --release --quiet -p gamut-av1 --example experiment_1257
arm=$work/arm
cp target/release/examples/experiment_1257 "$arm"

for run in 1 2; do
  for image in "${images[@]}"; do
    [ -s "$work/$run-$image.csv" ] && continue
    mkdir -p "$work/$image"
    python3 -B "$exp/ppm.py" "$photos/$image.png" "$work/$image/$image.ppm"
    "$arm" measure --dir "$work/$image" >"$work/part.csv"
    mv "$work/part.csv" "$work/$run-$image.csv"
  done
  {
    head -1 "$work/$run-${images[0]}.csv"
    for image in "${images[@]}"; do tail -n +2 "$work/$run-$image.csv"; done
  } >"$work/run-$run.csv"
done
# All but the CPU time must repeat exactly.
cmp <(cut -d, -f1-9 "$work/run-1.csv") <(cut -d, -f1-9 "$work/run-2.csv")

"$arm" times "$work/run-1.csv" "$work/run-2.csv" >"$work/times.csv"
"$arm" rates "$work/run-1.csv" >"$work/bd-rate.csv"
awk -F, -v OFS=, '
  NR == 1 { print; next }
  { key = $1 FS $2; d = log($5); if (d < 0) d = -d }
  !(key in best) || d < best[key] { best[key] = d; row[key] = $0; if (!(key in seen)) { seen[key]; order[++n] = key } }
  END { for (i = 1; i <= n; i++) print row[order[i]] }' "$work/times.csv" >"$work/nearest.csv"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
cp "$work"/{run-1,run-2,times,nearest,bd-rate}.csv "$exp/raw/"

sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cat >"$exp/run.json" <<EOF
{
  "issue": 1257,
  "git_sha": "$head_start",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha experiments/1216/corpus.tsv)",
  "images": "${images[*]}",
  "libaom": "$(git rev-parse HEAD:third_party/aom)",
  "libavif": "$(git rev-parse HEAD:third_party/libavif)",
  "seeds": "none: encodes are deterministic",
  "jobs": 1,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc),
  "load_average_start": "$(cat "$work/load")",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF

column -t -s, "$exp/raw/nearest.csv"
