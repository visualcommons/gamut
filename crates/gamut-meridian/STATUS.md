# gamut-meridian — status

Stage M2 of [`DESIGN.md`](DESIGN.md) is done (epic
[#1437](https://github.com/visualcommons/gamut/issues/1437)): transforms from 8 × 8 to 32 × 32 pixels, chroma
fitted from luma, the edge-preserving filter, and coefficient orders made for the image.

Its files against those of libjxl effort 7, in 8-bit sRGB at 2048 pixels, at equal score. Less is better:

| Photographs of `experiments/1440` | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| 24 that chose the settings | −5.0% [−5.9, −4.0] | +3.3% [1.9, 4.8] | −18.6% [−21.8, −16.0] |
| 16 held out | −5.0% [−7.4, −3.0] | +4.7% [2.4, 7.2] | −18.4% [−21.6, −15.3] |

- **Not yet good enough:** the design allows +1% by Butteraugli, which libjxl is tuned with.
- **Not yet known:** whether it looks better, since no person has compared the pictures; and how it does at
  full size, in Display P3 or in Adobe RGB.
- **Tried and off:** Gaborish and masking. Each made the files larger by SSIMULACRA 2 (experiments 1450, 1452
  and 1461).

The next stage, M3, is to choose transforms and coefficients at the entropy coder's own prices.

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
