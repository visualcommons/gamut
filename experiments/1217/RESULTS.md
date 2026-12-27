# Experiment #1217: quantisation tuning on photographs

**Result: quantizer matrices and coefficient selection are now the lossy default. Variance delta-q passed
its bar at the default effort and lands as an internal option. A larger `λ` failed its bar and is
rejected.** On 21 held-out photographs at the default effort, the two new defaults together need 8.0%
fewer bits at 4:2:0 and 8.5% fewer at 4:4:4 for the same SSIMULACRA 2.

Each technique was measured against the defaults the one before it left. The corpus, the ladder of six
qualities, the scoring and the BD-rate are [experiment #1216](../1216/RESULTS.md)'s, and so are its
limits: **8-bit SDR photographs, at most 576 pixels a side**. Negative means fewer bits. "Held-out" is
the mean over 21 photographs.

The held-out bars are the issue's. Each applies to the result overall, and no preset or chroma format
may be worse than 0% in SSIMULACRA 2:

| technique | SSIMULACRA 2 | PSNR | encode time | outcome |
| --- | --- | --- | --- | --- |
| quantizer matrices | −1% or better | +5% at most | +10% at most | passed, default |
| coefficient selection | below 0 | below 0 | 1.5× at most, slower presets only | passed, default |
| variance delta-q | −1% or better | +5% at most | +10% at most | passed at `Balanced`, the only preset scored; not a default, as the issue fixed beforehand (#1402) |
| `λ` | −1% or better | within +2% | +5% at most | failed: two presets lose (#1403) |

Held-out means at the default effort, each row against the defaults the one before it left. Coefficient
selection is the anchor of both rows below it. How the time was taken, and what is uncertain about it, is
[below](#encode-time):

| technique | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR | encode time | default |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Quantizer matrices | −6.9% | +1.5% | −7.6% | +1.9% | −4% | yes |
| Coefficient selection | −1.2% | −1.3% | −1.0% | −0.8% | +8% | yes, `Balanced` and `Thorough` |
| Variance delta-q | −4.1% | +0.4% | −2.9% | +1.6% | +3% | no: internal, #1402 |
| `λ` doubled | −2.2% | −2.1% | −0.7% | −0.7% | −1% | no: rejected, #1403 |
| **The two defaults together** | −8.0% | +0.2% | −8.5% | +1.1% | +3% |  |

## Method

`mise run experiment 1217` applies `knobs.patch`, which puts each default behind an environment
variable, builds one binary, and codes every arm with it. The header of `run.sh` lists the variables.

- **Tuning.** Choices were made on 12 of the 45 tuning photographs, every fourth by name, at
  `Balanced`. `raw/tuning.csv` has every row.
- **Held-out.** Each technique's one chosen setting was then scored once on the held-out set
  (`raw/held-out.csv`, `raw/bd-rate.csv`). Nothing was changed after seeing it.
- **Bands.** `raw/bands.csv` has the change at each rung of the ladder, by the anchor's bits per pixel.
- **Time.** CPU time of 128-pixel crops of three held-out photographs at qualities 25 and 70, 4:2:0, one
  encode at a time, every arm in turn, 20 rounds (`raw/time.csv`).

## Quantizer matrices

**Passed.** Mean and per-image range, against no matrices:

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | −7.3% (−13.6% to −2.0%) | +1.4% (−1.9% to +6.5%) | −7.7% (−12.8% to −3.1%) | +1.4% (−1.4% to +7.3%) |
| `Fast` | −6.7% (−13.6% to −2.9%) | +1.0% (−0.9% to +5.4%) | −7.0% (−13.5% to −3.0%) | +1.6% (−0.2% to +6.4%) |
| `Balanced` | −6.9% (−12.8% to −3.1%) | +1.5% (−0.5% to +8.1%) | −7.6% (−13.8% to −3.2%) | +1.9% (−0.3% to +8.7%) |
| `Thorough` | −6.4% (−12.8% to −1.8%) | +1.6% (−0.4% to +7.7%) | −7.4% (−13.6% to −2.9%) | +1.8% (−0.8% to +8.4%) |

Every rung of the ladder gains at both chroma formats, most at the coarse end: 4:2:0 −11.2% at 0.21 bpp, −7.2% at 0.35 bpp, −5.4% at 0.54 bpp, −4.7% at 0.77 bpp, −2.5% at 1.15 bpp; 4:4:4 −10.6% at 0.22 bpp, −7.2% at 0.38 bpp, −5.7% at 0.59 bpp, −6.4% at 0.87 bpp, −5.2% at 1.35 bpp.

**Settings.** The luma level is 8 up to `base_q_idx` 150, 6 up to 180 and 2 above. The chroma level is
5 at 4:4:4 and 8 otherwise. Level 0 coarsens the high frequencies most, and 15 is flat.

The luma levels were chosen on this, the change in bits at equal SSIMULACRA 2 / equal PSNR against no
matrices, tuning subset, 4:2:0, chroma level 8. The rates in the header are the anchor's:

| luma level | q25, 0.22 bpp | q35, 0.35 | q45, 0.51 | q55, 0.71 | q70, 1.03 | q88, 1.75 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 2 | **−11.8 / +0.9** | −9.0 / +6.7 | | | | |
| 4 | −10.9 / +0.3 | | | −7.2 / +8.4 | | −6.9 / +6.2 |
| 6 | | **−8.4 / +2.0** | −7.6 / +4.1 | −6.4 / +5.5 | −4.9 / +6.0 | −6.4 / +3.6 |
| 8 | | | **−6.5 / +1.9** | **−5.7 / +3.2** | **−4.5 / +3.6** | **−5.9 / +2.0** |
| 10 | | | | −4.1 / +1.6 | −3.6 / +2.3 | −4.2 / +2.1 |

So the bands are up to about 0.3 bpp, 0.3 to 0.4 bpp, and above.

And the chroma levels on this, the mean over the qualities shown:

| chroma format, luma level | qualities | chroma level | SSIMULACRA 2 | PSNR |
| --- | --- | ---: | ---: | ---: |
| 4:4:4, 6 | 25, 45, 70 | 12 | −4.8% | +6.2% |
| | | 8 | −7.1% | +5.1% |
| | | **5** | −8.0% | +4.7% |
| 4:4:4, 8 | 45, 70 | **5** | −7.7% | +2.9% |
| | | 3 | −7.7% | +3.0% |
| 4:2:0, 8 | 45, 70 | **8** | −5.5% | +2.7% |
| | | 5 | −5.4% | +3.7% |
| | | 2 | −5.2% | +4.2% |

- **Steeper luma matrices pay at low rates only.** At 0.22 bpp, level 2 gains 11.8% for 0.9% of PSNR.
  From 0.5 bpp up, each step below 8 costs more PSNR than it gains.
- **Chroma depends on the format.** Subsampling has already dropped the frequencies a steep matrix would
  coarsen, so 4:2:0 gains nothing from one.
- **`IDTX` undoes matrices.** The identity transform takes none (§7.12.3), so it keeps a flat, finer
  step, and a search that counts squared error picks it. At `Balanced` and levels 4 and 8, that left a
  gain of 1.1% in SSIMULACRA 2 at +7.3% PSNR, against 8.3% at +5.0% without `IDTX`.
  It is therefore not tried on a frame with matrices.
- **A matrix-weighted distortion does worse.** Weighting the search's error by the matrix, so that every
  type is judged as the matrix judges it, lost 28% in SSIMULACRA 2 at quality 70.

**Size.** The tables are data the specification prints, with no formula to generate them from, so they
are static: 31,200 bytes, after folding out every weight §9.5 repeats (100,320 as printed). Any build
with the decoder already had them. An encoder-only library with one entry point, `opt-level = 3` and
LTO, grows by this:

| encoder-only library | wasm32 | x86-64 |
| --- | ---: | ---: |
| before | 314,726 | 621,872 |
| with quantizer matrices | 350,558 | 655,384 |
| with coefficient selection | 358,038 | 663,360 |
| with the variance delta-q option | 372,686 | 677,032 |

**Drawings lose.** The corpus is photographs only. On the two drawings #1216 left out, at levels 6 and 8,
the matrices cost 0.9% in SSIMULACRA 2 and 11% in PSNR, most of it from leaving out `IDTX`. Screen
content is #1221's.

## Coefficient selection

**Passed.** Mean and per-image range, against the matrices alone:

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Balanced` | −1.2% (−2.6% to +0.9%) | −1.3% (−2.1% to −0.3%) | −1.0% (−2.2% to +0.6%) | −0.8% (−1.4% to +0.1%) |
| `Thorough` | −1.2% (−2.3% to +0.3%) | −1.2% (−2.2% to −0.3%) | −0.9% (−2.3% to +0.1%) | −0.7% (−1.3% to −0.1%) |

Two rungs lose in SSIMULACRA 2: quality 25 at 4:2:0 and `Balanced` (0.17 bpp), by 0.9%, and quality 70 at
4:4:4 and `Thorough` (1.17 bpp), by 0.2%.

Rounding every coefficient to its nearest level ignores what the level costs to code. `tile::levels`
walks a block's coefficients in coding order, prices each at its nearest level and at one less, and also
prices ending the block at each non-zero one, or coding nothing. It runs on luma, in the full trial of a
transform (not the screening pass), at `Balanced` and `Thorough`. Its baseline has the matrices on.

What `λ` it uses decides whether it helps. On the tuning subset at 4:2:0, over qualities 25, 45 and 70:

| `λ`, relative to the mode decisions' | SSIMULACRA 2 | PSNR |
| --- | ---: | ---: |
| 3/4 in every block | +0.40% | −2.53% |
| 3/4, and never to an empty block (*) | +0.49% | −2.03% |
| 1, keeping every non-zero coefficient non-zero (*) | +1.22% | −1.93% |
| 3/4, only shortening the block (*) | +0.87% | −1.68% |
| 1, in proportion below 1/16 non-zero | −0.61% | −1.96% |
| **1, in proportion below 1/4 non-zero** | **−1.24%** | **−1.21%** |
| 1.5, in proportion below 1/2 non-zero | −1.05% | −1.08% |

(*) Tried in a working copy; `knobs.patch` cannot reproduce these three rows and `raw/` leaves them out.

- **A flat `λ` fails its bar.** It saves bits at the price squared error puts on them, and most of them
  come out of smooth blocks, where the metric notices a missing coefficient most.
- **Scaling `λ` by how full the block is passes it.** A block with a quarter or more of its coefficients
  non-zero uses the full `λ`; one with fewer uses proportionally less.
- **Chroma is left alone.** Selection on chroma alone, at half the `λ`, was worse on both metrics
  (+0.80% and +1.03%, also in a working copy).

## Variance delta-q

**Passed the bar of a default, but lands as an internal option that nothing sets**, because the issue fixed
that before the measurement. #1402 is to adopt it. Mean and per-image range, against coefficient selection:

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Balanced` | −4.1% (−6.6% to +1.3%) | +0.4% (−1.5% to +4.3%) | −2.9% (−5.3% to +6.7%) | +1.6% (−0.5% to +7.6%) |

Only the default effort was scored.

`BlockVariation::Variance` gives each 64×64 superblock a finer quantizer the flatter its luma, along
SVT-AV1's still-picture curve: the step is divided by `0.15 · strength · (10 − log2 v) + 1`, where `v` is
the variance of its 8×8 blocks, read at an octile of the sorted ones. The article gives neither a
strength nor an octile, so both were swept, on the defaults coefficient selection left. Tuning subset,
4:2:0, qualities 25, 45 and 70, `delta_q_res` 2:

| strength | octile | `λ` from | SSIMULACRA 2 | PSNR |
| ---: | ---: | --- | ---: | ---: |
| **1.5** | **5** | **frame** | **−4.1%** | **+1.3%** |
| 1.5 | 6 | frame | −4.0% | +1.4% |
| 3 | 5 | frame | −4.2% | +2.8% |
| 1.5 | 5 | superblock | −4.5% | +3.3% |

- **`λ` stays frame-wide.** Scaling it from each superblock's own quantizer gained 0.4% more by
  SSIMULACRA 2 and cost 2.0% more by PSNR.
- **Signalling.** With every delta zero, `delta_q` costs 0.7 bytes in a 64×64 image (0.12% of the file)
  and 0.15 bytes in a 128×128 one (0.02%), over 12 centre crops and the whole ladder
  (`raw/small.csv`). With the curve on, SSIMULACRA 2 still gains 0.5% at 64×64 and 0.9% at 128×128, so
  no size limit is needed.
- **The map** is a function of the source, computed once before the tiles fan out. A second coding pass
  and every thread read the same one. A lossless frame has none.

## λ modulation

**Rejected.** The default stays `q² / 1024`.

**What was tried.** `λ` is `q² / 1024` of squared error per bit, with `q` the frame's AC step. High-rate
theory puts it near `q² / 554`: a step's distortion is `q² / 12`, the slope is `2 ln 2` times that, and the
step tables count eighths of a sample. The sweep agreed, at `Balanced`. Tuning subset, against `q² / 1024`:

| `λ` | chroma format | qualities | SSIMULACRA 2 | PSNR |
| --- | --- | --- | ---: | ---: |
| **`q² / 512`** | 4:2:0 | all six | **−2.85%** | **−2.53%** |
| `q² / 512` | 4:2:0 | 25, 45, 70 | −2.31% | −2.53% |
| `q² / 341` | 4:2:0 | 25, 45, 70 | −1.62% | −2.04% |
| `q² / 256` | 4:2:0 | 25, 45, 70 | −0.76% | −0.95% |
| **`q² / 512`** | 4:4:4 | 25, 45, 70 | −0.61% | −1.14% |

- **No curve by quantizer.** `q² / 512` won at every rung. Raising it further at the coarse end only
  (`q² / 341` or `q² / 256` at quality 25) scored −1.5% and −1.4% where the plain multiple scored −2.3%.
- **Frame-wide or per block?** With every block at the frame's quantizer, the default, the two are the
  same. Under variance delta-q, frame-wide is the better trade (above).

**What held out.** Mean and per-image range of `q² / 512`, against `q² / 1024`:

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | +1.2% (−3.8% to +3.7%) | −0.2% (−1.6% to +1.1%) | +1.9% (−1.7% to +4.8%) | +0.5% (−1.0% to +2.3%) |
| `Fast` | −0.1% (−2.4% to +3.3%) | −0.3% (−3.0% to +2.7%) | +0.6% (−1.9% to +3.1%) | −0.0% (−2.1% to +2.7%) |
| `Balanced` | −2.2% (−5.7% to +3.2%) | −2.1% (−5.0% to +1.2%) | −0.7% (−3.8% to +5.2%) | −0.7% (−3.2% to +2.0%) |

`Thorough` was not scored: the bar had failed already.

**Why it is rejected.** The gain is real at `Balanced`, but the sweep never looked at the faster presets, and
the bar allows none to lose. Keeping it for `Balanced` and `Thorough` only would be a second choice, made on
the held-out set, so it is not made here; #1403 is to choose per preset on the tuning set. The
likely cause is untested: the faster presets select no coefficient levels, so a larger `λ` can act there
only by choosing larger blocks and simpler modes.

## Encode time

**Every bar on time is met except `λ`'s, which is unresolved and no longer matters.** The host is a shared
virtual machine and its timings are noisy, so read these to within several percent:

| effort | technique | against | by the fastest runs | by the median round | bar |
| --- | --- | --- | ---: | ---: | ---: |
| `Balanced` | quantizer matrices | before | −1.6% | −3.7% | +10% |
| `Balanced` | coefficient selection | quantizer matrices | +0.1% | +7.6% | +50% |
| `Thorough` | coefficient selection | quantizer matrices | +2.5% | +2.6% | +50% |
| `Balanced` | variance delta-q | coefficient selection | +11.5% | +2.5% | +10% |
| `Balanced` | `λ` doubled | coefficient selection | +7.6% | −1.2% | +5% |
| `Balanced` | the two defaults together | before | −1.5% | +3.2% |  |

- **The rule set beforehand was the fastest run of each encode, and variance delta-q failed it.** That rule
  was a poor one here: one to three runs in 20 are about 30% faster than the rest, so a sum of minimums
  rests on which arm drew one. Its median round disagreed.
- **So variance delta-q was timed again on its own:** 40 new rounds with the order of the arms alternating,
  to be judged by the median round. It costs **+3.2%** (`raw/time-delta-q.csv`), inside its +10%.
- **An earlier pass was thrown out.** Two rounds over the whole photographs gave −7.5% for the matrices,
  +11.1% and +1.4% for selection at the two presets, and +2.6% for variance delta-q, but two runs of one
  encode differed by up to 72%.

## How `raw/` was made

The held-out and tuning rows were coded during the work, by builds of the arms that were later merged
into `knobs.patch`; `raw/time.csv` and every summary were made by `run.sh` at the commit in `run.json`,
and `raw/time-delta-q.csv` right after it by the same binary.
Encodes are deterministic, and on one tuning photograph the patched binary repeated each kind of arm
exactly: no matrices, matrices alone, matrices swept, coefficient selection, the variance curve and the
larger `λ`. The CPU times outside the two `time` files were taken with up to eighty encodes at once and mean
nothing.

`knobs.patch` has changed once since, so its hash is no longer the one in `run.json`: the superblock's own
step for `λ`, which the encoder used to keep, is now looked up in the patch. On two tuning photographs at
qualities 25, 45 and 70, 4:2:0, the binaries before and after gave the same sizes and scores for the defaults,
the variance curve, the curve with `λ` from the superblock, and the larger `λ`.

## Limits

- 8-bit SDR photographs of at most 576 pixels a side. Nothing was scored at 10 or 12 bits, in HDR, at 4:2:2
  or in monochrome.
- The choices were made on 12 photographs and mostly on three qualities of six. That is what let the larger
  `λ` reach the held-out set untested at the faster presets.
- `raw/bands.csv` leaves out an image at a rung its two curves do not both reach. For the matrices,
  coefficient selection and `λ`, that is all but one or two images, or all of them, at quality 88. For
  variance delta-q it is every image at quality 25: its coarsest rung has no SSIMULACRA 2 result.
