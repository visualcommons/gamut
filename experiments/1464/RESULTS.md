# Experiment #1464: transforms chosen at the entropy coder's prices

**Result: adopted.** Choosing the transforms again at the entropy coder's prices makes the files 0.4%
smaller at equal SSIMULACRA 2 and 0.8% at equal Butteraugli, with a bit priced at 0.12 squared steps as
before. ColorVideoVDP does not change (+0.05%). That is adopted.

BD-rate against `meridian:best+search=0.05` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+search=0.05+again` | −0.4 [−0.7, −0.2] | −0.8 [−1.0, −0.6] | 0.1 [−0.4, 0.6] |
| `meridian:best+search=0.05+again+price=0.05` | −0.0 [−0.8, 0.9] | −1.4 [−1.9, −0.9] | 1.8 [0.0, 4.1] |
| `meridian:best+search=0.05+again+price=0.06` | −0.2 [−0.9, 0.5] | −1.4 [−1.9, −1.0] | 1.3 [−0.2, 3.3] |
| `meridian:best+search=0.05+again+price=0.08` | −0.4 [−0.9, 0.0] | −1.2 [−1.6, −0.9] | 0.5 [−0.5, 1.7] |

**It is a small gain for the time:** the encoder takes 1.7 times as long. The maintainer decides at Gate 2
whether to keep it.

A lower price does not help. At 0.05 to 0.08 Butteraugli gains more, up to 1.4%, but the other two do not.
The estimate of stage M2 was already good.

## What this cannot show

- Whether prices that follow the neighbours would choose better. The context of a count is taken as if the neighbours were alike.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1464`, 2.0 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
