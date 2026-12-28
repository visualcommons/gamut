# Experiment #1473: feedback from Butteraugli on the quantisation of each block

**Result: rejected.** The gain is in the metric that drives the feedback, and in no other. One
round to the power of 0.2 makes files 1.4% smaller at equal Butteraugli, but by SSIMULACRA 2 the 0.1% is
within the noise (−0.4 to +0.2%), and by ColorVideoVDP they are 0.2% larger. The stronger setting gains 2.3%
by Butteraugli and loses 0.6 and 1.6% by the others.

BD-rate against `meridian:best` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:best+feedback=1/0.2` | −0.1 [−0.4, 0.2] | −1.4 [−1.8, −1.0] | 0.2 [−0.5, 0.8] |
| `meridian:best+feedback=2/0.1` | −0.1 [−0.4, 0.2] | −1.4 [−1.8, −1.0] | 0.2 [−0.4, 0.8] |
| `meridian:best+feedback=2/0.3` | 0.6 [−0.1, 1.4] | −2.3 [−3.1, −1.5] | 1.6 [0.2, 3.1] |

It also takes 2 to 3 times the encoder's CPU time, as another program computes Butteraugli's map in each
round.

So stage M4 adds nothing, and Meridian keeps quantising all blocks alike.

## What this cannot show

- **Whether people would prefer it.** The three metrics disagree, and only viewers can say which is right. Were it Butteraugli, one round to the power of 0.2 would be worth having.
- Feedback from another metric than Butteraugli, whose map for each block is the only one that was at hand.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1473`, 1.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
