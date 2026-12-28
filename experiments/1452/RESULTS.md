# Experiment #1452: which masking model sets the quantisation of each block

**Result: rejected.** No model beats flat quantisation by SSIMULACRA 2: libjxl's makes the files 3.5%
larger, and a power of contrast 0.7 to 2.8%, whether busy blocks get coarser or finer. Every block keeps the
same quantiser.

BD-rate against `meridian:edge=3/4` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian:edge=3/4+masking=-0.1` | 2.8 [2.4, 3.3] | 3.4 [2.7, 4.1] | 3.2 [2.4, 4.1] |
| `meridian:edge=3/4+masking=0.1` | 0.7 [0.2, 1.3] | 0.3 [−0.1, 0.8] | 0.6 [0.2, 0.9] |
| `meridian:edge=3/4+masking=0.2` | 1.6 [0.7, 2.6] | 1.1 [0.3, 2.0] | 1.1 [0.1, 2.1] |
| `meridian:edge=3/4+masking=libjxl` | 3.5 [2.2, 5.0] | 2.7 [1.5, 3.7] | 3.7 [1.7, 5.6] |

Being coarser and being finer in busy blocks both lose, so flat is close to the best that a power of
contrast can do here, and not only a default nobody moved. No model wins by Butteraugli or ColorVideoVDP
either.

libjxl's model changes the sizes at a distance most, and helps some images: by ColorVideoVDP the matterhorn
gets 9.0% smaller. A choice for each image, or one that measures the error it makes, is a question for stage
M4.

## What this cannot show

- The model of libjxl was fitted together with its Gaborish filter, larger transforms and rounding, and its later search, none of which are on here. This does not say that libjxl would do better without it.
- Metrics may undervalue masking. Nobody has looked at the pictures side by side.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=7 mise
run experiment 1452`, 0.4 CPU-hours. `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.
