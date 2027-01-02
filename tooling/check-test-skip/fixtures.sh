#!/usr/bin/env bash
# The regression battery for `run.sh`, the guard beside this file. Each fixture makes one edit to a
# copy of the repository's mise.toml or coverage.yml and asserts the guard's exit code and message.
#
# Usage: tooling/check-test-skip/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1
work="$(mktemp -d)" || exit 1
trap 'rm -rf "$work"' EXIT

passed=0
failed=0

# check <name> <expected exit> <output fragment> <file to edit> <sed expression>
check() {
    local out got
    cp mise.toml .github/workflows/coverage.yml "$work/"
    sed "$5" "$work/$4" >"$work/edited"
    if [ -n "$5" ] && cmp -s "$work/$4" "$work/edited"; then
        out="the fixture's edit changed nothing"
        got=none
    else
        mv "$work/edited" "$work/$4"
        out="$(./tooling/check-test-skip/run.sh "$work/mise.toml" "$work/coverage.yml" 2>&1)"
        got=$?
    fi
    if [ "$got" = "$2" ] && grep -qF -- "$3" <<<"$out"; then
        passed=$((passed + 1))
    else
        echo "FAIL  $1 -- expected exit $2 and '$3', got $got: $out"
        failed=$((failed + 1))
    fi
}

check "the files as they are" 0 "skips no test" mise.toml ""
for task in test coverage coverage-lcov; do
    table="/^\[tasks\.$task\]/,/^run = /"
    check "--skip in $task" 1 "the task '$task' passes --skip" mise.toml "$table s/^\(run = .*\)\"\$/\1 -- --skip slow::\"/"
    check "--skip in $task's environment" 1 "the task '$task' passes --skip" mise.toml \
        "$table s/^run = /env = { ARGS = \"--skip slow::\" }\n&/"
    check "--skip in a comment of $task" 0 "skips no test" mise.toml "$table s/^run = /# never --skip\n&/"
    check "$task hands over to test-quick" 1 "the task '$task' does not run 'cargo" mise.toml \
        "$table s/^run = .*/run = \"mise run test-quick\"/"
    check "$task names one crate" 1 "the task '$task' does not run 'cargo" mise.toml \
        "$table s/ --workspace / -p gamut-core /"
    check "no task $task" 1 "no [tasks.$task]" mise.toml "s/^\[tasks\.$task\]/[tasks.other]/"
done
check "--skip in the workflow" 1 "coverage.yml passes --skip" coverage.yml "s/mise run coverage-lcov/& -- --skip slow::/"
check "the workflow runs something else" 1 "does not run 'mise run coverage-lcov'" coverage.yml \
    "s/mise run coverage-lcov/mise run test-quick/"

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
