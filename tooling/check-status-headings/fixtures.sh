#!/usr/bin/env bash
# The regression battery for `run.sh`, the quoted STATUS.md heading guard beside this file.
#
# Every fixture is one source file set beside the same small STATUS.md files, and asserts the exit
# code the guard must return and a fragment it must print, so a fixture that starts failing for a
# different reason is caught rather than counted as a pass. The tree is written here, not cut from
# the repository, so an edit to a real STATUS.md cannot strand a fixture.
#
# Usage:
#     tooling/check-status-headings/fixtures.sh            # system awk
#     CHECK_STATUS_AWK='gawk --posix' tooling/check-status-headings/fixtures.sh
# SC2016: the backticks below are Markdown in the fixtures' text, not command substitution.
# shellcheck disable=SC2016
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || {
    echo "fixtures: not inside a git repository"
    exit 1
}
cd "$root" || exit 1
guard="./tooling/check-status-headings/run.sh"

work="$(mktemp -d)" || exit 1
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/crates/gamut-a/src" "$work/crates/gamut-b/src" "$work/tooling/t/src"
cat >"$work/crates/gamut-a/STATUS.md" <<'STATUS'
# gamut-a status

## Settled decisions (P4, shaper + chad)

Prose that says Only in prose.

- **Exif / XMP boxes.** Written and read.

**Carriage of `x` (issue #1).** A paragraph lead-in.

| Row | Status |
| --- | --- |
| **Manifest store** | yes |

```text
## Only in a fence
```
STATUS
cat >"$work/crates/gamut-b/STATUS.md" <<'STATUS'
## Only in b
STATUS

passed=0
failed=0

# check <name> <expected exit> <expected output fragment> <path of the source file> ; text on stdin
check() {
    cat >"$work/$4"
    out="$("$guard" "$work" 2>&1)"
    got=$?
    rm -f "${work:?}/$4"
    if [ "$got" != "$2" ] || ! grep -qF -- "$3" <<<"$out"; then
        echo "FAIL  $1 -- expected exit $2 saying '$3', got exit $got:"
        printf '%s\n' "$out" | sed 's/^/        /'
        failed=$((failed + 1))
        return
    fi
    passed=$((passed + 1))
}

lib=crates/gamut-a/src/lib.rs

# What a quote may name.
check "a whole heading" 0 "all 1 quoted" "$lib" <<<'//! See `STATUS.md`, "Settled decisions (P4, shaper + chad)".'
check "a heading cut short inside its parenthesis" 0 "all 1 quoted" "$lib" <<<'// (STATUS.md, "Settled decisions (P4)")'
check "a list item lead-in" 0 "all 1 quoted" "$lib" <<<'// STATUS.md "Exif / XMP boxes" (written)'
check "a paragraph lead-in, backticks aside" 0 "all 1 quoted" "$lib" <<<'/// `STATUS.md` ("Carriage of x").'
check "a table row after its row id" 0 "all 1 quoted" "$lib" <<<'// STATUS.md M4 "Manifest store" (the chunk)'

# What it may not.
check "a heading that is gone" 1 'lib.rs:1: "Old section": no such heading' "$lib" <<<'// See STATUS.md, "Old section".'
check "text only in prose" 1 '"Only in prose"' "$lib" <<<'// See STATUS.md, "Only in prose".'
check "a heading only in a code fence" 1 '"Only in a fence"' "$lib" <<<'// See STATUS.md, "Only in a fence".'
check "a heading cut mid-word" 1 '"Settled dec"' "$lib" <<<'// See STATUS.md, "Settled dec".'
check "another parenthesis than the heading's" 1 '"Settled decisions (P5)"' "$lib" <<<'// See STATUS.md, "Settled decisions (P5)".'

# Where the reference is written.
check "a reference wrapped before its quote" 1 'lib.rs:2: "Old section"' "$lib" <<'SOURCE'
//! One line.
//! See `STATUS.md`,
//! "Old section".
SOURCE
check "a quote wrapped in the middle" 0 "all 1 quoted" "$lib" <<'SOURCE'
    /// See `STATUS.md`, "Settled decisions
    /// (P4)".
SOURCE
check "the second reference of a file" 1 'lib.rs:3: "Old section"' "$lib" <<'SOURCE'
// See STATUS.md, "Exif / XMP boxes".
//
// See STATUS.md, "Old section".
SOURCE
check "a manifest comment" 1 'Cargo.toml:1: "Old section"' crates/gamut-a/Cargo.toml <<<'# See `STATUS.md`, "Old section".'

# Whose STATUS.md it is.
check "a crate named by path" 0 "all 1 quoted" "$lib" <<<'// `gamut-b/STATUS.md`, "Only in b"'
check "a crate named in prose" 0 "all 1 quoted" "$lib" <<<'// gamut-b STATUS.md "Only in b"'
check "a crate named on the line before" 0 "all 1 quoted" "$lib" <<'SOURCE'
// as gamut-b
// STATUS.md "Only in b"
SOURCE
check "another crate's heading, unqualified" 1 "crates/gamut-a/STATUS.md" "$lib" <<<'// STATUS.md "Only in b"'
check "a crate with no STATUS.md" 1 "crates/gamut-c/STATUS.md does not exist" "$lib" <<<'// gamut-c STATUS.md "Only in b"'
check "a tooling file that names no crate" 1 "whose crate is not named" tooling/t/src/lib.rs <<<'// STATUS.md "Only in b"'

# KNOWN: a listed pair is suppressed, and only that pair; one that no longer fires is an error.
export CHECK_STATUS_KNOWN="$lib	Old section
"
check "a known pair is suppressed" 0 "but for those in KNOWN" "$lib" <<<'// See STATUS.md, "Old section".'
check "a known pair does not cover another quote" 1 'lib.rs:2: "Older section": no such heading' "$lib" <<'SOURCE'
// See STATUS.md, "Old section".
// See STATUS.md, "Older section".
SOURCE
check "a known pair does not cover another file" 1 'main.rs:1: "Old section": no such heading' \
    crates/gamut-a/src/main.rs <<<'// See STATUS.md, "Old section".'
check "a known pair whose quote is gone" 1 '"Old section" is in KNOWN but no longer reported' "$lib" <<<'// Nothing quoted.'
CHECK_STATUS_KNOWN="$lib	Exif / XMP boxes
"
check "a known pair that resolves again" 1 '"Exif / XMP boxes" is in KNOWN but no longer reported' "$lib" <<<'// See STATUS.md, "Exif / XMP boxes".'
unset CHECK_STATUS_KNOWN

# What is not a quoted heading.
check "a string literal that ends in the name" 0 "all 0 quoted" "$lib" <<<'let x = ["STATUS.md", "Old section"];'
check "a quote in the next sentence" 0 "all 0 quoted" "$lib" <<<'// It is in STATUS.md. "Old section" is a phrase.'

echo "check-status-headings fixtures: $passed passed, $failed failed"
[ "$failed" = 0 ]
