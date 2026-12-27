#!/usr/bin/env bash
# Downloads what the screen-content corpus of experiment #1036 is made from (`mise run
# fetch-screen-corpus`, ~20 MB) into target/experiments/1036/source/SET/, and checks every file
# against screen.tsv. run.sh crops the captures and renders the rest (render.py).
#
# Nothing here is committed to the repository, and no build or test needs it. The licence of each file
# was read at its source before the first download (RESULTS.md, "Screen corpus"):
#   tuning, held-out  screen captures -- CC0 1.0, from GB82-SC and Wikimedia Commons
#   photo             what the rendered overlays lie on -- CC0 1.0, from GB82 and Wikimedia Commons
#   font              DejaVu 2.37 -- the Bitstream Vera licence and public-domain additions
# A run with every file in place downloads nothing.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
source=target/experiments/1036/source

while IFS=$'\t' read -r set name hash url; do
  [ "$set" = "# set" ] && continue
  file=$source/$set/$name
  if [ ! -f "$file" ]; then
    mkdir -p "$source/$set"
    # Wikimedia refuses curl's own name, and a burst of requests.
    curl -sfL --retry 3 --limit-rate 4M -A 'curl-corpus-fetch/1.0' -o "$file.part" "$url"
    echo "$hash  $file.part" | sha256sum --quiet -c -
    mv "$file.part" "$file"
  fi
  echo "$hash  $file" | sha256sum --quiet -c -
done <experiments/1036/screen.tsv
echo "screen-content sources ready in $source"
