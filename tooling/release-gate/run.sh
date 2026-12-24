#!/usr/bin/env bash
# The two questions `.github/workflows/release.yml` asks before it acts (issue #826).
#
# Crates are published by one act only: a maintainer merging the release pull request. These
# checks are what make every other push to master inert, and what keep a release pull request
# from being offered on a master that has not passed its own gates.
#
# Subcommands, each writing `run=true` or `run=false` to $GITHUB_OUTPUT (stdout when unset) with
# the reason on stdout. An API failure is a non-zero exit with no `run=` line, so the jobs that
# need `run == 'true'` do not start.
#
#   publish      Is $SHA the merge of a release pull request? It is when a pull request associated
#                with $SHA was merged into master, produced exactly that commit, came from a
#                `release-plz-*` branch of this repository (not of a fork), and was opened by
#                `github-actions[bot]`, the identity release.yml opens it with. release-plz's own
#                `release_always = false` looks at the branch name alone, so a hand-made
#                `release-plz-foo` branch would pass it; it does not pass this.
#                A merge and its pull request can take a moment to be associated, so an empty
#                answer is asked again: LOOKUP_TRIES times (default 5), LOOKUP_NAP seconds apart
#                (default 10). If the answer is still wrong, re-running the workflow run asks anew.
#
#   release-pr   Is $SHA still master's head, and did its push pass all four master workflows?
#                Each is judged by its newest push-triggered run at $SHA. Coverage and Mutants can
#                conclude `success` with their real work skipped (`tooling/ci-quiet/run.sh wait`
#                emitting `run=false`), so for those two the job that does the work must itself
#                have succeeded. release.yml asks this each time one of the four finishes; the
#                last one to finish gets `run=true`.
#
# Environment: SHA (full commit id), GH_TOKEN (any token that can read Actions, contents and pull
# requests), GITHUB_REPOSITORY (owner/name). Needs gh and jq.
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY must be owner/name}"
sha="${SHA:?SHA must be a full commit id}"
out="${GITHUB_OUTPUT:-/dev/stdout}"

# <workflow file>|<name prefix of the job that must have succeeded, empty for the run's own word>
gates=(
  "ci.yml|"
  "coverage.yml|Coverage (test gate)"
  "extended.yml|"
  "mutants.yml|Incremental (push diff)"
)

answer() {
  echo "$2"
  echo "run=$1" >> "$out"
}

cmd_publish() {
  local tries="${LOOKUP_TRIES:-5}" nap="${LOOKUP_NAP:-10}" try pulls number
  for ((try = 1; ; try++)); do
    pulls=$(gh api "repos/$repo/commits/$sha/pulls")
    if [ "$(jq length <<< "$pulls")" -gt 0 ] || [ "$try" -ge "$tries" ]; then
      break
    fi
    echo "no pull request associated with $sha yet (try $try of $tries)"
    sleep "$nap"
  done
  number=$(jq -r --arg sha "$sha" --arg repo "$repo" '
    [.[] | select(
      .merged_at != null
      and .merge_commit_sha == $sha
      and .base.ref == "master"
      and .head.repo.full_name == $repo
      and (.head.ref | startswith("release-plz-"))
      and .user.login == "github-actions[bot]"
    ) | .number] | first // empty' <<< "$pulls")
  if [ -n "$number" ]; then
    answer true "$sha is the merge of release pull request #$number; publishing"
  else
    answer false "$sha is not the merge of a release pull request; publishing nothing"
  fi
}

cmd_release_pr() {
  local head gate workflow job run state id worked
  head=$(gh api "repos/$repo/commits/master" --jq .sha)
  if [ "$head" != "$sha" ]; then
    answer false "master moved on to $head since $sha; its own runs decide"
    return 0
  fi
  for gate in "${gates[@]}"; do
    workflow="${gate%%|*}"
    job="${gate#*|}"
    run=$(gh api \
      "repos/$repo/actions/workflows/$workflow/runs?branch=master&event=push&head_sha=$sha&per_page=1" \
      --jq '.workflow_runs[0] // {} | "\(.id) \(.conclusion // .status // "not started")"')
    read -r id state <<< "$run"
    if [ "$state" != success ]; then
      answer false "$workflow at $sha: $state; no release pull request until it passes"
      return 0
    fi
    [ -n "$job" ] || continue
    worked=$(gh api "repos/$repo/actions/runs/$id/jobs?per_page=100" |
      jq -r --arg job "$job" '[.jobs[] | select(.name | startswith($job)) | .conclusion]
        | length > 0 and all(. == "success")')
    if [ "$worked" != true ]; then
      answer false "$workflow at $sha: '$job' did not run; no release pull request until it passes"
      return 0
    fi
  done
  answer true "$sha is master's head and passed all ${#gates[@]} workflows"
}

case "${1:-}" in
  publish) cmd_publish ;;
  release-pr) cmd_release_pr ;;
  *)
    echo "usage: $0 publish|release-pr" >&2
    exit 2
    ;;
esac
