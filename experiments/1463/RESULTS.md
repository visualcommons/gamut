# Experiment #1463: coefficients chosen at the entropy coder's prices

**Result: adopted.** Choosing each coefficient by its error plus the price of its bits makes the files 2.1%
smaller at equal SSIMULACRA 2 and 2.5% at equal Butteraugli, with a bit priced at 0.05 squared steps.
ColorVideoVDP loses 0.65%, within the bar. That is adopted.

BD-rate against `meridian` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+search=0.02` | −0.8 [−1.0, −0.5] | −0.8 [−1.1, −0.7] | −0.2 [−0.4, −0.0] |
| `meridian:best+search=0.03` | −1.4 [−1.7, −1.1] | −1.5 [−1.8, −1.2] | −0.1 [−0.5, 0.2] |
| `meridian:best+search=0.04` | −1.8 [−2.2, −1.4] | −2.1 [−2.5, −1.8] | 0.1 [−0.4, 0.7] |
| `meridian:best+search=0.05` | −2.1 [−2.5, −1.6] | −2.5 [−3.0, −2.0] | 0.7 [−0.1, 1.5] |
| `meridian:best+search=0.07` | −2.2 [−2.8, −1.8] | −2.8 [−3.5, −1.9] | 2.2 [0.9, 3.6] |

The price is a trade between metrics. At 0.07 a little more is saved by the first two, 2.2 and 2.8%, but
ColorVideoVDP loses 2.2%, which is over the bar. That is what the hypothesis expected: a high price wipes
out faint texture. Squared error alone would put the price near 0.12, far above what any of the three
metrics likes.

## What this cannot show

- Whether another price is better for X or B, or in smooth blocks: one price serves all.
- Whether more passes would help. The prices are those of plain rounding, and are not updated after the search.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1463`, 1.1 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
