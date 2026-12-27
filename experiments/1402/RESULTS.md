# Experiment #1402: variance delta-q at every effort preset

**Result: variance delta-q is now the lossy default, with one change: 8×8 blocks of constant luma no longer
count.** On 21 held-out photographs it needs 3.1% to 4.0% fewer bits for the same SSIMULACRA 2 at every preset
and at both chroma formats. Screen images and drawings gain too, 0.3% to 1.7%. It costs 2.8% in encode time at
the default effort and nothing measurable at the others.

[Experiment #1217](../1217/RESULTS.md) found the curve and scored it at `Balanced` only. The ladder of
qualities, the scoring and the BD-rate are [experiment #1216](../1216/RESULTS.md)'s, and so are its limits:
**8-bit SDR, at most 576 pixels a side**. Negative means fewer bits. The anchor is the encoder without the
curve, with today's other defaults.

The bar was fixed in `run.sh` before anything was held out:

| images | SSIMULACRA 2 | PSNR | encode time | outcome |
| --- | --- | --- | --- | --- |
| photographs | −1% or better, no preset or chroma format worse than 0% | +5% at most | +10% at most | −3.5%, +1.4%, +2.8% at most: passed |
| screen images | no preset or chroma format worse than 0% | | | worst −0.8%: passed |
| drawings | no preset or chroma format worse than 0% | | | worst −0.3%: passed |

The issue sets the first row. The other two are this experiment's: the issue asks for drawings to be measured
and names no bar for them.

## Held-out

Mean and per-image range:

| photographs (21) | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | −3.1% (−6.3% to +3.0%) | +1.7% (−0.7% to +6.5%) | −3.1% (−5.8% to +2.3%) | +2.4% (+0.1% to +8.9%) |
| `Fast` | −4.0% (−5.8% to −0.0%) | +1.4% (−0.4% to +6.1%) | −3.8% (−5.8% to +0.5%) | +1.8% (−0.3% to +7.5%) |
| `Balanced` | −4.0% (−6.3% to +1.8%) | +0.4% (−1.2% to +3.9%) | −3.1% (−5.7% to +5.7%) | +1.4% (−0.2% to +7.2%) |
| `Thorough` | −3.9% (−6.5% to +2.3%) | +0.4% (−1.6% to +4.1%) | −3.1% (−6.1% to +7.4%) | +1.6% (−0.3% to +9.0%) |

| screen images (24 of 25) | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | −0.9% (−4.7% to +0.8%) | +0.6% (0.0% to +4.2%) | −1.1% (−5.2% to +0.6%) | +0.6% (−0.1% to +4.3%) |
| `Fast` | −1.7% (−8.9% to +1.7%) | −0.1% (−9.3% to +3.1%) | −1.0% (−7.3% to +3.0%) | +0.5% (−0.0% to +3.3%) |
| `Balanced` | −1.4% (−5.2% to +1.3%) | +0.2% (−1.4% to +2.3%) | −1.3% (−5.9% to +1.5%) | +0.3% (−0.1% to +2.8%) |
| `Thorough` | −1.4% (−6.1% to +1.0%) | +0.2% (−1.5% to +1.8%) | −0.8% (−5.0% to +2.5%) | +0.3% (−0.1% to +1.8%) |

| drawings (13) | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | −0.9% (−3.4% to +1.9%) | +0.6% (−0.0% to +3.3%) | −0.9% (−4.8% to +2.8%) | +0.7% (0.0% to +4.8%) |
| `Fast` | −0.8% (−3.6% to +1.6%) | +0.3% (−0.2% to +2.0%) | −1.0% (−4.5% to +3.7%) | +0.5% (−0.1% to +3.6%) |
| `Balanced` | −0.7% (−5.2% to +1.5%) | +0.5% (−0.1% to +3.6%) | −0.4% (−4.9% to +5.5%) | +0.6% (−0.1% to +4.9%) |
| `Thorough` | −0.3% (−6.5% to +7.2%) | +0.3% (−0.3% to +2.9%) | −0.6% (−7.0% to +2.7%) | +0.6% (0.0% to +4.3%) |

- **Screen images and drawings gain on average, not each.** Most plain text and line art hardly changes. The
  gain comes from the images with shading or a photograph in them.
- **Some images lose.** The photograph `haze` needs 5.7% more bits at `Balanced` and 4:4:4, the cartoon
  apple 5.5%.
- One screen image, a chat window, is coded exactly by both arms, so it has no BD-rate.

## Constant blocks

The curve reads the variance of a superblock's 8×8 luma blocks and makes flat superblocks finer. Around text or a
drawing on a plain ground most blocks are constant. They have no detail to lose, but they pulled the superblock to
the largest boost, and the bits went to the busy blocks between them. Now they are left out, and a superblock of
nothing else keeps the frame's quantizer. "Constant" is a variance below 1 in 8-bit units, so a block that differs by
one step here and there is left out too, in a photograph as well.

It was chosen on this, the tuning images at qualities 25, 45 and 70, against no curve:

| images | effort | constant blocks | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | --- | --- | ---: | ---: | ---: | ---: |
| photographs (12) | `Fastest` | counted | −3.3% | +2.7% | −3.1% | +3.7% |
| | | **left out** | −3.4% | +2.5% | −3.4% | +3.4% |
| | `Fast` | counted | −4.5% | +2.5% | −4.5% | +3.1% |
| | | **left out** | −4.2% | +2.5% | −4.5% | +3.0% |
| | `Balanced` | counted | −3.9% | +1.5% | −4.1% | +2.5% |
| | | **left out** | −4.2% | +1.2% | −4.2% | +2.2% |
| screen images (25) | `Fastest` | counted | +1.0% | +2.3% | +2.0% | +2.8% |
| | | **left out** | −0.8% | +0.4% | −1.0% | +0.5% |
| | `Fast` | counted | −0.5% | +1.4% | +0.2% | +1.9% |
| | | **left out** | −1.0% | +0.2% | −0.7% | +0.4% |
| | `Balanced` | counted | −0.2% | +1.2% | +0.9% | +1.5% |
| | | **left out** | −0.6% | +0.2% | −0.6% | +0.3% |
| drawings (2) | `Fastest` | counted | +0.2% | +1.3% | +1.2% | +1.6% |
| | | **left out** | −0.3% | −0.1% | −0.0% | 0.0% |
| | `Fast` | counted | −1.8% | +0.2% | +1.4% | +1.1% |
| | | **left out** | −0.2% | −0.1% | −0.2% | +0.1% |
| | `Balanced` | counted | +0.2% | +0.2% | +1.7% | +0.8% |
| | | **left out** | +0.4% | +0.1% | −0.3% | +0.0% |

- The choice was made on the `Fastest` rows of the photographs and screen images; the others came after it and
  agree, but for photographs at `Fast` and 4:2:0 and the two drawings at 4:2:0.
- Leaving out every block of variance below 8 as well gained less on the screen images at `Fastest`: −0.6% and
  −0.8%. That was tried in a working copy; `knobs.patch` cannot reproduce it and `raw/` leaves it out.
- Strength 1.5, octile 5, `delta_q_res` 2 and a frame-wide `λ` are experiment #1217's, not swept again.

## Encode time

Every encode is divided by the other arm's encode next to it. The figure is the median of those ratios, with a 95%
bootstrap interval (`raw/time-summary.csv`):

| effort | encode pairs | encode time | bar |
| --- | ---: | ---: | ---: |
| `Fastest` | 240 | +1.2% (−0.3% to +1.9%) | +10% |
| `Fast` | 240 | +0.0% (−1.1% to +1.1%) | +10% |
| `Balanced` | 240 | +2.8% (+1.5% to +3.7%) | +10% |
| `Thorough` | 120 | −1.1% (−3.3% to +1.0%) | +10% |

CPU time of 128-pixel crops of three held-out photographs at qualities 25 and 70, 4:2:0, one encode at a time, the
arms in alternating order, 40 rounds and 20 at `Thorough`. This is experiment #1036's rule, and it settles the
+11.5% that one pass of experiment #1217 gave.

## Method

`mise run experiment 1402` applies `knobs.patch`, which puts the curve behind environment variables, builds one
binary, and codes every arm with it. The header of `run.sh` lists the variables.

- **Held-out.** The chosen curve was scored once, photographs at all six qualities, the others at 25, 45 and 70
  (`raw/held-out.csv`, `raw/bd-rate.csv`). Nothing was changed after seeing it. The photographs had been scored
  with experiment #1217's curve at `Balanced` before, and that result is why this one was run.
- **Anchor.** The photographs' anchor is experiment #1036's rows, which that experiment's defaults left as today's
  encoder. `run.sh` codes three photographs again at every preset and chroma format, and refuses to go on unless
  the sizes and scores repeat exactly.

| images | tuning | held-out |
| --- | --- | --- |
| photographs | 12, every fourth of experiment #1216's by name | its 21 |
| screen images | experiment #1036's 25 | its 25 |
| drawings | the 2 from CID22 that experiment #1216 left out | 13 from Wikimedia Commons, `drawings.tsv` |

Each of the 13 drawings is CC0 1.0 by its page on Wikimedia Commons, read before the download. `drawings.tsv` pins
them by URL and SHA-256, `fetch.sh` downloads them, and nothing is committed. Six are cartoons by one artist. All are
scaled down to fit 512×512 over white.

## Limits

- 8-bit SDR of at most 576 pixels a side. Nothing was scored at 10 or 12 bits, in HDR, at 4:2:2 or in
  monochrome, which is also how an alpha plane is coded.
- The curve reads luma only. A superblock of constant luma and busy chroma keeps the frame's quantizer.
- 13 drawings are few: one of them moves the mean by up to 0.6%.
- `Thorough` was not looked at on the tuning images.
