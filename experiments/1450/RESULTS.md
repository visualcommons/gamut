# Experiment #1450: whether Gaborish lowers the rate at distances 0.5 to 2

**Result: rejected.** Gaborish makes the files 8.0% larger at equal SSIMULACRA 2, and 19.8% at equal
ColorVideoVDP. It stays off.

BD-rate against `meridian:plain` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:smoothing` | 8.0 [6.3, 9.9] | 2.8 [1.1, 4.8] | 19.8 [16.6, 23.4] |

The inverse is not at fault: its frequency response times that of the decoder's filter is between 0.96 and
1.02. Sharpening more than doubles the highest frequencies, so at one distance the files grow by a third,
and the scores do not rise by as much.

## What this cannot show

It was tried on the first stage: 8 × 8 transforms and the same quantisation everywhere. The balance may
change with either, so it is to be tried again on the finished second stage. libjxl has it on, with a kernel
tuned under Butteraugli, the metric that minds it least here.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1450`, 0.24 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
