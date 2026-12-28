# Experiment #1451: the edge-preserving filter at 0 to 3 passes

**Result: adopted.** Three passes at strength 4 make the files 2.3% smaller at equal SSIMULACRA 2, 2.4% at
equal Butteraugli and 1.0% at equal ColorVideoVDP. Every arm passes, and this one has the lowest primary
mean.

BD-rate against `meridian:plain` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:edge=1/2` | −0.2 [−0.3, −0.2] | −0.1 [−0.2, −0.1] | −0.1 [−0.2, −0.1] |
| `meridian:edge=1/4` | −1.4 [−1.8, −1.0] | −1.4 [−1.7, −1.0] | −0.8 [−1.0, −0.5] |
| `meridian:edge=2/4` | −1.8 [−2.3, −1.3] | −1.5 [−1.9, −1.1] | −1.0 [−1.3, −0.6] |
| `meridian:edge=3/4` | −2.3 [−3.1, −1.6] | −2.4 [−2.9, −1.8] | −0.9 [−1.6, −0.4] |

The filter takes no bits: it acts on the decoded picture, by the quantiser of each block. More passes and
more strength both helped, so the best strength may lie above 4, the highest tried. libjxl makes at most two
passes at these distances.

## What this cannot show

- Whether a strength chosen for each block does better. All blocks had the same.
- What three passes cost the decoder in time.
- The race car, the image with the most hard edges, gets no gain at three passes, and 1.0% larger by ColorVideoVDP.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1451`, 0.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
