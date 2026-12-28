# Experiment #1454: transforms of up to 16 x 16 and 32 x 32 pixels on photographs

**Result: adopted.** Choosing among transforms of up to 32 × 32 pixels makes the files 7.9% smaller at equal
SSIMULACRA 2, 9.4% at equal Butteraugli and 15.5% at equal ColorVideoVDP, with a bit priced at 0.12 squared
steps. That is adopted.

BD-rate against `meridian:edge=3/4+chroma=search` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:edge=3/4+chroma=search+longest=2` | −7.2 [−8.6, −5.9] | −8.1 [−10.3, −6.0] | −11.3 [−14.0, −8.7] |
| `meridian:edge=3/4+chroma=search+longest=4` | −7.9 [−9.8, −6.1] | −9.4 [−12.4, −6.5] | −15.5 [−19.2, −11.8] |
| `meridian:edge=3/4+chroma=search+longest=4+price=0.03` | −6.2 [−8.4, −4.1] | −9.2 [−12.4, −6.3] | −12.0 [−16.1, −8.2] |
| `meridian:edge=3/4+chroma=search+longest=4+price=0.06` | −7.8 [−9.7, −6.1] | −10.1 [−13.0, −7.4] | −14.4 [−18.1, −10.8] |

Up to 16 × 16 gets 7.2, 8.1 and 11.3%, so most of the gain is there by two of the metrics. The price hardly
matters between 0.06 and 0.12, and 0.12 is also what theory gives for a uniform quantiser: error falls by 6
decibels for a bit, which is 0.1155 squared steps.

## What this cannot show

- How good the estimate of the bits is. It gives a coefficient 3.5 bits and 1.5 more for each doubling, numbers that were not fitted. Real prices from the entropy coder are a question for stage M3.
- 64 × 64 and the small transforms of 8 × 8 pixels are stage M3's too.
- One image gained almost nothing (0.2%) by SSIMULACRA 2.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1454`, 0.6 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
