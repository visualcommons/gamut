# Experiment #1477: the held-out check of the finished encoder, in every colour space

**Result: rejected**, by the Butteraugli guard alone. By SSIMULACRA 2 Meridian's files are 11 to 15% smaller
than those of libjxl effort 7 in every colour space, depth and size, and by ColorVideoVDP 17 to 22%. But the
mean by Butteraugli may be 1% larger at most, and at 2048 pixels it is 1.6% larger in sRGB, 1.3 to 1.5% in
Display P3 and 2.8 to 3.5% in Adobe RGB. At full size it passes, 0.1% smaller.

BD-rate against libjxl effort 7 in percent, with the 95% interval; less is better:

| space | bits | size | photographs | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| sRGB | 8 | 2048 | 16 | −10.9 [−13.3, −9.0] | 1.6 [−0.5, 4.0] | −17.4 [−20.5, −14.3] |
| sRGB | 8 | full | 15 | −13.6 [−15.9, −11.9] | −0.1 [−2.6, 2.4] | −17.3 [−21.3, −13.9] |
| Display P3 | 8 | 2048 | 10 | −15.0 [−18.4, −11.6] | 1.3 [−1.3, 4.0] | −22.0 [−26.9, −17.1] |
| Display P3 | 16 | 2048 | 10 | −14.8 [−18.4, −11.3] | 1.5 [−1.1, 4.3] | −21.9 [−26.8, −17.0] |
| Adobe RGB | 8 | 2048 | 7 | −14.2 [−18.3, −9.8] | 2.8 [−0.1, 5.5] | −19.3 [−22.7, −14.3] |
| Adobe RGB | 16 | 2048 | 7 | −14.1 [−17.8, −10.1] | 3.5 [0.1, 6.8] | −19.1 [−22.6, −14.1] |

The guard's intervals are wide: only that of Adobe RGB at 16 bits lies above 0%, and none lies above 1%.

## Without the edge-preserving filter

This arm does not decide. Experiment 1475 had left the filter in doubt on the tuning photographs, and here
files are smaller without it by all three metrics in every row:

| space | bits | size | photographs | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| sRGB | 8 | 2048 | 16 | −11.9 [−14.4, −9.7] | 1.2 [−0.5, 3.0] | −18.8 [−21.6, −16.2] |
| sRGB | 8 | full | 15 | −15.6 [−17.8, −13.8] | −1.2 [−3.4, 1.1] | −19.6 [−23.3, −16.4] |
| Display P3 | 8 | 2048 | 10 | −16.5 [−20.1, −13.0] | 0.4 [−1.8, 2.6] | −23.2 [−27.8, −18.9] |
| Display P3 | 16 | 2048 | 10 | −16.4 [−20.0, −12.7] | 0.6 [−1.6, 2.9] | −23.2 [−27.8, −18.8] |
| Adobe RGB | 8 | 2048 | 7 | −15.9 [−20.3, −11.4] | 1.7 [−0.9, 4.2] | −20.8 [−23.8, −16.6] |
| Adobe RGB | 16 | 2048 | 7 | −15.7 [−19.8, −11.7] | 2.4 [−0.5, 5.1] | −20.6 [−23.7, −16.4] |

Even so the Butteraugli guard would still fail in sRGB and in Adobe RGB at 2048 pixels.

## What this cannot show

- **One of the 16 photographs is missing at full size.** Scoring `5146-plaza`, of 46 megapixels, takes some
  16 GB, and the machine ran out of memory. It is missing for its size and not for its result, and is in the
  rows at 2048 pixels. It needs about 19 GB free.
- **Whether it looks better.** The metrics disagree, and no person has compared the pictures.
- **Skin.** No photograph shows any close up.
- **Seven photographs in Adobe RGB** are few, and all seven are among the ten in Display P3.

## Method

The held-out photographs of #1440 in sRGB. In Display P3 the ten of #1447's wide set, and in Adobe RGB the
seven of those with 1% of their pixels halfway to its edge. All were coded by one thread at distances 0.5,
0.75, 1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6
mise run experiment 1477`, about 2.4 CPU-hours, by an estimate for the scoring. After the memory ran out the
last steps of `run.sh` were run by hand on what was there. A first run was stopped after a few minutes to
add the arm without the filter, before any result was looked at. `cpu_ms` and `cpu_ratio` are no timing:
other work shared the machine.
