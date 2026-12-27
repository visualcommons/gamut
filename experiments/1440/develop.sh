#!/usr/bin/env bash
# Develops the raw files `fetch.sh` downloaded into 16-bit linear Rec. 2020 masters (`mise run
# develop-meridian-corpus`, ~3 minutes and ~5 GB), and checks their samples against masters.sha256.
#
#   develop.sh [DIR]    default target/experiments/1440/corpus/masters, with {tuning,held-out}/ in it
#
# THREADS (default 4) is how many threads darktable gets; the samples do not depend on it. JOBS
# (default 1) is how many files are developed at once, at ~2 GB each. UNPINNED=1, which only run.sh
# sets, leaves the samples unchecked. EXPERIMENT (default 1440) is the experiment whose corpus.tsv and
# masters.sha256 are used, in its own directory; darktable stays where #1440 unpacked it.
#
# darktable is its project's own AppImage, pinned by SHA-256 and unpacked, not installed. It runs
# without OpenCL and with an empty configuration of its own, so nothing of the machine's enters: its
# default scene-referred workflow, with the sigmoid tone curve, is the whole recipe. The TIFF files
# hold the time they were written, so masters.sha256 pins the samples and not the files.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
version=5.8.0
digest=62dd003880061ca3840ec5087bfbf0a3873afffde55fedbd992a3a91d9607346
EXPERIMENT=${EXPERIMENT:-1440}
exp=experiments/$EXPERIMENT
work=$PWD/target/experiments/$EXPERIMENT
darktable=$PWD/target/experiments/1440/darktable
out=${1:-$work/corpus/masters}
export darktable THREADS="${THREADS:-4}" cli=$darktable/squashfs-root/usr/bin/darktable-cli

if [ ! -f "$darktable/unpacked-$version" ]; then
  mkdir -p "$darktable"
  image=$darktable/dt.AppImage
  [ -f "$image" ] || curl -sfL --retry 3 -o "$image" \
    "https://github.com/darktable-org/darktable/releases/download/release-$version/Darktable-$version-x86_64.AppImage"
  echo "$digest  $image" | sha256sum --quiet -c -
  chmod +x "$image"
  (cd "$darktable" && ./dt.AppImage --appimage-extract >/dev/null)
  touch "$darktable/unpacked-$version"
fi

develop() {
  [ ! -f "$2" ] || return 0
  state=$(mktemp -d "$darktable/state.XXXXXX")
  "$cli" "$1" "$state/out.tif" --hq true --apply-custom-presets false --icc-type LIN_REC2020 \
    --core --disable-opencl --configdir "$state/config" --cachedir "$state/cache" \
    --tmpdir "$state" --library :memory: -t "$THREADS" \
    --conf plugins/imageio/format/tiff/bpp=16 --conf plugins/imageio/format/tiff/compress=0 \
    --conf "plugins/darkroom/workflow=scene-referred (sigmoid)" >"$state/log" 2>&1 ||
    { cat "$state/log" >&2; return 1; }
  mv "$state/out.tif" "$2"
  rm -r "$state"
}
export -f develop

mkdir -p "$out/tuning" "$out/held-out"
grep -v '^#' "$exp/corpus.tsv" | while IFS=$'\t' read -r set name _; do
  printf '%s\n' "$work/corpus/raw/$set/$name" "$out/$set/${name%.*}.tif"
done | xargs -d '\n' -n 2 -P "${JOBS:-1}" bash -euc 'develop "$@"' develop

cargo build --quiet --release --locked --manifest-path tooling/meridian-lab/Cargo.toml
lab=$PWD/tooling/meridian-lab/target/release/meridian-lab
(cd "$out" && "$lab" digest tuning/*.tif held-out/*.tif) >"$work/masters.new"
[ -n "${UNPINNED:-}" ] || diff "$exp/masters.sha256" "$work/masters.new" >&2 || {
  echo "refusing: these masters are not those of masters.sha256" >&2
  exit 1
}
echo "masters ready in $out"
