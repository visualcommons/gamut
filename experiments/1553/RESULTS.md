# Experiment #1553: faster chroma upsampling and colour conversion for JPEG

**Adopted.** `baseline-420` decodes 26.8% faster, and no stream is slower, with the same output.
gamut now takes 1.7 to 2.6 times as long as zune-jpeg, so #169 stays open.

Median of 50 decodes of a 6000x4000 stream to RGB, in ms:

| Stream | Before | New upsampling | Both changes | Change | zune-jpeg | gamut / zune-jpeg, before | after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline-420` | 190.8 | 144.4 | 139.7 | **−26.8%** | 70.0 | 2.73 | 1.99 |
| `baseline-422` | 224.5 | 189.1 | 184.2 | **−17.9%** | 75.9 | 2.96 | 2.43 |
| `baseline-444` | 238.3 | 238.3 | 235.2 | −1.3% | 91.7 | 2.60 | 2.57 |
| `progressive-420` | 331.8 | 283.4 | 279.5 | **−15.8%** | 168.3 | 1.97 | 1.66 |

Every condition of the plan holds. The bar was 10% on `baseline-420` and no loss on the others. Each stream has
one output fingerprint across the three gamut arms. The control, zune-jpeg from the binaries of `before` and
`head`, moves by at most 1.2% on any stream (`baseline-420`) and by 0.2% on `baseline-444`, where 3% was allowed.
The 1.3% that gamut gains on `baseline-444` is about the size of the control's largest movement, which is too small
to claim as a gain.

## What changed

- **The upsampling** (`gamut_dsp::upsample::libjpeg::h2v1` and `h2v2`) decided for every sample whether its column
  is even, clamped both neighbours and checked every index. Now only the two edge columns are handled that way, and
  the compiler vectorises the loop between them.
- **The conversion** (`gamut_color::bt601_ycbcr_to_rgb`, full range) multiplied by numbers past 16 bits. Their whole
  multiples of 65536 are now taken out, so that every product is of two 16-bit numbers and the sums stay in 16 bits.

## What did not help

Converting blocks of 16 pixels through separate R, G and B arrays gained nothing in a pilot of 12 decodes per arm,
without raw rows, so that is a hint and not a result.

## What this cannot show

- **Other machines.** One x86-64 processor, with SSE2 code. Nothing was measured on aarch64.
- **Photographs.** The streams are experiment #305's generated content, at quality 90 with the standard tables.
- **Equal conditions in instructions.** zune-jpeg picks AVX2 code at run time, and gamut does not.

## Method

`experiments/1553/run.sh`, about 4 minutes: the method of experiment #169. Ten rounds of five decodes, each arm
alone in its process after one warm-up, and every other round backwards. All other processes together used at most
0.06 CPUs in any round (`raw/load.csv`).
