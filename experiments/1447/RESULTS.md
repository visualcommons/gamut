# Experiment #1447: wide-gamut photographs, and whether the colour space matters to an encoder

**Result: adopted. On saturated photographs the source's colour space does not change how the encoders
compare.** From sRGB to Display P3 or Adobe RGB, every mean BD-rate moved by less than 0.2 percentage
points, and all nine 95% intervals lie within 0.6 points of zero, where the bar allowed 1.

**What follows.**

- An encoder can be tuned on sRGB alone. Display P3 and Adobe RGB show that its colour handling is right
  and that nothing got worse; they need not steer a choice.
- The wide-gamut set is now 19 photographs that reach across the band, 9 for tuning and 10 held out. It
  replaces `experiments/1440/wide-gamut.txt`, which counted noise in two of its 16.

## How far real photographs reach

A share of pixels outside sRGB does not say whether they lie just past its edge or near the edge of the
wider gamut. Here each pixel is placed on the ray from the grey of its own luminance: 0 where that leaves
sRGB, 1 where it leaves the wider gamut. Rays along which the two edges lie within a CIEDE2000 of 2 are not
counted. Images are first averaged down to 2048 pixels, which removes most noise.

Images with 1% or more of their pixels at least halfway across:

| images | of | Display P3 | Adobe RGB |
| --- | ---: | ---: | ---: |
| #1440's, chosen as good photographs | 40 | 9 | 4 |
| the wide set, chosen for colour | 19 | 19 | 10 |

So most ordinary photographs hardly use Display P3, and Adobe RGB still less. Those that do use it do so in
a few colours. In the wide set, this many images take 0.1% of their pixels nine tenths of the way or
further:

| | red | yellow | green | cyan | blue | magenta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Display P3 | 10 | 5 | 2 | 7 | 3 | 0 |
| Adobe RGB | 5 | 3 | 0 | 3 | 2 | 0 |

Deep greens near the edge of Adobe RGB, its main gain over sRGB, are in none of them. `raw/reach.csv` has
every image and hue.

## Whether it matters

Nine tuning images at 2048 pixels and 8 bits. The shift is each arm's BD-rate against libjxl effort 7 in
the wider space, less that in sRGB, in percentage points.

| arm | to | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | --- | ---: | ---: | ---: |
| jixel, slow | Display P3 | −0.13 [−0.36, 0.09] | −0.13 [−0.57, 0.18] | 0.11 [−0.22, 0.46] |
| libjxl, effort 5 | Display P3 | −0.09 [−0.35, 0.16] | −0.05 [−0.16, 0.03] | −0.03 [−0.11, 0.03] |
| libjxl, effort 5 | Adobe RGB | 0.16 [−0.05, 0.37] | −0.04 [−0.15, 0.04] | −0.01 [−0.07, 0.04] |

The gains themselves are far larger: jixel's is −20.7% in sRGB and −20.8% in Display P3 by SSIMULACRA 2.
The explanation is that both encoders convert to XYB first, so the source's primaries are gone before
anything is chosen.

## What each set is for

| set | images | stands for | what it decides |
| --- | --- | --- | --- |
| sRGB | #1440's 24 and 16 | nearly all photographs that are shared | every tuning choice, and the main result |
| Display P3 | the wide 9 and 10 | phones that save in it | that no colour or rate is lost: a guard |
| Adobe RGB | the 3 and 7 of those that reach across it | cameras and print work set to it | that it is signalled and converted correctly: a guard |

## What this cannot show

- **An encoder that uses the primaries** could behave differently. The result covers encoders that work in
  XYB, as every lossy JPEG XL encoder here does.
- **jixel in Adobe RGB** is missing: version 0.6.0 reads such samples as sRGB.
- **Single images move more than the mean**, by up to 1.7 points for jixel by Butteraugli.
- **16 bits and full size** were not measured.
- Five of the nine images were in the pilot named in the plan. The other four were not.
- **How common wide colours are in the world.** These are uploads to one archive, developed with one look.
- **Skin** is still missing.

## Corpus

`corpus.tsv` pins ten raw files from [raw.pixls.us](https://raw.pixls.us), listed as CC0 on 2026-12-27.
Embedded previews of 1,230 CC0 files were ranked by strongly saturated pixels, about 270 looked at, 24
downloaded and 22 developed; darktable does not support the other two cameras. Blurred frames, dark corners
and photographs of printed colour were passed over, and so was anything below 1% halfway across Display P3. No
camera is in both sets, #1440's included. The Panasonic TZ110 and TX1 are one camera under two names, so
both are held out. All ten develop to the same samples twice.

**To add photographs**, such as portraits: add a line to
[`experiments/1440/corpus.tsv`](../1440/corpus.tsv) with the set, a file name, the SHA-256, a URL that
serves the raw file, the camera, the ISO speed and the subject, separated by tabs. The licence must be CC0.
Then run `experiments/1440/fetch.sh` and `UNPINNED=1 experiments/1440/develop.sh`, and copy
`target/experiments/1440/masters.new` to `experiments/1440/masters.sha256`.

## Method

`EXPERIMENT_JOBS=6 mise run experiment 1447`, about 13 minutes on a machine busy with other work. The CPU
time in the record is an estimate from the pilot's: 64 cells took 0.5 hours, and this ran 72. The `cpu_ms`
in `raw/rd.csv` is no timing for the same reason. No encoder saw a held-out image.
