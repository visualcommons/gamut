#!/usr/bin/env bash
# The regression battery for `run.sh`, the docs index guard beside this file.
#
# Each fixture is one small `docs/`-shaped directory, and asserts the exit code the guard must
# return and a fragment it must print, so a fixture that starts failing for a different reason is
# caught rather than counted as a pass. The directories are written here, not cut from the
# repository's own docs/, so an edit to a document cannot strand a fixture.
#
# Usage:
#     tooling/check-docs-index/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || {
    echo "fixtures: not inside a git repository"
    exit 1
}
cd "$root" || exit 1
guard="./tooling/check-docs-index/run.sh"

work="$(mktemp -d)" || exit 1
trap 'rm -rf "$work"' EXIT

passed=0
failed=0

# check <name> <expected exit> <expected output fragment> <documents> ; the index is on stdin.
check() {
    dir="$work/$((passed + failed))"
    mkdir "$dir"
    cat >"$dir/README.md"
    for doc in $4; do : >"$dir/$doc"; done

    out="$("$guard" "$dir" 2>&1)"
    got=$?
    if [ "$got" != "$2" ] || ! grep -qF -- "$3" <<<"$out"; then
        echo "FAIL  $1 -- expected exit $2 saying '$3', got exit $got:"
        printf '%s\n' "$out" | sed 's/^/        /'
        failed=$((failed + 1))
        return
    fi
    passed=$((passed + 1))
}

check "every document listed" 0 "all 2 documents" "a.md b.md" <<'INDEX'
## This directory

| Document | Normative for |
| --- | --- |
| [`a.md`](a.md) | A, not [`b.md`](b.md)'s |
| [`b.md`](b.md) | B |
INDEX

check "an unlisted document" 1 "b.md has no row" "a.md b.md" <<'INDEX'
## This directory

| [`a.md`](a.md) | A |
INDEX

check "a document only mentioned in another row's prose" 1 "b.md has no row" "a.md b.md" <<'INDEX'
## This directory

See [`b.md`](b.md).

| [`a.md`](a.md) | A, not [`b.md`](b.md)'s |
INDEX

check "a document listed only under another heading" 1 "b.md has no row" "a.md b.md" <<'INDEX'
## This directory

| [`a.md`](a.md) | A |

## Elsewhere in the repo

| [`b.md`](b.md) | B |
INDEX

check "a row hidden in a code fence" 1 "a.md has no row" "a.md" <<'INDEX'
## This directory

```text
| [`a.md`](a.md) | A |
```
INDEX

check "a name that only contains another" 1 "a.md has no row" "a.md aa.md" <<'INDEX'
## This directory

| [`aa.md`](aa.md) | AA |
INDEX

check "a row for a document that is gone" 1 "lists b.md, which does not exist" "a.md" <<'INDEX'
## This directory

| [`a.md`](a.md) | A |
| [`b.md`](b.md) | B |
INDEX

check "a document listed twice" 1 "a.md has 2 rows" "a.md" <<'INDEX'
## This directory

| [`a.md`](a.md) | A |
| [`a.md`](a.md) | A again |
INDEX

check "a directory with no documents" 1 "no documents found" "" <<'INDEX'
## This directory
INDEX

echo "check-docs-index fixtures: $passed passed, $failed failed"
[ "$failed" = 0 ]
