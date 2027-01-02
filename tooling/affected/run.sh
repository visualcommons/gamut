#!/usr/bin/env bash
# Which crates a change can break, so that a pull request checks only those (issue #1522).
#
# Usage: tooling/affected/run.sh [<base>]
#   <base>  The commit to compare HEAD with. Without one, or with an empty one, every crate is
#           selected: that is what a push to master and a run started by hand do.
#
# Each changed file, both paths of a renamed one included, selects by the first row that fits:
#
#   a crate's tests, benches and examples     that crate
#   a crate's documents beside its manifest,  nothing
#     README.md aside (the crates compile it)
#   anything else in a crate, tests/common    that crate and its dependents
#     included
#   docs/, references/, experiments/, and the nothing
#     root *.md and LICENSE files
#   third_party/                              whatever names it, or everything if nothing does
#   any other path                            everything
#
# In every row but the last, a file that Rust code names in a "../" string literal (`#[path]`,
# `include_str!`, a path a build script joins) also selects the crate that names it, with its
# dependents unless only a test, bench or example does. A literal that stops at third_party/ itself
# names no submodule, so it counts for none of them.
#
# A crate's dependents are what Cargo rebuilds for it: everything that reaches it through normal and
# build dependencies, then the crates with a dev-dependency on any of those. It does not go on from
# there, since nobody builds the dev-dependencies of a dependency. The graph is the workspace plus
# the tooling/ and examples/ crates outside it.
#
# Writes these outputs to $GITHUB_OUTPUT (stdout without it), and to $GITHUB_STEP_SUMMARY (likewise)
# which file selected each crate:
#   selected        every selected crate, workspace or not, as a JSON array
#   clippy, tests, standalone   whether that job of ci.yml has anything to check
#   crates          the workspace crates to check. EMPTY MEANS THE WHOLE WORKSPACE, as it does for
#                   the mise tasks it is passed to, so read it only where `clippy` is true.
#   shards          the workspace crates to test, as the JSON matrix of the `tests` job: one shard of
#                   {number, crates}, or two above 12 crates, each with every second crate. There is
#                   always a shard, since a job with an empty matrix is skipped and the required check
#                   fails on that. Read its crates only where `tests` is true.
#
# Needs cargo, git and jq; builds and fetches nothing. The regression battery is `fixtures.sh`,
# beside this file.
set -euo pipefail

base="${1:-}"
root="$(git rev-parse --show-toplevel)"
cd "$root"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

manifests="$(git ls-files -- Cargo.toml ':(glob)tooling/*/Cargo.toml' ':(glob)examples/*/Cargo.toml')"
while read -r manifest; do
    cargo metadata --no-deps --format-version 1 --manifest-path "$manifest" >>"$work/metadata"
done <<<"$manifests"

: >"$work/changed"
if [ -n "$base" ]; then
    # Without rename detection a renamed file is a deleted one and an added one: both paths count.
    git diff -z --name-only --no-renames "$base" HEAD -- >"$work/changed"
fi

# One line per "../" literal: the file, a NUL, the literal in its quotes. One that is only dots names
# a directory to start from, not a file. No match is exit 1.
git grep --null -oE '"/?(\.\./)+[^"]*[^./"][^"]*"' -- '*.rs' >"$work/literals" || [ $? -eq 1 ]

jq -n --arg root "$root" --arg base "$base" \
    --slurpfile metadata "$work/metadata" \
    --rawfile changed "$work/changed" --rawfile literals "$work/literals" '
  def lines: split("\n") | map(select(. != ""));

  # The path a literal names from a directory, or null where it leaves the repository or is its root.
  def resolve($dir; $literal):
    reduce (($dir + "/" + $literal) | split("/")[] | select(. != "" and . != ".")) as $part ([];
      if . == null then null
      elif $part != ".." then . + [$part]
      elif length == 0 then null
      else .[:-1] end)
    | if . == null or . == [] then null else join("/") end;

  ($metadata | map(.workspace_root as $workspace | .packages[] | {
      key: .name,
      value: {
        dir: (.manifest_path | ltrimstr($root + "/") | rtrimstr("/Cargo.toml")),
        member: ($workspace == $root),
        deps: [.dependencies[] | select(.path and .kind != "dev") | .path | ltrimstr($root + "/")],
        dev: [.dependencies[] | select(.path and .kind == "dev") | .path | ltrimstr($root + "/")]
      }}) | from_entries) as $crates
  | ($crates | map_values(.dir)) as $dirs

  # The crate that owns a path, if any. No crate directory holds another crate.
  | def owner: . as $path
      | first($dirs | to_entries[] | select(.value as $dir | $path | startswith($dir + "/")).key) // null;
    def within($crate): ltrimstr($dirs[$crate] + "/");
    # A file only its own crate can compile: a test, bench or example that is not shared code.
    def leaf: test("^(tests|benches|examples)/") and (test("^tests/common(/|\\.rs$)") | not);

    def users($kind; $of): [$crates | to_entries[] | select(any(.value[$kind][]; IN($of[]))).key];
    def reach: . as $known
      | ($known + users("deps"; [$dirs[$known[]]]) | unique) as $more
      | if $more == $known then $known else $more | reach end;
    def dependents: ([.] | reach) as $built | $built + users("dev"; [$dirs[$built[]]]) | unique;

    ($crates | with_entries(.value = (.key | dependents))) as $dependents
  | [$literals | lines[] | split("\u0000") as [$file, $quoted]
      | ($file | owner) as $crate | select($crate)
      | ($quoted[1:-1]) as $literal
      | {crate: $crate, leaf: ($file | within($crate) | leaf),
         target: (resolve($file | split("/")[:-1] | join("/"); $literal), resolve($dirs[$crate]; $literal))}
      | select(.target and .target != "third_party")] as $named

  # What one path selects: a list of {crate, alone}, or null for everything.
  | def seeds: . as $path
      | [$named[] | select(.target as $target
            | $path == $target or ($path | startswith($target + "/")) or ($target | startswith($path + "/")))
          | {crate, alone: .leaf}] as $naming
      | owner as $crate
      | if $crate then
          within($crate) as $file
          | $naming + (
              if $file | leaf then [{crate: $crate, alone: true}]
              elif $file != "README.md" and ($file | test("^([^/]+\\.md|LICENSE[^/]*)$")) then []
              else [{crate: $crate, alone: false}] end)
        elif startswith("third_party/") and $naming != [] then $naming
        elif test("^(docs|references|experiments)/|^[^/]+\\.md$|^LICENSE[^/]*$") then $naming
        else null end;

    ($changed | split("\u0000") | map(select(. != "") | {file: ., seeds: seeds})) as $files
  | (if $base == "" then "this run has no base to compare with"
     else first($files[] | select(.seeds == null) | "`\(.file)` can affect all of them") // null end) as $everything
  | [$files[] | .file as $file | .seeds[]? | .crate as $through
      | (if .alone then $through else $dependents[$through][] end) as $crate
      | {crate: $crate, file: $file, through: $through}] as $hits
  | (if $everything then $crates | keys else $hits | map(.crate) | unique end) as $selected
  | [$selected[] | select($crates[.].member)] as $members
  | (if $members | length > 12 then 2 else 1 end) as $count
  | [range($count) as $nth
      | {number: ($nth + 1), crates: [$members | to_entries[] | select(.key % $count == $nth).value]}] as $shards
  | {
      outputs: ({
          selected: ($selected | tojson),
          clippy: ($members != []),
          tests: ($members != []),
          # The crates outside the workspace, and the C header generated from gamut-ffi.
          standalone: any($selected[]; . == "gamut-ffi" or ($crates[.].member | not)),
          crates: (if $everything then "" else $members | join(" ") end),
          shards: ($shards | tojson)
        } | to_entries | map("\(.key)=\(.value)") | join("\n")),
      summary: ("### Affected crates\n\n" + (
          if $everything then "All \($selected | length) crates: \($everything)."
          elif $selected == [] then "None: no changed file reaches a crate."
          else
            "\($selected | length) of \($crates | length) crates.\n\n"
            + "| Crate | Selected by | Through |\n| --- | --- | --- |\n"
            # A crate its own file selected says so, rather than naming a dependency first.
            + ($hits | group_by(.crate) | map(
                (first(.[] | select(.crate == .through)) // .[0]) as $hit
                | (map(.file) | unique | length - 1) as $others
                | "| \($hit.crate) | `\($hit.file)`\(if $others > 0 then " and \($others) more" else "" end)"
                  + " | \(if $hit.crate == $hit.through then "its own file, or one it names" else "`\($hit.through)`" end) |")
              | join("\n"))
          end))
    }' >"$work/answer"

jq -r .outputs "$work/answer" >>"${GITHUB_OUTPUT:-/dev/stdout}"
jq -r .summary "$work/answer" >>"${GITHUB_STEP_SUMMARY:-/dev/stdout}"
