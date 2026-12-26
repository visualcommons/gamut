#!/usr/bin/env bash
# Downloads the photographic corpus of experiment #1216 (`mise run fetch-avif-corpus`, ~27 MB) into
# target/experiments/1216/corpus/{tuning,held-out}/, and checks every file against corpus.tsv.
#
# Nothing here is committed to the repository, and no build or test needs it. The licence of each set
# was read at its source before the first download (RESULTS.md, "Corpus"):
#   tuning    CID22 validation set, reference images -- CC BY-SA 4.0, Cloudinary
#   held-out  GB82 image set -- CC0 1.0
# corpus.tsv: an `archive` row is a file other rows are members of; a url `ARCHIVE#MEMBER` names one.
# A run with every file in place downloads nothing.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
tsv=experiments/1216/corpus.tsv
work=target/experiments/1216
corpus=$work/corpus
mkdir -p "$corpus/archive"

check() { echo "$1  $2" | sha256sum --quiet -c -; }

listed=$(mktemp)
trap 'rm -f "$listed"' EXIT
while IFS=$'\t' read -r set name hash url; do
  [ "$set" = "# set" ] && continue
  file=$corpus/$set/$name
  echo "$file" >>"$listed"
  if [ ! -f "$file" ]; then
    mkdir -p "$corpus/$set"
    case $url in
      https://*) curl -sfL --retry 3 -o "$file.part" "$url" ;;
      *) unzip -p "$corpus/archive/${url%%#*}" "${url#*#}" >"$file.part" ;;
    esac
    check "$hash" "$file.part"
    mv "$file.part" "$file"
  fi
  check "$hash" "$file"
done <"$tsv"

# The arm reads whole directories, so a file the list does not name would enter the measurement.
extra=$(find "$corpus" -type f | sort | comm -13 <(sort "$listed") -)
[ -z "$extra" ] || {
  echo "refusing: files corpus.tsv does not list:" >&2
  echo "$extra" >&2
  exit 1
}
echo "corpus ready in $corpus: $(find "$corpus/tuning" -name '*.png' | wc -l) tuning and" \
  "$(find "$corpus/held-out" -name '*.png' | wc -l) held-out images"
