# Experiment #1440: a wide-gamut photographic corpus

**Result: rejected. The photographs develop to the same samples every time, but most of them do not
need a wider gamut than sRGB.** All 40 masters were identical in two developments. At least 1% of the
pixels are visibly outside sRGB in 10 of 24 tuning images and 6 of 16 held-out images, where the bar
asked for more than half of each set.

**What follows.** The 40 images stand as the full-size sRGB corpus. Display P3 and Adobe RGB results
are to be taken on the 16 images of `wide-gamut.txt`, which are the ones that passed, and reported as
such. No encoder has run on any of these images.

## Method

`mise run experiment 1440` fetches the raw files, develops each twice into empty directories, and
describes the result. It took 11.5 minutes and 0.24 CPU hours, on a machine busy with other work.

- **Development.** darktable 5.8.0, the project's own AppImage, pinned by SHA-256. No OpenCL, an empty
  configuration, and nothing but the defaults of its scene-referred workflow with the sigmoid tone
  curve. The output is linear Rec. 2020 at 16 bits. The first pass used 4 threads and the second 2.
- **Identity** is the SHA-256 of the samples, in `masters.sha256`. The TIFF files differ, because
  darktable writes the time into them.
- **Conversion** happens in `tooling/meridian-lab` when an image is used: averaged down in linear
  light to 2048 pixels on the long edge if asked, then converted, clipped, encoded and rounded.
  `raw/images.csv` has the digest of every variant.
- **Outside** counts pixels with a channel below 0 or above 1 in the linear target space, beyond a
  tolerance of 0.0001. **Visibly outside** counts those that clipping changes by a CIEDE2000
  difference of 1 or more.

## Corpus

`corpus.tsv` pins 40 raw files by URL and SHA-256, 0.98 GB in all, with the camera, the ISO speed and
one line on each picture. `mise run fetch-meridian-corpus` downloads them and `mise run
develop-meridian-corpus` develops them. Everything lands in `target/`; no image is in the repository.

- **Licence.** [raw.pixls.us](https://raw.pixls.us) lists each of the 40 as "Creative Commons 0 -
  Public Domain". The listing was read on 2026-12-27. Files it lists under another licence were never
  candidates.
- **Choice.** Embedded previews of about 560 files were looked at, 66 files developed, and the 40 kept
  also checked at full size for focus. Charts, blurred frames, near-duplicates and casual test shots
  were passed over. Of the 26 developed and not kept, 20 are sound spares. Six had a fault: two with dark corners (`792`, `2186`), one
  overexposed (`2634`), one photograph of a painting (`1680`), one of the same desert as a kept image
  (`2392`), and one whose master `gamut-tiff` refuses for a tag that is not UTF-8 (`3668`).
- **Split.** No camera model and no scene is in both sets.
- **Coverage.** Foliage, skies, water, architecture, animals, snow and saturated colour are in both sets.
  ISO runs from 50 to 6400 in tuning and from 64 to 4000 in held-out.

## How much lies outside sRGB

Full size, percent of pixels. `raw/images.csv` has every image and the 2048-pixel size.

| set | image | outside sRGB | visibly | visibly outside P3 | visibly outside Adobe RGB |
| --- | --- | ---: | ---: | ---: | ---: |
| tuning | 2052-tulips | 22.3 | 18.5 | 3.4 | 17.3 |
| tuning | 1596-fruit | 11.3 | 8.8 | 0.0 | 5.4 |
| tuning | 1303-annatto | 17.6 | 8.8 | 0.0 | 1.6 |
| tuning | 1342-polar-bear | 10.4 | 7.4 | 3.1 | 3.0 |
| tuning | 1731-facade | 7.0 | 5.1 | 0.2 | 0.0 |
| tuning | 2037-sunset-tree | 8.8 | 4.7 | 0.0 | 0.0 |
| tuning | 1883-vulture | 4.7 | 3.8 | 1.5 | 1.3 |
| tuning | 2247-tea-hill | 5.7 | 3.6 | 0.0 | 0.7 |
| tuning | 1214-market-stall | 7.4 | 2.5 | 0.0 | 2.3 |
| tuning | 1797-green-canal | 2.9 | 1.7 | 0.1 | 0.6 |
| held-out | 1754-red-car | 14.0 | 9.2 | 0.3 | 6.8 |
| held-out | 1561-capri | 11.7 | 8.7 | 1.8 | 0.1 |
| held-out | 1192-stained-glass | 10.5 | 6.2 | 3.1 | 4.0 |
| held-out | 2188-lava | 4.8 | 4.0 | 1.6 | 0.0 |
| held-out | 1341-lorikeets | 2.6 | 1.6 | 0.1 | 0.3 |
| held-out | 5146-plaza | 1.7 | 1.0 | 0.0 | 0.6 |

The other 24 images have between 0.00% and 0.99% visibly outside. At 2048 pixels 9 tuning and 5
held-out images reach 1%: `1883-vulture` and `5146-plaza` no longer do.

## What this cannot show

- **Skin is barely covered.** The archive discourages photographs of people. One tuning image, a
  crowd, has faces, and no held-out image does. The photographs of #1216 have to stand in.
- **Two of the wide images are mostly noise.** `1342-polar-bear` and `1883-vulture` were taken at ISO
  6400. Averaged down to 2048 pixels, their visible share falls from 7.4% to 1.3% and from 3.8% to
  0.5%, while the tulips and the fruit keep theirs. Counting saturated colour alone, tuning has eight
  wide images.
- **The recipe is one look.** Another tone curve or more saturation would move these shares.
- **The threshold of 1% was a judgement**, made before the run. `2521-orange-tulips` misses it by
  0.01 points.
