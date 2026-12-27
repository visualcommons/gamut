#!/usr/bin/env bash
# Downloads the held-out drawings of experiment #1402 (~8 MB) into target/experiments/1402/source/, and
# checks every file against drawings.tsv. run.sh scales them.
#
# Nothing here is committed to the repository, and no build or test needs it. Every file is CC0 1.0, as
# its page on Wikimedia Commons states, read before the first download.
# A run with every file in place downloads nothing.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
source=target/experiments/1402/source
mkdir -p "$source"

while IFS=$'\t' read -r name hash url; do
  [ "$name" = "# name" ] && continue
  file=$source/$name
  if [ ! -f "$file" ]; then
    # Wikimedia refuses curl's own name, and answers a burst with 429 and a time to come back.
    curl -sfL --retry 5 --limit-rate 4M -A 'curl-corpus-fetch/1.0' -o "$file.part" "$url"
    echo "$hash  $file.part" | sha256sum --quiet -c -
    mv "$file.part" "$file"
  fi
  echo "$hash  $file" | sha256sum --quiet -c -
done <experiments/1402/drawings.tsv
echo "drawings ready in $source"
