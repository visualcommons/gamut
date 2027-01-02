#!/usr/bin/env bash
# The regression battery for `run.sh`, the selection of affected crates beside this file.
#
# Each of the first fixtures makes one change to a small repository written here, commits it, and
# asserts exactly which crates the commit selects. The last ones hold ci.yml to the answers: a step
# whose condition names a crate or an output that does not exist would be skipped on every run, and
# no check would report it. Needs cargo (for `cargo metadata`), git and jq; builds nothing.
#
# Usage: tooling/affected/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1
run="$root/tooling/affected/run.sh"
ci="$root/.github/workflows/ci.yml"

work="$(mktemp -d)" || exit 1
work="$(cd "$work" && pwd -P)" || exit 1
trap 'rm -rf "$work"' EXIT
export GITHUB_OUTPUT="$work/output" GITHUB_STEP_SUMMARY="$work/summary"

passed=0
failed=0

report() {
    if [ -z "$2" ]; then
        passed=$((passed + 1))
    else
        echo "FAIL  $1 -- $2"
        failed=$((failed + 1))
    fi
}

# What `run.sh` last wrote under a name.
output() { sed -n "s/^$1=//p" "$GITHUB_OUTPUT"; }

# select_from <base>: runs the selection in the current directory. Its exit code is the script's.
select_from() {
    : >"$GITHUB_OUTPUT"
    : >"$GITHUB_STEP_SUMMARY"
    "$run" "$1" >"$work/log" 2>&1
}

# crate <dir> <name> <rust file> <manifest lines>; the Rust file's text is on stdin.
crate() {
    mkdir -p "$1/$(dirname "$3")"
    cat >"$1/$3"
    printf '[package]\nname = "%s"\nversion = "0.0.0"\nedition = "2024"\n%s\n' "$2" "$4" >"$1/Cargo.toml"
}

# The fixture repository:
#   mid -> base; tool (a binary) -> mid; top -> mid (dev); last -> top; checked -> oracle (dev)
#   a test of top reads a file inside third_party/deep
#   shares compiles a file of base's tests; mid compiles the root README.md and references/table.txt
#   outside the workspace: oracle -> helper, oracle builds third_party/lib; app -> base
#   helper names third_party itself, which must not count as naming what is in it
repo="$work/repo"
mkdir -p "$repo/crates/base/tests/common" "$repo"/{docs,references,experiments,third_party,.cargo}
cd "$repo" || exit 1
printf '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\nexclude = ["tooling", "examples/app"]\n' >Cargo.toml
crate crates/base base src/lib.rs '' <<<'pub mod extra;'
crate crates/mid mid src/lib.rs $'[dependencies]\nbase = { path = "../base" }' <<'RUST'
#![doc = include_str!("../../../README.md")]
const TABLE: &str = include_str!("../../../references/table.txt");
RUST
crate crates/tool tool src/main.rs $'[dependencies]\nmid = { path = "../mid" }' <<<'fn main() {}'
crate crates/top top src/lib.rs $'[dev-dependencies]\nmid = { path = "../mid" }' </dev/null
crate crates/last last src/lib.rs $'[dependencies]\ntop = { path = "../top" }' </dev/null
crate crates/checked checked src/lib.rs $'[dev-dependencies]\noracle = { path = "../../tooling/oracle" }' <<'RUST'
/// Where a walk up the tree starts. It names no file.
const UP: &str = "../..";
const DATA: &[u8] = include_bytes!("../tests/data/sample.bin");
RUST
crate crates/shares shares src/lib.rs '' </dev/null
mkdir -p crates/{shares,top}/tests crates/checked/tests/data tooling/guard
echo '#[path = "../../base/tests/common/mod.rs"] mod common;' >crates/shares/tests/law.rs
echo 'const DATA: &str = "../../third_party/deep/tests/data";' >crates/top/tests/data.rs
crate crates/gamut-ffi gamut-ffi src/lib.rs '' </dev/null
crate tooling/helper helper src/lib.rs '' </dev/null
crate tooling/oracle oracle src/lib.rs $'[build-dependencies]\nhelper = { path = "../helper" }' </dev/null
echo 'fn main() { let source = manifest().join("../../third_party/lib"); }' >tooling/oracle/build.rs
echo 'fn main() { let sources = manifest().join("../../third_party"); }' >tooling/helper/build.rs
crate examples/app app src/main.rs $'[dependencies]\nbase = { path = "../../crates/base" }' <<<'fn main() {}'
for file in README.md AGENTS.md LICENSE-MIT Cargo.lock mise.toml unknown.toml \
    docs/guide.md references/table.txt references/spec.pdf experiments/plan.sh tooling/guard/run.sh \
    third_party/{lib,deep,orphan} crates/base/{README.md,STATUS.md,LICENSE-other,data.bin} \
    crates/base/src/extra.rs crates/base/tests/{one.rs,common/mod.rs} crates/checked/tests/data/sample.bin; do
    echo "# $file" >"$file"
done
cp "$root/rust-toolchain.toml" . # rustup reads it, so it has to be a real one
mkdir -p .github/workflows crates/base/{benches,examples}
echo ci >.github/workflows/ci.yml
echo bench >crates/base/benches/speed.rs
echo example >crates/base/examples/show.rs

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=fixture@localhost
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=fixture@localhost
commit() { git add -A && git commit -q -m change; }
{ git init -q && commit && git tag start; } || exit 1

# check <name> <expected crates> <command that makes the change>: the crates are sorted, and
# `everything` stands for all of them.
all="app base checked gamut-ffi helper last mid oracle shares tool top"
check() {
    local got want="$2"
    [ "$want" != everything ] || want="$all"
    { git reset -q --hard start && eval "$3" && commit; } || {
        report "$1" "the fixture's change failed: $3"
        return
    }
    if ! select_from HEAD^1; then
        report "$1" "the selection failed: $(cat "$work/log")"
        return
    fi
    got="$(output selected | jq -r 'join(" ")')"
    report "$1" "$([ "$got" = "$want" ] || echo "expected '$want', got '$got'")"
}
edit() { for file in "$@"; do echo '# more' >>"$file"; done; }

# base's dependents: mid and tool through it, app, and top, which only tests with mid. last does not
# build top's tests, so it is not one.
dependents="app base mid tool top"
check "a crate's source" "$dependents" "edit crates/base/src/extra.rs"
report "the workspace crates to check leave out app" \
    "$([ "$(output crates)" = "base mid tool top" ] || echo "got '$(output crates)'")"
report "up to 12 crates to test are one shard" \
    "$([ "$(output shards)" = '[{"number":1,"crates":["base","mid","tool","top"]}]' ] || output shards)"
report "all three jobs have work" \
    "$([ "$(output clippy) $(output tests) $(output standalone)" = "true true true" ] || cat "$GITHUB_OUTPUT")"
# shellcheck disable=SC2016 # the backquotes are Markdown
for row in '| base | `crates/base/src/extra.rs` | its own file, or one it names |' \
    '| top | `crates/base/src/extra.rs` | `base` |'; do
    report "the summary has the row $row" "$(grep -qxF -- "$row" "$GITHUB_STEP_SUMMARY" || cat "$GITHUB_STEP_SUMMARY")"
done

check "a crate's manifest" "$dependents" "edit crates/base/Cargo.toml"
check "a crate's README" "$dependents" "edit crates/base/README.md"
check "any other file of a crate" "$dependents" "edit crates/base/data.bin"
check "a build or dev dependency on a build dependency" "checked helper oracle" "edit tooling/helper/src/lib.rs"
check "a crate's other documents" "" "edit crates/base/STATUS.md crates/base/LICENSE-other"
check "a crate's own test" "base" "edit crates/base/tests/one.rs"
report "no crate outside the workspace, so no standalone work" \
    "$([ "$(output clippy) $(output standalone)" = "true false" ] || cat "$GITHUB_OUTPUT")"
check "a crate's bench" "base" "edit crates/base/benches/speed.rs"
check "a crate's example" "base" "edit crates/base/examples/show.rs"
check "a shared test file, compiled by another crate's test through #[path]" \
    "app base mid shares tool top" "edit crates/base/tests/common/mod.rs"
check "test data that the crate's source includes" "checked" "edit crates/checked/tests/data/sample.bin"
check "a new test of the crate named by nothing" "checked" "edit crates/checked/tests/data/new.bin"
check "only a binary crate" "tool" "edit crates/tool/src/main.rs"
check "gamut-ffi" "gamut-ffi" "edit crates/gamut-ffi/src/lib.rs"
report "gamut-ffi's C header is standalone work" "$([ "$(output standalone)" = true ] || cat "$GITHUB_OUTPUT")"

check "an oracle outside the workspace" "checked oracle" "edit tooling/oracle/src/lib.rs"
check "a vendored source a build script names" "checked oracle" "edit third_party/lib"
# A submodule is one changed path, so a literal that goes inside it has to match too.
check "a vendored source only a test names, by a path inside it" "top" "edit third_party/deep"
check "a vendored source nothing names" everything "edit third_party/orphan"
check "an example app outside the workspace" "app" "edit examples/app/src/main.rs"
report "only a crate outside the workspace, so nothing for Clippy or the tests" \
    "$([ "$(output clippy) $(output tests) $(output standalone)" = "false false true" ] || cat "$GITHUB_OUTPUT")"

check "documentation" "" \
    "edit AGENTS.md LICENSE-MIT docs/guide.md references/spec.pdf experiments/plan.sh"
report "no crate, but still a shard, whose job does nothing" \
    "$([ "$(output shards)" = '[{"number":1,"crates":[]}]' ] || output shards)"
report "no crate, so no work" \
    "$([ "$(output clippy) $(output tests) $(output standalone)" = "false false false" ] || cat "$GITHUB_OUTPUT")"
report "the summary says that nothing was selected" \
    "$(grep -q '^None: ' "$GITHUB_STEP_SUMMARY" || cat "$GITHUB_STEP_SUMMARY")"
check "documentation a crate compiles" "mid tool top" "edit README.md"
check "a reference a crate compiles" "mid tool top" "edit references/table.txt"

for file in Cargo.lock rust-toolchain.toml mise.toml .github/workflows/ci.yml unknown.toml tooling/guard/run.sh; do
    check "$file" everything "edit $file"
done
check "the root manifest" everything "edit Cargo.toml"
report "the summary names the file that selected everything" \
    "$(grep -qF "All 11 crates: \`Cargo.toml\`" "$GITHUB_STEP_SUMMARY" || cat "$GITHUB_STEP_SUMMARY")"
report "everything is the whole workspace, so no crate is named" \
    "$([ "$(output crates)" = "" ] || cat "$GITHUB_OUTPUT")"
report "the shards name them even then" \
    "$([ "$(output shards | jq -r '.[].crates | join(" ")')" = "base checked gamut-ffi last mid shares tool top" ] || output shards)"
check "a file that selects everything beside one that selects a crate" everything \
    "edit crates/base/tests/one.rs unknown.toml"

check "a deleted source file" "$dependents" "git rm -q crates/base/src/extra.rs"
check "a deleted test" "base" "git rm -q crates/base/tests/one.rs"
check "a deleted crate selects all that are left" "${all/ last/}" "git rm -q -r crates/last"
check "a renamed file selects by its old path and its new one" "base last" \
    "git mv crates/base/tests/one.rs crates/last/src/one.rs"
check "a file renamed out of every crate" "base" "git mv crates/base/tests/one.rs docs/one.md"
check "a path with a space and a quote" "base" "edit 'crates/base/tests/a \"b\".rs'"

# The fixture workspace has 8 crates.
more() { for ((n = 1; n <= $1; n++)); do crate "crates/x$n" "x$n" src/lib.rs '' </dev/null; done; }
for row in "4 [12]" "5 [7,6]"; do
    { git reset -q --hard start && more "${row% *}" && commit && select_from ""; } || cat "$work/log"
    shards="$(output shards | jq -c 'map(.crates | length)')"
    report "$((8 + ${row% *})) crates to test are shards of ${row#* }" \
        "$([ "$shards" = "${row#* }" ] || echo "the shards hold $shards")"
done
report "the shards are numbered, and test no crate twice" \
    "$(output shards | jq -c 'select(map(.number) != [1, 2] or ([.[].crates[]] | unique | length) != 13)')"

git reset -q --hard start
select_from ""
report "no base selects everything" \
    "$([ "$(output selected | jq -r 'join(" ")')" = "$all" ] && [ -z "$(output crates)" ] || cat "$GITHUB_OUTPUT" "$work/log")"
report "a base that does not exist fails, with no answer" \
    "$(if select_from no-such-commit || [ -s "$GITHUB_OUTPUT" ]; then cat "$GITHUB_OUTPUT"; fi)"
echo 'not a manifest' >crates/base/Cargo.toml
report "a manifest Cargo cannot read fails, with no answer" \
    "$(if select_from "" || [ -s "$GITHUB_OUTPUT" ]; then cat "$GITHUB_OUTPUT"; fi)"

# The rest reads the repository itself.
cd "$root" || exit 1
report "the repository's own graph" "$(select_from "" || cat "$work/log")"
known="$(output selected | jq -r '.[]')"
named="$(sed -nE "s/.*contains\((fromJSON\(needs\.affected\.outputs\.selected\)|matrix\.shard\.crates), '([^']*)'\).*/\2/p" "$ci")"
report "ci.yml names crates" "$([ -n "$named" ] || echo "no step has a condition on a crate")"
pieces="$(git grep -lE '"/?(\.\./)+third_party/?"' -- '*.rs' | xargs)"
report "every submodule path is one literal, which the selection can see" \
    "${pieces:+these join it from pieces: $pieces}"
unknown="$(grep -vxF -f <(echo "$known") <<<"$named" | xargs)"
report "every crate ci.yml names exists" "${unknown:+these do not: $unknown}"
# shellcheck disable=SC2016 # a workflow expression
report "only a pull request has a base" \
    "$(grep -qF "BASE: \${{ github.event_name == 'pull_request' && 'HEAD^1' || '' }}" "$ci" || echo "ci.yml's BASE is not that")"
# The step conditions of the three jobs: the job's own output, or a crate by name, which in the tests
# job has to be one of the shard's own.
bad="$(awk '
    function flush() {
        if (step == "") return
        steps[job]++
        own = "needs.affected.outputs." job " == '\''true'\''"
        crate = "contains(fromJSON(needs.affected.outputs.selected), "
        if (job == "tests") crate = "contains(matrix.shard.crates, "
        if (cond != own && cond != "always() && " own && index(cond, crate) != 1) print job ":" step
        step = ""
    }
    /^  [A-Za-z0-9_-]+:$/ { flush(); job = $1; sub(/:$/, "", job); on = job ~ /^(clippy|tests|standalone)$/ }
    on && /^      - / { flush(); step = substr($0, 9); cond = "" }
    on && /^        if: / { cond = substr($0, 13) }
    END { flush(); if (!steps["clippy"] || !steps["tests"] || !steps["standalone"]) print "a job has no steps" }' "$ci")"
report "every step of the three jobs runs by what was selected" "${bad:+these do not: $bad}"
# shellcheck disable=SC2016 # a workflow expression
report "the tests job has one job for each shard" \
    "$(grep -qxF '        shard: ${{ fromJSON(needs.affected.outputs.shards) }}' "$ci" || echo "its matrix is not that")"
while IFS='=' read -r name _; do
    # shellcheck disable=SC2016 # a workflow expression
    report "ci.yml passes the output $name on" \
        "$(grep -qxF "      $name: \${{ steps.select.outputs.$name }}" "$ci" || echo "the affected job does not")"
done <"$GITHUB_OUTPUT"

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
