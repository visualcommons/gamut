# Experiment #1465: block contexts made for the image

**Result: rejected.** A context map made for each image makes the files larger, by 0.2% with two ranges of
the LF image and 0.4% with four. With one range nothing changes (+0.04%). The format's default map stays,
and the code that made the others is removed.

BD-rate against `meridian:best+search=0.05+again` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+search=0.05+again+contexts=1` | 0.0 [−0.0, 0.1] | −0.1 [−0.1, −0.0] | 0.0 [−0.0, 0.1] |
| `meridian:best+search=0.05+again+contexts=2` | 0.2 [0.1, 0.3] | 0.2 [0.1, 0.3] | 0.3 [0.2, 0.4] |
| `meridian:best+search=0.05+again+contexts=4` | 0.4 [0.3, 0.5] | 0.4 [0.3, 0.5] | 0.4 [0.3, 0.5] |

The coefficients themselves take about 1% fewer bits in the contexts made for them. The larger map and the
further distributions, which have to be stated too, take as much and more.

## What this cannot show

- Larger images. At 2048 pixels the tables are a larger part of a file than at full size, where a map of its own may pay.
- Ranges of the block's quantiser, which the format also allows. Every block has the same one here.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1465`, 0.8 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
