# gamut-meridian — status

Stage M6 of [`DESIGN.md`](DESIGN.md) is done (epic
[#1437](https://github.com/visualcommons/gamut/issues/1437)). All constants were fitted together on squares of
the tuning photographs.

**On photographs that chose nothing it beats libjxl effort 7 by all three metrics**, in 8-bit sRGB at 2048 pixels
and at full size, and in Display P3 and Adobe RGB at 8 and 16 bits. Files at equal score are 18 to 23% smaller by
SSIMULACRA 2, 6 to 9% by Butteraugli and 21 to 27% by ColorVideoVDP (experiment 1483).

On the tuning photographs, at 2048 pixels in 8-bit sRGB, with the 95% interval (experiment 1480). Less is better:

| Against | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| libjxl effort 7 | −17.2% [−19.1, −15.5] | −8.0% [−9.6, −6.5] | −22.1% [−25.1, −19.5] |
| Meridian at Gate 2 | −6.9% [−8.0, −5.8] | −7.3% [−8.3, −6.4] | −3.8% [−6.0, −1.8] |
| `jixel` 0.6.0, slow | +1.5% [0.2, 3.0] | +2.2% [0.9, 3.5] | −1.8% [−4.4, 0.7] |

- **Time:** 5.0 times the CPU time of effort 7, and 4.0 to 6.6 times by photograph; the limit is 10. On 11 of the
  tuning photographs at 2048 pixels and distance 1, on an otherwise quiet machine. Beside other work the busiest
  photograph, `1342-polar-bear`, took 8.8 times. Its files decode as fast as effort 7's (experiment 1480).
- **`jixel` is still ahead** by two metrics, on both sets of photographs, and by more the lower the quality. Y's
  coefficients make up most of that, then the LF image ([`DESIGN.md`](DESIGN.md#why-jixel-pulls-ahead)). The tables
  were a part too, until shorter context maps (#1537) saved 1.4% of a file at 512 pixels and 0.28% at 2048 to 2500,
  nearly all that the tables had cost beyond `jixel`'s at 512. The table above is from before that.
- **Off for now, until the photographs of experiment 1440 can be downloaded again (#1542):**
  - Transforms of half a block with a table of their own, an edge-preserving filter that reaches further, and a
    finer B. Together they save 0.7% by SSIMULACRA 2 on small photographs (experiment 1484).
  - A search for coefficients that drops less faint texture (`zeroed` at 0.5). Alone it loses 1.2% by Butteraugli. With
    the first two of those, files are 1.7% smaller by SSIMULACRA 2, 1.5% by Butteraugli and 2.7% by ColorVideoVDP, on
    22 small photographs (experiment 1539).
  - Fixed rounding thresholds in place of the search, which that search beats.
- **The photographs in Display P3 and Adobe RGB** are approved for now, and may be replaced.
- **Not known:** whether it looks better, since no person has compared the pictures.
- **Weak on the finest saturated detail.** A chessboard of single pixels in magenta and green loses its colours
  at distance 2, where libjxl keeps most of them for far more bytes. Photographs do not show it: where theirs
  have the finest colours, Meridian's files are as near to them as effort 7's (experiment 1484).
- **Tried and off:** Gaborish, masking, context maps made for the image, transforms that divide a block of
  8 × 8 with the format's tables, and feedback from Butteraugli (experiments 1450, 1452, 1461, 1465, 1466 and 1473).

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
