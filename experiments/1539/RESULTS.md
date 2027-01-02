# Experiment #1539: why Meridian's search for coefficients loses to fixed thresholds

**Result: rejected, by one guard.** With an error that leaves nothing of a coefficient counted for more
(`zeroed` at 0.5), files are 0.6% smaller by SSIMULACRA 2 and 1.6% by ColorVideoVDP, but 1.2% larger by
Butteraugli, where the bar allows 1%. The cause was found all the same: the search is then better than the
thresholds, so it lost by its constants. With halved blocks and a filter that reaches further, all three metrics
gain, 1.7, 1.5 and 2.7%. Nothing that ships changes.

BD-rate against `meridian:best`, the settings that ship, in percent, with the 95% interval; less is better. The mean is
half of the first, 35% of the second and 15% of the third. `T` stands for
`rounding=0.52/0.75/0.05/0.45`, the thresholds of experiment 1484.

On `small`, 22 photographs of 512 pixels that chose neither the constant nor the thresholds:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP | mean |
| --- | ---: | ---: | ---: | ---: |
| `meridian:best+zeroed=0.5` | −0.6 [−1.0, −0.2] | 1.2 [0.8, 1.7] | −1.6 [−2.3, −0.9] | −0.1 |
| `meridian:best+T` | −0.2 [−0.5, 0.0] | 0.9 [0.6, 1.3] | −0.4 [−0.8, 0.1] | 0.2 |
| `meridian:best+small+reach=1.4` | −0.7 [−1.3, −0.2] | −1.9 [−2.8, −1.2] | −0.9 [−1.8, −0.1] | −1.2 |
| `meridian:best+small+reach=1.4+zeroed=0.5` | −1.7 [−2.5, −1.0] | −1.5 [−2.4, −0.6] | −2.7 [−4.2, −1.4] | −1.8 |
| `meridian:best+small+reach=1.4+T` | −1.2 [−2.0, −0.5] | −1.1 [−1.9, −0.2] | −2.1 [−3.3, −1.0] | −1.3 |
| `meridian:best+small+reach=1.4+format` | 0.6 [−0.1, 1.3] | −1.7 [−2.9, −0.7] | −0.5 [−1.5, 0.7] | −0.4 |
| `meridian:best+small+reach=1.4+format+T` | −0.3 [−1.3, 0.7] | −0.7 [−1.9, 0.5] | −3.8 [−5.0, −2.5] | −1.0 |
| `meridian:best+small+reach=1.4+b=3+zeroed=0.5` | −2.2 [−3.0, −1.3] | −0.7 [−1.5, 0.1] | −4.0 [−6.3, −1.8] | −1.9 |
| `jixel-slow` | −6.1 [−7.5, −4.7] | −6.9 [−9.0, −4.9] | −5.8 [−8.2, −3.6] | −6.3 |

On `large`, 5 photographs at 2048 pixels, which decide nothing:

| arm | SSIMULACRA 2 | Butteraugli | ColorVideoVDP | mean |
| --- | ---: | ---: | ---: | ---: |
| `meridian:best+zeroed=0.5` | −0.4 [−0.9, 0.3] | −0.2 [−1.3, 1.0] | −1.3 [−2.1, −0.5] | −0.4 |
| `meridian:best+T` | 0.6 [0.1, 1.2] | 0.9 [0.5, 1.4] | 0.5 [−0.3, 1.3] | 0.7 |
| `meridian:best+small+reach=1.4` | −0.1 [−0.5, 0.5] | −0.7 [−1.2, −0.3] | 0.2 [−0.5, 1.1] | −0.3 |
| `meridian:best+small+reach=1.4+zeroed=0.5` | −0.7 [−1.2, 0.0] | −1.5 [−2.3, −0.5] | −1.3 [−2.6, 0.2] | −1.0 |
| `meridian:best+small+reach=1.4+T` | 0.5 [−0.2, 1.3] | 0.1 [−0.4, 0.7] | 0.4 [−0.3, 1.3] | 0.4 |
| `meridian:best+small+reach=1.4+format` | 1.2 [0.8, 1.9] | −0.4 [−1.1, 0.4] | 0.5 [−0.9, 1.9] | 0.6 |
| `meridian:best+small+reach=1.4+format+T` | 2.1 [1.0, 3.1] | 0.4 [−0.6, 1.5] | 0.0 [−2.4, 2.4] | 1.2 |
| `meridian:best+small+reach=1.4+b=3+zeroed=0.5` | −0.4 [−1.1, 0.5] | −0.6 [−1.5, 0.7] | −0.8 [−2.3, 0.8] | −0.5 |
| `jixel-slow` | −2.8 [−4.0, −1.4] | −4.3 [−6.4, −1.8] | −0.4 [−5.0, 4.4] | −3.0 |

- **The thresholds do not hold at this size.** They lose by all three metrics, by 0.5 to 0.9%, and the format's tables
  lose more by SSIMULACRA 2. As far as five can tell, what experiment 1484 saw
  belongs to small photographs.
- **The dearer zero does.** It gains by all three, alone and with halved blocks and the longer reach. With so few
  photographs half of the six intervals hold 0.

## The bar

| Bar, on `small` | Result |
| --- | --- |
| The interval by SSIMULACRA 2 for `zeroed=0.5` lies below 0% | Met: −1.0 to −0.2% |
| Neither guard is worse by more than 1% | **Not met:** Butteraugli 1.2% |
| The mean of the metrics is lower than with the thresholds | Met, twice: −0.1 against 0.2%, and −1.8 against −1.3% with halved blocks and the longer reach |

## Why the search lost

- **It gave up coefficients too easily.** The fit had made an error that leaves nothing of a coefficient count 0.79
  times as much as one that makes it larger. At distance 1, on the other 23 photographs, the search left 7% fewer
  of Y's coefficients other than 0 than at `zeroed` 0.5, 1.24 against 1.33 million, and 10% fewer of 1. What goes is
  faint texture, which SSIMULACRA 2 and ColorVideoVDP miss and Butteraugli hardly does.
- **The thresholds differ in another way.** They keep larger coefficients large, since they round up from 0.45 of a step,
  and drop more of the lone ones at high frequencies.
- **No other constant did better alone.** In pilots a lower price of bits or a dearer shrinking gained a little less, or
  cost more by Butteraugli. They all keep more coefficients.
- **The format's tables are no better than the fitted ones,** with the search or with the thresholds. What experiment
  1484 saw was mostly the thresholds.
- **It is a trade.** On small photographs more texture costs Butteraugli 0.4 to 1.2%. The halved blocks and the longer reach pay for it.

Pilots on the other 23 photographs, at distances 0.5, 1 and 2, against `meridian:best+small+reach=1.4`, in percent:

| Change | Mean | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: | ---: |
| `zeroed=0.3` | −0.6 | −0.8 | −0.1 | −1.1 |
| **`zeroed=0.5`** | −0.7 | −1.1 | 0.1 | −1.5 |
| `zeroed=0.8` | −0.5 | −1.0 | 0.7 | −1.7 |
| `shrunk=0+zeroed=0` | −0.5 | −0.7 | 0.1 | −1.2 |
| `shrunk=0.3+zeroed=0` | −0.5 | −1.0 | 0.5 | −1.4 |
| `search=0.045`, a bit 0.7 times as dear | −0.5 | −0.7 | 0.1 | −0.9 |
| `search=0.03` | −0.6 | −1.0 | 0.3 | −1.5 |
| The thresholds | −0.1 | −0.7 | 0.9 | −0.5 |
| The thresholds, with larger ones to the nearest | −0.1 | −0.3 | 0.4 | −0.2 |

Pilots after the run, on the same 23 photographs and against `meridian:best`. They did not decide anything:

| Change | Mean | SSIMULACRA 2 | Butteraugli | ColorVideoVDP |
| --- | ---: | ---: | ---: | ---: |
| `zeroed=0.15` | −0.3 | −0.4 | 0.1 | −0.7 |
| `zeroed=0.3` | −0.4 | −0.7 | 0.4 | −1.0 |
| `zeroed=0.5` | −0.2 | −0.7 | 0.9 | −1.2 |
| `reach=1.4` | −0.3 | 0.1 | −1.2 | 0.4 |
| `reach=1.4+zeroed=0.5` | −0.9 | −0.9 | −0.8 | −1.0 |

So alone a smaller value is better, and the longer reach by itself is enough to pay for 0.5. 0.5 was chosen with the
other two settings on.

## What `jixel`'s division does

Experiment 1484's `raw/parts.csv` has the answer in part. At distance 1, 16 × 16, 32 × 32 and 32 × 8 cover 41% of `jixel`'s
blocks and 1.6% of Meridian's, which the fit had made too dear. Bringing them back is no quick fix. Pilots on the same
23 photographs, against `meridian:best+small+reach=1.4+zeroed=0.5`, by the mean of the metrics, in percent:

| Size | Cost as without the fit | And the format's table |
| --- | ---: | ---: |
| 16 × 16 | 0.5 | 1.5 |
| 32 × 32 | 1.2 | 1.6 |
| 32 × 8 | 0.2 | 0.2 |
| All three | | 1.0 |

So they need tables fitted together with the others, as the issue expected.

## What this cannot show

- **Enough photographs at 2048 pixels.** raw.pixls.us answered nothing on 2027-01-02, neither page nor file, so the 24
  photographs that decide defaults could not be had. Five are too few, two of them are mostly out of focus, and they
  were chosen for their file formats. #1542 has what waits.
- **Photographs new to all of it.** `small` had chosen no constant here, but the table of the halved blocks was fitted on
  these photographs in experiment 1484, so the arms with `small` look better than they are. A pilot with the thresholds
  had also seen them.

## Method

8-bit sRGB, coded by one thread and decoded by libjxl, at distances 0.5, 0.75, 1, 1.4 and 2. The interval is a paired
bootstrap over images. `EXPERIMENT_JOBS=7 experiments/1539/run.sh`, about 1 CPU-hour. `cpu_ms` and `cpu_ratio` are no
timing: other work shared the machine. darktable needed `libfribidi.so.0`, which its AppImage does not bring; it came
from Fedora's package fribidi 1.0.18. The pilots used `meridian-lab serve` and have no raw rows.
