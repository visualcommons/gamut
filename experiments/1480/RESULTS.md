# Experiment #1480: whether constants fitted together on squares hold on whole photographs

**Result: adopted.** The fit holds on whole photographs: files are 6.9% smaller by SSIMULACRA 2 (5.8 to 8.0%),
7.3% by Butteraugli and 3.8% by ColorVideoVDP than with the constants of Gate 2.

BD-rate against `meridian:gate2` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian` | −6.9 [−8.0, −5.8] | −7.3 [−8.3, −6.4] | −3.8 [−6.0, −1.8] |
| `jixel-slow` | −8.1 [−9.9, −6.6] | −9.3 [−11.0, −7.8] | −1.1 [−5.4, 3.3] |
| `libjxl-e7` | 12.8 [11.3, 14.6] | 0.9 [−0.4, 2.2] | 24.7 [19.8, 30.9] |

**jixel is still ahead, by much less.** Meridian against `jixel-slow`, from the same encodes:

| | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian` | 1.5 [0.2, 3.0] | 2.2 [0.9, 3.5] | −1.8 [−4.4, 0.7] |

At Gate 2 `jixel` was 8.8% and 9.9% smaller than Meridian by the first two (experiment 1475). What is left is
largest from `jixel`'s distance 1.4, and its cause is not known (#1484).

## What this cannot show

- **Photographs that chose nothing.** The constants were fitted on squares of these same 24. Experiment 1483 has
  the held-out ones.
- **What each part of the fit gives.** The arms differ in all of it at once: the tables, the prices, the
  learned tree, the LF image, transforms of 64 pixels and the edge-preserving filter's strength.
- **Time.** `cpu_ratio` is no timing: other work shared the machine. The next section has one.

## Beside the plan

These were measured after the verdict and did not decide it.

- **Time:** 5.0 times the CPU time of libjxl effort 7, and 4.0 to 6.6 times by photograph. `raw/time.csv` has the
  least of three encodes and decodes at distance 1, by `meridian-lab time`, for the 11 of the 24 photographs
  during which other work used less than half a core. Beside other work `1342-polar-bear` took 5.78 s against
  0.66 s, 8.8 times.
- **The edge-preserving filter:** the fit left one pass of it on, at strength 7. Without it (`meridian:best+edge=0/0`
  against `meridian:best`, `raw/edge.csv`) files are 1.3% larger by Butteraugli [1.0, 1.6], and level by
  SSIMULACRA 2 (0.1% [−0.1, 0.3]) and ColorVideoVDP (−0.1% [−0.3, 0.1]).

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=8 mise
run experiment 1480`, about 0.8 CPU-hours. For the second table, `meridian-lab compare --anchor jixel-slow` on `raw/rd.csv`. It was run again after a fix to the
prices of contexts that no transform had used yet. No photograph changed by more than 0.4% in size, and no
number in these tables did.
