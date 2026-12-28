#!/usr/bin/env bash
# Experiment #1473: feedback from Butteraugli on the quantisation of each block. record.pkl holds the
# plan, and RESULTS.md the verdict.
#
# The feedback is no part of the encoder. A copy of the tree is patched instead: feedback.patch gives
# the lab the loop and the encoder a quantiser for each block, and butteraugli-map.patch makes the metric
# library say where it sees the error.
#
# Regenerates raw/rd.csv, every encode with its scores; raw/compare.csv, the BD-rates against the
# baseline; and run.pkl. EXPERIMENT_JOBS=6 takes a few minutes and about 9 GB.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
patches=$PWD/experiments/1473
tree=$PWD/target/experiments/1473/tree
rm -rf "$tree"
mkdir -p "$tree"
git ls-files -z crates tooling Cargo.toml Cargo.lock README.md LICENSE-\* rust-toolchain.toml | tar -c --null -T - | tar -x -C "$tree"
git apply --directory="${tree#"$PWD/"}" "$patches/feedback.patch"
git clone -q https://github.com/visualcommons/iqa-rs "$tree/target/iqa"
git -C "$tree/target/iqa" checkout -q d6e23d99ac176e46248e497919f29788c957ee35
git -C "$tree/target/iqa" submodule --quiet update --init
git -C "$tree/target/iqa" apply "$patches/butteraugli-map.patch"
export EXPERIMENT_LAB=$tree/tooling/meridian-lab

exec tooling/meridian-lab/experiment.sh 1473 \
  'meridian:best' \
  'meridian:best+feedback=2/0.1' \
  'meridian:best+feedback=1/0.2' \
  'meridian:best+feedback=2/0.3'
