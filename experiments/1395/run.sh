#!/usr/bin/env bash
# Experiment #1395: the shared colour and transform kernels before and after their speed-ups.
#
# Writes raw/<crate>-<arm>-<round>.txt: divan's report for each crate's benchmark, with the kernels'
# sources as they stood at before_sha ("before") and as checked out ("after"), run alternately, and
# raw/gamut-cmm-mat-shaper.txt: that benchmark's row alone from 15 more alternate runs, because its
# difference is small enough for one unlucky run to hide it.
# raw/gamut-cmm-levels.txt: every gamut-cmm optimization level, "after" only, for the table in that
# crate's STATUS.md, and raw/environment.txt: commit, compiler, CPU, and the load average around the
# runs. RESULTS.md reads them.
#
# Both arms run the benchmarks as checked out. before_sha is the default branch the work started
# from. Take the timings on a quiet machine. The script refuses to run over uncommitted changes to
# the sources it swaps.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
raw=experiments/1395/raw
before_sha=847e2d6f6ff4bede9b715aec2c222a0d2fb217a1
sources=(crates/gamut-dsp/src crates/gamut-color/src crates/gamut-cmm/src)
benches=(gamut-dsp:transforms:'jpeg|adst' gamut-color:color:'matrix|yuv'
  gamut-cmm:pipeline:'mat_shaper|fixed16|lcms2_optimized')

git diff --quiet HEAD -- "${sources[@]}" || {
  echo "refusing: the kernels' sources have uncommitted changes" >&2
  exit 1
}
git cat-file -e "$before_sha^{commit}" || {
  echo "refusing: $before_sha is not in this clone" >&2
  exit 1
}

build() {
  CARGO_TARGET_DIR=target/experiments/1395/$1 \
    cargo bench -p gamut-dsp -p gamut-color -p gamut-cmm --benches --no-run
}
restore() { git checkout HEAD -- "${sources[@]}"; }

trap restore EXIT
git checkout "$before_sha" -- "${sources[@]}"
build before
restore
trap - EXIT
build after

mkdir -p "$raw"
{
  git rev-parse HEAD
  rustc -V
  grep -m1 'model name' /proc/cpuinfo
  uptime
} >"$raw/environment.txt"
# Exactly one executable of a name exists per arm: each has a target directory of its own.
binary() { find "target/experiments/1395/$1/release" -type f -name "$2-*" -perm -u+x; }
for round in 1 2; do
  for arm in before after; do
    for bench in "${benches[@]}"; do
      IFS=: read -r crate name filter <<<"$bench"
      "$(binary "$arm" "$name")" --bench "$filter" >"$raw/$crate-$arm-$round.txt"
    done
  done
done
for _ in {1..15}; do
  for arm in before after; do
    echo "$arm $("$(binary "$arm" pipeline)" --bench mat_shaper 2>/dev/null | grep mat_shaper_8)"
  done
done >"$raw/gamut-cmm-mat-shaper.txt"
"$(binary after pipeline)" --bench shaper_ --sample-count 60 >"$raw/gamut-cmm-levels.txt"
uptime >>"$raw/environment.txt"
