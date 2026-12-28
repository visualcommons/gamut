# Experiment #1472: the finished stage M3 against libjxl

**Result: adopted.** Stage M3 passes: at equal SSIMULACRA 2 its files are 10.7% smaller than those of libjxl
effort 7 on the tuning photographs (95% interval −12.0 to −9.5%), where stage M2's were 5.0% smaller. Both
guards hold now: Butteraugli is level (−0.1%), and by ColorVideoVDP the files are 18.1% smaller.

BD-rate against `libjxl-e7` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `libjxl-e9` | −3.1 [−3.9, −2.5] | −3.1 [−3.6, −2.6] | −2.0 [−3.1, −1.2] |
| `meridian` | −10.7 [−12.0, −9.5] | −0.1 [−1.4, 1.2] | −18.1 [−21.5, −15.4] |

libjxl's own effort 9 gains 3.1% over effort 7, for 5 times its CPU time. Meridian took 3.7 times as much,
on a machine that was busy, so that is a rough figure.

By Butteraugli the interval still includes +1.2%, so on other photographs this guard may not hold.

## What this cannot show

- Photographs that did not choose the settings. The held-out ones get their one look next.
- Full-size images, Display P3 and Adobe RGB.
- Whether it looks better. No person has compared the pictures.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1472`, 0.9 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
