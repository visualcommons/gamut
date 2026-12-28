# Experiment #1462: stage M2 on the held-out photographs

**Result: adopted.** On 16 photographs that chose nothing, the files of stage M2 are 5.0% smaller than
libjxl effort 7's at equal SSIMULACRA 2 (95% interval −7.4 to −3.0%), the same as on the tuning set. They
are 18.4% smaller at equal ColorVideoVDP (−21.6 to −15.3%) and 4.7% larger at equal Butteraugli (2.4 to
7.2%). The stage's bar and the hypothesis both hold.

BD-rate against `libjxl-e7` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian` | −5.0 [−7.4, −3.0] | 4.7 [2.4, 7.2] | −18.4 [−21.6, −15.3] |

The gain is not spread evenly. The median is 4.1%, and the tulips alone gain 18.7%; one photograph is 1.8%
larger.

**Butteraugli is still over the guard** that the finished encoder has to meet, +1% against libjxl, as it was
on the tuning set. The worst is the pier at dusk, at 15.3%.

## A slip in the plan

The plan says 15 held-out images, and there are 16. It is left as it was, since the run is tied to the
plan's digest. All 16 were measured.

## What this cannot show

- That it looks better: these are three metrics, two of which prefer Meridian and one libjxl. No person has compared the pictures.
- Anything about Display P3 or Adobe RGB, full-size pictures, or skin, which the set lacks.

## Method

The 16 held-out photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1462`, 0.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
