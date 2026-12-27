# Experiment #1396: faster progressive decoding

**Result: progressive decoding is 10.9% faster, and baseline decoding is 2.7% to 3.0% slower.** Output
is identical. That passes the acceptance rule, with almost no room on `baseline-444`:

| stream | before | after | change (run 4, decides) | change, gamut alone | limit |
| --- | ---: | ---: | ---: | ---: | ---: |
| `progressive-420` | 335.5 ms | 298.8 ms | **-10.94%** | -11.36% | -5% |
| `baseline-420` | 201.0 ms | 206.4 ms | **+2.69%** | +2.12% | +3% |
| `baseline-422` | 239.5 ms | 246.3 ms | **+2.80%** | +1.83% | +3% |
| `baseline-444` | 268.4 ms | 276.4 ms | **+2.99%** | +2.49% | +3% |

(Medians of 100 decodes. The times are run 4's; "gamut alone" is the [validity check](#validity-check).)

**The baseline slowdown is real, and its cause is not established.** It has the same direction on all
three streams in both measurements, while zune-jpeg stays within 0.4% on them. In run 4,
`baseline-444` is within 0.01 points of the limit. The change does not touch the baseline decoding code,
so a different code layout in the binary is suspected, but that is not confirmed.

**The progressive gain is gamut's own.** It holds with gamut alone in its process, where zune-jpeg, the
control, moves by 0.14%.

**Acceptance rule** (issue #1396): median `progressive-420` decode time at least 5% below the base
commit's, no baseline stream more than 3% slower, and identical output.

## Method

`run.sh` is experiment #305's method, with the same arm, corpus (6000x4000) and reference decoders:
100 decodes per stream and variant, in ten alternating rounds. `before` is `crates/gamut-jpeg/src` at
`847e2d6f`.

A run counts only if the machine was quiet. In every turn (one binary in one round), all other
processes together may use at most 0.5 CPUs on average. The script abandons the run at the first turn
over that, and prints no timing. This rule was committed in `d9aec233`, before runs 3 and 4. The same
commit fixed the code and said that the first run the rule accepted would decide.

## Runs, in order

| run | code | outcome |
| --- | --- | --- |
| 1 | `4bd02637`, the refinement change alone | complete: **2.3% faster, short of the 5%** |
| 2 | `0c70cfa9`, all changes | stopped part-way and dropped, timings unread: another project's build was running |
| 3 | `d9aec233`, same code as run 2 | abandoned by the quiet rule in its first turn: other processes used 6.3 CPUs |
| 4 | `ab95a05b`, same code as run 2 | accepted, and decides: **10.9% faster** |
| check | `9c526d63`, same code as run 2, each decoder alone | accepted: run 4's verdict stands |

**The changes after run 1 were made because of its result.** Run 4 measures all of them together, so it
does not say what each one is worth.

### Run 4

Data: `raw/` and `run.json`. Medians, with the 10th to 90th percentile:

| stream | before | after |
| --- | --- | --- |
| `baseline-420` | 201.0 ms (199.8-207.5) | 206.4 ms (205.1-212.5) |
| `baseline-422` | 239.5 ms (238.2-242.8) | 246.3 ms (244.5-250.6) |
| `baseline-444` | 268.4 ms (267.0-272.5) | 276.4 ms (274.9-280.2) |
| `progressive-420` | 335.5 ms (333.3-351.3) | 298.8 ms (297.2-313.5) |

- **Quiet:** other processes used at most 0.05 CPUs in any turn (`raw/quiet.csv`).
- **Output:** every fingerprint is the same in both variants, and every decode equals libjpeg-turbo's.
- **Every round agrees:** `progressive-420` is 10.5% to 12.9% faster in each of the ten.
- **zune-jpeg's times here are affected by the shared process.** All decoders run in one process in this
  arm. zune-jpeg, whose code is the same in both binaries, ran 11.9% faster on `progressive-420` beside
  the new build (138.8 to 122.3 ms). In a process of its own that shift disappears (0.14%), so sharing
  the process caused it; the exact mechanism is not established. Do not read a ratio to zune-jpeg from
  this run, or from run 1. The validity check has the isolated ones.

### Validity check

Because the control moved in run 4, `isolated.sh` times each decoder alone, in processes that decode one
stream and hold no other decoder's work: gamut at both source versions, and zune-jpeg from both binaries
as the control. It keeps run 4's streams, sample count and quiet rule.

The rule was committed in `9c526d63`, before the check ran, and could only withdraw run 4's claim. On
`progressive-420`:

1. zune-jpeg alone moves by 2% or more: the comparison is confounded, and nothing is claimed until the
   cause is found.
2. Otherwise, gamut alone is less than 5% faster: the code is reverted.
3. Otherwise, run 4's verdict stands.

**Outcome: run 4's verdict stands.** This was the first and only full run of the check. Medians of 100
decodes; data in `raw/isolated/`:

| stream | gamut before | gamut after | change | zune-jpeg before | zune-jpeg after | change | gamut / zune-jpeg, before | after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `progressive-420` | 359.6 ms | 318.8 ms | **-11.36%** | 148.3 ms | 148.5 ms | +0.14% | 2.42x | 2.15x |
| `baseline-420` | 201.3 ms | 205.6 ms | +2.12% | 59.6 ms | 59.7 ms | +0.17% | 3.38x | 3.44x |
| `baseline-422` | 240.0 ms | 244.4 ms | +1.83% | 64.5 ms | 64.8 ms | +0.39% | 3.72x | 3.77x |
| `baseline-444` | 268.5 ms | 275.2 ms | +2.49% | 77.6 ms | 77.6 ms | +0.03% | 3.46x | 3.55x |

- Other processes used at most 0.16 CPUs in any turn, and no output fingerprint changed.
- The baseline rows are for information. Run 4 decides those streams, because its controls held within
  0.3% there.

### Run 1

Medians of 100 decodes. Data: `raw/refinement-only/`.

| stream | before | after | change |
| --- | ---: | ---: | ---: |
| `baseline-420` | 205.6 ms | 206.6 ms | +0.5% |
| `baseline-422` | 244.0 ms | 245.1 ms | +0.4% |
| `baseline-444` | 271.3 ms | 274.9 ms | +1.3% |
| `progressive-420` | 338.9 ms | 331.1 ms | -2.3% |

Output was identical here too. The machine was not quiet: the load average at the start of a round ran
from 2.7 to 22.9 (`raw/refinement-only/load.csv`), and this run predates the quiet rule.

## What the code changes

1. **Refinement scans** (in run 1). One word per block marks its non-zero AC coefficients. A scan finds
   a run's target by bit search and reads the correction bits it passes together.
2. **DC-only blocks** (after run 1). Reconstruction skips the transform for them, as the sequential
   decoder already did.
3. **Dequantization** (after run 1). The loop has no bounds checks, so the compiler vectorises it.
4. **DC coefficients** (after run 1). They have their own array, so a DC scan no longer strides over the
   whole coefficient grid.

Short unrecorded probes guided steps 2 to 4. Some were taken under load, so none of them is evidence
here.

**Tried and dropped:** reading a new coefficient's sign and corrections in one go, with a single
correction pass per block. It decoded correctly but was about 2.5% slower in those probes.

## Reproducing

`mise run experiment 1396` writes `raw/before.csv`, `raw/head.csv`, `raw/quiet.csv` and `run.json`. It
needs the `third_party/libjpeg-turbo` submodule and a C toolchain. `isolated.sh build`, then
`isolated.sh run`, writes `raw/isolated/`; its arm is `experiment_1396_alone`. Both scripts compare the
checked-out `crates/gamut-jpeg/src` with the one at `847e2d6f`, which is on `master`.

**Every other commit named here and in the recorded `run.json` files was on the work's own branch, and
does not survive its squash merge.** They date the steps; they are not there to check out.

- The code that run 4 and the check measured is the git tree `d5b9b6b03bec45cd81b4277b691ea4082bdb9fcc`.
  `git rev-parse COMMIT:crates/gamut-jpeg/src` prints the same hash for any commit that holds it.
- Run 1's code, the refinement change alone, is not kept. Its record is `raw/refinement-only/`.
