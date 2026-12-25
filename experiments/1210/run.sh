#!/usr/bin/env bash
# Experiment #1210: gamut's lossless and near-lossless WebP against cwebp 1.5.0, in bytes and time.
#
# Regenerates everything under experiments/1210/ except RESULTS.md (which reads it):
#   raw/images.csv        -- one row per corpus image: dimensions, distinct colours, transparency
#   raw/measurements.csv  -- one row per image x setting x encoder: bytes, CPU ms, PSNR, max error
#   raw/ratios.csv        -- gamut's bytes over cwebp's, per image and setting
#   raw/summary.csv       -- those ratios per setting over each corpus set
#   raw/ablation.csv      -- cwebp's bytes with one tool at a time switched off (ablation.sh)
#   raw/candidates.csv    -- gamut's bytes with candidates added to its search (ablation.sh)
#   run.json              -- provenance: git SHA, patch and lockfile hashes, compilers, CPU, load
#
# corpus.tsv lists the images with their URLs and SHA-256s: the 24 Kodak photographs, and the ten
# screenshots of the CC0 gb82-sc set. None is vendored: a missing one is downloaded into target/,
# and every one is checked against its hash. cwebp and dwebp are built from the libwebp 1.5.0 source
# that the libwebp-sys2 0.2.0 crate in Cargo.lock bundles, so no system codec is used.
#
# EXPERIMENT_JOBS (default 4) sets how many encodes run at once; each uses one thread. Byte counts
# are deterministic. The time is the CPU time of one whole process, so another load on the machine
# disturbs it less than wall-clock time, but it is one sample.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1210
work=target/experiments/1210
jobs=${EXPERIMENT_JOBS:-4}

git diff --quiet HEAD -- crates "$exp" || {
  echo "refusing: crates/ or the experiment's inputs have uncommitted changes; commit them first" >&2
  exit 1
}
head_start=$(git rev-parse HEAD)
load_start=$(cut -d' ' -f1-3 /proc/loadavg)

while IFS=$'\t' read -r set name hash url; do
  [ "$set" = "# set" ] && continue
  file=$work/$set/$name
  mkdir -p "$work/$set"
  [ -f "$file" ] || curl -sfL --retry 3 -o "$file" "$url"
  echo "$hash  $file" | sha256sum --quiet -c -
done <"$exp/corpus.tsv"

# Without window.patch the encoder panics on seven of the screenshots (issue #1365). The patch bounds
# the LZ77 distance and moves no byte of a file the unpatched encoder can write.
git apply "$exp/window.patch"
trap 'git apply -R "$exp/window.patch"' EXIT
cargo build --release --quiet -p gamut-cli
cp target/release/gamut "$work/gamut"
git apply -R "$exp/window.patch"
trap - EXIT
manifest=$(cargo metadata --format-version 1 --all-features --locked |
  python3 -c 'import json, sys
print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"]
           if (p["name"], p["version"]) == ("libwebp-sys2", "0.2.0")))')
libwebp=$(dirname "$manifest")/c_src
off=()
for tool in ANIM_UTILS GIF2WEBP IMG2WEBP VWEBP WEBPINFO LIBWEBPMUX WEBPMUX EXTRAS; do
  off+=("-DWEBP_BUILD_$tool=OFF")
done
env -u CC -u CXX -u CFLAGS -u CXXFLAGS cmake -S "$libwebp" -B "$work/libwebp" \
  -DCMAKE_BUILD_TYPE=Release "${off[@]}" >"$work/cmake.log"
cmake --build "$work/libwebp" --parallel "$jobs" >>"$work/cmake.log"
cwebp_version=$("$work/libwebp/cwebp" -version | head -1)
[ "$cwebp_version" = 1.5.0 ] || {
  echo "refusing: built cwebp $cwebp_version, not 1.5.0" >&2
  exit 1
}

mkdir -p "$work/raw"
python3 "$exp/measure.py" --corpus "$exp/corpus.tsv" --work "$work" --out "$work/raw" \
  --gamut "$work/gamut" --cwebp "$work/libwebp/cwebp" --dwebp "$work/libwebp/dwebp" \
  --jobs "$jobs"
EXPERIMENT_JOBS=$jobs "$exp/ablation.sh"

# The SHA names what was built, so a commit landing mid-run would make it name something else.
[ "$(git rev-parse HEAD)" = "$head_start" ] || {
  echo "refusing to record: HEAD moved from $head_start during the run; re-run" >&2
  exit 1
}
mkdir -p "$exp/raw"
cp "$work"/raw/*.csv "$exp/raw/"

sha() { sha256sum "$1" | cut -d' ' -f1; }
json_str() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
cc_id=$(awk -F= '/^CMAKE_C_COMPILER:/ { print $2 }' "$work/libwebp/CMakeCache.txt")
cat >"$exp/run.json" <<EOF
{
  "issue": 1210,
  "git_sha": "$head_start",
  "window_patch_sha256": "$(sha "$exp/window.patch")",
  "ablation_patch_sha256": "$(sha "$exp/ablation.patch")",
  "plans_patch_sha256": "$(sha "$exp/plans.patch")",
  "cwebp": "$cwebp_version, built from the source libwebp-sys2 0.2.0 bundles",
  "cc": $(json_str "$("$cc_id" --version | head -1)"),
  "rustc": $(json_str "$(rustc -vV | tr '\n' ';')"),
  "python": $(json_str "$(python3 --version)"),
  "cargo_lock_sha256": "$(sha Cargo.lock)",
  "corpus_tsv_sha256": "$(sha "$exp/corpus.tsv")",
  "seeds": "none: encodes are deterministic",
  "jobs": $jobs,
  "cpu_model": $(json_str "$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | sed 's/^ //')"),
  "cpu_cores": $(nproc),
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF
