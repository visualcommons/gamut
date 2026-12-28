# Experiment #1257: the libaom speed each effort preset compares with

**Result: all four presets compare with libaom `cpu-used` 0, its slowest, which is libavif `speed` 0.** `Fastest`
takes about as long as it does. `Fast`, `Balanced` and `Thorough` take about 2, 3 and 9 times as long, and libaom has
nothing slower to compare them with. Both runs choose the same value for every preset.

"Closest" is the nearest single-threaded encode time, on a log scale. Size and quality are reported beside it and do
not choose.

## Encode time

Preset time over libaom time, the geometric mean of 12 encodes (`raw/times.csv` has every `cpu-used`):

| effort | against `cpu-used` 0, run 1 | run 2 | against `cpu-used` 1, run 1 | run 2 | nearest |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Fastest` | 1.00× | 0.91× | 2.80× | 2.62× | 0 |
| `Fast` | 2.28× | 2.11× | 6.39× | 6.05× | 0 |
| `Balanced` | 3.38× | 3.02× | 9.46× | 8.67× | 0 |
| `Thorough` | 9.37× | 9.03× | 26.2× | 25.9× | 0 |

- **The ratio depends on the quantizer.** libaom gets faster at a coarse one and gamut-av1 less so. Against
  `cpu-used` 0, by libaom's `cq-level`, run 1 then run 2:

| effort | 12 | 24 | 36 | 48 |
| --- | ---: | ---: | ---: | ---: |
| `Fastest` | 0.62 / 0.63 | 0.86 / 0.69 | 1.12 / 0.96 | 1.66 / 1.64 |
| `Fast` | 1.41 / 1.40 | 1.99 / 1.53 | 2.64 / 2.35 | 3.68 / 3.93 |
| `Balanced` | 2.12 / 2.18 | 2.88 / 2.31 | 4.13 / 3.26 | 5.17 / 5.06 |
| `Thorough` | 5.98 / 6.50 | 7.69 / 7.34 | 11.1 / 10.2 | 15.0 / 13.7 |

- **`cpu-used` 0 is still the nearest at each of the four**, for every preset, in both runs.
- **libaom's faster settings are far away.** At `cpu-used` 6, the default `speed` of libavif's `avifenc`, libaom codes these
  images about 50 times as fast as `Fastest`.

## Size and quality at that speed

BD-rate of each preset against `cpu-used` 0, the mean over the three images; negative means the preset needs fewer bits
(`raw/bd-rate.csv` has every `cpu-used`). The bytes are the geometric mean at the same `base_q_idx`.

| effort | SSIMULACRA 2 | PSNR | bytes at the same quantizer |
| --- | ---: | ---: | ---: |
| `Fastest` | +2.5% | +20.8% | +6.9% |
| `Fast` | −1.2% | +13.3% | +6.6% |
| `Balanced` | −6.0% | +7.6% | +0.1% |
| `Thorough` | −7.9% | +4.8% | −1.1% |

The two metrics disagree because gamut-av1's defaults are tuned for SSIMULACRA 2, with quantizer matrices and
variance delta-q, and libaom ran at its default tune, which is for PSNR. This says nothing about libaom's `tune=iq`.

## Method

`mise run experiment 1257` codes everything twice and writes `raw/` and `run.json`.

- **Images:** `dog`, `night` and `nyc`, the three held-out photographs that [experiment #1216](../1216/RESULTS.md) coded
  serially, whole at 576×576.
- **Input:** both encoders get the same 8-bit 4:2:0 full-range BT.709 planes, one tile, one thread.
- **Quantizer:** libaom's `cq-level` 12, 24, 36 and 48, which it codes as `base_q_idx` 48, 96, 144 and 192. gamut-av1
  gets those. The arm reads the value back from every coded frame header and stops if it differs.
- **libaom:** the vendored `03087864`, a release build with its assembly, all-intra, constant quantizer, `cpu-used` 0 to 9 and
  every other control at its default. gamut-av1 is a plain release build for baseline x86-64.
- **Time:** the CPU time Linux charged the thread for the encode call, one encode at a time. All 14 settings code
  one image at one quantizer before the next, so a slow spell of the machine falls on all of them.
- **Score:** libaom decodes both streams. The chroma is upsampled as libavif does by default, and SSIMULACRA 2 and PSNR
  compare the RGB with the source.
- **libavif:** `third_party/libavif/src/codec_aom.c` clamps `speed` to 0 to 9 and hands it to libaom as `cpu-used`, so
  `speed` 10 is `cpu-used` 9. It codes a still in all-intra mode at every speed. libavif itself was not run.

The two runs agree exactly in every size and score; `run.sh` stops if they do not.

## Limits

- **Three images.** The ratios are good for the order of magnitude, not for single percents. The nearest value is safe:
  it would take a `Fastest` about 1.5 times as fast to move it to `cpu-used` 1.
- **The machine was not perfectly idle.** It is a virtual machine whose host was busy, and run 1 began at a load
  average of 5.6. Its times are 23% to 32% longer than run 2's, depending on the preset, and the ratios are up to 12% higher.
- **libavif's default tune was not timed.** For a YCbCr still, libavif picks `tune=iq` with this libaom. That changes what
  libaom searches, and may change its time.
- 8-bit 4:2:0 photographs under one megapixel only. Nothing here speaks for tiles, threads, larger images or other
  depths and chroma formats.
