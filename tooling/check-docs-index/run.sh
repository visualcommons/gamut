#!/usr/bin/env bash
# `docs/README.md` says what each workspace document is normative for, and that anything it does not
# list is descriptive. A document missing from it is therefore silently demoted:
# `security-audit.md` was, from the day it landed (issue #1356).
#
# WHAT IS CHECKED, in the table(s) under the index's `## This directory` heading:
#
#   * every `docs/*.md` other than the index itself has exactly one row, whose first cell links it as
#     `](NAME.md)`;
#   * every row links a document that exists.
#
# WHAT IS NOT CHECKED: whether the row describes the document correctly, and the documents outside
# `docs/`. A document that exists but is not yet committed counts: it is read from the working tree.
#
# Usage:
#     tooling/check-docs-index/run.sh          # the repository's docs/
#     tooling/check-docs-index/run.sh DIR      # another directory with a README.md index
set -euo pipefail

root="$(git rev-parse --show-toplevel)" || {
    echo "check-docs-index: not inside a git repository"
    exit 1
}
dir="${1:-$root/docs}"
index="$dir/README.md"
test -f "$index" || {
    echo "check-docs-index: no such index: $index"
    exit 1
}

listed="$(awk '
    { sub(/\r$/, "") }
    /^```/ { fence = !fence; next }
    fence { next }
    /^## / { in_section = ($0 ~ /^## This directory *$/); next }
    in_section && /^\|/ {
        split($0, cell, "|")
        if (match(cell[2], /\]\([^)\/#]+\.md\)/)) print substr(cell[2], RSTART + 2, RLENGTH - 3)
    }
' "$index")"

errors=0
count=0
for path in "$dir"/*.md; do
    name="${path##*/}"
    [ "$name" != README.md ] || continue
    [ -e "$path" ] || continue
    count=$((count + 1))
    rows="$(grep -cxF -- "$name" <<<"$listed" || true)"
    if [ "$rows" = 0 ]; then
        echo "$name has no row under \"## This directory\" in README.md: say what it is normative for"
        errors=$((errors + 1))
    elif [ "$rows" != 1 ]; then
        echo "$name has $rows rows under \"## This directory\" in README.md: keep one"
        errors=$((errors + 1))
    fi
done
while IFS= read -r name; do
    [ -n "$name" ] || continue
    if [ ! -f "$dir/$name" ]; then
        echo "README.md lists $name, which does not exist"
        errors=$((errors + 1))
    fi
done <<<"$listed"

# An index that lists nothing while the directory holds nothing is a wrong DIR, not a clean run.
if [ "$count" = 0 ]; then
    echo "check-docs-index: no documents found in $dir"
    exit 1
fi
if [ "$errors" != 0 ]; then
    echo "check-docs-index: $errors problem(s)"
    exit 1
fi
echo "check-docs-index: all $count documents are listed in the index"
