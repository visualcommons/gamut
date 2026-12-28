# Experiment #1470: a better predictor for the LF image and the list of transforms

**Result: adopted.** The weighted predictor for the LF image, with each transform's kind coded after the one
before it, makes the files 0.7% smaller by all three metrics, and the encoder takes no longer. That is
adopted.

BD-rate against `meridian:best+search=0.05+again` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+search=0.05+again+weighted` | −0.7 [−1.0, −0.4] | −0.7 [−1.0, −0.4] | −0.7 [−1.0, −0.4] |

The picture is the same, so the gain is all in the size: 0.5% of the bytes over all images and distances,
and 0.7% at equal score. It is most in smooth images.

## What this cannot show

- How much of it is due to each of the two. The estimate before the run gave about two thirds to the LF image.
- Whether other thresholds for its contexts are better. These are libjxl's, and were not tuned.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1470`, 0.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
