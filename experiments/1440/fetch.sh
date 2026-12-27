#!/usr/bin/env bash
# Downloads the raw photographs of experiment #1440 (`mise run fetch-meridian-corpus`, ~0.9 GB) into
# target/experiments/1440/corpus/raw/{tuning,held-out}/, and checks every file against corpus.tsv.
#
# Nothing here is committed to the repository, and no build or test needs it. Every file is from
# https://raw.pixls.us, whose listing gave its licence as CC0 1.0 when it was chosen (RESULTS.md,
# "Corpus"). A run with every file in place downloads nothing.
#
# EXPERIMENT (default 1440) is the experiment whose corpus.tsv is fetched, into its own directory.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
EXPERIMENT=${EXPERIMENT:-1440}
tsv=experiments/$EXPERIMENT/corpus.tsv
raw=target/experiments/$EXPERIMENT/corpus/raw
mkdir -p "$raw/tuning" "$raw/held-out"

fetch() {
  file=$1/$2/$3
  if [ ! -f "$file" ]; then
    curl -sfL --retry 3 -A corpus-fetch/1.0 -o "$file.part" "$5"
    echo "$4  $file.part" | sha256sum --quiet -c -
    mv "$file.part" "$file"
  fi
  echo "$4  $file" | sha256sum --quiet -c -
}
export -f fetch

# Three at a time, to go easy on a volunteers' server.
grep -v '^#' "$tsv" | cut -f 1-4 | tr '\t' '\n' |
  xargs -d '\n' -n 4 -P 3 bash -euc 'fetch "$@"' fetch "$raw"

# The lab reads whole directories, so a file the list does not name would enter the measurement.
extra=$(find "$raw" -type f | sort |
  comm -13 <(grep -v '^#' "$tsv" | awk -F '\t' -v raw="$raw" '{print raw "/" $1 "/" $2}' | sort) -)
[ -z "$extra" ] || {
  echo "refusing: files corpus.tsv does not list:" >&2
  echo "$extra" >&2
  exit 1
}
echo "raw files ready in $raw: $(find "$raw/tuning" -type f | wc -l) tuning and" \
  "$(find "$raw/held-out" -type f | wc -l) held-out"
