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
- **Time.** `cpu_ratio` is no timing: other work shared the machine.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=8 mise
run experiment 1480`, about 0.8 CPU-hours. For the second table, `meridian-lab compare --anchor jixel-slow` on `raw/rd.csv`. It was run again after a fix to the
prices of contexts that no transform had used yet. No photograph changed by more than 0.4% in size, and no
number in these tables did.
