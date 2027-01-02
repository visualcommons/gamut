#!/usr/bin/env bash
# Whether a crate that exposes another crate's types is released as breaking when that crate is
# (issue #1546).
#
# release-plz chooses a crate's version from the commits that touch its own files, so a crate that
# breaks only through a dependency gets a compatible version, and `cargo update` then hands its
# users the breaking API. This compares every published crate's version with its last release, the
# newest `<crate>-vX.Y.Z` tag (release candidates do not count), and fails where a crate's version is
# incompatible with that release while a crate exposing it, directly or through others, stays
# compatible. A crate that was never released has nobody to break, so it is not held to this.
#
# Every normal dependency counts as exposed, optional ones included, except the pairs in
# `private-deps.txt`, beside this file.
#
# Usage: tooling/release-majors/run.sh [--report]
#   --report  Say what a release would have to raise, and exit 0. Master is in that state between a
#             version bumped by hand and its release. A stale `private-deps.txt` still fails.
#
# Needs cargo, git with the repository's tags, and jq; builds and fetches nothing. The regression
# battery is `fixtures.sh`, beside this file.
set -euo pipefail

report=false
case "${1:-}" in
    "") ;;
    --report) report=true ;;
    *)
        echo "usage: $0 [--report]" >&2
        exit 2
        ;;
esac

private="$(cd "$(dirname "$0")" && pwd)/private-deps.txt"
private="${RELEASE_MAJORS_PRIVATE:-$private}"
tags="$(git tag --list)"
metadata="$(cargo metadata --no-deps --format-version 1)"

answer="$(jq -r --arg tags "$tags" --rawfile private "$private" '
  def numbers: split(".") | map(tonumber);
  # What Cargo holds fixed in a compatible update: everything up to the first number that is not 0.
  def line: if .[0] > 0 then .[:1] elif .[1] > 0 then .[:2] else . end;

  [.packages[] | select(.publish != [])] as $packages
  | ($packages | map({key: .name, value: (.version | sub("[-+].*"; "") | numbers)}) | from_entries) as $now
  | (reduce ($tags | split("\n")[]
        | capture("^(?<name>.+)-v(?<version>[0-9]+\\.[0-9]+\\.[0-9]+)$")) as $tag ({};
      .[$tag.name] = ([.[$tag.name], ($tag.version | numbers)] | max))) as $last
  | [$packages[] | .name as $name | .dependencies[]
      | select(.kind == null and $now[.name]) | [$name, .name]] as $edges
  | [$private | split("\n")[] | sub("#.*"; "") | [splits("[ \t]+") | select(. != "")]
      | select(. != [])] as $hidden
  | ($hidden - $edges) as $stale
  | ($edges - $hidden) as $exposed
  | [$now | keys[] | select($last[.])] as $released
  | [$released[] | select(($now[.] | line) != ($last[.] | line))] as $raised

  # Grows a map of crate to the breaking crate it exposes, until no released crate is left to add.
  | def spread: . as $known
      | (reduce ($exposed[] | select(.[0] as $name | $known[$name] | not)
            | select($known[.[1]] and $last[.[0]])) as $edge ($known; .[$edge[0]] = $edge[1])) as $more
      | if $more == $known then $known else $more | spread end;

    if ($released == []) then "error no release tag found: this needs the tags of the repository"
    elif $stale != [] then
      $stale[] | "error private-deps.txt: \(join(" ")) is not a dependency between published crates"
    else
      (reduce $raised[] as $name ({}; .[$name] = $name) | spread) as $breaking
      | ($breaking | to_entries[] | select(.key | IN($raised[]) | not)
          | "raise \(.key): \($last[.key] | join(".")) -> \($now[.key] | join(".")), but it exposes \(.value)"
            + (if .value | IN($raised[])
               then ", which goes \($last[.value] | join(".")) -> \($now[.value] | join("."))"
               else ", which has to be raised too" end)),
        "ok \($raised | length) of \($released | length) released crates have an incompatible version"
    end' <<<"$metadata")"

if grep -q '^error ' <<<"$answer"; then
    sed -n 's/^error //p' <<<"$answer" >&2
    exit 2
fi
sed -n 's/^ok //p' <<<"$answer"
missing="$(sed -n 's/^raise /  /p' <<<"$answer")"
if [ -z "$missing" ]; then
    echo "every released crate that exposes one of them has an incompatible version too"
    exit 0
fi
echo "these expose a breaking crate and have a compatible version:"
echo "$missing"
echo "How to raise them: docs/dependencies.md, \"When a gamut crate breaks\"."
$report
