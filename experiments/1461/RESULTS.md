# Experiment #1461: the finished stage M2 against libjxl, with the filters tried again

**Result: rejected.** The finished stage beats libjxl effort 7 on the tuning photographs: its files are 5.0%
smaller at equal SSIMULACRA 2 (95% interval −5.9 to −4.0%), where the bar was to be no more than 10% larger.
They are 18.6% smaller at equal ColorVideoVDP, and 3.3% larger at equal Butteraugli (1.9 to 4.8%). None of
the filter settings tried is adopted: the edge-preserving filter stays at 3 passes and strength 4, and
Gaborish stays off.

BD-rate against `meridian:edge=3/4+chroma=search+longest=4+orders` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `libjxl-e7` | 5.3 [4.3, 6.4] | −3.1 [−4.5, −1.8] | 24.1 [19.3, 30.1] |
| `meridian:edge=3/5+chroma=search+longest=4+orders` | 0.5 [0.3, 0.7] | −0.4 [−0.8, −0.1] | 0.9 [0.5, 1.4] |
| `meridian:edge=3/7+chroma=search+longest=4+orders` | 2.9 [2.2, 3.6] | 0.2 [−0.8, 1.3] | 3.9 [2.4, 5.5] |
| `meridian:smoothing+edge=3/4+chroma=search+longest=4+orders` | 4.9 [3.9, 6.0] | −4.2 [−5.5, −2.6] | 16.1 [13.2, 19.5] |

| Against libjxl effort 7 | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
|---|---|---|---|
| The finished stage | −5.0% | +3.3% | −18.6% |
| With Gaborish | −1.1% | −0.7% | −6.2% |
| Filter at strength 5 | −4.5% | +2.9% | −17.8% |
| Filter at strength 7 | −2.1% | +3.4% | −15.1% |

## What it means for the next stages

- **Butteraugli is over the guard.** The project's success needs each guard at +1% or less against libjxl. This stage's bar does not include them, but +3.3% would fail the final one, so stage M3 has to bring it down.
- **Gaborish trades one metric for the others.** It gains 4.2% by Butteraugli and costs 4.9% by SSIMULACRA 2 and 16% by ColorVideoVDP. The rule on the primary metric decides against it.

## What this cannot show

- How it does on photographs that chose nothing. These 24 chose every setting, so this result flatters Meridian; the held-out set is what counts.
- That it looks better. libjxl is tuned with Butteraugli, and Meridian's settings were chosen by SSIMULACRA 2, so each does best by its own metric. No person has compared the pictures.
- Anything about full-size pictures, or about images other than photographs.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1461`, 0.9 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
