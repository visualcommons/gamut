# gamut-meridian — status

Stage M6 of [`DESIGN.md`](DESIGN.md) is done but for its check on held-out photographs (epic
[#1437](https://github.com/visualcommons/gamut/issues/1437)). All constants were fitted together on squares of
the tuning photographs.

**On the tuning photographs it beats libjxl effort 7 by all three metrics.** Files at equal score, at 2048 pixels
in 8-bit sRGB, with the 95% interval (experiment 1480). Less is better:

| Against | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| libjxl effort 7 | −17.2% [−19.1, −15.5] | −8.0% [−9.6, −6.5] | −22.1% [−25.1, −19.5] |
| Meridian at Gate 2 | −6.9% [−8.0, −5.8] | −7.3% [−8.3, −6.4] | −3.8% [−6.0, −1.8] |
| `jixel` 0.6.0, slow | +1.5% [0.2, 3.0] | +2.2% [0.9, 3.5] | −1.8% [−4.4, 0.7] |

- **Not confirmed on photographs that chose nothing** (#1483): neither held-out ones, nor full size, Display P3
  or Adobe RGB. Before the fit it passed there by SSIMULACRA 2 and ColorVideoVDP, and missed the bar of +1% by
  Butteraugli by up to 1.8 points at 2048 pixels (experiment 1477).
- **Time:** about 5 times the CPU time of effort 7, measured only beside other work. The limit is 10.
- **`jixel` is still ahead** by two metrics, mostly from its distance 1.4. Why is not known (#1484).
- **The photographs in Display P3 and Adobe RGB** are approved for now, and may be replaced.
- **Not known:** whether it looks better, since no person has compared the pictures.
- **Weak on the finest saturated detail.** A chessboard of single pixels in magenta and green loses its colours
  at distance 2, where libjxl keeps most of them for far more bytes. Whether photographs show it is not known
  (#1484).
- **Tried and off:** Gaborish, masking, context maps made for the image, transforms that divide a block of
  8 × 8, and feedback from Butteraugli (experiments 1450, 1452, 1461, 1465, 1466 and 1473).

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
- Distances above 2 (web quality), then below 0.5: after high quality.

## Out of scope

Modular coding of pixels, patches, splines, dots, noise synthesis, custom colour transforms, animation and
progressive modes. A VarDCT frame still holds Modular sub-streams, for its low-frequency image and its
metadata: the format has no other way to code them.
