#!/usr/bin/env bash
# The regression battery for `run.sh`, beside this file, and for the workflows that depend on it.
#
# Each fixture serves `gh` one set of answers from files and asserts the exit code, the `run=` line
# and a fragment of the stated reason, so nothing here touches the network. Only one fixture
# sleeps, for a second. The last ones hold extended.yml, mutants.yml and codeql.yml to the triggers
# they may have, extended.yml to the job names and conditions `unbuilt` relies on, and codeql.yml to
# scanning Rust only nightly or by hand.
#
# Usage: tooling/ci-quiet/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1

work="$(mktemp -d)" || exit 1
trap 'rm -rf "$work"' EXIT
passed=0
failed=0

sha=1111111111111111111111111111111111111111
other=2222222222222222222222222222222222222222

# The stub: `gh api <endpoint> --jq <filter>`, answered from $work/api by endpoint path. A missing
# answer is a failed request, as an unreachable API is.
mkdir "$work/bin" "$work/api"
cat > "$work/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = api ] && [ "$3" = --jq ] || { echo "stub gh: unexpected '$*'" >&2; exit 1; }
echo "$2" >> "$STUB_API/calls"
path="${2%%\?*}"
file="$STUB_API/$(tr / _ <<< "${path#repos/o/r/}").json"
[ -f "$file" ] || { echo "stub gh: HTTP 502 for $2" >&2; exit 1; }
jq -r "$4" "$file"
STUB
chmod +x "$work/bin/gh"

report() {
    if [ -z "$2" ]; then
        passed=$((passed + 1))
    else
        echo "FAIL  $1 -- $2"
        failed=$((failed + 1))
    fi
}

# check <name> <subcommand> <expected exit> <expected run= value, or ""> <output fragment> [VAR=value...]
check() {
    local name="$1" sub="$2" want="$3" run="$4" fragment="$5" out got answer
    shift 5
    : > "$work/output"
    out="$(env PATH="$work/bin:$PATH" STUB_API="$work/api" GITHUB_REPOSITORY=o/r GITHUB_SHA="$sha" \
        GITHUB_OUTPUT="$work/output" "$@" ./tooling/ci-quiet/run.sh "$sub" 2>&1)"
    got=$?
    answer="$(grep '^run=' "$work/output")"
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

# runs <id>...: the finished Extended runs at the commit, newest first.
runs() {
    rm -f "$work"/api/*
    printf '%s\n' "$@" | jq -n '{workflow_runs: [inputs | {id: .}]}' \
        > "$work/api/actions_workflows_extended.yml_runs.json"
}
# jobs <run id> <conclusion of a build job>...: that run's jobs, with a failed fuzz job beside them.
jobs() {
    local id="$1"
    shift
    jq -n '{jobs: ([{name: "Anything new on master", conclusion: "success"},
                    {name: "Fuzz ifd_read", conclusion: "failure"}]
                   + [$ARGS.positional[] | {name: "Cross-compile", conclusion: .}])}' --args "$@" \
        > "$work/api/actions_runs_${id}_jobs.json"
}
nightly=GITHUB_EVENT_NAME=schedule

runs
check "a commit no run finished at" unbuilt 0 true "no earlier run finished" "$nightly"
asked="$(grep -cE "/runs\?branch=master&head_sha=$sha&status=completed&" "$work/api/calls")"
report "unbuilt asks for finished master runs at the commit" "$([ "$asked" = 1 ] || echo "$asked queries did, not 1")"

runs 1 && jobs 1 success success
check "a commit already built, whatever its fuzz jobs said" unbuilt 0 false "run 1 already passed" "$nightly"
check "a run started by hand on a built commit" unbuilt 0 true "started by hand" GITHUB_EVENT_NAME=workflow_dispatch
runs 1 && jobs 1 success failure
check "a commit already built and red" unbuilt 1 false "run 1 failed" "$nightly"
runs 2 1 && jobs 2 success && jobs 1 failure
check "a newer green run settles an older red one" unbuilt 0 false "run 2 already passed" "$nightly"
runs 2 1 && jobs 2 skipped && jobs 1 success
check "a skipped night defers to the run it skipped for" unbuilt 0 false "run 1 already passed" "$nightly"
for conclusion in cancelled timed_out skipped; do
    runs 1 && jobs 1 success "$conclusion"
    check "a run with a $conclusion job did not finish" unbuilt 0 true "no earlier run finished" "$nightly"
done
runs 1 && jobs 1
check "a run with no build job built nothing" unbuilt 0 true "no earlier run finished" "$nightly"
rm "$work/api/actions_runs_1_jobs.json"
check "a run's jobs cannot be read" unbuilt 1 "" "HTTP 502" "$nightly"
rm "$work"/api/*
check "the runs cannot be read" unbuilt 1 "" "HTTP 502" "$nightly"

# pushed <seconds ago>: when master last moved, to $sha.
pushed() {
    rm -f "$work"/api/*
    jq -n --arg sha "$sha" --argjson ago "$1" '[{after: $sha, timestamp: (now - $ago | floor | todate)}]' \
        > "$work/api/activity.json"
}
pushed 7200
check "master is quiet" wait 0 true "running at master's head $sha"
check "a newer push owns the work" wait 0 false "master moved on to $sha" EXPECT_SHA="$other"
echo '[]' > "$work/api/git_matching-refs_heads_release-plz-1.json"
check "the release branch is gone" wait 0 false "release-plz-1 is gone" EXPECT_BRANCH=release-plz-1
# Master just moved, so an hour of quiet is out of reach and the one-second cap ends the wait.
pushed 0
check "master stays busy past the longest wait" wait 0 true "still busy after 1s" MAX_WAIT_SECS=1
rm "$work"/api/*
check "the last push cannot be read" wait 1 "" "HTTP 502"

# states <state>...: one workflow in each state, named after it.
states() {
    jq -n '{workflows: [$ARGS.positional[] | {path: ".github/workflows/\(.).yml", state: .}]}' --args "$@" \
        > "$work/api/actions_workflows.json"
}
states active disabled_manually
check "every schedule is on, or was turned off by hand" enabled 0 "" "every scheduled workflow is on"
states active disabled_inactivity
check "GitHub turned a schedule off" enabled 1 "" "for inactivity: disabled_inactivity.yml. Turn"
rm "$work"/api/*
check "the workflows cannot be read" enabled 1 "" "HTTP 502"
check "an unknown subcommand" nonsense 2 "" "usage:"

# triggers <workflow file>: the events that start it, on one line.
triggers() {
    awk '/^on:/ { on = 1; next } /^[^ #]/ { on = 0 } on && /^  [a-z_]+:/ { sub(/:.*/, ""); print $1 }' "$1" | sort | xargs
}
# only <workflow file> <events>
only() {
    local got
    got="$(triggers "$1")"
    report "$1 starts on $2 alone" "$([ "$got" = "$2" ] || echo "it starts on '$got'")"
}
# holds <name> <file> <line it must contain>
holds() {
    report "$1" "$(grep -qxF -- "$3" "$2" || echo "$2 has no line '$3'")"
}
extended=.github/workflows/extended.yml
only $extended "schedule workflow_dispatch"
only .github/workflows/mutants.yml workflow_dispatch
holds "extended.yml names the job unbuilt ignores" $extended "    name: Anything new on master"
holds "extended.yml names the fuzz jobs unbuilt ignores" $extended '    name: Fuzz ${{ matrix.target }}'
holds "extended.yml runs one at a time per branch" $extended '  group: extended-${{ github.ref }}'
holds "extended.yml never cancels a running one" $extended "  cancel-in-progress: false"
# Every job but `changed` and `fuzz` must obey the answer, or it rebuilds an unchanged master.
free="$(awk '
    /^jobs:/ { jobs = 1; next }
    jobs && /^  [a-z0-9_-]+:$/ { job = $1; sub(/:/, "", job); seen[job] = 0 }
    /^    if: needs\.changed\.outputs\.run == .true.$/ { seen[job] = 1 }
    END { for (job in seen) if (!seen[job]) print job }' $extended | sort | xargs)"
report "every other Extended job skips an unchanged master" "$([ "$free" = "changed fuzz" ] || echo "these do not: '$free'")"

codeql=.github/workflows/codeql.yml
only $codeql "pull_request push schedule workflow_dispatch"
holds "codeql.yml scans pushes to master alone" $codeql "    branches: [master]"
holds "codeql.yml scans the quick languages" $codeql "        language: [actions, c-cpp, python]"
holds "codeql.yml scans them on pull requests and pushes" $codeql \
    "    if: github.event_name == 'push' || github.event_name == 'pull_request'"
# A Rust scan can take hours, so every job that names Rust must carry this condition. CodeQL scans
# every language it finds when it is given none, so each init step must name its own.
rust="$(awk '
    /^jobs:/ { jobs = 1; next }
    !jobs || /^ *#/ { next }
    /^  [a-z0-9_-]+:$/ { job = $1; when[job] = "always" }
    /^    if: / { when[job] = substr($0, 9) }
    /rust/ { named[job] = 1 }
    END { for (job in named) print job, when[job] }' $codeql | sort)"
want="rust: github.event_name == 'schedule' || github.event_name == 'workflow_dispatch'"
report "codeql.yml scans Rust only nightly or by hand" "$([ "$rust" = "$want" ] || echo "the jobs that name Rust are '$rust'")"
inits="$(grep -c 'uses: github/codeql-action/init@' $codeql)"
languages="$(grep -cE '^ +languages: (rust|\$\{\{ matrix\.language \}\})$' $codeql)"
report "every CodeQL init names its language" "$([ "$inits" = "$languages" ] || echo "$languages of $inits do")"

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
