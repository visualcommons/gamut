#!/usr/bin/env bash
# The regression battery for `run.sh`, the check beside this file that a crate exposing a breaking
# one is released as breaking too.
#
# Each of the first fixtures sets some versions in a small workspace written here, whose crates were
# all released once, and asserts the exit code and exactly which crates the check wants raised. The
# last ones hold ci.yml to running it, and to enforcing it on the release pull request alone. Needs
# cargo (for `cargo metadata`), git and jq; builds nothing.
#
# Usage: tooling/release-majors/fixtures.sh
set -uo pipefail

root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1
run="$root/tooling/release-majors/run.sh"
ci="$root/.github/workflows/ci.yml"

work="$(mktemp -d)" || exit 1
work="$(cd "$work" && pwd -P)" || exit 1
trap 'rm -rf "$work"' EXIT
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

# crate <name> <version> <manifest lines>
crate() {
    mkdir -p "crates/$1/src"
    : >"crates/$1/src/lib.rs"
    printf '[package]\nname = "%s"\nversion = "%s"\nedition = "2024"\n%s\n' "$1" "$2" "$3" >"crates/$1/Cargo.toml"
}

# The fixture repository: a base and what stands on it.
#   direct -> base 1.0.0; optional -> base (optional); through -> direct; young -> base, at 0.2.0
#   hidden -> base, a private pair; behind -> hidden
#   tested -> base (dev); built -> base (build); internal -> base, never published
#   unreleased -> base, without a tag; tiny, at 0.0.10; on-tiny -> tiny
#   base-extra, whose tags must not be read as base's
repo="$work/repo"
mkdir -p "$repo"
cd "$repo" || exit 1
cp "$root/rust-toolchain.toml" . # rustup reads it, so it has to be a real one
printf '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n' >Cargo.toml
on() { printf '[dependencies]\n%s = { path = "../%s"%s }' "$1" "$1" "${2:-}"; }
crate base 1.0.0 ''
crate base-extra 9.0.0 ''
crate direct 2.1.0 "$(on base)"
crate optional 1.0.0 "$(on base ', optional = true')"
crate through 3.0.0 "$(on direct)"
crate young 0.2.0 "$(on base)"
crate hidden 1.0.0 "$(on base)"
crate behind 1.0.0 "$(on hidden)"
crate tested 1.0.0 $'[dev-dependencies]\nbase = { path = "../base" }'
crate built 1.0.0 $'[build-dependencies]\nbase = { path = "../base" }'
crate internal 1.0.0 "publish = false
$(on base)"
crate unreleased 0.1.0 "$(on base)"
crate tiny 0.0.10 ''
crate on-tiny 1.0.0 "$(on tiny)"
export RELEASE_MAJORS_PRIVATE="$work/private-deps.txt"
pairs=$'# a comment\n\nhidden base  # a reason'

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=fixture@localhost
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=fixture@localhost
{ git init -q && git add -A && git commit -q -m start; } || exit 1
# git lists tags by name: base's newest release is its last tag there, tiny's its first, so only
# comparing numbers finds both. direct has a candidate.
for tag in base-v0.9.0 base-v0.10.0 base-v1.0.0 base-extra-v9.0.0 direct-v2.1.0 direct-v3.0.0-rc.1 \
    optional-v1.0.0 through-v3.0.0 young-v0.2.0 hidden-v1.0.0 behind-v1.0.0 tested-v1.0.0 \
    built-v1.0.0 internal-v1.0.0 tiny-v0.0.9 tiny-v0.0.10 on-tiny-v1.0.0 notes; do
    git tag "$tag" || exit 1
done

# check <name> <expected exit> <expected crates> <crate=version>...: the crates it wants raised.
args=()
check() {
    local name="$1" exit="$2" want="$3" pair out got crates
    shift 3
    git reset -q --hard || exit 1
    echo "$pairs" >"$RELEASE_MAJORS_PRIVATE"
    for pair in "$@"; do
        sed -i.bak "s/^version = .*/version = \"${pair#*=}\"/" "crates/${pair%%=*}/Cargo.toml"
    done
    out="$("$run" ${args[@]+"${args[@]}"} 2>&1)"
    got=$?
    crates="$(sed -n 's/^  \([^:]*\): .*/\1/p' <<<"$out" | sort | xargs)"
    if [ "$got $crates" != "$exit $want" ]; then
        report "$name" "expected exit $exit and '$want', got $got and '$crates': $out"
    else
        report "$name" ""
    fi
}

check "no version changed" 0 ""
check "a compatible release" 0 "" base=1.1.0 direct=2.1.1
exposers="direct optional through young"
check "a major version" 1 "$exposers" base=2.0.0
check "compatible versions do not count" 1 "$exposers" \
    base=2.0.0 direct=2.2.0 optional=1.0.1 through=3.0.1 young=0.2.1
check "every exposer raised" 0 "" base=2.0.0 direct=3.0.0 optional=2.0.0 through=4.0.0 young=0.3.0
check "one left behind, through a raised one" 1 "through" \
    base=2.0.0 direct=3.0.0 optional=2.0.0 young=0.3.0
check "1.0 is a breaking version of 0.x" 0 "" \
    base=2.0.0 direct=3.0.0 optional=2.0.0 through=4.0.0 young=1.0.0
check "release candidates" 0 "" \
    base=2.0.0-rc.1 direct=3.0.0-rc.1 optional=2.0.0-rc.1 through=4.0.0-rc.1 young=0.3.0-rc.1
check "a raised private dependent still reaches its own" 1 "behind" hidden=2.0.0
check "a minor version of 0.x" 0 "" young=0.3.0
check "a patch version of 0.0.x" 1 "on-tiny" tiny=0.0.11
args=(--report)
check "a report names them and passes" 0 "$exposers" base=2.0.0
args=(--repot)
check "an unknown option" 2 ""
args=()
pairs=$'hidden base\nbase hidden'
check "a private pair that is no dependency" 2 ""
args=(--report)
check "a stale pair fails a report too" 2 ""
args=()
pairs='tested base'
check "a dev-dependency is no pair" 2 ""
pairs=''
check "without its private pair a dependent counts" 1 "behind direct hidden optional through young" base=2.0.0
pairs='hidden base'
git tag -l | xargs git tag -d >/dev/null
check "a clone without tags" 2 ""

unset RELEASE_MAJORS_PRIVATE
cd "$root" || exit 1
# The command of the step that runs the check, run with a stub for the task, once per branch.
step="$(awk '
    /^      - / { on = ($0 == "      - name: Breaking releases reach the crates that expose them") }
    on && /^        run: \|$/ { body = 1; next }
    on && body && /^          / { print substr($0, 11) }' "$ci")"
ran() { BRANCH="$1" bash -c "mise() { echo \"\$*\"; }; $step" 2>&1; }
got="$(ran release-plz-2027-01-02T03-04-05Z)"
report "ci.yml enforces it on the release pull request" \
    "$([ "$got" = "run check-release-majors" ] || echo "it runs '$got'")"
got="$(ran fix/1-release-plz-x)"
report "ci.yml reports it everywhere else" \
    "$([ "$got" = "run check-release-majors --report" ] || echo "it runs '$got'")"

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
