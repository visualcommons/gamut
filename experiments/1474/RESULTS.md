# Experiment #1474: stage M3 on the held-out photographs

**Result: adopted.** The gain holds on photographs that chose nothing: at equal SSIMULACRA 2 the files are
10.9% smaller than those of libjxl effort 7 (95% interval −13.2 to −9.0%), and 17.4% smaller at equal
ColorVideoVDP. By Butteraugli they are 1.6% larger, where stage M2's were 4.7% larger.

BD-rate against `libjxl-e7` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian` | −10.9 [−13.2, −9.0] | 1.6 [−0.5, 4.0] | −17.4 [−20.5, −14.3] |

**The finished encoder would not pass on this.** The design allows a mean of +1% by Butteraugli, and this is
+1.6% (−0.5 to +4.0%). On the tuning photographs it was −0.1%.

This is the one look that stage M3 gets at these photographs, and nothing was changed after it.

## What this cannot show

- Full-size images, Display P3 and Adobe RGB.
- Whether it looks better. libjxl is itself tuned with Butteraugli, and Meridian's settings were chosen by SSIMULACRA 2, so each metric favours one side. Only people comparing pictures can settle that.

## Method

The 16 held-out photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1474`, 0.2 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
