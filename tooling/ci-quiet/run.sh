#!/usr/bin/env bash
# When the slow workflows on master have something to do (issues #956, #1457).
#
# The test/coverage gate (`.github/workflows/coverage.yml`) runs after merge, not per pull request:
# a ~2 h instrumented test run on every PR held up ad-hoc merging, and a release PR re-verifies
# master anyway. It does not start on every push either. A burst of merges would otherwise queue
# one ~2 h run per commit, each verifying a tree that is already stale. It starts once master has
# gone QUIET_SECS without a push, and then verifies only the head. The Extended workflow
# (`.github/workflows/extended.yml`) runs nightly, and skips a master it has already built.
#
# Subcommands. The first two write `key=value` lines to $GITHUB_OUTPUT (stdout when unset):
#
#   wait          Block until the last push to master is QUIET_SECS old, then emit
#                 `run=true` and `sha=<head of EXPECT_BRANCH>`. The push time comes from the
#                 repository activity API, which records when the ref moved. A commit's own date can
#                 be arbitrarily old: a merge commit carries the merge time, but a rebased or
#                 locally made commit does not.
#                   EXPECT_BRANCH  (release-PR runs) the branch to verify once master is quiet;
#                                  master when unset. Emit `run=false` if it no longer exists: its
#                                  pull request was merged or closed.
#                   EXPECT_SHA     (push and release-PR runs) that branch's head must still be this
#                                  commit. Once it is not, a newer run owns the work, so emit
#                                  `run=false` and stop. That run's own `wait` normally cancels this
#                                  one through the job's concurrency group already; this check
#                                  closes the window before that cancellation lands.
#                   MAX_WAIT_SECS  (scheduled and release-PR runs) give up waiting after this long
#                                  and emit `run=true` anyway with a warning, so a busy day cannot
#                                  cost master its nightly verification. 0 or unset waits forever.
#
#   unbuilt       Has the nightly Extended run anything new to build? Emit `run=true` unless this is
#                 a scheduled run and an earlier Extended run already finished at $GITHUB_SHA: every
#                 job but the fuzz ones and the one asking concluded `success` or `failure`. Then
#                 emit `run=false`, and exit 1 if any of them failed, so that a quiet night does not
#                 turn a broken master green.
#
#   enabled       Fail if GitHub has turned a scheduled workflow off. It does that to a public
#                 repository after 60 days without activity, and tells nobody who isn't watching. The
#                 nightly checks cannot report that they no longer run, so ci.yml, which a push or a
#                 pull request starts, asks for them. A workflow a person turned off is left alone.
#
# Environment: GH_TOKEN (any token that can read Actions and the repository), GITHUB_REPOSITORY
# (owner/name); `unbuilt` also reads GITHUB_EVENT_NAME and GITHUB_SHA. GitHub sets all but the
# token. Needs gh and jq. The regression battery is `fixtures.sh`, beside this file.
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must be owner/name}"
out="${GITHUB_OUTPUT:-/dev/stdout}"

# Print "<sha> <epoch seconds>" for the most recent change to master.
last_push() {
  gh api "repos/$repo/activity?ref=refs/heads/master&per_page=1" \
    --jq '.[0] | "\(.after) \(.timestamp | fromdateiso8601)"'
}

# Print the head of branch $1, or nothing when the branch does not exist. The endpoint matches by
# prefix and answers a missing branch with an empty list, so a failed request stays an error.
branch_head() {
  BRANCH="$1" gh api "repos/$repo/git/matching-refs/heads/$1" \
    --jq '.[] | select(.ref == "refs/heads/" + env.BRANCH) | .object.sha'
}

cmd_wait() {
  local quiet="${QUIET_SECS:-3600}" max_wait="${MAX_WAIT_SECS:-0}" expect="${EXPECT_SHA:-}"
  local branch="${EXPECT_BRANCH:-master}"
  local start now sha pushed head age nap
  start=$(date +%s)
  while :; do
    read -r sha pushed < <(last_push)
    if [ -z "$sha" ] || [ -z "$pushed" ]; then
      echo "::error::could not read the last push to master from the activity API"
      exit 1
    fi
    head="$sha"
    [ "$branch" = master ] || head=$(branch_head "$branch")
    if [ -z "$head" ]; then
      echo "$branch is gone, so there is nothing left to verify on it"
      echo "run=false" >> "$out"
      return 0
    fi
    if [ -n "$expect" ] && [ "$head" != "$expect" ]; then
      echo "$branch moved on to $head since $expect was pushed; the newer run verifies it"
      echo "run=false" >> "$out"
      return 0
    fi
    now=$(date +%s)
    age=$((now - pushed))
    if [ "$age" -ge "$quiet" ]; then
      echo "master has been quiet for ${age}s (>= ${quiet}s); running at $branch's head $head"
      break
    fi
    if [ "$max_wait" -gt 0 ] && [ $((now - start)) -ge "$max_wait" ]; then
      echo "::warning::master was still busy after ${max_wait}s of waiting; running at $branch's head $head anyway"
      break
    fi
    nap=$((quiet - age))
    if [ "$max_wait" -gt 0 ] && [ "$nap" -gt $((start + max_wait - now)) ]; then
      nap=$((start + max_wait - now))
    fi
    echo "last push to master ($sha) was ${age}s ago; waiting ${nap}s for ${quiet}s of quiet"
    sleep "$nap"
  done
  {
    echo "run=true"
    echo "sha=$head"
  } >> "$out"
}

cmd_unbuilt() {
  local sha="${GITHUB_SHA:?GITHUB_SHA must be a full commit id}" runs run_id jobs
  if [ "${GITHUB_EVENT_NAME:?GITHUB_EVENT_NAME must be set}" != schedule ]; then
    echo "started by hand, so everything runs"
    echo "run=true" >> "$out"
    return 0
  fi
  # Newest first. This run is still in progress, so it is not among them.
  runs=$(gh api "repos/$repo/actions/workflows/extended.yml/runs?branch=master&head_sha=$sha&status=completed&per_page=100" \
    --jq '.workflow_runs[].id')
  for run_id in $runs; do
    # A job that was skipped, cancelled or timed out left its work undone, so its run does not count.
    jobs=$(gh api "repos/$repo/actions/runs/$run_id/jobs?per_page=100" --jq '
      [.jobs[] | select(.name | (startswith("Fuzz ") or . == "Anything new on master") | not) | .conclusion]
      | if length == 0 or any(. != "success" and . != "failure") then "unfinished"
        elif all(. == "success") then "passed" else "failed" end')
    case "$jobs" in
      passed)
        echo "nothing new: run $run_id already passed at $sha"
        echo "run=false" >> "$out"
        return 0
        ;;
      failed)
        echo "::error::nothing new, and run $run_id failed at $sha; re-run its failed jobs or start this workflow by hand"
        echo "run=false" >> "$out"
        exit 1
        ;;
    esac
  done
  echo "no earlier run finished at $sha"
  echo "run=true" >> "$out"
}

cmd_enabled() {
  local off
  off=$(gh api "repos/$repo/actions/workflows?per_page=100" \
    --jq '.workflows[] | select(.state == "disabled_inactivity") | .path | sub(".*/"; "")')
  if [ -n "$off" ]; then
    echo "::error::GitHub turned these scheduled workflows off for inactivity: ${off//$'\n'/ }. Turn each back on with: gh workflow enable <file>"
    exit 1
  fi
  echo "every scheduled workflow is on"
}

case "${1:-}" in
  wait) cmd_wait ;;
  unbuilt) cmd_unbuilt ;;
  enabled) cmd_enabled ;;
  *)
    echo "usage: $0 wait|unbuilt|enabled" >&2
    exit 2
    ;;
esac
