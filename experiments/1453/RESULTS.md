# Experiment #1453: how to fit chroma from luma

**Result: adopted.** A search in each tile makes the files 2.2% smaller at equal SSIMULACRA 2, 2.0% at equal
Butteraugli and 2.5% at equal ColorVideoVDP. Least squares gets 1.7, 1.5 and 1.9%. The search is adopted.

BD-rate against `meridian:edge=3/4` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:edge=3/4+chroma=search` | −2.2 [−2.7, −1.7] | −1.9 [−2.4, −1.5] | −2.5 [−3.1, −1.8] |
| `meridian:edge=3/4+chroma=squares` | −1.7 [−2.3, −1.2] | −1.5 [−2.0, −0.9] | −1.9 [−2.5, −1.3] |

It never made an image larger by SSIMULACRA 2 or Butteraugli, as least squares did by up to 1.2%. The sum of
ln(1 + |steps|) follows the size better than a sum of squares, in which a few large coefficients count for
most.

## What this cannot show

- How far from the best the search ends. It looks at up to 12 of the 256 shares for each tile and channel.
- Whether an estimate from the real entropy coder finds better shares. That is a question for stage M3.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1453`, 0.3 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
