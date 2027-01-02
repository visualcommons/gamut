# Experiment #1484: why jixel pulls ahead from its distance 1.4, and what closes the gap

**Result: the cause is in Meridian's own choices, and the remedies tried pass only just.** `jixel`'s lead has no start
at distance 1.4: it grows evenly as quality falls. Most of it is in Y's coefficients. A pilot with the format's
tables, fixed rounding thresholds and `jixel`'s division into transforms takes back 4.0 of 10.6% at its
distance 1.4. Halves of a block, a filter that reaches further and a finer B together make files 0.7% smaller
on photographs that chose nothing, and the interval only just excludes 0. They stay in the encoder, off.

BD-rate against `meridian:best`, the settings that ship, on the 21 held-out photographs, in percent, with the 95%
interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+b=3` | −0.6 [−1.0, −0.3] | 0.5 [0.3, 0.7] | −2.1 [−3.7, −0.8] |
| `meridian:best+small` | −0.6 [−1.2, −0.1] | −0.4 [−0.8, −0.1] | −1.3 [−3.0, −0.2] |
| `meridian:best+reach=1.5` | 0.3 [0.1, 0.5] | −0.8 [−1.0, −0.7] | 0.5 [0.3, 0.8] |
| `meridian:best+small+reach=1.5+b=3` | −0.7 [−1.5, 0.0] | −0.5 [−1.1, 0.0] | −2.7 [−5.5, −0.4] |
| `meridian:best+small+reach=1.5+b=3+x=4` | −0.7 [−1.5, 0.1] | 0.2 [−0.5, 0.9] | −4.1 [−7.1, −1.3] |
| `jixel-slow` | −5.3 [−7.1, −3.5] | −5.1 [−6.7, −3.5] | −4.9 [−7.9, −2.0] |

On the 45 tuning photographs, where the new table was fitted:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+b=3` | −0.9 [−1.1, −0.7] | 0.6 [0.5, 0.8] | −1.4 [−2.2, −0.8] |
| `meridian:best+small` | −0.9 [−1.2, −0.6] | −1.2 [−1.7, −0.8] | −1.3 [−1.9, −0.8] |
| `meridian:best+reach=1.5` | 0.1 [−0.1, 0.2] | −1.3 [−1.6, −1.1] | 0.3 [0.2, 0.5] |
| `meridian:best+small+reach=1.5+b=3` | −1.5 [−2.0, −1.1] | −1.5 [−2.1, −1.0] | −2.2 [−3.4, −1.2] |
| `meridian:best+small+reach=1.5+b=3+x=4` | −1.3 [−1.8, −0.8] | −0.6 [−1.2, −0.1] | −4.5 [−6.0, −3.1] |
| `jixel-slow` | −6.1 [−7.1, −5.2] | −6.6 [−8.0, −5.3] | −4.7 [−6.4, −2.9] |

## Where the gap to jixel is

How much larger Meridian's files are at the score of `jixel`'s, in percent, by `jixel`'s distance, on the tuning
set (`raw/gaps.csv`):

| arm | metric | 0.5 | 0.75 | 1 | 1.2 | 1.3 | 1.4 | 1.7 | 2 |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `meridian:best` | SSIMULACRA 2 | 4.4 | 5.8 | 6.7 | 7.5 | 8.2 | 9.8 | 12.3 | 14.0 |
| `meridian:best` | Butteraugli | 5.3 | 7.1 | 8.6 | 8.1 | 6.4 | 7.7 | 7.0 | 5.0 (43) |
| `meridian:best` | ColorVideoVDP | 1.9 | 3.2 | 4.1 | 6.7 | 11.7 | 11.7 | 11.2 | 10.9 (42) |
| `meridian:best+small+reach=1.5+b=3` | SSIMULACRA 2 | 2.5 | 4.1 | 5.0 | 5.9 | 6.6 | 8.4 | 11.8 | 14.4 |
| `meridian:best+small+reach=1.5+b=3` | Butteraugli | 4.2 | 5.7 | 6.8 | 6.1 | 4.1 | 5.4 | 5.4 | 3.9 (42) |
| `meridian:best+small+reach=1.5+b=3` | ColorVideoVDP | −1.9 | 0.8 | 2.2 | 4.9 | 9.8 | 10.1 | 11.1 | 11.3 (43) |

In brackets, how many of the 45 photographs the curve of Meridian reaches, where not all.

- **Nothing starts at distance 1.4.** By SSIMULACRA 2 the gap grows evenly as quality falls.
- **One step is real.** From distance 1.25 `jixel` quantises X 1.25 times finer: its files say so. Its lead by
  ColorVideoVDP jumps there, and by Butteraugli it falls back. Doing the same in Meridian (`+x=4`) gains 1.4% and
  more by the one and loses 0.7% by the other, so it is a choice between metrics.

What Meridian's files have more of, at equal SSIMULACRA 2, in percent of `jixel`'s file (`raw/parts.csv`):

| part | at 0.5 | at 1 | at 1.4 | at 2 |
| --- | ---: | ---: | ---: | ---: |
| all | 2.9 | 5.7 | 8.7 | 12.6 |
| coefficients of Y | 1.5 | 2.7 | 5.5 | 8.2 |
| of X | 0.5 | 0.7 | −0.7 | 0.1 |
| of B | −0.4 | −0.3 | −0.5 | −0.1 |
| tables, orders and histograms | 1.4 | 2.2 | 2.9 | 4.7 |
| LF image | 0.8 | 1.6 | 2.5 | 2.2 |
| kinds of transform and steps | −0.3 | −0.4 | −0.1 | −0.9 |
| global header | −0.6 | −0.8 | −1.0 | −1.6 |
| photographs | 45 | 45 | 45 | 45 |

- **Y's coefficients are the largest part, and the one that grows.** Meridian codes more of them, and leaves less error
  in the busiest blocks than `jixel` and more in the calm ones.
- **The tables and histograms** are a fixed cost that weighs more in small files. Most of it is the context map,
  which `gamut-bitstream` writes at twice the length `jixel` needs (#1537). At 2048 pixels it matters about eight
  times less.
- **The LF image** is finer in Meridian. The metrics want it so: coarser or finer by 10% gained nothing.
- **The three remedies help at high quality, and not where the gap is widest.** At `jixel`'s distances 1.7 and 2
  they gain nothing by SSIMULACRA 2.

What `jixel`'s files show of its choices: one table for Y at every distance, flat quantisation, one set of
histograms, the default block contexts, one pass of the edge-preserving filter with a reach set for each image, and
fixed rounding thresholds rather than a search. Only its output was read.

## What takes the gap back

A pilot put the choices that `jixel`'s files show into Meridian one by one (`thresholds.patch`). Nothing in it was
fitted. Change of the files at equal score against `meridian:best`, in percent, on the 36 tuning photographs
whose quality at `jixel`'s distance 1.4 is within Meridian's range. `jixel`'s lead there is 10.6, 8.4 and 12.5%:

| Division into transforms | Tables | Coefficients | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | --- | --- | ---: | ---: | ---: |
| Meridian's | the format's | search | −0.1 | −2.7 | −0.7 |
| Meridian's | the format's | thresholds | −1.9 | −2.4 | −3.8 |
| `jixel`'s | the format's | search | −1.9 | −3.0 | −1.5 |
| `jixel`'s | the format's | thresholds | −4.0 | −2.8 | −4.8 |
| `jixel`'s | Meridian's | search | 3.8 | 3.1 | 5.7 |

"The format's" tables are its defaults but for 32 × 8 and B of the halves, which are as coarse as in `jixel`'s files.
The filter reaches 1.4 times as far in all five, and blocks may be halved.

- **The search for coefficients loses to fixed thresholds** once the tables are the format's. It is meant to win: it
  weighs error against bits, where a threshold looks at one number.
- **It is no matter of distance.** With Meridian's own division, the format's tables and thresholds gain 0.7, 0.9, 1.7,
  1.5 and 1.6% by SSIMULACRA 2 at distances 0.5, 0.7, 1, 1.4 and 2, and more by ColorVideoVDP.
- **About 6% is left at that distance**, some 3 of them in the tables and histograms.

These photographs are not those that the tables were fitted on, and are much smaller. At 2048 pixels the fit and
the search were both confirmed (1463, 1480 and 1483). Which of the two explains the difference is open (#1539).

## The remedies of the issue

| Remedy | Result |
| --- | --- |
| Constants that depend on the distance | Of no use. Everything tried (`all`, `lf`, `lf-price`, `search`, `price`, `shrunk`, `zeroed`, the LF factors and X) gained or lost alike at distances 0.6, 1 and 1.9, within 0.5%. X finer from distance 1.25 on, as in `jixel`, gains by ColorVideoVDP and loses by Butteraugli |
| Transforms smaller than 8 × 8 | With a table of their own 0.9% smaller on the tuning set and 0.6% on the held-out one, for 1.15 times the time. Experiment 1466 found nothing with the format's table |
| Choices that look at the decoded picture | Not built. The best of four reaches for each image gains 0.3% more than 1.5 for all, by the mean of the three metrics |
| Several sets of histograms | Not tried. `jixel` writes one, and here one set already takes 3% of a file |

The pilots in this table are on the tuning set, with `meridian-lab serve`, and are not in `raw/`.

## Fine saturated texture

Photographs do not show what the chessboard of the issue does.

- On the 12 tuning photographs with the most fine saturated texture (`saturated.txt`), in the 5% of blocks with the
  most of it, Meridian's RMS error in RGB is 9.2, 11.0 and 12.5 at distances 1, 1.5 and 2. libjxl effort 7 has 9.7,
  11.5 and 12.9 in the same blocks, from files 9 to 14% larger. This is a pilot too.
- Steps 1.3 times finer for the fine frequencies of X and B do not pay on those photographs:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| finer X and B | 0.0 [−0.1, 0.2] | −0.1 [−0.2, 0.0] | 0.0 [−0.3, 0.3] |

## What this cannot show

- **Photographs at 2048 pixels.** These are 512 and 576 pixels a side and were scaled down before, so they have more
  detail for each pixel, and tables weigh more. On those of #1440 the gap at `jixel`'s distance 1 is 1.1%, not
  the 6.7% here. They could not be downloaded when this was run.
- **Whether the settings should ship.** That is #1539's question.
- **Who gains.** On the held-out set `haze` alone makes nearly a third of the gain by SSIMULACRA 2, and `dog` a third of
  that by ColorVideoVDP. The median by SSIMULACRA 2 is nearly 0.
- **Distance 2 of `jixel`** lies beyond Meridian's range. There its steps were made coarser than its distance 2 has
  them, which it was never tuned for, and the lowest scores of some photographs were not reached.

## Method

8-bit sRGB, coded by one thread and decoded by libjxl, at distances 0.5, 0.75, 1, 1.4 and 2, and `jixel` at 1.2, 1.3
and 1.7 too. The interval is a paired bootstrap over images. The parts come from the decoder crate jxl 0.8.0 with
`dissect.patch`. `EXPERIMENT_JOBS=10 experiments/1484/run.sh`, 1.0 CPU-hours. `cpu_ms` and `cpu_ratio` are
no timing: other work shared the machine. Timed apart on the 12 photographs of `saturated.txt`, the least CPU time
of 3, halves of a block take 1.15 times as long to encode and none longer to decode.
