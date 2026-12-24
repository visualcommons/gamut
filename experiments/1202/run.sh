#!/usr/bin/env bash
# Experiment #1202: the workspace's tests under libtest (`cargo test`) and under cargo-nextest, in
# the two modes the repository runs them: plain (`mise run test`) and instrumented (the coverage
# gate).
#
#   run.sh <test|coverage> <libtest|nextest>   measure one arm on this machine
#   run.sh aggregate <dir>                     turn the arms' outputs under <dir> into raw/ + run.json
#
# The arms are measured on CI runners, one fresh VM each, by .github/workflows/experiment-1202.yml;
# the workflow's `aggregate` job then runs the second form. RESULTS.md is written by hand from it.
#
# Measuring writes target/experiments/1202/<mode>-<arm>-<rep>/:
#   job.json         machine, toolchain, commit and counters
#   phases.csv       start, end, wall, user, sys, max RSS and exit status of build, test and report
#   calibration.csv  the gamut-deflate unit tests on one thread, 3x before and 3x after
#   memory.csv       memory in use and free disk every 5 s of the test phase
#   outcomes.csv     one row per test: binary (nextest's ID for it), test, result, seconds
#   binaries.csv     libtest only: each binary's own totals and `finished in`
#   *.log, junit.xml, lcov.info, executables.tsv
#   complete         written last; without it the job did not finish
#
# Aggregating writes, under experiments/1202/:
#   raw/jobs.csv            one row per job
#   raw/summary.csv         median and range per mode and metric, and the nextest / libtest ratio
#   raw/floor.csv           nextest's summed durations over nproc, against its longest test
#   raw/binaries.csv        libtest's per-binary seconds
#   raw/tests.csv           nextest's per-test seconds, one column per repetition
#   raw/outcome-diffs.csv   tests whose result is not the same in every job of a mode
#   raw/coverage-diffs.csv  lines covered under one arm only
#   run.json                provenance, and every validity check with what failed it
# It exits 1 when a check failed: such a run is repeated, not read.
#
# Both arms pass `--tests`, which leaves doctests out: nextest cannot run them, and neither does
# the coverage gate (cargo-llvm-cov passes `--tests` itself). `mise run test-doc` runs them.
#
# Needs GNU time, jq, python3 and what `mise run test` needs. For a quick check of this script,
# EXPERIMENT_SCOPE replaces `--workspace`; it must include `-p gamut-deflate`, the calibration load.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
exp=experiments/1202

usage() {
  echo "usage: $exp/run.sh <test|coverage> <libtest|nextest>" >&2
  echo "       $exp/run.sh aggregate <dir>" >&2
  exit 2
}

die() {
  echo "run.sh: $*" >&2
  exit 1
}

# phase NAME COMMAND...: run COMMAND under GNU time, its output in NAME.log, and append its row to
# phases.csv. Returns the command's own status.
phase() {
  local name=$1 status=0 start end
  shift
  echo "== $name: $*"
  start=$EPOCHREALTIME
  "$gnu_time" -q -f '%e,%U,%S,%M' -o "$out/time" "$@" >"$out/$name.log" 2>&1 </dev/null || status=$?
  end=$EPOCHREALTIME
  echo "$name,$start,$end,$(cat "$out/time"),$status" >>"$out/phases.csv"
  rm "$out/time"
  return "$status"
}

calibrate() {
  local when=$1 sample start end
  for sample in 1 2 3; do
    start=$EPOCHREALTIME
    (cd crates/gamut-deflate && LLVM_PROFILE_FILE=/dev/null "$calibration" --test-threads=1) \
      >/dev/null 2>&1 || die "the calibration binary failed"
    end=$EPOCHREALTIME
    awk -v w="$when" -v n="$sample" -v a="$start" -v b="$end" \
      'BEGIN { printf "%s,%d,%.3f\n", w, n, b - a }' >>"$out/calibration.csv"
  done
}

sample_memory() {
  while :; do
    printf '%s,%s,%s\n' "$EPOCHSECONDS" "$(awk '
      { v[$1] = $2 }
      END { print v["MemTotal:"] - v["MemAvailable:"] + v["SwapTotal:"] - v["SwapFree:"] }
    ' /proc/meminfo)" "$(df --output=avail -k . | tail -1 | tr -d ' ')"
    sleep 5
  done
}

oom_kills() { awk '$1 == "oom_kill" { print $2 }' /proc/vmstat; }

# job_set FILTER [jq args...]: update job.json.
job_set() {
  local filter=$1
  shift
  jq "$@" "$filter" "$out/job.json" >"$out/job.json.new"
  mv "$out/job.json.new" "$out/job.json"
}

measure() {
  local mode=$1 arm=$2 rep=${EXPERIMENT_REP:-1} oom_before sampler
  local -a scope select run
  read -ra scope <<<"${EXPERIMENT_SCOPE:---workspace}"
  select=("${scope[@]}" --all-features --tests)
  gnu_time=$(type -P time) || die "GNU time is not on PATH"

  # Reach the two cargo plugins at their install directories, not through mise's shims. A shim
  # prepends to PATH, and the oracles' build scripts rerun when PATH changes (tooling/build-env), so
  # `cargo nextest` through one would rebuild the oracles inside the timed phase.
  PATH=$(dirname "$(mise which cargo-nextest)"):$(dirname "$(mise which cargo-llvm-cov)"):$PATH
  export PATH
  unset RUST_TEST_THREADS NEXTEST_TEST_THREADS
  export CARGO_TERM_COLOR=never
  # Cargo does not see whether an artifact was built instrumented, so both modes start by removing
  # the workspace's own: on a fresh runner there are none.
  # shellcheck disable=SC1090 # generated, not a file
  (source <(cargo llvm-cov show-env --sh) && cargo llvm-cov clean --workspace)
  if [ "$mode" = coverage ]; then
    # shellcheck disable=SC1090 # as above
    source <(cargo llvm-cov show-env --sh)
  fi

  out=$root/target/experiments/1202/$mode-$arm-$rep
  rm -rf "$out"
  mkdir -p "$out"
  # Cargo tags the target directory it creates, and refuses to clean one without the tag: an
  # uncleaned tree would leave a later coverage arm uninstrumented.
  [ -e target/CACHEDIR.TAG ] ||
    echo 'Signature: 8a477f597d28d172789f06886806bc55' >target/CACHEDIR.TAG
  jq -n \
    --arg mode "$mode" --arg arm "$arm" --argjson rep "$rep" \
    --argjson reps "${EXPERIMENT_REPS:-1}" --arg scope "${scope[*]}" --arg root "$root" \
    --arg git_sha "$(git rev-parse HEAD)" \
    --argjson git_dirty "$(git diff --quiet HEAD && echo false || echo true)" \
    --arg rustc "$(rustc -vV)" --arg cargo "$(cargo -V)" \
    --arg nextest "$(cargo nextest --version | head -1)" \
    --arg llvm_cov "$(cargo llvm-cov --version)" \
    --arg cargo_lock_sha256 "$(sha256sum <Cargo.lock | cut -d' ' -f1)" \
    --arg nextest_toml_sha256 "$(sha256sum <"$exp/nextest.toml" | cut -d' ' -f1)" \
    --arg cpu_model "$(sed -n 's/^model name[[:space:]]*: //p' /proc/cpuinfo | head -1)" \
    --argjson nproc "$(nproc)" \
    --argjson mem_total_kb "$(awk '$1 == "MemTotal:" { print $2 }' /proc/meminfo)" \
    --arg runner_image "${ImageOS:-} ${ImageVersion:-}" \
    --arg run "${GITHUB_RUN_ID:-local}/${GITHUB_RUN_ATTEMPT:-1}" \
    '$ARGS.named' >"$out/job.json"
  echo "phase,start,end,wall_s,user_s,sys_s,max_rss_kb,exit" >"$out/phases.csv"
  echo "when,sample,seconds" >"$out/calibration.csv"
  echo "epoch,used_kb,disk_avail_kb" >"$out/memory.csv"

  # 1. Build: the same command in both arms.
  phase build cargo test "${select[@]}" --no-run --message-format=json-render-diagnostics || {
    grep -v '^{' "$out/build.log" | tail -50 >&2
    die "the build failed"
  }
  # Each test executable under the ID nextest gives it, so the arms' outcomes can be compared.
  grep '^{' "$out/build.log" | jq -r '
    select(.reason == "compiler-artifact" and .profile.test and .executable != null)
    | (.package_id | split("#")) as [$source, $spec]
    | (if $spec | contains("@") then $spec | split("@")[0] else $source | split("/")[-1] end) as $package
    | .target.kind[0] as $kind
    | [ .executable,
        if $kind == "test" then "\($package)::\(.target.name)"
        elif $kind == "bin" or $kind == "example" or $kind == "bench"
        then "\($package)::\($kind)/\(.target.name)"
        else $package end ]
    | @tsv' >"$out/executables.tsv"
  calibration=$(awk -F'\t' '$2 == "gamut-deflate" { print $1 }' "$out/executables.tsv")
  [ -x "$calibration" ] || die "the scope does not build gamut-deflate's unit tests"

  # Both arms start without the memos tests keep in CARGO_TARGET_TMPDIR (docs/testing.md).
  mkdir -p target/tmp
  find target/tmp -mindepth 1 -delete
  # Build scripts write profiles too; only the test phase's are counted and reported.
  [ "$mode" = test ] || cargo llvm-cov clean --profraw-only

  # 2. Calibration, 3. test phase. A failing test is an outcome, not an error of this script.
  calibrate before
  case $arm in
    libtest) run=(cargo test "${select[@]}" --no-fail-fast) ;;
    nextest)
      run=(cargo nextest run "${select[@]}" --no-fail-fast
        --config-file "$exp/nextest.toml" --profile experiment)
      rm -f target/nextest/experiment/junit.xml
      ;;
  esac
  oom_before=$(oom_kills)
  sample_memory >>"$out/memory.csv" &
  sampler=$!
  # shellcheck disable=SC2064 # expanded now: `sampler` is local
  trap "kill $sampler 2>/dev/null || true" EXIT
  phase test "${run[@]}" || echo "the test phase exited $?"
  kill "$sampler"
  trap - EXIT
  # shellcheck disable=SC2016 # jq's variables, not the shell's
  job_set '.oom_kills = $n | .recompiled = $r' \
    --argjson n "$(($(oom_kills) - oom_before))" \
    --argjson r "$(grep -c '^ *Compiling ' "$out/test.log" || true)"
  tail -5 "$out/test.log"

  # 4. Report phase, with the flags of the gate's own task, read from mise.toml.
  if [ "$mode" = coverage ]; then
    local files bytes
    local -a report
    read -r files bytes < <(find "$(dirname "$LLVM_PROFILE_FILE")" -maxdepth 1 -name '*.profraw' \
      -printf '%s\n' | awk '{ n++; s += $1 } END { printf "%d %.0f\n", n, s }')
    # shellcheck disable=SC2016 # jq's variables, not the shell's
    job_set '.profraw_files = $files | .profraw_bytes = $bytes' \
      --argjson files "$files" --argjson bytes "$bytes"
    mapfile -t report < <(python3 -I - <<'PY'
import shlex, tomllib
with open("mise.toml", "rb") as f:
    command = shlex.split(tomllib.load(f)["tasks"]["coverage-lcov"]["run"])
print("\n".join(a for a in command[3:] if a not in ("--workspace", "--all-features")))
PY
    )
    rm -f lcov.info
    phase report cargo llvm-cov report "${report[@]}" || echo "the report phase exited $?"
    [ ! -f lcov.info ] || mv lcov.info "$out/"
  fi

  # 5. Calibration again, then the outcomes.
  calibrate after
  [ "$arm" = libtest ] || cp target/nextest/experiment/junit.xml "$out/"
  python3 -I - "$out" "$arm" <<'PY'
import csv, os, re, sys
import xml.etree.ElementTree as ET

out, arm = sys.argv[1:]
outcomes = []
if arm == "nextest":
    for suite in ET.parse(f"{out}/junit.xml").getroot().iter("testsuite"):
        for case in suite.iter("testcase"):
            bad = case.find("failure") is not None or case.find("error") is not None
            outcomes.append((suite.get("name"), case.get("name"), "FAILED" if bad else "ok", case.get("time")))
else:
    with open(f"{out}/executables.tsv") as f:
        ids = {os.path.basename(path): name for path, name in (line.rstrip("\n").split("\t") for line in f)}
    running = re.compile(r"^ +Running .*\((\S+)\)$")
    # Unanchored: output a C library left unterminated can precede the line.
    test = re.compile(r"\btest (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)")
    total = re.compile(r"test result: \S+ (\d+) passed; (\d+) failed; (\d+) ignored; .* finished in ([\d.]+)s")
    binaries = []
    with open(f"{out}/test.log", errors="replace") as f:
        for line in f:
            if m := running.match(line):
                # `parsed` counts this binary's outcome lines; its totals stay blank if it aborts.
                binaries.append({"binary": ids[os.path.basename(m[1])], "parsed": 0})
            elif m := total.search(line):
                binaries[-1].update(zip(("passed", "failed", "ignored", "seconds"), m.groups()))
            elif m := test.search(line):
                binaries[-1]["parsed"] += 1
                outcomes.append((binaries[-1]["binary"], m[1], m[2], ""))
    with open(f"{out}/binaries.csv", "w", newline="") as f:
        w = csv.DictWriter(f, ("binary", "parsed", "passed", "failed", "ignored", "seconds"), lineterminator="\n")
        w.writeheader()
        w.writerows(binaries)
with open(f"{out}/outcomes.csv", "w", newline="") as f:
    w = csv.writer(f, lineterminator="\n")
    w.writerow(("binary", "test", "result", "seconds"))
    w.writerows(sorted(outcomes))
print(f"{len(outcomes)} outcomes recorded in {out}")
PY
  touch "$out/complete"
}

aggregate() {
  python3 -I - "$1" "$exp" <<'PY'
import csv, glob, json, os, sys
from collections import defaultdict
from statistics import mean, median

source, exp = sys.argv[1:]
ARMS = ("libtest", "nextest")


def rows(path):
    if not os.path.exists(path):
        return []
    with open(path, newline="") as f:
        return list(csv.DictReader(f))


def write(name, header, body):
    with open(f"{exp}/raw/{name}", "w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(header)
        w.writerows(body)


def covered(path, root):
    """The (file, line) pairs an lcov file counts at least one execution of."""
    lines, name = set(), None
    with open(path) as f:
        for line in f:
            if line.startswith("SF:"):
                name = os.path.relpath(line[3:].strip(), root)
            elif line.startswith("DA:"):
                number, count = line[3:].split(",")[:2]
                if int(count) > 0:
                    lines.add((name, int(number)))
    return lines


jobs = []
for path in sorted(glob.glob(f"{source}/**/job.json", recursive=True)):
    at = os.path.dirname(path)
    with open(path) as f:
        job = json.load(f)
    job["at"] = at
    job["complete"] = os.path.exists(f"{at}/complete")
    job["phases"] = {r["phase"]: r for r in rows(f"{at}/phases.csv")}
    job["outcomes"] = {(r["binary"], r["test"]): r for r in rows(f"{at}/outcomes.csv")}
    job["binaries"] = rows(f"{at}/binaries.csv")
    jobs.append(job)
if not jobs:
    sys.exit(f"run.sh: no job.json under {source}")
jobs.sort(key=lambda j: (j["mode"], j["arm"], j["rep"]))
modes = sorted({j["mode"] for j in jobs})
os.makedirs(f"{exp}/raw", exist_ok=True)

# Validity: each check maps to what failed it, so an empty list is a pass.
label = lambda j: f"{j['mode']}-{j['arm']}-{j['rep']}"
present = {(j["mode"], j["arm"], j["rep"]) for j in jobs}
reps = max(j["reps"] for j in jobs)
checks = {
    "every job finished": [label(j) for j in jobs if not j["complete"]]
    + [f"{m}-{a}-{r} is missing" for m in modes for a in ARMS for r in range(1, reps + 1) if (m, a, r) not in present],
    "no job was OOM-killed": [label(j) for j in jobs if j.get("oom_kills")],
    "the timed command compiled nothing": [label(j) for j in jobs if j.get("recompiled")],
    "every job ran a clean checkout": [label(j) for j in jobs if j["git_dirty"]],
    "every libtest outcome was parsed": [
        f"{label(j)} {b['binary']}"
        for j in jobs
        for b in j["binaries"]
        if b["passed"] and int(b["parsed"]) != sum(int(b[k]) for k in ("passed", "failed", "ignored"))
    ],
}
SAME = ("git_sha", "scope", "rustc", "cargo", "nextest", "llvm_cov", "cargo_lock_sha256", "nextest_toml_sha256", "nproc")
checks["every job had the same commit, toolchain and nproc"] = [
    f"{key}: {sorted({str(j[key]) for j in jobs})}" for key in SAME if len({j[key] for j in jobs}) > 1
]

done = [j for j in jobs if j["complete"]]
outcome_diffs, coverage_diffs, unstable = [], [], {}
for mode in modes:
    of = [j for j in done if j["mode"] == mode]
    # libtest lists an ignored test and nextest's JUnit omits it. One that ran in some job only is
    # still a difference, because the others have no result for it.
    results = [{k: r["result"] for k, r in j["outcomes"].items() if r["result"] != "ignored"} for j in of]
    for key in sorted(set().union(*results)):
        seen = [r.get(key, "absent") for r in results]
        if len(set(seen)) > 1:
            outcome_diffs += [(mode, *key, j["arm"], j["rep"], s) for j, s in zip(of, seen)]
    if mode == "coverage":
        union, every = {}, {}
        for arm in ARMS:
            sets = [covered(f"{j['at']}/lcov.info", j["root"]) for j in of if j["arm"] == arm and os.path.exists(f"{j['at']}/lcov.info")]
            union[arm] = set().union(*sets)
            every[arm] = set.intersection(*sets) if sets else set()
            unstable[arm] = len(union[arm] - every[arm])
        for arm, other in (ARMS, ARMS[::-1]):
            coverage_diffs += [(arm, *line) for line in sorted(union[arm] - union[other])]
        checks["every coverage job wrote lcov.info"] = [label(j) for j in of if not os.path.exists(f"{j['at']}/lcov.info")]
checks["every job of a mode had the same outcomes"] = sorted({f"{d[0]} {d[1]} {d[2]}" for d in outcome_diffs})
checks["both arms covered the same lines"] = [f"{len(coverage_diffs)} lines"] if coverage_diffs else []

# One row per job.
JOB = ("mode", "arm", "rep", "complete", "cpu_model", "nproc", "mem_total_kb", "runner_image", "oom_kills",
       "profraw_files", "profraw_bytes")
for j in jobs:
    p = j["phases"]
    cal = defaultdict(list)
    for r in rows(f"{j['at']}/calibration.csv"):
        cal[r["when"]].append(float(r["seconds"]))
    j["m"] = m = {f"calibration_{w}_s": median(v) for w, v in cal.items()}
    for name in ("build", "test", "report"):
        if name in p:
            m[f"{name}_wall_s"] = float(p[name]["wall_s"])
            m[f"{name}_cpu_s"] = float(p[name]["user_s"]) + float(p[name]["sys_s"])
            m[f"{name}_max_rss_kb"] = int(p[name]["max_rss_kb"])
            m[f"{name}_exit"] = int(p[name]["exit"])
    memory = rows(f"{j['at']}/memory.csv")
    if memory:
        m["test_peak_memory_kb"] = max(int(r["used_kb"]) for r in memory)
        m["min_disk_avail_kb"] = min(int(r["disk_avail_kb"]) for r in memory)
    if j["complete"]:
        # The gate pays for the report too; test mode has none.
        m["total_wall_s"] = m["test_wall_s"] + m.get("report_wall_s", 0)
        speed = mean((m["calibration_before_s"], m["calibration_after_s"]))
        m["test_wall_per_calibration"] = m["test_wall_s"] / speed
        m["total_wall_per_calibration"] = m["total_wall_s"] / speed
        for result in ("ok", "FAILED", "ignored"):
            m[f"tests_{result.lower()}"] = sum(r["result"] == result for r in j["outcomes"].values())
columns = list(dict.fromkeys(k for j in jobs for k in j["m"]))
show = lambda v: f"{v:.3f}" if isinstance(v, float) else v
write("jobs.csv", JOB + tuple(columns), [[j.get(k, "") for k in JOB] + [show(j["m"].get(k, "")) for k in columns] for j in jobs])

summary = []
for mode in modes:
    metrics = ["test_wall_s", "test_cpu_s", "test_peak_memory_kb", "test_max_rss_kb", "test_wall_per_calibration"]
    if mode == "coverage":
        metrics += ["report_wall_s", "total_wall_s", "total_wall_per_calibration"]
    for metric in metrics:
        v = {a: [j["m"][metric] for j in done if (j["mode"], j["arm"]) == (mode, a) and metric in j["m"]] for a in ARMS}
        if all(v.values()):
            stats = [f(v[a]) for a in ARMS for f in (median, min, max)]
            summary.append([mode, metric, *map(show, stats), f"{stats[3] / stats[0]:.4f}"])
write("summary.csv", ("mode", "metric", *(f"{a}_{s}" for a in ARMS for s in ("median", "min", "max")), "nextest_over_libtest"), summary)

floor, tests = [], defaultdict(dict)
for j in done:
    if j["arm"] == "nextest":
        seconds = {k: float(r["seconds"]) for k, r in j["outcomes"].items()}
        longest = max(seconds, key=seconds.get)
        total = sum(seconds.values())
        floor.append((j["mode"], j["rep"], show(total), j["nproc"], show(total / j["nproc"]), show(seconds[longest]), " ".join(longest), show(j["m"]["test_wall_s"])))
        for key, s in seconds.items():
            tests[(j["mode"], *key)][j["rep"]] = s
write("floor.csv", ("mode", "rep", "sum_s", "nproc", "sum_over_nproc_s", "longest_s", "longest_test", "test_wall_s"), floor)
write("tests.csv", ("mode", "binary", "test", *(f"seconds_{r}" for r in range(1, reps + 1))),
      [(*key, *(tests[key].get(r, "") for r in range(1, reps + 1))) for key in sorted(tests)])
write("binaries.csv", ("mode", "rep", "binary", "passed", "failed", "ignored", "seconds"),
      [(j["mode"], j["rep"], *(b[k] for k in ("binary", "passed", "failed", "ignored", "seconds"))) for j in done for b in j["binaries"]])
write("outcome-diffs.csv", ("mode", "binary", "test", "arm", "rep", "result"), outcome_diffs)
write("coverage-diffs.csv", ("covered_only_under", "file", "line"), coverage_diffs)

valid = not any(checks.values())
with open(f"{exp}/run.json", "w") as f:
    json.dump({
        "issue": 1202,
        **{k: jobs[0][k] for k in SAME},
        "runs": sorted({j["run"] for j in jobs}),
        "repetitions": reps,
        "cpu_models": sorted({j["cpu_model"] for j in jobs}),
        "lines_covered_in_some_repetitions_only": unstable,
        "valid": valid,
        "failed_checks": {name: failed[:50] for name, failed in checks.items() if failed},
        "checks": list(checks),
    }, f, indent=2)
    f.write("\n")
print(f"{len(jobs)} jobs aggregated into {exp}")
for name, failed in checks.items():
    print(f"  {'FAIL' if failed else 'pass'}  {name}" + (f": {', '.join(failed[:5])}" if failed else ""))
sys.exit(not valid)
PY
}

case "${1:-} ${2:-}" in
  "test libtest" | "test nextest" | "coverage libtest" | "coverage nextest")
    [ $# -eq 2 ] || usage
    measure "$1" "$2"
    ;;
  "aggregate "?*)
    [ $# -eq 2 ] || usage
    aggregate "$2"
    ;;
  *) usage ;;
esac
