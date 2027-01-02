#!/usr/bin/env bash
# Fails if a task that promises the whole test suite leaves a test out (issue #1523).
#
# A pull request skips the tests in modules named `slow`, because `mise run test` and the coverage gate
# run them. So `--skip` must not reach the mise tasks `test`, `coverage` and `coverage-lcov`, nor the
# workflow that runs the last one. A comment may name it. Each task must also run cargo on the whole
# workspace itself, because one that hands over to another task leaves out whatever that one does. A
# task that is missing fails too: a guard that looked at nothing must not pass.
#
# It does not judge cargo's other ways to leave a test out, such as `--lib` or a name to filter by.
#
# Usage: tooling/check-test-skip/run.sh [<mise.toml> [<coverage.yml>]]
# Static. The regression battery is `fixtures.sh`, beside this file.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
mise="${1:-$root/mise.toml}"
workflow="${2:-$root/.github/workflows/coverage.yml}"
failed=0

for task in test coverage coverage-lcov; do
    case "$task" in
        test) cargo="cargo test --workspace" ;;
        *) cargo="cargo llvm-cov --workspace" ;;
    esac
    # The task's table without its comments, up to the next table.
    body="$(awk -v table="[tasks.$task]" '
        /^\[/ { on = ($1 == table); next }
        on && !/^[[:space:]]*#/ && NF' "$mise")"
    if [ -z "$body" ]; then
        echo "check-test-skip: $mise has no [tasks.$task]"
        failed=1
    elif grep -q -- '--skip' <<<"$body"; then
        echo "check-test-skip: the task '$task' passes --skip, so no gate runs what it leaves out"
        failed=1
    elif ! grep -qE "^run = \"$cargo( |\")" <<<"$body"; then
        echo "check-test-skip: the task '$task' does not run '$cargo' itself"
        failed=1
    fi
done
runs="$(grep -v '^[[:space:]]*#' "$workflow")"
if ! grep -qE 'mise run coverage-lcov$' <<<"$runs"; then
    echo "check-test-skip: $workflow does not run 'mise run coverage-lcov' as it is"
    failed=1
fi
if grep -q -- '--skip' <<<"$runs"; then
    echo "check-test-skip: $workflow passes --skip, so no gate runs what it leaves out"
    failed=1
fi
[ "$failed" -eq 0 ] && echo "check-test-skip: the full suite skips no test"
exit "$failed"
