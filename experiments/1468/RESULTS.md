# Experiment #1468: the balance of LF, X and B

**Result: adopted.** An LF image quantised 1.4 times finer makes the files 2.7% smaller at equal SSIMULACRA
2. The guards hold: Butteraugli +0.8% and ColorVideoVDP +0.5%. That is adopted, with the usual balance of X
and B.

BD-rate against `meridian:best+search=0.05+again` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+search=0.05+again+lf=1.2` | −1.7 [−2.0, −1.5] | 0.3 [0.2, 0.4] | 0.1 [−0.3, 0.4] |
| `meridian:best+search=0.05+again+lf=1.4` | −2.7 [−3.1, −2.4] | 0.8 [0.6, 1.0] | 0.5 [−0.1, 1.0] |
| `meridian:best+search=0.05+again+lf=1.4+b=1` | −2.8 [−3.3, −2.3] | −0.2 [−0.6, 0.0] | 3.5 [1.7, 5.5] |
| `meridian:best+search=0.05+again+lf=1.4+x=2` | −2.9 [−3.5, −2.4] | −0.3 [−0.6, 0.0] | 4.9 [2.9, 7.0] |
| `meridian:best+search=0.05+again+lf=1.8` | −3.2 [−3.7, −2.8] | 2.0 [1.7, 2.4] | 1.8 [1.0, 2.4] |
| `meridian:best+search=0.05+again+lf=1.8+x=2+b=1` | −3.3 [−4.2, −2.5] | −0.1 [−0.7, 0.4] | 8.0 [5.4, 10.5] |

**It favours the primary metric.** The other two get slightly worse, within what the plan allows. At 1.8
times finer SSIMULACRA 2 gains more, 3.2%, but Butteraugli loses 2.0%, which is over the bar.

Coarser X or B costs 3 to 8% by ColorVideoVDP, which weighs colour most. Neither passes.

## What this cannot show

- Whether an eye agrees with SSIMULACRA 2 here. It works at several scales, and an LF image is most of what it sees at the coarser ones.
- Whether the best balance changes with the distance. One was chosen for all five.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1468`, 1.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
