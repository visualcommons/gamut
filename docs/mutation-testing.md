# Mutation testing

Normative for **how a mutation survey is invoked, what bounds it, and how to read what it
reports**. What counts as an acceptable survivor or a justified exclusion is `AGENTS.md`'s rule
and `.cargo/mutants.toml`'s prose — this document points at them rather than restating them. It
is about running the thing without taking the machine down, and about not misreading the result
once it has run.

## The one entry point

```bash
mise run mutants -- --help                 # selection, budget and guard flags
mise run mutants -- --crate gamut-png      # one package
mise run mutants-crate gamut-png           # same thing, shorter
mise run mutants-diff                      # only what this branch changed (what CI runs on master)
mise run mutants -- --shard 1/16           # one shard of the whole workspace
```

All of these are `tooling/mutants/run.sh`, and so is every CI invocation. That is the point: when
CI spelled its own `cargo mutants` line, the dials documented in `mise.toml` applied to
everything except CI, which is where the runs were being killed.

Arguments after the task name go to the runner. Anything after a further `--` is handed to
`cargo mutants` verbatim — but some mise versions swallow that separator, so a script should
prefer the runner's own flags (`--verbose` rather than `-- -vV`) instead of relying on it.

## Why a plain `cargo mutants` overruns

Mutation testing multiplies the cost of a full `cargo test --all-features` by the mutant count
(`cargo mutants --list | wc -l` prints today's), and that test build compiles every vendored C/C++
oracle (libjxl, libaom, dav1d, exiv2, the Adobe DNG SDK and the rest) plus every integration
binary. What runs out is memory, not cores, so the failure is an OOM kill rather than a slow run.

**Parallelism is a product, not a number.** `MUTANTS_JOBS` scenarios run at once; within each,
cargo runs `CARGO_BUILD_JOBS` build scripts concurrently; each of those fans out to
`CMAKE_BUILD_PARALLEL_LEVEL` compilers. Build scripts do not join cargo's jobserver, so
`--jobserver-tasks` bounds rustc and nothing underneath it. Bounding only the outer dial is what
makes "1 job" mean sixteen memory-hungry C++ compiles.

**Nothing bounds a mutant's memory.** cargo-mutants times a mutant out after 5x the baseline, but
there is no equivalent for allocation. In the codec crates, a mutant that changes a dimension, a
stride or a decode limit allocates without limit. This is the failure that arrives hours into a
run, and when the cgroup OOM killer answers it, it picks the largest process in the group — as
often `cargo mutants` itself, discarding every result collected so far.

**The tree is copied per job.** cargo-mutants stopped honouring `.gitignore` by default in
25.0.2 and excludes only the top-level `target/` on its own, so every ignored artifact underneath
was copied into every build directory: a stale `mutants.out/`, `lcov.info`, a `tooling/*/target`
left by a standalone oracle build. `.cargo/mutants.toml` sets `gitignore = true`. Each job's
directory still grows a cold `target/` of its own, which is why the runner warns when the
filesystem is tight.

## What the runner does

Everything is derived from one memory budget, taken from the cgroup limit where one exists, else
`MemAvailable`. On a workstation running agents under a capped slice, or in a container, `free`
reports the host's memory and the process is killed long before reaching it.

| Dial | Derived from the budget | Override |
| ---- | ----------------------- | -------- |
| `MUTANTS_JOBS` | scenarios in flight, at most 4 | env |
| `MUTANTS_JOBSERVER_TASKS` | total compiler slots | env |
| `CARGO_BUILD_JOBS` | cargo jobs per scenario; also `NUM_JOBS`, which `cc::Build` obeys | env |
| `CMAKE_BUILD_PARALLEL_LEVEL` | compilers per vendored native build | env |
| `RUST_TEST_THREADS` | test threads per scenario | env |
| `TMPDIR` | `target/mutants-tmp` | env |
| `GAMUT_MUTANTS_BASE` | base ref for `--diff` (`origin/master`) | env |

The split is anchored on a measured configuration: jobs 2, jobserver-tasks 4,
`CARGO_BUILD_JOBS` 2 and `CMAKE_BUILD_PARALLEL_LEVEL` 2 — a product of 8 — peaks at about
12.8 GiB on a cold build, so the runner budgets roughly 2 GiB per concurrent compiler.

Two memory guards, because one is not enough:

- a systemd scope with `MemoryMax` and `MemorySwapMax=0` around the whole run, which stops it
  taking the machine down (`GAMUT_MUTANTS_NO_CGROUP=1` opts out);
- a per-process `ulimit -v` of a fixed 6 GiB — not derived from the budget, see *Reading the
  result* — which is what makes a runaway mutant abort itself first, so it is scored `caught`
  and the run continues instead of the cgroup killing cargo-mutants
  (`GAMUT_MUTANTS_NO_ULIMIT=1` opts out).

Both auto-detect: on a runner with no systemd user manager only the address-space limit applies.

Two refusals, each of which would otherwise surface as a crash much later:

- a tmpfs `TMPDIR`, which charges every build directory to memory — `/tmp` is a tmpfs on many
  systems, sometimes under a bind mount that is absent inside a mount namespace;
- an unsharded whole-workspace run, which takes days and is the run most likely to meet the
  mutant that allocates without limit. `--shard i/n` bounds it; `--all-at-once` means it anyway.

Low disk is a warning rather than a refusal: running out of it fails the build loudly, at the
point of failure, with a message naming the problem. That is the opposite of running out of
memory, where the OOM killer picks a victim that may be cargo-mutants itself.

`--dry-run` resolves and prints the whole invocation without running it.

## Reading the result

A run that prints no `MISSED` line is not necessarily a clean run.

**Exit code 3 is a timeout, not a survivor.** A mutant that makes the suite hang is scored
neither caught nor missed; the runner reports it as `TIMEOUT` and exits 3, and the `--in-diff`
gate fails on it just as it does on a survivor. Read the counts before triaging: a shard that
hits its own cap silently stops, so every mutant it never reached is unreported rather than
caught. For what to do about one, see `AGENTS.md` — a hang is a survivor for policy purposes,
and the loop that cannot make progress under mutation is usually a loop that should have been
bounded by the data it walks. Rewriting it as one turns an unkillable `TIMEOUT` into an ordinary
killable mutant, which is how `gamut-ifd`'s ledger walks lost theirs.

**The address-space cap is fixed so a verdict is a property of the code.** A mutant that
allocates without bound is ended by whichever limit it reaches first: under the per-process
address-space cap the scenario aborts and scores `caught`, past it the mutant runs to the test
timeout and scores `TIMEOUT`. `run.sh` used to derive that cap as budget ÷ jobs, so the same
mutant scored `caught` on an 8 GiB workstation and `TIMEOUT` on the 14 GiB CI runner (issue
#613). The cap is now a constant **6 GiB** on every machine; the budget still derives every
parallelism dial, but not this. 6 GiB because:

- it is the smallest address space a full build and test of one package fits in, and the
  budget's clamp floor, so no accepted budget is smaller than what one process may map and the
  per-process guard always fires before the cgroup's — the derived job count is 1 or at most
  budget ÷ 8, so even every scenario at its cap together stays inside the budget;
- it is ordered against the test timeout (`minimum_test_timeout = 60` in
  `.cargo/mutants.toml`): a runaway reaches 6 GiB inside 60 s at any sustained rate above
  about 100 MiB/s, which an allocation loop exceeds by an order of magnitude, so it meets the cap
  first everywhere. A lower cap widens that margin, which is the reason not to raise it without
  measuring a package that genuinely needs more.

The ordering is a rate argument, not a guarantee: a mutant that allocates slower than ~100 MiB/s
still reaches the timeout first, and does so on every machine alike. There is deliberately no
variable to change the cap — `GAMUT_MUTANTS_NO_ULIMIT=1` removes it, and a verdict taken without
it is not comparable with CI's.

**What the tool mutates is a short list**, and everything outside it is invisible to the gate.
Derive the list instead of trusting a written one — the hand-written version this replaces was
taken from three crates and was two verbs short. Each rule below matches one verb's exact shape,
and the `awk` tail is the point of the thing: a line no rule rewrote is printed as `UNCLASSIFIED`
and the pipeline exits non-zero, so a verb this repository has never seen announces itself instead
of being folded into the nearest bucket. A derivation that cannot detect a new class would be a
hand-written list wearing a script — which is what it replaces.

```bash
cargo mutants --list --no-config | sed -E '
  s/^.*:[0-9]+:[0-9]+: //
  s/^replace match guard .* with (true|false) in .*/replace match guard/
  s/^replace .* -> .* with .*/replace body/
  s/^replace .* with \(\)$/replace body/
  s/^replace [-+*\/%&|^<>=!]+ with [-+*\/%&|^<>=!]+( in .*)?$/replace operator/
  s/^delete (match arm|field|!|-).*/delete \1/
' | sort | uniq -c | sort -rn | awk '
  /(replace (operator|body|match guard)|delete (match arm|field|!|-))$/ { print; next }
  { print "UNCLASSIFIED: " $0 > "/dev/stderr"; bad = 1 }
  END { exit bad }'
```

Over the whole tree that is exactly seven verbs, and it exits 0: a binary or compound-assignment
operator swapped, a function body replaced by a default value, a whole match arm deleted, a unary
`-` deleted, a `!` deleted, a match guard forced to `true`/`false`, and a struct field deleted from
a struct literal. The operator rule carries an optional ` in <fn>` tail because some swaps sit
outside any function body — `const`/`static` initialisers, and an array length in a signature — so
the tool has no function name to attach and prints the swap bare; without the tail, a catch-all
would absorb them silently.
Nothing else is generated, so the gate can never report:

- a case that is **missing** from a `match` or a table — there is nothing there to mutate, and a
  survey of nine absent spec-defined cases still scores zero missed;
- a wrong **literal or `const` inside an expression or a guard operand** — `>= 3` is never
  mutated into `>= 4`, and a guard's operands are not touched at all, so a test that asserts an
  error message against its own copy of the literal is self-referential and pins nothing. Assert
  the value, not the symbol. (A literal that *is* a function body is reachable, because bodies
  are replaced wholesale: `replace SrgbIntent::code -> u8 with 0` is that mutant.)
- one **alternative of an or-pattern** — `delete match arm A(v) | B(v)` removes both at once, so
  a wrong alternative stays green. Assert each alternative separately rather than looping.

**A green mutant can also mean the expression is unobservable.** A `Vec` capacity hint, a
discarded return value, arithmetic whose operands cannot disagree at the sizes the suite builds:
none of these can be killed by any test, because nothing depends on them. That is a reason to
delete the expression, not to test harder — and where deleting it costs something (an extra
allocation, say), record the cost where the code is.

**Verify a hand-applied mutant the way the tool does.** Commit first, so `git diff` shows exactly
the mutation and nothing else; apply the expression verbatim from the `--list` line; run the whole
package suite (`test_workspace = false` — the workspace suite is not what scored it); and re-read
the file to confirm the edit landed before believing the verdict. A test asserting only `is_err()`
cannot kill a guard-removal mutant when a later check rejects the same input for a different
reason — assert the message.

## Exclusion anchors

A `.cargo/mutants.toml` exclusion is a regex over the mutant's name as `cargo mutants --list`
prints it: `crates/<crate>/src/<path>:LINE:COLUMN: <description>`. Write each one as exactly that
name, regex-escaped, single-quoted and anchored at both ends — the shapes the file's own header
gives. Two things go wrong otherwise, and neither fails anything on its own. A bare function name
reaches every same-named function in the workspace (`replace > with >= in decode` matched twenty
comparisons in four crates, one of them argued for). And a line anchor goes stale the moment code
above it moves: the mutant it argued for returns to the survey, or worse, a sibling nobody argued
for slides under it. Issue #1054 found 29 of 44 line anchors in that state.

```bash
mise run check-mutants-anchors      # CI's Format & Metadata job runs it on every pull request
```

It is pure text, no cargo: for every entry it checks that the path exists, that the operator the
description names (`<`, `+=`, `match guard r.start`, `match arm Predictor::None`, …) starts at
LINE:COLUMN, and that the line sits inside the function the description names. A whole-body
replacement (`replace FN -> T with V`) has no operator to find, and cargo-mutants names it by the
**first token of the body**, not the `fn` line: so its LINE:COLUMN must be exactly where the body
starts, after the `{` that closes the signature and any comments. Before #1162 the check accepted
any line inside the function, and six whole-body entries sat on the signature or a line away from
the body — each passed and excluded nothing. So a change that
moves an excluded site fails in the change that moved it, and the fix is to re-anchor the entry on
the name `cargo mutants --list` now prints for it — after checking the comment's argument still
holds for the code that moved. What it cannot check is the argument itself; that stays the
survey's job.

## Tight debug loops

When killing a specific survivor, narrow the selection and reuse the previous verdicts:

```bash
mise run mutants-crate gamut-png -- --iterate     # skip what was already caught
mise run mutants -- --file 'crates/gamut-png/src/filter.rs'
mise run mutants -- --crate gamut-png -- -F 'replace .* in apply_filter'
```

`--iterate` is what makes the loop tight: after the first pass, only survivors are retried, so
each edit costs one build of one package rather than the whole survey.

A file whose own tests are a small part of a slow suite can be scored against those tests alone.
What follows the third `--` goes to `cargo test`:

```bash
mise run mutants --file crates/gamut-av1/src/decode/tile.rs \
  -- -- --shard 0/4 --sharding round-robin -- --lib --test decode_profile0 -- decode
```

mise swallows the first `--`, the runner the second and cargo-mutants the third. Pass `--shard` in
the cargo-mutants group, not as the runner's own flag, which the runner appends after the test
arguments. The narrowed run only ever misses more: a mutant it catches the whole suite catches,
and one it misses may still be caught by a test it left out, so name the test filters for every
caller of the file before calling a survivor real.

## CI

[`.github/workflows/mutants.yml`](../.github/workflows/mutants.yml) has two surveys, both through
`mise run mutants`. The workflow owns their schedule, shard counts, rotation and timeouts; what
follows is what each one promises.

- **incremental** — after pushes to master, `--in-diff`, sharded. A surviving mutant in changed
  code fails the check and turns that master commit red. A `quiet` job first waits until master
  has gone quiet (`tooling/ci-quiet/run.sh wait`, issue #956), and a newer push cancels an older
  run's wait, so a burst of merges is surveyed once at its end. It passes `GAMUT_MUTANTS_BASE`
  from `tooling/ci-quiet/run.sh mutants-base`: the head of the newest push run whose every
  incremental shard came back clean. A run therefore scores everything since master was last
  scored clean — including a superseded push, or a diff a red or pre-empted run left behind, so a
  survivor stays red until it is fixed. Without such a run in HEAD's history it falls back to
  `github.event.before`, then `HEAD^`.
- **full** — nightly and manual (`workflow_dispatch`), whole workspace as a rotation,
  informational (`continue-on-error`). An unsharded pass runs for days, longer than a
  GitHub-hosted job may, so each run scores the next few round-robin shards in parallel, and
  consecutive rounds cover every mutant once. A `rotation` job decides the round once per run,
  before the slots fan out, so a run that straddles 00:00 UTC still scores one round's shards. The
  survey step times out before its job does, leaving the job alive to upload the partial
  `mutants.out`. Runs do not cancel each other, since a newer round does not re-cover an older
  one's shards. It waits for the same quiet, but only up to a cap, so a busy day cannot cost a
  round.

Neither runs on pull requests (issue #964): a blocking pass per pull request held up the review
loop. So CI does not mutation-gate a pull request: `mise run mutants-diff` scores a branch locally
before it merges, and the master push run is where a survivor that slipped through surfaces.

Round-robin sharding rather than contiguous slices, because mutants from one file land in one
slice and a file with slow tests would then load a single shard while the others idle. Sharding
also exists because the runners are preemptible: a single long pass was being killed partway
through, and short shards finish inside the window.

## Past surveys

Whole-crate surveys already taken, with how each survivor was resolved, are recorded in
[`experiments/585/RESULTS.md`](../experiments/585/RESULTS.md). A row there is evidence about the
commit it was taken at, not a standing claim — re-survey before relying on it.
