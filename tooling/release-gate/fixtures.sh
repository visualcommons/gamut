#!/usr/bin/env bash
# The regression battery for `run.sh`, the release gate beside this file.
#
# Each fixture starts from answers GitHub gives when the gate should open -- a merged release pull
# request, or a master head with green workflows -- changes one thing, and asserts the exit
# code, the `run=` line and a fragment of the stated reason. `gh` is a stub that serves those
# answers from files, so nothing here touches the network. The last fixtures hold the names the
# gate matches on (workflow names, the branch prefix) to the files that define them,
# because a renamed workflow would otherwise keep the gate shut with nothing saying why, and hold
# release.yml to obeying the gate's answers and to starting the release pull request's checks.
#
# Usage: tooling/release-gate/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1

gate="./tooling/release-gate/run.sh"
work="$(mktemp -d)" || exit 1
trap 'rm -rf "$work"' EXIT
passed=0
failed=0

sha=1111111111111111111111111111111111111111
other=2222222222222222222222222222222222222222

# The stub: `gh api <endpoint> [--jq <filter>]`, answered from $work/api by endpoint path. Every
# call is logged. A missing answer is a failed request, as an unreachable API is, and a
# `<answer>.next` file replaces the answer once it has been served.
mkdir "$work/bin"
cat > "$work/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = api ] || { echo "stub gh: unexpected '$*'" >&2; exit 1; }
echo "$2" >> "$STUB_API/calls"
path="${2%%\?*}"
file="$STUB_API/$(tr / _ <<< "${path#repos/o/r/}").json"
[ -f "$file" ] || { echo "stub gh: HTTP 502 for $2" >&2; exit 1; }
if [ "${3:-}" = --jq ]; then jq -r "$4" "$file"; else cat "$file"; fi
[ ! -f "$file.next" ] || mv "$file.next" "$file"
STUB
chmod +x "$work/bin/gh"

pulls="commits_${sha}_pulls.json"

# Answers under which both subcommands say `run=true`.
reset_api() {
    rm -rf "$work/api"
    mkdir "$work/api"
    jq -n --arg sha "$sha" '[{
        number: 7, merged_at: "2026-12-24T00:00:00Z", merge_commit_sha: $sha,
        base: {ref: "master"}, user: {login: "gamut-release[bot]"},
        head: {ref: "release-plz-2026-12-19T19-42-07Z", repo: {full_name: "o/r"}}
    }]' > "$work/api/$pulls"
    jq -n --arg sha "$sha" '{sha: $sha}' > "$work/api/commits_master.json"
    local workflow
    for workflow in ci coverage extended mutants; do
        jq -n '{workflow_runs: [{id: 1, status: "completed", conclusion: "success"}]}' \
            > "$work/api/actions_workflows_${workflow}.yml_runs.json"
    done
}

# edit <answer file> <jq filter>: change one thing about an answer.
edit() {
    jq "$2" "$work/api/$1" > "$work/edited" && mv "$work/edited" "$work/api/$1"
}

report() {
    if [ -z "$2" ]; then
        passed=$((passed + 1))
    else
        echo "FAIL  $1 -- $2"
        failed=$((failed + 1))
    fi
}

# check <name> <subcommand> <expected exit> <expected run= value, or ""> <output fragment> [<edit>...]
check() {
    local name="$1" sub="$2" want="$3" run="$4" fragment="$5" out got answer
    shift 5
    reset_api
    if [ "$#" -gt 0 ] && ! "$@"; then
        report "$name" "the fixture's own edit failed"
        return
    fi
    : > "$work/output"
    out="$(PATH="$work/bin:$PATH" STUB_API="$work/api" GITHUB_REPOSITORY=o/r SHA="$sha" \
        GITHUB_OUTPUT="$work/output" LOOKUP_TRIES=2 LOOKUP_NAP=0 "$gate" "$sub" 2>&1)"
    got=$?
    answer="$(cat "$work/output")"
    if [ "$got" != "$want" ]; then
        report "$name" "expected exit $want, got $got: $out"
    elif [ "$answer" != "${run:+run=$run}" ]; then
        report "$name" "expected '${run:+run=$run}', got '$answer': $out"
    elif ! grep -qF -- "$fragment" <<< "$out"; then
        report "$name" "the output does not say '$fragment': $out"
    else
        report "$name" ""
    fi
}

no="is not the merge of a release pull request"
late_association() {
    mv "$work/api/$pulls" "$work/api/$pulls.next"
    echo '[]' > "$work/api/$pulls"
}

check "a merged release PR publishes" publish 0 true "release pull request #7"
check "the PR is associated only on the second look" publish 0 true "try 1 of 2" late_association
check "a release PR opened before the app" publish 0 true "#7" edit "$pulls" '.[0].user.login = "github-actions[bot]"'
check "another app's branch named like a release" publish 0 false "$no" edit "$pulls" '.[0].user.login = "other[bot]"'
check "a direct push" publish 0 false "$no" edit "$pulls" '[]'
check "an ordinary merged PR" publish 0 false "$no" edit "$pulls" '.[0].head.ref = "feat/thing"'
check "a person's branch named like a release" publish 0 false "$no" edit "$pulls" '.[0].user.login = "someone"'
check "a fork's branch named like a release" publish 0 false "$no" edit "$pulls" '.[0].head.repo.full_name = "fork/r"'
check "a fork since deleted" publish 0 false "$no" edit "$pulls" '.[0].head.repo = null'
check "the prefix in mid-name" publish 0 false "$no" edit "$pulls" '.[0].head.ref = "x/release-plz-1"'
check "a release PR closed unmerged" publish 0 false "$no" edit "$pulls" '.[0].merged_at = null'
check "a commit inside the release PR, not its merge" publish 0 false "$no" edit "$pulls" ".[0].merge_commit_sha = \"$other\""
check "a release PR merged elsewhere" publish 0 false "$no" edit "$pulls" '.[0].base.ref = "next"'
check "an ordinary PR listed before the release PR" publish 0 true "#7" edit "$pulls" '[(.[0] | .number = 6 | .head.ref = "feat/x"), .[0]]'
check "the pull request API fails" publish 1 "" "HTTP 502" rm "$work/api/$pulls"

check "a green master head" release-pr 0 true "passed CI"
check "master moved on" release-pr 0 false "master moved on to $other" edit commits_master.json ".sha = \"$other\""
check "the head cannot be read" release-pr 1 "" "HTTP 502" rm "$work/api/commits_master.json"
runs=actions_workflows_ci.yml_runs.json
check "CI failed" release-pr 0 false "ci.yml at $sha: failure" edit "$runs" '.workflow_runs[0].conclusion = "failure"'
check "CI still running" release-pr 0 false "ci.yml at $sha: in_progress" edit "$runs" '.workflow_runs[0] |= (.status = "in_progress" | .conclusion = null)'
check "CI never started" release-pr 0 false "ci.yml at $sha: not started" edit "$runs" '.workflow_runs = []'
check "CI cannot be read" release-pr 1 "" "HTTP 502" rm "$work/api/$runs"
# The slow workflows report and hold nothing (issue #1354).
for workflow in coverage extended mutants; do
    runs="actions_workflows_${workflow}.yml_runs.json"
    check "$workflow failed, and CI passed" release-pr 0 true "passed CI" edit "$runs" '.workflow_runs[0].conclusion = "failure"'
    check "$workflow still running, and CI passed" release-pr 0 true "passed CI" edit "$runs" '.workflow_runs[0] |= (.status = "in_progress" | .conclusion = null)'
done
check "an unknown subcommand" nonsense 2 "" "usage:"

# Only push runs at the commit itself count: a nightly run does different work.
reset_api
PATH="$work/bin:$PATH" STUB_API="$work/api" GITHUB_REPOSITORY=o/r SHA="$sha" GITHUB_OUTPUT=/dev/null "$gate" release-pr > /dev/null
asked="$(grep -cE "/runs\?branch=master&event=push&head_sha=$sha&" "$work/api/calls")"
report "the gate asks for push runs at the commit" "$([ "$asked" = 1 ] || echo "$asked queries did, not 1")"

# holds <name> <file> <line it must contain>
holds() {
    report "$1" "$(grep -qxF -- "$3" "$2" || echo "$2 has no line '$3'")"
}
w=.github/workflows
holds "release.yml wakes on CI alone" $w/release.yml "    workflows: [CI]"
holds "CI keeps the name release.yml wakes on" $w/ci.yml "name: CI"
holds "the publish job obeys the gate" $w/release.yml "    if: needs.release-merged.outputs.run == 'true'"
holds "the release PR job obeys the gate" $w/release.yml "    if: needs.master-green.outputs.run == 'true' && vars.RELEASE_APP_CLIENT_ID != ''"
# The app's pushes start ci.yml by its `pull_request` trigger; with any other token they start nothing.
# coverage.yml has no such trigger, so losing either half of its dispatch leaves the release PR without
# it: the line that starts it, and the trigger that lets it be started. That GitHub then runs them, and
# counts ci.yml towards the required checks, only a live release PR can show.
holds "release-plz opens the release PR as the app" $w/release.yml '          GITHUB_TOKEN: ${{ steps.app.outputs.token }}'
holds "the lockfile refresh pushes as the app" $w/release.yml '          token: ${{ steps.app.outputs.token }} # the lockfile refresh below pushes with it'
holds "ci.yml runs on the release PR" $w/ci.yml "  pull_request:"
holds "release.yml starts coverage.yml on the release PR" $w/release.yml '        run: gh workflow run coverage.yml --ref "${HEAD_BRANCH}"'
holds "coverage.yml can be started by name" $w/coverage.yml "  workflow_dispatch:"
# Not this gate's name: `tooling/ci-quiet/run.sh mutants-base` finds the last clean survey by this job
# name, and has no fixtures of its own. After a rename it would find none and fall back to the last
# push's diff with only a warning, dropping earlier changes nobody scored.
holds "mutants.yml names the job ci-quiet reads" $w/mutants.yml "    name: Incremental (push diff)"
holds "release-plz publishes release PR merges only" release-plz.toml "release_always = false"
holds "release-plz keeps the branch prefix the gate matches" release-plz.toml 'pr_branch_prefix = "release-plz-"'

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
