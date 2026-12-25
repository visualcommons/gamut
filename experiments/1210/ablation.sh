#!/usr/bin/env bash
# Experiment #1210, second half: which libwebp tools its lossless advantage over gamut comes from.
#
# Writes two files into target/experiments/1210/raw/, one row per corpus image x variant, at cwebp's
# `-lossless -m 4` and gamut's matching default:
#   raw/ablation.csv  -- cwebp 1.5.0 rebuilt with ablation.patch, which switches one tool at a time
#                        to what gamut-webp does instead:
#     clustering -- one prefix-code group for the image, instead of clustering block histograms
#     cost-parse -- no TraceBackwards, libwebp's cost-model LZ77 parse
#     predictor  -- predictors by least residual magnitude, instead of least estimated entropy
#   raw/candidates.csv -- gamut rebuilt with plans.patch, which adds candidates to its search:
#     no-predictor -- four plans with neither the predictor nor the colour transform
#     deep         -- LZ77 chains 64 times as long; only on the screenshots under 2 MP, for time
# run.sh calls it last, once the corpus is fetched and converted and dwebp is built, and records its
# output with the provenance. Run alone after that, it leaves the recorded files as they are.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
exp=experiments/1210
work=target/experiments/1210
jobs=${EXPERIMENT_JOBS:-4}
git diff --quiet HEAD -- crates "$exp/window.patch" "$exp/plans.patch" || {
  echo "refusing: crates/ or a patch has uncommitted changes; commit them first" >&2
  exit 1
}
[ -x "$work/libwebp/dwebp" ] || {
  echo "refusing: run $exp/run.sh first" >&2
  exit 1
}

source_dir=$(awk -F= '/^CMAKE_HOME_DIRECTORY:/ { print $2 }' "$work/libwebp/CMakeCache.txt")
rm -rf "$work/ablated-src" "$work/ablated"
cp -r "$source_dir" "$work/ablated-src"
chmod -R u+w "$work/ablated-src"
git apply --directory="$work/ablated-src" "$exp/ablation.patch"
off=()
for tool in ANIM_UTILS DWEBP GIF2WEBP IMG2WEBP VWEBP WEBPINFO LIBWEBPMUX WEBPMUX EXTRAS; do
  off+=("-DWEBP_BUILD_$tool=OFF")
done
env -u CC -u CXX -u CFLAGS -u CXXFLAGS cmake -S "$work/ablated-src" -B "$work/ablated" \
  -DCMAKE_BUILD_TYPE=Release "${off[@]}" >"$work/ablated.log"
cmake --build "$work/ablated" --parallel "$jobs" >>"$work/ablated.log"

git apply "$exp/window.patch" "$exp/plans.patch"
trap 'git apply -R "$exp/plans.patch" "$exp/window.patch"' EXIT
cargo build --release --quiet -p gamut-cli
cp target/release/gamut "$work/gamut-plans"
git apply -R "$exp/plans.patch" "$exp/window.patch"
trap - EXIT

export work
# One image x tool: encodes it, checks that dwebp returns the input, and prints the CSV row.
encode() {
  local pnm=$1 tool=$2 name out layout=-ppm
  name=$(basename "$(dirname "$pnm")"),$(basename "${pnm%.*}")
  out=$work/ablation-${name/,/-}-$tool
  case $pnm in *.pam) layout=-pam ;; esac
  WEBP_ABLATE=$tool "$work/ablated/cwebp" -quiet -lossless -m 4 -exact "$pnm" -o "$out.webp"
  "$work/libwebp/dwebp" -quiet "$out.webp" "$layout" -o "$out.pnm"
  cmp "$pnm" "$out.pnm"
  echo "$name,$tool,$(stat -c %s "$out.webp")"
  rm "$out.webp" "$out.pnm"
}
export -f encode
{
  echo "set,image,ablated,bytes"
  for pnm in "$work"/{kodak,screen}/*.p[pa]m; do
    for tool in none clustering cost-parse predictor clustering,cost-parse,predictor; do
      printf '%s\0%s\0' "$pnm" "$tool"
    done
  done | xargs -0 -n 2 -P "$jobs" bash -euo pipefail -c 'encode "$@"' _ | LC_ALL=C sort
} >"$work/raw/ablation.csv"
sed -i 's/clustering,cost-parse,predictor/all/' "$work/raw/ablation.csv"

# The same for one image x set of extra gamut candidates.
candidates() {
  local pnm=$1 extra=$2 name out layout=-ppm source=$1
  name=$(basename "$(dirname "$pnm")"),$(basename "${pnm%.*}")
  out=$work/candidates-${name/,/-}-$extra
  # gamut reads no PAM, so an image with transparency goes in as the PNG it came from.
  case $pnm in *.pam) layout=-pam source=${pnm%.pam}.png ;; esac
  GAMUT_PLANS=$extra "$work/gamut-plans" convert "$source" "$out.webp" -f -q --strip-metadata
  "$work/libwebp/dwebp" -quiet "$out.webp" "$layout" -o "$out.pnm"
  cmp "$pnm" "$out.pnm"
  echo "$name,$extra,$(stat -c %s "$out.webp")"
  rm "$out.webp" "$out.pnm"
}
export -f candidates
{
  echo "set,image,added,bytes"
  {
    for pnm in "$work"/{kodak,screen}/*.p[pa]m; do
      printf '%s\0%s\0' "$pnm" none "$pnm" no-predictor
    done
    for name in graph gui terminal windows95; do
      printf '%s\0%s\0' "$work/screen/$name".p[pa]m no-predictor+deep
    done
  } | xargs -0 -n 2 -P "$jobs" bash -euo pipefail -c 'candidates "$@"' _ | LC_ALL=C sort
} >"$work/raw/candidates.csv"

awk -F, 'NR > 1 { b[$1 "," $3] += $4 }
  END { for (k in b) { split(k, p, ","); printf "%-7s %-11s %10d %+.1f%%\n", p[1], p[2], b[k],
        100 * (b[k] / b[p[1] ",none"] - 1) } }' "$work/raw/ablation.csv" | sort
