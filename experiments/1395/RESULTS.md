# Experiment #1395: shared colour and transform kernels

**Result: all six candidates won, with every output unchanged.** The JPEG reference transforms are
about twice as fast, the forward ADST 12 to 15 times, 8- and 10-bit RGB to YCbCr matrixing 1.6 to 1.9
times and the fixed-point CLUT about 1.6 times. BT.601 to RGB gains 11% and the 8-bit matrix-shaper 7%.

`run.sh` regenerates `raw/`. "Before" is each crate's `src` at `master@847e2d6f`, "after" as this
change leaves it, both under the same benchmarks. The two were built first and then run alternately, twice,
in one session: 2026-12-26, rustc 1.100.1, a Ryzen 9 7900X with 24 virtual CPUs, x86-64 baseline
features. The machine was quiet: no other build or test ran, and what load average
`raw/environment.txt` shows is left over from building the two arms.

`raw/environment.txt` names the commit that was measured, `567656f4`. Rewording an earlier commit's
subject has since made it `e463d3a2`, with the same tree.

There is no `run.json`. The provenance is in `raw/environment.txt` (commit, compiler, CPU and load
average) and in `run.sh` (the "before" commit).

The tables give the fastest of 100 samples, the better of the two runs. It is one machine, so the
ratios are the result. Lower is better.

## gamut-dsp

`cargo bench -p gamut-dsp --bench transforms -- 'jpeg|adst'`, one block or one 1-D transform:

| kernel | before | after | speed-up |
| --- | ---: | ---: | ---: |
| `jpeg::forward_dct8x8` | 630.8 ns | 292.5 ns | 2.2 |
| `jpeg::inverse_dct8x8` | 560.8 ns | 312.8 ns | 1.8 |
| `av1::forward_adst`, size 4 | 36.7 ns | 2.7 ns | 13.6 |
| `av1::forward_adst`, size 8 | 143.6 ns | 12.1 ns | 11.9 |
| `av1::forward_adst`, size 16 | 870.8 ns | 56.8 ns | 15.3 |

The unchanged kernels in the same file moved by up to 4%, which is the noise to read these against.

## gamut-color

`cargo bench -p gamut-color --bench color -- 'matrix|yuv'`, 256×256 pixels:

| conversion | before | after | speed-up |
| --- | ---: | ---: | ---: |
| `Rgb8` to 8-bit planes | 189.2 µs | 117.1 µs | 1.62 |
| `Rgba8` to 8-bit planes | 175.8 µs | 103.9 µs | 1.69 |
| `Rgb16` to 10-bit planes | 205.6 µs | 109.3 µs | 1.88 |
| `Rgba16` to 10-bit planes | 205.8 µs | 110.1 µs | 1.87 |
| `Rgb16` to 12-bit planes | 205.7 µs | 181.7 µs | 1.13 |
| `Rgba16` to 12-bit planes | 205.7 µs | 180.2 µs | 1.14 |
| BT.601 4:2:0 to `Rgb8` | 130.4 µs | 117.6 µs | 1.11 |

The unchanged RGB to BT.601 4:2:0 conversions moved by less than 1%.

## gamut-cmm

`cargo bench -p gamut-cmm --bench pipeline -- 'mat_shaper|fixed16|lcms2_optimized'`, 256×256 pixels:

| scenario | entry | before | after | speed-up | lcms2 default |
| --- | --- | ---: | ---: | ---: | ---: |
| sRGB → Display P3, 8-bit matrix-shaper | `u8` | 338.9 µs | 317.6 µs | 1.07 | 401 µs |
| sRGB → Display P3, CLUT | `u8` | 1417 µs | 856 µs | 1.66 | — |
| sRGB → Display P3, CLUT | `u16` | 1027 µs | 613 µs | 1.68 | — |
| sRGB → CMYK, CLUT | `u8` | 1577 µs | 1010 µs | 1.56 | 1075 µs |
| sRGB → CMYK, CLUT | `u16` | 1109 µs | 677 µs | 1.64 | — |

- **The matrix-shaper's gain is small but holds.** In 15 more alternate runs
  (`raw/gamut-cmm-mat-shaper.txt`) every "after" was faster than every "before": 317.6 to 318.3 µs
  against 338.6 to 351.9 µs. While the change was being tried, 2 of 17 runs came out near 340 µs, so
  a single pair of runs can miss it.
- **The CLUT is now slightly faster than lcms2's default path** on the RGB → CMYK pair, where it took
  1.47 times as long. lcms2 allocates its output on every call, which the gamut rows do not.

## What was tried and not kept

These were timed on the same machine, some in the crates and some in a throwaway program that held only
the loop. None of them is in the repository.

| candidate | variant | result |
| --- | --- | --- |
| RGB → YCbCr | one pass per output plane | 234 µs for `Rgb8`, slower than the 194 µs it would replace |
| RGB → YCbCr | 64 pixels split into channel arrays, then one 32-bit vector loop per plane | 165 µs, against 121 µs for one scalar pass |
| RGB → YCbCr | the same with 16-bit coefficient halves | 200 µs |
| BT.601 → RGB | 32 pixels in 16-bit lanes, then interleaved | 0.57 ns a pixel, against 0.59 for the clamp that was kept; not worth the code |
| matrix-shaper | 32 pixels at a time | 2.5 to 2.6 ns a pixel, against 2.1 for the premultiplied tables |
| CLUT, `u8` | a 256-entry table of grid positions per axis | about 2.5 ns a pixel faster, but 650 ns to build, which is that much again on the 256-pixel chunks the image functions pass |

The vector loops lose because x86-64's baseline features have no packed 32-bit multiply, and
because splitting and joining three-byte pixels is itself scalar work.

## What is left

- **Chroma upsampling** (`gamut_dsp::upsample::libwebp::fancy_row`) is now more than half of the BT.601
  to RGB time.
- **The image functions around the CMM kernels**: the matrix-shaper's loop alone took about 2.1 ns a
  pixel in the throwaway program, where `transform_interleaved` takes 4.8. The rest is copying each
  256-pixel chunk into and out of scratch buffers, even where the layout already matches.
