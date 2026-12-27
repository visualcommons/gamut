#!/usr/bin/env bash
# Experiment #1396, validity check: is run 4's progressive gain gamut-jpeg's own?
#
# In run 4, zune-jpeg -- the same code in both binaries -- moved by as much as gamut did on
# progressive-420. Both ran in one process. Here every process decodes one stream with one decoder
# and nothing else, so neither can disturb the other.
#
#   isolated.sh build  -- builds both variants and the corpus under target/; needs no quiet machine
#   isolated.sh run    -- times them; needs a quiet machine and builds nothing
#
# THE RULE, fixed before any run. It can withdraw run 4's claim and never improve it. On
# progressive-420, comparing medians of head against before:
#   1. zune-jpeg alone moves by 2% or more, either way: CONFOUNDED. Nothing is claimed until the
#      cause is found.
#   2. otherwise, gamut alone is less than 5% faster: WITHDRAWN. The code is reverted and the
#      negative record merges.
#   3. otherwise: STANDS. Run 4's verdict and its numbers are kept.
# A changed output fingerprint withdraws the claim too. The baseline streams are timed for
# information: run 4 decides them, because its controls held within 0.3% there.
#
# The first run the quiet rule accepts decides. The quiet rule is run.sh's: in every turn (one
# decoder of one variant over the four streams, in one round) all other processes together use at
# most 0.5 CPUs on average, or the run is abandoned with no timing shown.
#
# `before` is crates/gamut-jpeg/src at 847e2d6f and `head` is the same directory as checked out, as in
# run.sh. RESULTS.md gives the git tree hash of the directory the recorded check measured.
# 100 decodes per decoder, variant and stream, in ten rounds with a new process and one untimed
# warm-up each; the variant that goes first alternates. EXPERIMENT_SMOKE=1 takes one decode in each
# of two rounds to show that the script works, on a busy machine too: it prints no timing and
# records nothing.
#
# `run` writes raw/isolated/samples.csv, raw/isolated/quiet.csv and raw/isolated/run.json.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
cd "$root"
raw=experiments/1396/raw/isolated
work=target/experiments/1396-isolated
site=crates/gamut-jpeg/src
before_sha=$(git rev-parse --verify '847e2d6f^{commit}')
streams=(baseline-420 baseline-422 baseline-444 progressive-420)
max_other_cpus=0.5
rounds=10
per_round=10
if [ -n "${EXPERIMENT_SMOKE:-}" ]; then
  rounds=2
  per_round=1
  max_other_cpus=1000
fi

refuse() {
  echo "refusing: $*" >&2
  exit 1
}

build() {
  git diff --quiet HEAD -- "$site" || refuse "$site has uncommitted changes"
  rm -rf "$work"
  mkdir -p "$work/corpus"
  git diff --binary HEAD "$before_sha" -- "$site" >"$work/before.patch"
  [ -s "$work/before.patch" ] || refuse "$site is the same as at the base: nothing to compare"

  # Experiment #305's arm writes the corpus: no timed sample, only its files.
  cargo build --release --quiet -p gamut-jpeg --example experiment_305 --example experiment_1396_alone
  cp target/release/examples/experiment_1396_alone "$work/arm-head"
  target/release/examples/experiment_305 --samples 0 --corpus-dir "$work/corpus" >/dev/null
  for s in "${streams[@]}"; do
    grep -q "\"$s.jpg\": \"$(sha256sum "$work/corpus/$s.jpg" | cut -d' ' -f1)\"" \
      experiments/1396/run.json || refuse "$s.jpg is not the stream run 4 decoded"
  done

  git apply "$work/before.patch"
  trap 'git apply -R "$work/before.patch"' EXIT
  cargo build --release --quiet -p gamut-jpeg --example experiment_1396_alone
  cp target/release/examples/experiment_1396_alone "$work/arm-before"
  git apply -R "$work/before.patch"
  trap - EXIT
  cmp -s "$work/arm-before" "$work/arm-head" && refuse "both variants built the same binary"
  git rev-parse "HEAD:$site" >"$work/head-tree"
  echo "built: $(cd "$work" && sha256sum arm-before arm-head | tr '\n' ' ')"
}

# "WALL MACHINE OWN", as in run.sh: uptime in seconds, then CPU ticks the whole machine has been busy
# (all but idle and iowait) and those this script and its finished children used.
clock() {
  local up cpu self
  read -r up _ </proc/uptime
  read -r -a cpu </proc/stat
  self=$(<"/proc/$$/stat")
  read -r -a self <<<"${self##*) }"
  echo "$up $((cpu[1] + cpu[2] + cpu[3] + cpu[6] + cpu[7] + cpu[8]))" \
    "$((self[11] + self[12] + self[13] + self[14]))"
}

run() {
  [ -x "$work/arm-before" ] && [ -x "$work/arm-head" ] || refuse "run 'isolated.sh build' first"
  [ "$(cat "$work/head-tree")" = "$(git rev-parse "HEAD:$site")" ] ||
    refuse "$site is not what the binaries were built from; run 'isolated.sh build' again"
  local load_start turn_start load
  load_start=$(cut -d' ' -f1-3 /proc/loadavg)
  echo "decoder,variant,input,round,sample,decode_ns,output_fnv64" >"$work/samples.csv"
  echo "round,decoder,variant,load_1min,seconds,other_cpus" >"$work/quiet.csv"
  for ((r = 0; r < rounds; r++)); do
    order=(before head)
    [ $((r % 2)) -eq 0 ] || order=(head before)
    for d in gamut zune-jpeg; do
      for v in "${order[@]}"; do
        load=$(cut -d' ' -f1 /proc/loadavg)
        turn_start=$(clock)
        for s in "${streams[@]}"; do
          "$work/arm-$v" "$d" "$work/corpus/$s.jpg" "$per_round" "$d,$v,$s,$r" >>"$work/samples.csv"
        done
        echo "$turn_start $(clock)" |
          awk -v hz="$(getconf CLK_TCK)" -v turn="$r,$d,$v,$load" '
            { s = $4 - $1; printf "%s,%.1f,%.3f\n", turn, s, (($5 - $2) - ($6 - $3)) / hz / s }
          ' >>"$work/quiet.csv"
        tail -n 1 "$work/quiet.csv" | awk -F, -v max="$max_other_cpus" '{ exit !($6 <= max) }' ||
          refuse "other processes were busy in turn $(tail -n 1 "$work/quiet.csv")"
      done
    done
  done
  if [ -n "${EXPERIMENT_SMOKE:-}" ]; then
    echo "smoke run complete: $(($(wc -l <"$work/samples.csv") - 1)) decodes, nothing recorded"
    return
  fi

  mkdir -p "$raw"
  cp "$work/samples.csv" "$work/quiet.csv" "$raw/"
  cat >"$raw/run.json" <<EOF
{
  "issue": 1396,
  "git_sha": "$(git rev-parse HEAD)",
  "before_src_sha": "$before_sha",
  "head_src_tree": "$(cat "$work/head-tree")",
  "arm_before_sha256": "$(sha256sum "$work/arm-before" | cut -d' ' -f1)",
  "arm_head_sha256": "$(sha256sum "$work/arm-head" | cut -d' ' -f1)",
  "rustc": "$(rustc -vV | tr '\n' ';')",
  "samples_per_decoder_variant_and_stream": $((rounds * per_round)),
  "rounds": $rounds,
  "max_other_cpus_per_turn": $max_other_cpus,
  "load_average_start": "$load_start",
  "load_average_end": "$(cut -d' ' -f1-3 /proc/loadavg)"
}
EOF
  verdict
}

# Medians and their change per decoder and stream, then the rule at the top of this file.
verdict() {
  awk -F, '
    NR == 1 { next }
    {
      t[$1, $2, $3, ++n[$1, $2, $3]] = $6
      if (($1, $3) in print_of && print_of[$1, $3] != $7) moved = 1
      print_of[$1, $3] = $7
    }
    function median(d, v, s,   m, i, j, a, tmp) {
      m = n[d, v, s]
      for (i = 1; i <= m; i++) a[i] = t[d, v, s, i]
      for (i = 1; i <= m; i++) for (j = i + 1; j <= m; j++) if (a[j] < a[i]) { tmp = a[i]; a[i] = a[j]; a[j] = tmp }
      return m % 2 ? a[(m + 1) / 2] : (a[m / 2] + a[m / 2 + 1]) / 2
    }
    END {
      nd = split("gamut zune-jpeg", ds, " ")
      ns = split("baseline-420 baseline-422 baseline-444 progressive-420", ss, " ")
      for (i = 1; i <= nd; i++) for (j = 1; j <= ns; j++) {
        b = median(ds[i], "before", ss[j]); h = median(ds[i], "head", ss[j])
        change[ds[i], ss[j]] = (h / b - 1) * 100
        printf "%-10s %-16s %8.1f ms %8.1f ms %+8.3f%%\n", ds[i], ss[j], b / 1e6, h / 1e6, change[ds[i], ss[j]]
      }
      control = change["zune-jpeg", "progressive-420"]
      if (moved) print "WITHDRAWN: an output fingerprint changed"
      else if (control >= 2 || control <= -2) print "CONFOUNDED: the control moved by 2% or more"
      else if (change["gamut", "progressive-420"] > -5) print "WITHDRAWN: gamut alone is less than 5% faster"
      else print "STANDS: gamut alone is at least 5% faster and the control held"
    }
  ' "$raw/samples.csv"
}

case "${1:-}" in
  build) build ;;
  run) run ;;
  *) refuse "usage: isolated.sh build|run" ;;
esac
