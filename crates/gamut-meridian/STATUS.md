# gamut-meridian — status

All five stages of [`DESIGN.md`](DESIGN.md) are done (epic
[#1437](https://github.com/visualcommons/gamut/issues/1437)), and Gate 2 is open: the maintainer decides what
to keep and whether to go on.

**It misses its own bar by one metric.** Files against those of libjxl effort 7, on held-out photographs at equal
score (experiment 1477). Less is better:

| Space, 8 bits | Size | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | --- | ---: | ---: | ---: |
| sRGB | 2048 pixels | −10.9% | +1.6% | −17.4% |
| sRGB | full | −13.6% | −0.1% | −17.3% |
| Display P3 | 2048 pixels | −15.0% | +1.3% | −22.0% |
| Adobe RGB | 2048 pixels | −14.2% | +2.8% | −19.3% |

The bar is less than 0% by SSIMULACRA 2, with certainty, and at most +1% by the others.

- **Time:** coding takes 2.05 times the CPU time of effort 7, and decoding 1.66 times (experiment 1475).
- **The edge-preserving filter is in doubt.** Without it files are smaller by all three metrics on the
  held-out photographs, though by Butteraugli larger on those that chose the settings, and decoding takes 0.73
  times as long as effort 7's. It is on until the maintainer decides.
- **`jixel` 0.6.0 does better:** 8.8% smaller by SSIMULACRA 2 and 9.9% by Butteraugli than Meridian, and level
  by ColorVideoVDP, for 1.8 times its time (experiment 1475).
- **Not known:** whether it looks better, since no person has compared the pictures.
- **Tried and off:** Gaborish, masking, context maps made for the image, transforms of 64 × 64 pixels, those
  that divide a block of 8 × 8, and feedback from Butteraugli (experiments 1450, 1452, 1461, 1465, 1466 and
  1473).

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
