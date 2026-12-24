#!/usr/bin/env bash
# Source comments send a reader to a section of a STATUS.md by quoting it: `STATUS.md`,
# "Precision budget (#992)". Renaming or removing that section leaves the comment pointing at
# nothing, and no compiler or link checker reads it (issue #1356).
#
# WHAT IT READS: the tracked `.rs` and `.toml` files under `crates/` and `tooling/`, each with its
# comment markup stripped and its lines joined, so a reference wrapped across lines is read whole.
#
# WHAT COUNTS AS A QUOTED HEADING: a double-quoted string that follows the word `STATUS.md` with
# nothing between them but a closing backtick, spaces, commas, colons, an opening parenthesis and at
# most one row id (`P16`, `M4`). A later quote in the same sentence is not read, and neither is an
# unquoted reference (`STATUS.md` P7, `STATUS.md` section L).
#
# WHICH STATUS.md: the crate named directly before it (`gamut-avif/STATUS.md`, gamut-avif
# STATUS.md), else the crate the file belongs to.
#
# WHAT THE QUOTE MUST NAME: something a reader can find by searching for a title, namely
#
#   * a heading (`## Built-in profiles`);
#   * the bold text that opens a paragraph or a list item (`**C2PA carriage (issue #444).**`);
#   * the first cell of a table row (`| C2PA manifest store | ...`).
#
# The quote may stop early at a word boundary, and an early stop may close its parenthesis: "Settled
# decisions (P4)" names `## Settled decisions (P4, shaper + chad)`. Backticks are ignored.
#
# KNOWN holds `path <TAB> quote` pairs that do not resolve and that an open issue, named beside the
# pair, fixes. A pair that resolves again, or is gone, is itself reported, so the list only shrinks.
#
# Usage:
#     tooling/check-status-headings/run.sh           # this repository
#     tooling/check-status-headings/run.sh DIR       # a tree with crates/ under DIR; KNOWN is read
#                                                    # from CHECK_STATUS_KNOWN, empty if unset
set -euo pipefail

root="$(git rev-parse --show-toplevel)" || {
    echo "check-status-headings: not inside a git repository"
    exit 1
}

# #1358: gamut-jpeg files the two deferrals this comment means under "Deferred / out of scope".
KNOWN="crates/gamut/src/capability.rs	Not implemented
"

if [ "$#" -gt 0 ]; then
    cd "$1" || exit 1
    # This repository's list says nothing about another tree. The fixtures pass their own.
    KNOWN="${CHECK_STATUS_KNOWN:-}"
    files="$(find crates tooling -type f \( -name '*.rs' -o -name '*.toml' \) 2>/dev/null | sort)" || true
else
    cd "$root" || exit 1
    files="$(git ls-files -- 'crates/*.rs' 'crates/*.toml' 'tooling/*.rs' 'tooling/*.toml')"
fi
# Only the files that say STATUS.md at all are worth joining.
files="$(printf '%s\n' "$files" | while IFS= read -r f; do
    # A tracked file can be deleted in the working tree.
    if [ -f "$f" ] && grep -q 'STATUS\.md' "$f"; then printf '%s\n' "$f"; fi
done)"

# KNOWN reaches awk `;`-joined: POSIX awk refuses a newline inside a `-v` value.
known="$(printf '%s' "$KNOWN" | tr '\n' ';')"
# `CHECK_STATUS_AWK` picks the interpreter, unquoted so `CHECK_STATUS_AWK='gawk --posix'` works.
# SC2016: the backticks below are awk text, not command substitution.
# shellcheck disable=SC2016
printf '%s\n' "$files" | LC_ALL=C ${CHECK_STATUS_AWK:-awk} -v known="$known" '
function plain(s) {
    gsub(/`/, "", s)
    gsub(/[ \t]+/, " ", s)
    sub(/^ /, "", s)
    sub(/ $/, "", s)
    return s
}
function add_title(crate, s) {
    s = plain(s)
    if (s != "") titles[crate, ++title_count[crate]] = s
}
# Reads one STATUS.md once. title_count stays unset where the file does not exist.
function load(crate,    path, line, fence, rest, end, cell, got) {
    if (crate in loaded) return
    loaded[crate] = 1
    path = "crates/" crate "/STATUS.md"
    while ((got = (getline line < path)) > 0) {
        exists[crate] = 1
        sub(/\r$/, "", line)
        if (line ~ /^ *```/) { fence = !fence; continue }
        if (fence) continue
        if (line ~ /^#+ /) {
            sub(/^#+ +/, "", line)
            sub(/ +#+ *$/, "", line)
            add_title(crate, line)
        } else if (line ~ /^ *([-*] +|[0-9]+\. +)?\*\*/) {
            rest = line
            sub(/^ *([-*] +|[0-9]+\. +)?\*\*/, "", rest)
            end = index(rest, "**")
            # A lead-in that wraps is known by its first line; the quote rule accepts a prefix.
            add_title(crate, end ? substr(rest, 1, end - 1) : rest)
        } else if (line ~ /^\|/) {
            split(line, cell, "|")
            gsub(/\*\*/, "", cell[2])
            add_title(crate, cell[2])
        }
    }
    close(path)
}
# A prefix of a title, stopping at a word boundary; the quote may close a parenthesis early.
function names(quote, title,    q, next_char) {
    q = quote
    if (index(title, q) != 1) {
        if (q !~ /\)$/) return 0
        q = substr(q, 1, length(q) - 1)
        if (index(title, q) != 1) return 0
    }
    next_char = substr(title, length(q) + 1, 1)
    return next_char == "" || next_char !~ /[A-Za-z0-9]/
}
function resolves(crate, quote,    i) {
    for (i = 1; i <= title_count[crate]; i++) if (names(quote, titles[crate, i])) return 1
    return 0
}
function report(file, lineno, quote, msg) {
    if ((file SUBSEP quote) in known_pair) { known_hit[file SUBSEP quote] = 1; return }
    printf "%s:%d: \"%s\": %s\n", file, lineno, quote, msg
    errors++
}
function check_file(file,    n, line, text, i, at, rest, before, quote, crate, own, lineno, start) {
    n = 0
    text = ""
    while ((getline line < file) > 0) {
        n++
        sub(/\r$/, "", line)
        sub(/^[ \t]*(\/\/[\/!]?|#+)?[ \t]*/, "", line)
        start[n] = length(text) + 1
        text = text line " "
    }
    close(file)
    own = ""
    if (match(file, /^crates\/[^\/]+\//)) own = substr(file, 8, RLENGTH - 8)
    at = 1
    i = 1
    while (match(substr(text, at), /STATUS\.md/)) {
        at += RSTART - 1
        while (i < n && start[i + 1] <= at) i++
        lineno = i
        before = substr(text, at > 80 ? at - 80 : 1, at > 80 ? 80 : at - 1)
        at += RLENGTH
        rest = substr(text, at, 400)
        # At least one separator, so the closing quote of a string literal that ends in STATUS.md
        # is not read as an opening one; and a letter or digit first, for the same reason.
        if (!match(rest, /^`?[ ,:(]+([A-Z][0-9]+[ ,:(]+)?"[A-Za-z0-9`][^"]*"/)) continue
        quote = substr(rest, 1, RLENGTH - 1)
        sub(/^[^"]*"/, "", quote)
        quote = plain(quote)
        crate = own
        if (match(before, /gamut[a-z0-9-]*`?[\/ ]`?$/)) {
            crate = substr(before, RSTART, RLENGTH)
            gsub(/[`\/ ]/, "", crate)
        }
        total++
        if (crate == "") {
            report(file, lineno, quote, "quoted from a STATUS.md whose crate is not named")
            continue
        }
        load(crate)
        if (!(crate in exists))
            report(file, lineno, quote, "crates/" crate "/STATUS.md does not exist")
        else if (!resolves(crate, quote))
            report(file, lineno, quote, "no such heading, lead-in or row in crates/" crate "/STATUS.md")
    }
}
BEGIN {
    n_known = split(known, pair, ";")
    for (k = 1; k <= n_known; k++)
        if (split(pair[k], field, "\t") == 2) known_pair[field[1] SUBSEP field[2]] = 1
}
$0 != "" { check_file($0) }
END {
    for (p in known_pair) {
        if (!(p in known_hit)) {
            split(p, field, SUBSEP)
            printf "%s: \"%s\" is in KNOWN but no longer reported; delete its KNOWN line\n", field[1], field[2]
            errors++
        }
    }
    if (errors) {
        printf "check-status-headings: %d problem(s) in %d quoted headings\n", errors, total
        exit 1
    }
    printf "check-status-headings: all %d quoted headings resolve", total
    if (n_known) printf ", but for those in KNOWN"
    printf "\n"
}
'
