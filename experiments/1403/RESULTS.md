# Experiment #1403: the rate–distortion multiplier for each effort preset

**Result: rejected at every preset. `λ` stays `q² / 1024`.** On the tuning photographs no preset gains 0.5% at
both chroma formats with any other multiplier, so there was nothing to score on the held-out ones. The gain
that experiment #1217 saw at `Balanced` with `q² / 512` is gone because of variance delta-q, the default since
[experiment #1402](../1402/RESULTS.md).

`λ` is what the encoder counts one bit as, in squared error; `q` is the frame's AC step. The ladder of
qualities, the scoring and the BD-rate are [experiment #1216](../1216/RESULTS.md)'s, and so are its limits:
**8-bit SDR photographs, at most 576 pixels a side**. Negative means fewer bits. The anchor is today's encoder.

## The sweep

Means over 23 tuning photographs, 12 at `Thorough`, on all six qualities (`raw/bd-rate.csv`):

| effort | `λ` | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | --- | ---: | ---: | ---: | ---: |
| `Fastest` | `q² / 2048` | +0.03% | +1.43% | −0.79% | +0.84% |
| | `q² / 1365` | −0.24% | +0.43% | −0.61% | +0.19% |
| | `q² / 683` | +0.84% | −0.04% | +1.43% | +0.23% |
| | `q² / 512` | +1.71% | +0.39% | +2.70% | +0.82% |
| `Fast` | `q² / 2048` | +3.20% | +2.94% | +3.16% | +3.25% |
| | `q² / 1365` | +0.81% | +0.77% | +0.84% | +0.84% |
| | `q² / 683` | +0.06% | −0.05% | +0.03% | −0.16% |
| | `q² / 512` | +0.73% | +0.73% | +0.72% | +0.32% |
| `Balanced` | `q² / 1365` | +1.45% | +1.52% | +0.97% | +1.22% |
| | `q² / 683` | −0.21% | −1.14% | +0.64% | −0.39% |
| | `q² / 512` | +0.65% | −1.20% | +2.55% | +0.29% |
| `Thorough` | `q² / 683` | +0.30% | −1.08% | +0.79% | −0.19% |
| | `q² / 512` | +1.19% | −1.03% | +3.35% | +0.75% |

- **Only `Fastest` at `q² / 1365` gains at both chroma formats**, by 0.24% and 0.61%. That misses the margin.
- **The margin does not decide the result.** Without it `Fastest` would move and the other three would not. Over the
  four presets and two chroma formats that is −0.1%, and the bar is −1%.
- **By PSNR** `Balanced` and `Thorough` would gain about 1% at 4:2:0 with a larger `λ`. The bar is on SSIMULACRA 2.

## Why the gain is gone

Experiment #1217 measured `q² / 512` when every superblock had the frame's quantizer. Variance delta-q gives
smooth superblocks a finer one, and `λ` still comes from the frame's. Coding the same 23 photographs with the curve
switched off, at `Balanced`, `q² / 512` against `q² / 1024`:

| variance delta-q | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR |
| --- | ---: | ---: | ---: | ---: |
| off | −2.38% | −2.22% | −0.67% | −1.25% |
| on, the default | +0.65% | −1.20% | +2.55% | +0.29% |

- **The switch alone turns the result around.** Everything else in the encoder is the same in both rows.
- **A likely mechanism, not tested:** in a smooth superblock, `λ` from the frame's step is already larger than its own
  finer step calls for. Doubling it takes back detail that the finer quantizer was there to keep.
- **Not tried:** a larger multiple of each superblock's own step. Experiment #1217 tried the superblock's step at
  `q² / 1024` only, where it gained 0.4% by SSIMULACRA 2 and cost 2.0% by PSNR.

The issue suggested another cause for the faster presets losing: that they select no coefficient levels. This
experiment did not test it.

## The rule and the bar

Both were committed before the sweep, in `choose.py` and in the header of `run.sh`:

- **The rule.** A preset leaves `q² / 1024` only for a multiplier that gains at least 0.5% by SSIMULACRA 2 and loses
  at most 2% by PSNR, at both chroma formats. The margin is there because one preset losing on the held-out set
  fails the whole change.
- **The bar.** The issue's: held-out SSIMULACRA 2 at −1% or better, PSNR at +2% at most, encode time up 5% at most, and no
  preset or chroma format worse than 0% by SSIMULACRA 2. The first two are means over the presets and chroma formats,
  as in experiment #1402.

The held-out scores that experiment #1217 published for `q² / 512`, −2.2% and −0.7% at `Balanced`, were known when
this was planned. They say nothing about today's encoder, as the table above shows.

## How `raw/` was made

`mise run experiment 1403` applies `knobs.patch`, which reads the multiplier from the environment, and experiment
#1402's, which can switch the curve off. It builds one binary and codes every arm with it.

- `raw/tuning.csv` was coded at `090b3f2f`. `run.json` names the later commit that added the runs without the curve
  (`raw/uniform.csv`). No encoder source or dependency changed between the two.
- Before it finishes, `run.sh` codes three held-out photographs, two screen images and two drawings with the defaults, and
  refuses to go on unless the sizes and scores repeat experiment #1402's exactly. They did.
- With nothing chosen, there is no held-out file and no timing.
- The CPU times were taken with eight encodes at once and mean nothing.

## Limits

- Photographs only. Screen images and drawings were not swept.
- Nothing was scored at 10 or 12 bits, in HDR, at 4:2:2 or in monochrome.
- `Balanced` was not swept at `q² / 2048`, nor `Thorough` below `q² / 1024`. `Balanced` already loses at `q² / 1365`.
