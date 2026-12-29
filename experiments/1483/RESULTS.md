# Experiment #1483: whether the fitted constants hold on the held-out photographs

**Result: adopted.** On photographs that chose nothing, Meridian's files are smaller than those of libjxl
effort 7 at equal score by all three metrics, in every colour space, depth and size: 18 to 23% by SSIMULACRA 2,
6 to 9% by Butteraugli and 21 to 27% by ColorVideoVDP. The bar is met in every row.

BD-rate against libjxl effort 7 in percent, with the 95% interval; less is better:

| space | bits | size | photographs | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| sRGB | 8 | 2048 | 16 | −17.9 [−20.7, −15.1] | −6.5 [−8.3, −4.5] | −21.4 [−24.0, −19.2] |
| sRGB | 8 | full | 16 | −22.0 [−24.0, −20.0] | −9.4 [−11.8, −6.9] | −23.4 [−26.4, −20.7] |
| Display P3 | 8 | 2048 | 10 | −22.7 [−27.0, −18.6] | −7.1 [−8.5, −5.4] | −26.9 [−30.8, −22.8] |
| Display P3 | 16 | 2048 | 10 | −22.6 [−27.0, −18.2] | −6.8 [−8.4, −5.1] | −26.8 [−30.8, −22.7] |
| Adobe RGB | 8 | 2048 | 7 | −22.8 [−27.8, −17.6] | −6.1 [−8.0, −4.4] | −25.3 [−29.4, −20.8] |
| Adobe RGB | 16 | 2048 | 7 | −22.7 [−27.8, −17.6] | −5.8 [−8.0, −3.7] | −25.3 [−29.5, −20.8] |

Before the fit the Butteraugli guard failed in five of these six rows (experiment 1477). Single photographs can
still be larger by it: `3041-pier-dusk` is, by 2.5% at 2048 pixels and 0.9% at full size.

**jixel is still ahead in sRGB**, as on the tuning photographs. This does not decide. Meridian against
`jixel-slow`, from the same encodes at 2048 pixels:

| | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `meridian` | 2.1 [1.1, 3.1] | 2.8 [1.3, 4.3] | −1.3 [−2.9, 0.3] |

## What this cannot show

- **Whether it looks better.** No person has compared the pictures.
- **Skin.** No photograph shows any close up.
- **Seven photographs in Adobe RGB** are few, and all seven are among the ten in Display P3.
- **The wider spaces at full size.** They were coded at 2048 pixels only.
- **Time.** `cpu_ms` and `cpu_ratio` are no timing: other work shared the machine.

## Method

The held-out photographs of #1440 in sRGB. In Display P3 the ten of #1447's wide set, and in Adobe RGB the
seven of those with 1% of their pixels halfway to its edge. All were coded by one thread at distances 0.5,
0.75, 1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=4
mise run experiment 1483`, about 2.5 CPU-hours, by an estimate for the scoring. For the second table,
`meridian-lab compare --anchor jixel-slow` on those rows of `raw/rd.csv`.

The run was stopped for want of memory and went on several times, and an earlier one was dropped for a fix to
the encoder. No score was looked at before all 148 encodes were done.
