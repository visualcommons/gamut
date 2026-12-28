# Experiment #1475: what each of Meridian's techniques saves and what it costs

**Result: rejected.** One technique does not earn its place: the edge-preserving filter. Without it files are
0.4% smaller by SSIMULACRA 2 (0.1 to 0.6%) and 1.0% smaller by ColorVideoVDP, and larger only by
Butteraugli, by 0.7%. In stage M2 it saved 2.3%; with what came later it no longer does. It costs the encoder
nothing, but it is why a file takes 1.66 times as long to decode as effort 7's, against 0.73 times without
it.

BD-rate against `meridian` in percent, with the 95% interval; less is better:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: |
| `jixel-slow` | −8.8 [−10.5, −7.2] | −9.9 [−11.6, −8.3] | −2.1 [−6.5, 2.1] |
| `libjxl-e5` | 11.8 [10.2, 13.6] | 0.4 [−1.0, 1.7] | 23.2 [17.9, 29.9] |
| `libjxl-e7` | 12.1 [10.6, 13.8] | 0.2 [−1.1, 1.6] | 23.5 [18.4, 29.9] |
| `libjxl-e9` | 8.5 [7.0, 10.1] | −2.9 [−4.4, −1.4] | 20.4 [16.5, 25.1] |
| `meridian:best+edge=0/1` | −0.4 [−0.6, −0.1] | 0.7 [0.3, 1.0] | −1.0 [−1.6, −0.5] |
| `meridian:best+lf=1` | 2.9 [2.5, 3.3] | −0.8 [−0.9, −0.6] | −0.5 [−1.0, 0.2] |
| `meridian:best+longest=1` | 12.7 [9.8, 16.0] | 15.1 [10.8, 19.8] | 20.8 [15.5, 26.3] |
| `meridian:best+longest=2` | 0.9 [0.0, 1.9] | 1.8 [0.5, 3.2] | 5.2 [3.4, 7.1] |
| `meridian:best+no-again` | 0.4 [0.2, 0.8] | 0.8 [0.6, 1.0] | −0.1 [−0.6, 0.4] |
| `meridian:best+no-chroma` | 2.5 [1.8, 3.2] | 1.5 [1.1, 1.9] | 3.0 [2.0, 3.9] |
| `meridian:best+no-orders` | 1.2 [0.8, 1.9] | 1.0 [0.6, 1.6] | 1.3 [0.9, 2.0] |
| `meridian:best+no-search` | 2.1 [1.6, 2.9] | 3.3 [2.7, 3.9] | −0.9 [−1.9, −0.0] |
| `meridian:best+no-weighted` | 0.7 [0.4, 1.1] | 0.7 [0.4, 1.0] | 0.8 [0.4, 1.1] |

Every other technique still makes files smaller, by 0.4 to 12.7%, and the encoder takes 2.05 times the CPU
time of effort 7, where 10 times is allowed.

**jixel is well ahead of Meridian.** At equal score its files are 8.8% smaller by SSIMULACRA 2 and 9.9% by
Butteraugli, for 1.8 times Meridian's time. By ColorVideoVDP the two are level.

## Time

The least of three runs at distance 1 on every third photograph, alone on a quiet machine, as a multiple of
libjxl effort 7's. Decoding is by libjxl:

| arm | coding | decoding |
| --- | ---: | ---: |
| `meridian` | 2.05 | 1.66 |
| `meridian:best+edge=0/1` | 2.05 | 0.73 |
| `meridian:best+no-chroma` | 1.91 | 1.66 |
| `meridian:best+longest=1` | 1.29 | 1.74 |
| `meridian:best+longest=2` | 1.62 | 1.67 |
| `meridian:best+no-orders` | 1.95 | 1.67 |
| `meridian:best+no-search` | 0.79 | 1.70 |
| `meridian:best+no-again` | 1.44 | 1.68 |
| `meridian:best+lf=1` | 2.05 | 1.67 |
| `meridian:best+no-weighted` | 2.04 | 1.69 |
| `libjxl-e5` | 0.52 | 1.09 |
| `libjxl-e7` | 1.00 | 1.00 |
| `libjxl-e9` | 5.95 | 1.06 |
| `jixel-slow` | 3.71 | 0.99 |

## What this cannot show

- **Whether the filter looks better.** It smooths ringing, and only Butteraugli rewards that here.
- Full-size images, wide colour and distances outside 0.5 to 2.

## Method

The 24 tuning photographs of #1440 at 2048 pixels in 8-bit sRGB, coded by one thread at distances 0.5, 0.75,
1, 1.4 and 2 and decoded by libjxl. The interval is a paired bootstrap over images. `EXPERIMENT_JOBS=6 mise
run experiment 1475`, 2.3 CPU-hours. `cpu_ms` in `raw/rd.csv` and
`cpu_ratio` are no timing: other work shared the machine. `raw/time.csv` is.
