# Experiment #1466: 64 × 64 and the small transforms

**Result: rejected.** Neither 64 × 64 nor the transforms that divide a block make the files smaller at equal
SSIMULACRA 2: −0.1% and 0.0%, and both intervals include zero. With 64 × 64 ColorVideoVDP gets 1.5% worse,
over the bar. The largest transform stays 32 × 32 and the smallest 8 × 8, and the code of the others is
removed; the commit that `run.pkl` names has it.

BD-rate against `meridian:best+search=0.05+again+weighted` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+search=0.05+again+weighted+longest=8` | −0.1 [−0.4, 0.2] | −1.0 [−1.5, −0.6] | 1.5 [0.8, 2.2] |
| `meridian:best+search=0.05+again+weighted+small` | −0.0 [−0.1, 0.1] | −0.2 [−0.4, −0.1] | 0.1 [0.0, 0.2] |
| `meridian:best+search=0.05+again+weighted+small+longest=8` | −0.1 [−0.5, 0.2] | −1.2 [−1.7, −0.8] | 1.5 [0.8, 2.3] |

By Butteraugli both help, 64 × 64 by 1.0% and all together by 1.2%. They also cost time: 1.25 times as much
for 64 × 64, 1.34 for the divided blocks and 1.6 for both.

## What this cannot show

- Full-size images, where the same sky covers more blocks and 64 × 64 has more to gain.
- The transform that codes pixels and the four with a cut corner. They were not tried, and the format has them for hard edges and text rather than photographs.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1466`, 0.9 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
