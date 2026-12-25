# Experiment #624: running `BruteForce`'s candidates concurrently

**Result: 5.4x faster on `photo_rgb8` with a thread per candidate, for 2.7x to 5.0x the memory.** The
output does not change. The timing was taken with seven candidates; re-measuring it with today's eight
on a quiet host is [#1363](https://github.com/visualcommons/gamut/issues/1363).

Moved from `crates/gamut-png/STATUS.md`, which keeps the timing's verdict and the memory table that
currently holds. There is no `run.sh`, `run.json` or `raw/`: the runs predate this record.

## Time

`cargo bench -p gamut-png --bench encode -- brute_force_trials`, on `photo_rgb8` at 256x256 and
`Level::Best`, the level `Effort::Smallest` uses. `serial` is the pre-#624 work: the candidates encoded
one after another through the public API, keeping the smallest. `brute_force` is the encoder's own race
with a thread per candidate. Medians are over five one-shot samples, on a 16-thread x86-64 host that
other jobs were also using. The search had seven candidates, before #480 added `MinTrialDeflate` as the
eighth (the bench's `serial` arm now lists all eight).

| arm | median | mean | relative |
| --- | ---: | ---: | ---: |
| `serial` | 16.54 s | 17.82 s | 1x |
| `brute_force` | 3.057 s | 3.128 s | **0.18x (5.4x faster)** |

The ceiling is not the candidate count (7x as measured, 8x now). The wall time is now the slowest single
candidate rather than the sum of all of them, and a machine with fewer free cores than candidates gets
proportionally less.

**An eight-candidate run that is not used.** Taken at `9e1553be` while the host's load average stayed
between 124 and 152 on its 16 threads, it measured `serial` at 1.2 min and `brute_force` at 16.99 s by
median, 4.4x and 5.6x slower than the run above. The 4.2x between them describes how the host divided
its CPU rather than what the threads buy.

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
