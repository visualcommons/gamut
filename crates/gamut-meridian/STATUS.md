# gamut-meridian — status

Stage M3 of [`DESIGN.md`](DESIGN.md) is done (epic
[#1437](https://github.com/visualcommons/gamut/issues/1437)): transforms and coefficients are chosen at the
entropy coder's own prices, the LF image is quantised finer, and it is predicted better.

Its files against those of libjxl effort 7, in 8-bit sRGB at 2048 pixels, at equal score. Less is better:

| Photographs of `experiments/1440` | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| 24 that chose the settings | −10.7% [−12.0, −9.5] | −0.1% [−1.4, 1.2] | −18.1% [−21.5, −15.5] |
| 16 held out | −10.9% [−13.2, −9.0] | +1.6% [−0.5, 4.0] | −17.4% [−20.5, −14.3] |

- **Not yet good enough:** the design allows +1% by Butteraugli, which libjxl is tuned with, and the held-out
  photographs give +1.6%.
- **Not yet known:** whether it looks better, since no person has compared the pictures; and how it does at
  full size, in Display P3 or in Adobe RGB.
- **Tried and off:** Gaborish, masking, context maps made for the image, transforms of 64 × 64 pixels, and
  those that divide a block of 8 × 8 (experiments 1450, 1452, 1461, 1465 and 1466).

Stage M4 asked whether feedback from a metric on each block's quantisation helps. It helps only by the
metric that gives it, so it is off (experiment 1473). M5, speed and a review of what each part costs, is next.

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
