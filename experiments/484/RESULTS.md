# Experiment #484: what each `gamut-png` effort rung costs and buys

**Result: the ladder is steep in time and shallow in size, and the last step is the filter search.**
Going from `Small` to `Smallest` cost 6.26x the time, all of it `FilterStrategy::BruteForce`. `Fast`
uses a fixed Paeth filter because not filtering is both larger and slower. `Smallest` parses in
8 MiB spans because a wider span saves almost nothing more and costs memory without bound.

Moved from `crates/gamut-png/STATUS.md`, which keeps the tables that currently hold: the ladder, its
per-row bytes, and the peak memory per parse span. This record keeps how they were measured, what was
measured to choose each rung's settings, and the figures they replaced. There is no `run.sh`,
`run.json` or `raw/`: the runs predate this record, and each section says how they were taken.

## Method

The corpus is the nine rows of `crates/gamut-png/tests/effort.rs` at 64x64 (32x32 for the 16-bit
row). The byte columns are exact, and `cargo test -p gamut-png --test effort -- --nocapture` prints
them: the size-ordering test encodes every row at every rung to make its assertion.

The millisecond columns are not produced by that command, and nothing in this repository reproduces
them in one step. They were taken by an ad-hoc harness in the test profile rather than by
`cargo bench`, on one machine, with every arm warmed up and the minimum kept over three interleaved
passes. They are not in `benches/encode.rs` because that suite runs at 256x256, where one
`Effort::Smallest` row is eight whole-image DEFLATE passes over sixteen times these pixels — minutes
per row, which is not a benchmark anyone would run.

They were also taken when `BruteForce` had seven candidates; #480 added an eighth and re-pasted only
the byte columns, so the `Smallest` times are low by about one candidate's share. Read the ratios, not
the absolute milliseconds, and read them as approximate: a first pass measured without warm-up put
`Small` and `Smallest` at 150x and 968x `Balanced` rather than 186x and 1147x, so the order of
magnitude is the finding and the third digit is not. Every arm is the same pure-Rust binary and no
reference codec is linked into this measurement, so nothing here depends on which native library the
loader resolved.

#480's re-paste moved the `Small` column too, and `Small` runs no brute-force search, so that much of
the change is drift since the paste before it rather than the eighth candidate. The per-row table
cannot separate the two on the `Smallest` column.

## What the `Small` to `Smallest` step spends time on

One knob at a time added to `Small`, same method:

| arm | ms per corpus pass | relative |
| --- | ---: | ---: |
| `Small` | 575.3 | 1x |
| `Small` + `BruteForce` | 3 604.0 | **6.26x** |
| `Small` + effort 15 | 574.0 | 1.00x |
| `Small` + the top rung's parse span | 581.6 | 1.01x |
| `Smallest` (all three) | 3 563.3 | 6.19x |

**The whole step is the filter search.** Raising the refinement budget from 6 to 15 costs nothing
measurable, because the passes stop early at a fixed point and this corpus reaches it well before six.
The parse span costs nothing *at this size* by construction: the whole corpus filters to less than the
32 KiB window the span floor already covers, so every arm parses each row as one span whatever the
limit says. The parse-span row was taken when the rung set an unbounded span and stands unchanged for
the 8 MiB it sets now, because at this size the two are the same parse. So the 6.26x is the seven
whole-image candidates of the time running one after another, which made this table the direct case for
[#624](../624/RESULTS.md): it is the one factor here that parallelism could reclaim.

**The top rung buys nothing at all on a third of the corpus.** `Smallest` is byte-identical to `Small`
on `grey_as_rgb8` and `flat_rgba8`, ties with every other rung on `noise_rgb8`, and saves three bytes on
`demotable_rgb16`: four of nine rows where 6.26x the time buys three bytes or fewer, and three where it
buys none. `Smallest`'s 3.7% over `Small` is earned on the five rows that are left, and mostly on
`photo_rgb8`.

## Which filter `Fast` uses

`Fast` filters with a fixed Paeth rather than not filtering at all, which is the opposite of the
obvious guess and was settled by measuring. Same corpus, warmed up, minimum of five interleaved passes:

| `Fast` candidate | relative time | bytes |
| --- | ---: | ---: |
| `FilterStrategy::None` | 1.21x | 46 267 |
| `Fixed(Up)` | 0.94x | 18 064 |
| `Fixed(Paeth)` | 1x | **17 530** |
| `MinSumAbs` | 1.25x | 17 600 |

Skipping the filter hands DEFLATE a stream so much larger that the compressor loses more time than the
filter pass saves: `None` is both 2.6x the largest result *and* 21% slower than fixed Paeth, a
dominated candidate rather than a trade. `Fixed(Paeth)` likewise dominates `MinSumAbs` here, smaller
*and* faster. Only `Fixed(Up)` is a genuine alternative, 6% quicker for 3% more bytes; Paeth takes the
rung because the ladder already has three slower entries above it and the bottom rung's job is to cost
almost nothing extra in size.

## How wide a span `Smallest` parses

At 64x64 this knob does nothing, so it was measured where the filtered stream exceeds the 1 MiB
default: `Level::Best`, one filter (`MinSumAbs`), auto-reduce on, the span the only thing varied, on
the same generators at larger sizes.

**Whether a wider span saves bytes is a property of the picture, not a direction.** At 1024x1024,
refinement budget 6, no bound against the 1 MiB default:

| input | filtered stream | 1 MiB | no bound | change |
| --- | ---: | ---: | ---: | ---: |
| `grey_as_rgb8` | 1 049 600 | 2 272 | 2 255 | **−0.75%** |
| `gradient_rgb8` | 3 146 752 | 21 905 | 21 866 | **−0.18%** |
| `sprite_rgba8` | 4 195 328 | 25 775 | 25 743 | **−0.12%** |
| `palette64_rgba8` | 1 049 600 | 3 729 | 3 726 | −0.08% |
| `opaque256_rgba8` | 1 049 600 | 5 738 | 5 734 | −0.07% |
| `flat_rgba8` | 132 096 | 222 | 222 | — one span already |
| `noise_rgb8` | 3 146 752 | 3 147 636 | 3 147 636 | — stored blocks |
| `photo_rgb8` | 3 146 752 | 314 121 | 314 436 | **+0.10%** |

A wider span is a *different* cost model, not a better one: it refines one histogram over material the
narrower spans were free to model separately, and on a photograph — the least homogeneous row here —
that loses. Five rows win by under a percent, one loses by a tenth of one, two cannot move either way,
and the spread is small in both directions.

The photograph still loses at the rung's own settings, where the filter search gets a say in the
result: one encode of the same 1024x1024 `photo_rgb8` at the whole `Effort::Smallest` rung emits
284 991 bytes at the 1 MiB default and **285 022** at 8 MiB, 16 MiB and no bound alike. The three agree
because that image's filtered stream is 3.1 MB, inside any of them. So the top rung's span costs this
picture 31 bytes, and the rung takes it anyway on the strength of the five rows above that it saves
more on.

**And the win saturates.** At 2048x2048 the gradient's stream is 12 MiB, so the span choice is a real
one:

| span | spans over the stream | bytes | vs 1 MiB |
| --- | ---: | ---: | ---: |
| 1 MiB (default) | 13 | 73 663 | — |
| 2 MiB | 7 | 73 619 | −0.060% |
| 4 MiB | 4 | 73 603 | −0.081% |
| **8 MiB** | 2 | 73 589 | **−0.100%** |
| 16 MiB | 1 | 73 585 | −0.106% |
| no bound | 1 | 73 585 | −0.106% |

**So the rung takes a finite 8 MiB span and not an unbounded one.** At 8 MiB the span is the whole
stream — byte-identical to no bound — for any image up to about 1670x1670 RGB or 1448x1448 RGBA, which
is where every win in the 1024x1024 table lives. Past that it keeps most of what is left (−0.100% of
the −0.106% available on the 2048 gradient; −0.028% of −0.044% on a 4096 photograph) for about a quarter
of the memory (290.9 against 1130.8 MiB). Doubling to 16 MiB buys a further 0.005% at 4096x4096 and
costs another 164.9 MiB, which is the trade the constant declines; #959's match cache made that trade
dearer (it was 94 MiB without it), not cheaper, so the re-measurement argues for the same span.

## What the span costs in memory

The current table is in `STATUS.md`: peak resident set for one encode per process
(`/usr/bin/time -v`, release build, `photo_rgb` at the given side, `Level::Best`, `MinSumAbs`,
auto-reduce on, refinement budget 1), measured at `5fbd78e2`, whose `gamut-png` and `gamut-deflate` are
#959's (#971) unchanged.

`gamut-deflate`'s shortest-path parse allocates three span-length vectors per refinement pass — the cost
row (`u64`), the chosen length and the chosen distance (`u16` each) — for 12 bytes per byte of span, and
since #959 it also holds the span's match cache, capped at 10 bytes per byte of span: at most 22.
Against the 1 MiB column the extra resident set per extra byte of span is 20.3, 20.7 and 20.3 bytes
across the three sizes — less than 22 because the two `u16` rows are zero-initialised and pages they
never write are never faulted in, and because the match cache is filled only as far as the span's
matches reach its cap.

**Before the match cache** the same rows measured 12.3, 11.0 and 11.1 bytes (no bound: 46.5, 177.2 and
701.8 MiB), so the cache costs about nine resident bytes per byte of span. That is more than
`gamut-deflate`'s "about 16 to 19" bytes per byte of span suggests, and the two are not in conflict. A
cached position costs `2 + 4r` bytes for its `r` runs, and that range is the 12-byte table plus the
cache at the 0.6 to 1.1 runs per byte #959 counted on its own synthetic corpus (a noisy synthetic
photograph, gradients, flat fills, periodic data). Row by row the cache costs 8.0, 9.7 and 9.2 bytes
(20.3 − 12.3, 20.7 − 11.0, 20.3 − 11.1), and solving each as `2 + 4r` gives `r` = 1.5, 1.9 and 1.8, so
`photo_rgb`'s *filtered* stream carries about 1.5 to 1.9 runs per byte. That run count is inferred from
the resident set, not counted. It is under the cache's cap of two runs per byte, consistent with the
cache covering the whole span, and inside the 22-byte bound.

The host these runs shared was under load (load averages 38–71 on 16 threads). A single stream's peak
does not depend on scheduling — two runs at 1024 differed by 0.2% at the 1 MiB span (32.3 / 32.3 MiB)
and 0.2% with no bound (72.8 / 73.0 MiB) — so the table is read as measured.

**Time is not what scales.** Load does move time, so these timings are the pre-cache run's and were not
re-measured: they describe the encoder before #971 changed what each span's search costs. The twelve
runs moved by under 2% and not monotonically (8.41 / 8.37 / 8.37 / 8.47 s, 34.65 / 34.08 / 33.92 /
33.95 s, 133.9 / 135.4 / 134.3 / 132.7 s, each at 1 MiB / 8 MiB / 16 MiB / no bound), because the
parse's work is linear in the input whatever the span. A wider span *can* still take more refinement
passes to converge, so time is data-dependent rather than flat; memory is neither.
