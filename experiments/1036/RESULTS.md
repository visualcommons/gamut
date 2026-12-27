# Experiment #1036: in-loop filters, screen detection and block shapes

**Result: deblocking sharpness 6 is now the lossy default, and `Effort::Thorough` searches the A, B and
4-way partitions and splits rectangular transforms. Per-superblock CDEF, fitted Wiener taps, self-guided
restoration, chroma restoration and a screen-content detector failed their bars and are rejected.** On 21
held-out photographs, sharpness needs 1.0% to 1.9% fewer bits for the same SSIMULACRA 2 at every preset,
and the block shapes 1.1% to 1.3% fewer again at `Thorough`.

Each technique was measured against the defaults the one before it left. The photographs, the ladder of six
qualities, the scoring and the BD-rate are [experiment #1216](../1216/RESULTS.md)'s, and so are its
limits: **8-bit SDR, at most 576 pixels a side**. Negative means fewer bits. "Held-out" is the mean over 21
photographs.

The held-out bars are the issue's. Each applies to the result overall, and no preset or chroma format may
be worse than 0% in SSIMULACRA 2:

| technique | SSIMULACRA 2 | PSNR | encode time | outcome |
| --- | --- | --- | --- | --- |
| deblocking sharpness | −0.5% or better | within +1% | within 2% | passed, default |
| per-superblock `cdef_idx` | −1% or better | +5% at most | +10% at most | failed: −0.05% |
| fitted Wiener taps | −1% or better | +5% at most | +10% at most | failed: −0.5% |
| self-guided restoration | −1% or better | +5% at most | +10% at most | failed: it loses |
| chroma restoration | −1% or better | +5% at most | +10% at most | failed: it loses |
| screen-content detection | below 0, and no held-out screen image changes | within +1% | within 2% | failed both |
| block shapes, `Thorough` only | −1% or better | +5% at most | 1.5× at most | passed, default |

Held-out means, each row against sharpness 6 except the first, which is against sharpness 0:

| technique | effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR | default |
| --- | --- | ---: | ---: | ---: | ---: | --- |
| Deblocking sharpness 6 | `Balanced` | −1.05% | −0.03% | −1.02% | +0.52% | yes |
| Per-superblock `cdef_idx` | `Balanced` | −0.06% | −0.06% | −0.03% | −0.15% | no |
| Fitted luma Wiener taps | `Balanced` | −0.46% | −1.24% | −0.55% | −1.32% | no |
| Self-guided luma restoration | `Balanced` | +0.22% | −0.48% | +0.25% | −0.60% | no |
| Chroma restoration | `Balanced` | +0.30% | +0.91% | +0.06% | −0.89% | no |
| Screen-content detection | `Balanced` | −0.12% | −0.09% | +0.06% | −0.04% | no |
| Block shapes | `Thorough` | −1.33% | −0.96% | −1.09% | −0.92% | yes, `Thorough` |

## Method

`mise run experiment 1036` applies `knobs.patch`, which puts every technique behind an environment
variable, builds one binary, and codes every arm of `arms/` with it. The header of `run.sh` lists the
variables. The patch alone holds the rejected techniques; the encoder does not.

- **Tuning.** Choices were made on 12 of the 45 tuning photographs, every fourth by name, at qualities 25, 45
  and 70 and at `Balanced`. The block shapes were chosen at `Thorough`, on 256-pixel centre crops of the
  same 12 (`raw/tuning-*.csv`).
- **Held-out.** Each technique's one chosen setting was scored once, at all six qualities
  (`raw/held-out.csv`, `raw/bd-rate.csv`). Nothing was changed after seeing it. The four filters failed at
  `Balanced`, so no other preset was scored. The detector was not scored at `Thorough`.
- **Time.** CPU time of 128-pixel crops of three held-out photographs at qualities 25 and 70, 4:2:0, one
  encode at a time, the arms in alternating order, 20 rounds (`raw/time.csv`), and 60 more for the sharpness
  (`raw/time-sharpness.csv`).

## Deblocking sharpness

**Passed.** `loop_filter_sharpness` lowers the threshold below which an edge is filtered, so more texture
survives. Mean and per-image range of level 6, against level 0:

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | −1.92% (−5.36% to +0.04%) | +0.11% (−0.51% to +1.02%) | −1.78% (−6.42% to −0.03%) | +0.64% (−0.38% to +1.64%) |
| `Fast` | −1.45% (−2.89% to −0.28%) | −0.06% (−0.73% to +0.61%) | −1.39% (−2.78% to +0.07%) | +0.55% (−0.48% to +1.26%) |
| `Balanced` | −1.05% (−2.30% to +0.26%) | −0.03% (−0.73% to +0.49%) | −1.02% (−2.04% to −0.02%) | +0.52% (−0.38% to +1.15%) |
| `Thorough` | −0.95% (−2.39% to −0.05%) | −0.01% (−0.59% to +0.54%) | −0.98% (−2.05% to −0.04%) | +0.53% (−0.35% to +1.20%) |

The level was chosen on this, tuning subset, against level 0:

| level | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| ---: | ---: | ---: | ---: | ---: |
| 1 | −0.68% | −0.14% | −0.61% | +0.19% |
| 2 | −0.79% | −0.16% | −0.70% | +0.23% |
| 3 | −0.85% | −0.19% | −0.76% | +0.29% |
| 4 | −0.93% | −0.22% | −0.79% | +0.38% |
| 5 | −1.00% | −0.20% | −0.86% | +0.49% |
| **6** | **−1.05%** | **−0.18%** | **−0.87%** | **+0.59%** |
| 7 | −1.09% | −0.16% | −0.90% | +0.70% |

Level 7 gains 0.03% to 0.04% more by SSIMULACRA 2 and costs 0.1% more by PSNR at 4:4:4, where the bar on
PSNR is nearest, so 6 was taken. The level is fixed: a search by squared error would pick another.

## In-loop filters

**All four rejected.** Tuning subset, each against sharpness 6 alone. The setting in bold is the one that went
to the held-out set. "Unit" is the side of a restoration unit:

| technique | setting | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | --- | ---: | ---: | ---: | ---: |
| `cdef_idx` | **2 strength sets** | −0.06% | −0.07% | −0.04% | −0.13% |
| | 4 sets | −0.01% | −0.07% | −0.08% | −0.17% |
| | 8 sets | −0.03% | −0.08% | −0.07% | −0.18% |
| | 8 sets, bits priced double | −0.01% | −0.08% | −0.07% | −0.18% |
| fitted Wiener taps, luma | unit 64 | +1.02% | −0.77% | +0.79% | −1.14% |
| | unit 64, bits priced double | +0.59% | −0.85% | +0.39% | −1.15% |
| | unit 128 | +0.16% | −1.36% | −0.01% | −1.59% |
| | **unit 256** | −0.18% | −1.46% | −0.27% | −1.53% |
| self-guided, luma | unit 64 | +0.87% | +0.02% | +0.74% | −0.18% |
| | unit 128 | +0.48% | −0.51% | +0.39% | −0.65% |
| | **unit 256** | +0.34% | −0.69% | +0.28% | −0.78% |
| fitted Wiener and self-guided, luma | unit 64 | +1.01% | −0.88% | +0.77% | −1.30% |
| | unit 256 | −0.14% | −1.57% | −0.22% | −1.72% |
| chroma, fitted Wiener | unit 64 | +0.68% | +0.79% | +0.73% | −0.00% |
| | **unit 256** | +0.11% | +0.55% | −0.02% | −0.55% |
| chroma, self-guided | unit 64 | +0.63% | +0.55% | +0.57% | +0.26% |
| chroma, both | unit 256 | +0.15% | +0.54% | +0.00% | −0.58% |
| no restoration at all | | −0.11% | +0.69% | −0.03% | +0.77% |

- **No setting reached the bar on the tuning set either.** The best of each was scored on the held-out set all
  the same, because the issue asks for one held-out result per technique.
- **Restoration serves squared error.** Every unit is chosen by it. It gains up to 1.7% by PSNR and little or
  nothing by SSIMULACRA 2, and taking today's default-tap filter away altogether changes SSIMULACRA 2 by
  0.1%.
- **Smaller units lose.** More of them are filtered, and the metric sees more smoothing.

## Screen-content detection

**Rejected, on both halves of its bar.** Every lossy frame today codes `allow_screen_content_tools = 1`,
which costs a flag per block and lets the search pick palette. The detector turns the tools off for
photographs.

**The rule.** Count the 8×8 luma blocks that hold 2 to 8 distinct values whose extremes are 64 or more apart
on an 8-bit scale. A frame with at least one such block in 400 is screen content. It was fixed on the
tuning sets (`raw/screen-blocks.csv`): of 4096 blocks, a tuning photograph has at most 8 and a tuning
screen image at least 17. It was written from the issue's description and these counts, without reading
`photodetect2`.

**Photographs gain nothing.** Held-out, mean and per-image range:

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | +0.11% (−0.36% to +1.37%) | +0.00% (−0.26% to +0.15%) | +0.08% (−0.21% to +0.39%) | −0.02% (−0.20% to +0.08%) |
| `Fast` | +0.01% (−0.65% to +0.72%) | −0.09% (−0.48% to +0.18%) | −0.01% (−0.32% to +0.49%) | −0.04% (−0.26% to +0.15%) |
| `Balanced` | −0.12% (−0.99% to +0.74%) | −0.09% (−0.44% to +0.13%) | +0.06% (−0.47% to +0.49%) | −0.04% (−0.36% to +0.16%) |

The mean of the six is +0.02%, where the bar asks for less than 0. On the tuning subset, turning the tools off
gave +0.05% and −0.20% at `Balanced`, and +0.02% and −0.13% at `Fastest`.

**Screen images change.** The 25 held-out ones were coded with the tools on, as today, and as detected: at
every quality at `Fastest` and at quality 45 at the other presets, 4:2:0 and 4:4:4. Compared byte for byte,
**54 of the 450 pairs differ**: all 18 of each of three images (`raw/screen-bytes.csv`).

| held-out image | counted blocks of 4096 | needed |
| --- | ---: | ---: |
| `gb82-gmessages`, a chat window | 0 | 11 |
| `render-caption`, a photograph with a caption | 7 | 11 |
| `render-outlined`, a photograph with outlined text | 10 | 11 |

The other 22 have 38 or more, and a held-out photograph at most 6 of 5184
(`raw/screen-blocks-held-out.csv`). A lower threshold would catch two of
the three, but that would be a choice made on the held-out set, and photographs would still gain nothing.

## Block shapes

**Passed.** `Thorough` now offers `PARTITION_HORZ_A`, `HORZ_B`, `VERT_A`, `VERT_B`, `HORZ_4` and `VERT_4` at
16×16 and 32×32. A rectangular block also tries `DC_PRED` and the directional modes at `AngleDeltaY = 0`, a
transform split once or twice, and the four transform types. The other presets' bytes did not change. Mean
and per-image range:

| `Thorough` against | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| sharpness 6 | −1.33% (−2.94% to +0.00%) | −0.96% (−2.45% to +0.47%) | −1.09% (−5.46% to +0.46%) | −0.92% (−1.67% to +0.09%) |
| before this issue | −2.26% (−4.08% to −0.69%) | −0.97% (−2.33% to +0.68%) | −2.04% (−6.23% to −0.20%) | −0.40% (−1.62% to +1.01%) |

The set was chosen on this, 256-pixel crops of the tuning subset, against none of it:

| what is added | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR | CPU time (*) |
| --- | ---: | ---: | ---: | ---: | ---: |
| A and B partitions | +0.06% | −0.12% | −0.20% | −0.40% | 1.03× |
| 4-way partitions | −0.11% | −0.11% | −0.66% | −0.31% | 1.04× |
| split transforms | +0.04% | +0.16% | −0.67% | −0.28% | 1.07× |
| transform types | −0.25% | −0.08% | −0.45% | −0.35% | 1.09× |
| `DC_PRED` | −0.42% | +0.04% | −0.58% | −0.16% | 1.01× |
| `DC_PRED` and directional modes | −0.48% | −0.15% | −0.33% | −0.30% | 1.05× |
| all but the modes | −0.81% | −0.54% | −1.06% | −0.89% | 1.25× |
| **all** | **−1.28%** | **−0.93%** | **−1.47%** | **−1.59%** | **1.40×** |
| all, and the partitions at 64×64 | −1.42% | −1.13% | −1.46% | −1.67% | 1.65× |

(*) Taken with several encodes at once: good enough to rule the last row out, not a timing result.

No part passes alone. Together they do, because a 4-way block is worth little without a mode and a
transform to suit it.

## Thorough on screen content

`the_full_search_needs_no_more_bits_than_any_pruned_preset` (`crates/gamut-av1/tests/preset_rd.rs`) had a list of
known losses, which had become empty. It passes without the list, which is removed. By PSNR, `Thorough` needs
51.8%, 10.0% and 6.1% fewer bits than `Fastest`, `Fast` and `Balanced` on that test's screen image, and 47.0%,
25.7% and 3.7% fewer on its photograph.

## Encode time

**Both defaults are inside their bars.** Every encode is divided by the other arm's encode next to it, and the
figure is the median of those ratios, with a 95% bootstrap interval:

| effort | technique | against | encode pairs | encode time | bar |
| --- | --- | --- | ---: | ---: | ---: |
| `Balanced` | sharpness 6 | sharpness 0 | 360 | −0.3% (−1.0% to +0.4%) | ±2% |
| `Thorough` | block shapes | sharpness 6 | 120 | 1.44× (1.42× to 1.46×) | 1.5× |

- **By the median round, experiment #1217's rule, sharpness gave no usable answer.** The host is a shared virtual
  machine, and the time of one round varies by 60%. Three passes gave +0.1%, +6.1% and +1.0%.
- **So its row comes from a pass of its own:** 60 rounds (`raw/time-sharpness.csv`), with the rule above fixed before it
  ran. The 120 pairs of `raw/time.csv` agree: −0.4% (−1.5% to +0.4%).
- **For the block shapes the two rules agree.** The median round gives 1.40× in `raw/time.csv`. In an earlier pass that is
  not kept, it gave 1.48× and the pairs 1.42×.
- Sharpness was timed at `Balanced` only, and the rejected techniques were not timed.

## Screen corpus

50 images of at most 512×512 pixels, 25 in each of two disjoint splits, fixed before the detector was. Nothing is
committed: `screen.tsv` pins each source by URL and SHA-256, and `mise run fetch-screen-corpus` fetches them.

| source | licence, read at the source before the download | tuning | held-out |
| --- | --- | ---: | ---: |
| captures of GB82-SC, the screen half of the [GB82 set](https://github.com/gianni-rosato/gb82-image-set) | CC0 1.0 | 5 | 5 |
| screenshots from Wikimedia Commons | CC0 1.0 | 6 | 6 |
| renders by `render.py`: text, code, a table, a form, charts, and photographs with text over them | made here | 14 | 14 |

- The renders use the DejaVu 2.37 fonts (Bitstream Vera licence, with public-domain additions) and eight CC0
  photographs, four a split. The splits share the kinds of picture, and no font, colour scheme, seed or photograph.
- The held-out photographs under the renders come from GB82, as those of experiment #1216's held-out set do.

## How `raw/` was made

The tuning and held-out rows, and the coded screen images, were made during the work by builds of the arms
that were later merged into `knobs.patch`, and `run.sh` found them already in its work directory. It made every
summary, `raw/screen-blocks.csv`, `raw/screen-bytes.csv` and `raw/time.csv` at the commit in `run.json`, and drew the screen
corpus again to the same bytes. Its binary made `raw/time-sharpness.csv` right after it. Encodes are
deterministic, and 24 encodes over the arms had the same sizes and scores in the work build and in one
with the patch applied. A whole run from nothing has not been made. The CPU times outside the two `time` files were taken
with several encodes at once and mean nothing.

`raw/screen-blocks-held-out.csv` and the `blocks,base` rows of `raw/bd-rate.csv` were added after the commit in
`run.json`, by those steps of `run.sh` alone, over the committed `raw/held-out.csv` and a corpus drawn again. The same pass
made the rest of `raw/bd-rate.csv` and all of `raw/screen-blocks.csv` again, to the same bytes.

## Limits

- 8-bit SDR of at most 576 pixels a side. Nothing was scored at 10 or 12 bits, in HDR, at 4:2:2 or in
  monochrome. Every partition a layout allows does decode bit-exactly in libaom and dav1d, at 16×16 and
  32×32, in all four layouts and at 8, 10 and 12 bits (`crates/gamut-av1/src/encoder/pipeline/tests/block_shapes.rs`).
- The choices were made on 12 photographs and three qualities of six, and all but the detector's at one preset.
- Each filter was tried as this encoder chooses filters, by squared error. A choice by a perceptual measure was
  not tried.
- The shapes gain at the qualities of the ladder and were not looked at one by one on the held-out set.
