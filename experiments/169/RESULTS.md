# Experiment #169: a faster inverse DCT and entropy decoder for JPEG

**Adopted.** Baseline streams decode 16.7 to 20.7% faster and the progressive one 10.6%, with the same output.
gamut still takes 2.6 to 2.9 times as long as zune-jpeg on baseline streams, so #169 stays open.

Median of 50 decodes of a 6000x4000 stream to RGB, in ms:

| Stream | Before | New transform | Both changes | Change | zune-jpeg | gamut / zune-jpeg, before | after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline-420` | 230.7 | 211.7 | 192.3 | **−16.7%** | 72.4 | 3.19 | 2.66 |
| `baseline-422` | 276.8 | 248.3 | 224.3 | **−19.0%** | 77.3 | 3.58 | 2.90 |
| `baseline-444` | 306.1 | 275.7 | 242.9 | **−20.7%** | 93.3 | 3.28 | 2.60 |
| `progressive-420` | 367.6 | 342.6 | 328.8 | **−10.6%** | 168.8 | 2.18 | 1.95 |

Every condition of the plan holds. The bar was 10% on the baseline streams and no loss on the progressive one.
Each stream has one output fingerprint across the three gamut arms. The control, zune-jpeg from the binaries of
`before` and `head`, moves by at most 1.1%, where 3% was allowed.

## What changed

- **The transform** (`gamut_dsp::jpeg::inverse_dct8x8_int`) did one column at a time in `i64`. A block that fits
  16 bits, before the first pass and after it, now has eight columns done at once in `i32`. The butterfly is
  multiplied out, so that every product is of two 16-bit numbers. The compiler makes SSE2 code of it without
  `unsafe`. In `cargo bench -p gamut-dsp --bench transforms` a dense block went from about 88 to 42 ns, the best of
  several runs.
- **The entropy decoder** has its refill, code lookup and bit accounting inlined into the block decoder. The
  bytewise refill and the read past the data stay out of line.

## What did not help

Pilots of 8 to 32 decodes per arm, without raw rows, so they are hints and not results:

- Lookup tables of 10, 11 or 12 bits in place of 9 gained nothing clear, and 12 bits looked slower on
  `baseline-444`.
- A copy of the reader's state per block, to keep it in registers, looked at most 4% faster. It was not worth
  passing the reader by value on its slow paths.
- Taking a code and its value off the buffer in one step gained nothing that stood out from the noise.

## What is left

In a pilot, about 90 of the 225 ms of `baseline-420` were spent after decoding, on chroma upsampling and the
conversion to RGB. That is more than zune-jpeg's whole decode. #1553 has it.

## What this cannot show

- **Other machines.** One x86-64 processor, with SSE2 code. Nothing was measured on aarch64.
- **Photographs.** The streams are experiment #305's generated content, at quality 90 with the standard tables.
- **Equal conditions in instructions.** zune-jpeg picks AVX2 code at run time, and gamut does not.

## Method

`experiments/169/run.sh`, about 5 minutes. Ten rounds of five decodes, each arm alone in its process after one
warm-up, and every other round backwards. The machine was shared; all other processes together used at most 0.24
CPUs in any round (`raw/load.csv`). The 90th percentiles in `raw/summary.csv` are far above some medians, so single
decodes do vary.
