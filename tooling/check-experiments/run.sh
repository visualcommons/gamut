#!/usr/bin/env bash
# Checks the experiment records (`mise run check-experiments`, issue #1440): the schema accepts and
# refuses what its tests say, and every experiments/<issue>/record.pkl evaluates against it.
#
# Experiments before #1440 have a RESULTS.md, and most a run.json, but no record. They stay as they
# are, so only a directory from #1440 on must have one.
set -euo pipefail

cd "${1:-$(git rev-parse --show-toplevel)}"
command -v pkl >/dev/null || { echo "pkl not found: run 'mise install'" >&2; exit 1; }
failed=0
fail() {
  echo "$1" >&2
  failed=1
}

pkl test experiments/schema/*_test.pkl || failed=1

records=0
for dir in experiments/*/; do
  dir=${dir%/} issue=$(basename "$dir")
  [[ $issue =~ ^[0-9]+$ ]] || continue
  if [ ! -f "$dir/record.pkl" ]; then
    [ "$issue" -lt 1440 ] || fail "$dir: no record.pkl (docs/benchmarking.md)"
    continue
  fi
  records=$((records + 1))
  # Everything is evaluated here, so that a value that breaks a constraint fails.
  json=$(pkl eval -f json "$dir/record.pkl") || { fail "$dir/record.pkl does not evaluate"; continue; }
  [ "$(jq .issue <<<"$json")" = "$issue" ] || fail "$dir/record.pkl: issue is not $issue"
  while read -r manifest; do
    [ -f "$manifest" ] || fail "$dir/record.pkl: no manifest $manifest"
  done < <(jq -r '.plan.sets[].manifest' <<<"$json")
  if jq -e '.outcome != null' <<<"$json" >/dev/null; then
    [ -f "$dir/RESULTS.md" ] || fail "$dir: decided, but has no RESULTS.md"
    compgen -G "$dir/raw/*.csv" >/dev/null || fail "$dir: decided, but has no raw/*.csv"
  fi
done
[ "$failed" = 0 ] || exit 1
echo "$records experiment record(s) evaluate"
