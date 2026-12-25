# Experiment #624: running `BruteForce`'s candidates concurrently

**Result: 5.1x faster on `photo_rgb8` with a thread per candidate, for 2.7x to 5.0x the memory.** The
output does not change.

Moved from `crates/gamut-png/STATUS.md`, which keeps the timing's verdict and the memory table that
currently holds. There is no `run.sh`, `run.json` or `raw/`: the command below reproduces the timing, and
the memory runs predate this record.

## Time

`cargo bench -p gamut-png --bench encode -- brute_force_trials`, on `photo_rgb8` at 256x256 and
`Level::Best`, the level `Effort::Smallest` uses. `serial` is the pre-#624 work: the candidates encoded
one after another through the public API, keeping the smallest. `brute_force` is the encoder's own race
with a thread per candidate. Both arms run all eight candidates. Medians and means are over five one-shot
samples, measured on 2026-12-25 at `fc976772` with rustc 1.100.1, on a 24-thread x86-64 host (AMD Ryzen 9
7900X).

| arm | median | mean | relative |
| --- | ---: | ---: | ---: |
| `serial` | 8.303 s | 8.309 s | 1x |
| `brute_force` | 1.621 s | 1.616 s | **0.20x (5.1x faster)** |

**The host's load.** Other jobs shared the host, but its load averages, sampled every five seconds, stayed
below its 24 threads for the whole run. The highest were 11.60, 19.00 and 23.10 (1, 5 and 15 minutes),
and the run ended at 4.77, 14.24 and 20.88. The run before it gave the same ratio: 8.275 s against
1.614 s by median, with the 1-minute average falling from 22.72 to 7.09. It is not the table because its
5- and 15-minute averages began above 24, at 25.18 and 25.48, carrying load from before it started.

The ceiling is 8x, one for each candidate, and the race does not reach it. The wall time is the slowest
single candidate rather than an eighth of the sum of all of them, and a machine with fewer free cores than
candidates gets proportionally less.

**The figures it replaced** were 16.54 s against 3.057 s by median, 5.4x, on a busy 16-thread host. They
raced seven candidates, before #480 added `MinTrialDeflate` as the eighth, so the two ratios do not compare.

## Memory

The current table is in `STATUS.md`: peak resident set for one `BruteForce` encode per process
(`/usr/bin/time -v`, release build, `photo_rgb` at the given side, `Level::Best`, the
`Effort::Smallest` 8 MiB span, refinement budget 1, auto-reduce off). `serial` encodes all eight
candidates one after another through the public API, as the bench's `serial` arm does, and `concurrent`
has all eight at once, a thread each. The two arms emit the same bytes at every size. Measured at
`5fbd78e2`, whose `gamut-png` and `gamut-deflate` are #959's (#971) unchanged, so every parse holds its
match cache.

**How steady it is.** The serial peak does not depend on scheduling: two runs at 1024 differed by 0.1%
(84.2 / 84.1 MiB). The concurrent peak can, because it depends on which candidates' buffers are alive at
the same moment, and these runs shared the host with other jobs (load averages 22–63 on 16 threads).
Three concurrent runs at 1024 peaked at 424.0, 422.7 and 422.7 MiB, and two at 2048 at 1114.5 and
1116.2 MiB — a far tighter spread than the 3.4–3.8x the pre-cache runs scattered over at 1024, on a host
then under heavier load (124–152). Still read the column as typical rather than a bound: it is one
host's schedule.

**The figures it replaced**, before the match cache, at `9e1553be` (serial/concurrent): 77.3/294.6,
211.7/690.3 and 517.2/1293.9 MiB at 1024, 2048 and 4096. The serial column rose by 3–9% and the
concurrent one by 11–61%, which fits the cache being paid once per parse alive at the peak: serially
that is one, concurrently up to eight. The ratio is measured, not derived. It is short of eight, and why
was not investigated.
