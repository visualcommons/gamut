# Experiment #1455: coefficient orders made for the image

**Result: adopted.** Coefficient orders made for the image make the files 1.0% smaller at equal quality by
all three metrics, as they should, since the picture is the same. No image got larger: the least saved was
0.09% and the most 3.9%. That is adopted.

BD-rate against `meridian:edge=3/4+chroma=search+longest=4` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:edge=3/4+chroma=search+longest=4+orders` | −1.0 [−1.3, −0.8] | −1.0 [−1.3, −0.8] | −1.0 [−1.4, −0.8] |

## What this cannot show

- Whether a better estimate would choose better. Orders are judged by the entropy of each context by itself, before the contexts are merged into fewer histograms.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1455`, 0.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
