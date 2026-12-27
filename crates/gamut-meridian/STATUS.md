# gamut-meridian — status

Stage M1 of [`DESIGN.md`](DESIGN.md) is done (issue
[#1448](https://github.com/visualcommons/gamut/issues/1448), epic
[#1437](https://github.com/visualcommons/gamut/issues/1437)): 8 × 8 transforms, one quantiser for every
block, and the format's default tables, orders and block contexts. Nothing is tuned.

On the 24 tuning photographs of `experiments/1440` at 2048 pixels in 8-bit sRGB, its files are 9.7% larger than
libjxl effort 7's at equal SSIMULACRA 2 (95% interval 6.8 to 12.9), 20.5% at equal Butteraugli and 2.4% at
equal ColorVideoVDP (−3.8 to 8.8). No held-out image has been coded.

The next stage, M2, is to have the smoothing and edge-preserving filters, adaptive quantisation, fitted
chroma from luma, transforms to 32 × 32 and coded coefficient orders.

## Scope

- **Input:** RGB at 8 or 16 bits without alpha, in sRGB, Display P3 or Adobe RGB. The 16-bit form is for
  the two wider spaces.
- **Quality:** Butteraugli distance 0.5 to 2, the range between visually lossless and high quality.
- **Output:** one VarDCT frame, as a bare codestream. `gamut-jxl` writes the container.
- **Everything else is declined** through `JxlCodestreamEncoder::supports`, so that the next backend or
  libjxl takes it: grey, alpha, ICC profiles, PQ and HLG, lossless, any other distance, and any
  `FrameSettings` that are set.

## Deferred

- ProPhoto RGB: nothing is tuned for it.
- Distances above 2 (web quality), then below 0.5. The maintainer decides at Gate 2.

## Out of scope

Modular coding of pixels, patches, splines, dots, noise synthesis, custom colour transforms, animation and
progressive modes. A VarDCT frame still holds Modular sub-streams, for its low-frequency image and its
metadata: the format has no other way to code them.
