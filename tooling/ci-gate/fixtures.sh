#!/usr/bin/env bash
# The regression battery for `run.sh`, the required check's decision beside this file.
#
# The first fixtures give it each result GitHub reports for a job, alone among successes, and assert
# the exit code and the job it blames. The last ones hold ci.yml to what the decision rests on: the
# name the ruleset requires, `always()`, a `needs` that leaves no job out, and the time limit that
# keeps a hung job from holding a pull request. Static: bash, awk and jq.
#
# Usage: tooling/ci-gate/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1

gate="./tooling/ci-gate/run.sh"
ci=.github/workflows/ci.yml
passed=0
failed=0

report() {
    if [ -z "$2" ]; then
        passed=$((passed + 1))
    else
        echo "FAIL  $1 -- $2"
        failed=$((failed + 1))
    fi
}

# needs <clippy> <doctests> <standalone>: the context GitHub passes for these three results.
needs() {
    jq -n --arg a "$1" --arg b "$2" --arg c "$3" \
        '{clippy: $a, doctests: $b, standalone: $c} | map_values({result: ., outputs: {}})'
}

# check <name> <expected exit> <output fragment> <NEEDS>
check() {
    local out got
    out="$(NEEDS="$4" "$gate" 2>&1)"
    got=$?
    if [ "$got" != "$2" ]; then
        report "$1" "expected exit $2, got $got: $out"
    elif ! grep -qF -- "$3" <<< "$out"; then
        report "$1" "the output does not say '$3': $out"
    else
        report "$1" ""
    fi
}

check "every job succeeded" 0 "standalone: success" "$(needs success success success)"
for result in failure cancelled skipped; do
    check "the first job: $result" 1 "the clippy job did not succeed: $result" "$(needs "$result" success success)"
    check "the middle job: $result" 1 "the doctests job did not succeed: $result" "$(needs success "$result" success)"
    check "the last job: $result" 1 "the standalone job did not succeed: $result" "$(needs success success "$result")"
done
check "a job with no result" 1 "the clippy job did not succeed: null" '{"clippy": {}}'
check "no jobs" 5 "NEEDS names no job" '{}'
check "not an object" 5 "NEEDS names no job" '[]'
check "not JSON" 5 "parse error" 'oops'
check "no context" 1 "NEEDS must be" ""

# One line per job of ci.yml: its id, its name, its `needs`, `if` and limit, tab-separated.
jobs="$(awk '
    function flush() { if (id != "") print id "\t" name "\t" needs "\t" cond "\t" limit }
    /^jobs:/ { on = 1; next }
    on && /^  [A-Za-z0-9_-]+:$/ { flush(); id = $1; sub(/:$/, "", id); name = needs = cond = limit = "" }
    /^    name: /  { name = substr($0, 11) }
    /^    needs: / { needs = substr($0, 12) }
    /^    if: /    { cond = substr($0, 9) }
    /^    timeout-minutes: / { limit = $2 }
    END { flush() }' "$ci")"

row="$(awk -F'\t' '$1 == "gate" { print $2 "|" $4 }' <<< "$jobs")"
report "the gate has the required name and always runs" \
    "$([ "$row" = "Clippy & Doctests|always()" ] || echo "ci.yml's gate job is '$row'")"
# `fast` and `msrv` are checks of their own; every other job has to be behind the gate.
behind="$(awk -F'\t' '$1 !~ /^(fast|msrv|gate)$/ { print $1 }' <<< "$jobs" | sort | xargs)"
needed="$(awk -F'\t' '$1 == "gate" { gsub(/[][,]/, " ", $3); print $3 }' <<< "$jobs" | xargs -n1 | sort | xargs)"
report "the gate needs every other job" \
    "$([ -n "$behind" ] && [ "$behind" = "$needed" ] || echo "ci.yml has '$behind', the gate needs '$needed'")"
conditional="$(awk -F'\t' '$1 != "gate" && $4 != "" { print $1 }' <<< "$jobs" | xargs)"
report "no job the gate needs can be skipped" "${conditional:+these have a condition: $conditional}"
unlimited="$(awk -F'\t' '$5 != 20 { print $1 }' <<< "$jobs" | xargs)"
report "every job stops after 20 minutes" "${unlimited:+these do not: $unlimited}"

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
