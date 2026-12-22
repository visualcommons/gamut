#!/usr/bin/env bash
# Experiment #1284: gamut-webp's rate-distortion mode decision against the lowest-SAD decision it
# replaced, and against libwebp at the same method, on the 24 Kodak images.
#
# Regenerates everything under experiments/1284/ except RESULTS.md (which reads it):
#   raw/before.csv   -- one row per image x encoder x quality for crates/gamut-webp/src as it stood
#                       at before_sha below, and for libwebp (columns in the module doc of
#                       crates/gamut-webp/examples/experiment_1284.rs)
#   raw/after.csv    -- the same for the tree as checked out
#   raw/bdrate.csv   -- per image, and their mean, for each pair of encoders and metric
#   run.json         -- provenance: git SHA, rustc, lockfile hashes, input SHA-256s, CPU
#
# The corpus is not vendored. Point EXPERIMENT_KODAK at a directory holding kodim01.png ..
# kodim24.png (https://r0k.us/graphics/kodak/); run.json records each file's SHA-256.
#
# Encodes are deterministic, so there is one sample per point; `encode_ms` is one wall-clock
# encode with eight running at once, an order of magnitude and not a benchmark. The script refuses
# to run if crates/gamut-webp/src carries uncommitted changes.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1284
raw=$exp/raw
work=target/experiments/1284
site=crates/gamut-webp/src
before_sha=9ebefcbffa37a4441a6d584030c62ab09222dfa0
kodak=${EXPERIMENT_KODAK:?set EXPERIMENT_KODAK to the directory holding kodim01.png .. kodim24.png}

images=()
for n in $(seq -w 1 24); do
  [ -f "$kodak/kodim$n.png" ] || {
    echo "refusing: $kodak/kodim$n.png is missing" >&2
    exit 1
  }
  images+=("$kodak/kodim$n.png")
done
git diff --quiet HEAD -- "$site" || {
  echo "refusing: $site has uncommitted changes; commit or set them aside first" >&2
  exit 1
}
git cat-file -e "$before_sha^{commit}" || {
  echo "refusing: $before_sha is not in this clone; fetch the default branch first" >&2
  exit 1
}

mkdir -p "$work"
rm -f "$work"/*.csv "$work"/before.patch "$work"/arm-*
git diff --binary HEAD "$before_sha" -- "$site" >"$work/before.patch"
head_start=$(git rev-parse HEAD)
dirty_start=$(git diff --quiet HEAD && echo false || echo true)

build_arm() {
  cargo build --release --quiet -p gamut-webp --example experiment_1284
  cp target/release/examples/experiment_1284 "$work/arm-$1"
}
git apply "$work/before.patch"
trap 'git apply -R "$work/before.patch"' EXIT
build_arm before
git apply -R "$work/before.patch"
trap - EXIT
build_arm after

"$work/arm-before" measure --build before --libwebp "${images[@]}" >"$work/before.csv"
"$work/arm-after" measure --build after "${images[@]}" >"$work/after.csv"

echo "image,anchor,test,metric,bd_rate_pct,overlap_lo,overlap_hi" >"$work/bdrate.csv"
for pair in before-m4:after-m4 before-m6:after-m6 libwebp-m4:before-m4 libwebp-m4:after-m4 \
  libwebp-m6:after-m6 after-m4:after-m6; do
  for metric in ssimulacra2 psnr_rgb; do
    "$work/arm-after" bdrate --anchor "${pair%:*}" --test "${pair#*:}" --metric "$metric" \
      "$work/before.csv" "$work/after.csv" | tail -n +2 >>"$work/bdrate.csv"
  done
done

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
mkdir -p "$raw"
cp "$work"/before.csv "$work"/after.csv "$work"/bdrate.csv "$raw/"

sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
inputs_json=$(
  first=1
  for i in "${images[@]}"; do
    [ $first -eq 1 ] || printf ','
    first=0
    printf '\n    "%s": "%s"' "$(basename "$i")" "$(sha "$i")"
  done
)
cat >"$exp/run.json" <<EOF
{
  "issue": 1284,
  "git_sha": "$head_start",
  "git_dirty": $dirty_start,
  "before_sha": "$before_sha",
  "libwebp": "1.5.0, as libwebp-sys2 0.2.0 bundles it",
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "rust_toolchain_toml_sha256": "$(sha rust-toolchain.toml)",
  "seeds": "none: encodes are deterministic",
  "input_sha256": {$inputs_json
  },
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc)
}
EOF

echo "mean BD-rate %, negative is smaller at equal score"
awk -F, '$1 == "mean" { printf "  %-10s -> %-10s %-12s %8s\n", $2, $3, $4, $5 }' "$raw/bdrate.csv"
echo "mean encode ms (loaded machine)"
awk -F, 'FNR > 1 { s[$2] += $8; n[$2]++ } END { for (e in s) printf "  %-10s %6.0f\n", e, s[e] / n[e] }' \
  "$raw/before.csv" "$raw/after.csv" | sort
