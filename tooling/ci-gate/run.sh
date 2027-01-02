#!/usr/bin/env bash
# The decision behind the required check `Clippy & Doctests` (issue #1518).
#
# That check is the last job of `.github/workflows/ci.yml`. It runs no check of its own: it passes
# when every job it needs succeeded, and fails when one failed, was cancelled or was skipped. None of
# those jobs has a condition, so a skipped one is always a mistake.
#
# Environment: NEEDS, the job's `needs` context as JSON (`${{ toJSON(needs) }}`). An empty or
# malformed one fails: a gate that looked at nothing must not pass. Needs jq. The regression battery
# is `fixtures.sh`, beside this file.
set -euo pipefail

results=$(jq -er '
  if type == "object" and length > 0
  then to_entries[] | "\(.key) \(.value.result)"
  else error("NEEDS names no job") end' <<< "${NEEDS:?NEEDS must be the needs context as JSON}")

failed=0
while read -r job result; do
  echo "$job: $result"
  if [ "$result" != success ]; then
    echo "::error::the $job job did not succeed: $result"
    failed=1
  fi
done <<< "$results"
exit "$failed"
