# Experiment #1401: decoding TIFF strips straight into the page

**Result: `gamut-tiff` is now faster than the `tiff` crate on both of the issue's cases, and all four
points of the acceptance rule pass.**

- **16-bit uncompressed** pages decode 4 to 5 times faster: from 2.7 to 3.2 times the `tiff` crate's
  time to 0.62 to 0.66 times.
- **8-bit Deflate decoded to 16-bit samples** takes 36% to 41% less time: from 1.5 times the `tiff`
  crate's time to 0.88 to 0.96 times.
- **8-bit Deflate decoded to 8-bit samples did not get faster.** It was already within the limit at the
  base commit.

So the part of the issue's "8-bit Deflate" case that this fixes is the widening to 16-bit samples, which
is what rawshift asks for. Inflating the data takes as long as it did.

## The rule's four points

Ratios are gamut's time over the `tiff` crate's, on the same file.

| page | file written by | gamut | `tiff` | ratio | ratio before | limit |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 16-bit uncompressed | gamut | 0.112 ms | 0.179 ms | **0.62** | 2.68 | 1.10 |
| 16-bit uncompressed | `tiff` | 0.105 ms | 0.159 ms | **0.66** | 3.15 | 1.10 |
| 8-bit Deflate, to 8-bit | gamut | 10.285 ms | 10.800 ms | **0.95** | 0.95 | 1.10 |
| 8-bit Deflate, to 8-bit | `tiff` | 8.184 ms | 9.393 ms | **0.87** | 0.88 | 1.10 |
| 8-bit Deflate, to 16-bit | gamut | 10.440 ms | 10.885 ms | **0.96** | 1.50 | 1.10 |
| 8-bit Deflate, to 16-bit | `tiff` | 8.330 ms | 9.502 ms | **0.88** | 1.52 | 1.10 |

1. **Close to the `tiff` crate: pass**, as above.
2. **Widening is cheap: pass.** Decoding to 16-bit samples takes 1.015 and 1.018 times as long as
   decoding to 8-bit ones. It took 1.59 and 1.73 times as long before.
3. **Nothing gets slower: pass.** One gamut benchmark's median rose: 8-bit Deflate to 8-bit samples on
   gamut's own file, by 0.2%. Its rounds went both ways.
4. **The control holds: pass.** The `tiff` crate's medians moved by -0.7% to +1.8%, against a limit of 5%.

**One shift in the control is unexplained.** On the Deflate file the `tiff` crate wrote, that crate was
slower beside the new build in all ten rounds, by 1.5% to 8-bit samples and 1.8% to 16-bit. Its code is
the same in both builds. The shift is far smaller than the gains above.

## Acceptance rule

Issue #1401 is done when "benchmarks cover both cases and show them close to the `tiff` crate on the
same files". This rule was written before the deciding run. All times are medians over the run's
rounds, and each point holds for both files, the one gamut wrote and the one the `tiff` crate wrote.

1. **Close to the `tiff` crate:** gamut takes at most 1.10 times its time on
   - the 16-bit uncompressed page,
   - the 8-bit Deflate page decoded to 8-bit samples,
   - the 8-bit Deflate page decoded to 16-bit samples, where the `tiff` crate's caller widens them.
2. **Widening is cheap:** gamut decodes the 8-bit Deflate page to 16-bit samples in at most 1.10 times
   its time to 8-bit samples.
3. **Nothing gets slower:** no gamut benchmark in the run, LZW included, takes over 3% longer than at
   the base commit.
4. **The control holds:** the `tiff` crate is the same code in both variants. Where its time on a file
   moves by 5% or more between them, that file's before-and-after change is not claimed.

The first run the quiet rule accepts decides. Every full run is reported here, misses included, and so
is every case that gets slower.

## Every benchmark, before and after

Medians over ten rounds of 50 decodes each, 2026-12-26, on one machine, so read the ratios and changes
rather than the milliseconds. Data: `raw/` and `run.json`.

gamut:

| page | file written by | before | after | change | range over rounds |
| --- | --- | ---: | ---: | ---: | ---: |
| 16-bit uncompressed | gamut | 0.483 ms | 0.112 ms | -76.9% | -77.9% to -75.0% |
| 16-bit uncompressed | `tiff` | 0.498 ms | 0.105 ms | -79.0% | -79.6% to -77.5% |
| 8-bit Deflate, to 8-bit | gamut | 10.265 ms | 10.285 ms | +0.2% | -1.7% to +1.9% |
| 8-bit Deflate, to 8-bit | `tiff` | 8.190 ms | 8.184 ms | -0.1% | -0.3% to +0.9% |
| 8-bit Deflate, to 16-bit | gamut | 16.275 ms | 10.440 ms | -35.9% | -36.5% to -35.4% |
| 8-bit Deflate, to 16-bit | `tiff` | 14.170 ms | 8.330 ms | -41.2% | -41.4% to -40.9% |
| 16-bit LZW | gamut | 18.035 ms | 17.750 ms | -1.6% | -2.5% to -0.3% |
| 16-bit LZW | `tiff` | 18.080 ms | 17.660 ms | -2.3% | -3.0% to -0.3% |
| 8-bit LZW, 256×256 | gamut | 0.538 ms | 0.530 ms | -1.5% | -4.5% to +3.0% |

The `tiff` crate, the control:

| page | file written by | before | after | change | range over rounds |
| --- | --- | ---: | ---: | ---: | ---: |
| 16-bit uncompressed | gamut | 0.180 ms | 0.179 ms | -0.7% | -7.2% to +3.1% |
| 16-bit uncompressed | `tiff` | 0.158 ms | 0.159 ms | +0.3% | -7.9% to +12.1% |
| 8-bit Deflate, to 8-bit | gamut | 10.760 ms | 10.800 ms | +0.4% | -1.5% to +0.7% |
| 8-bit Deflate, to 8-bit | `tiff` | 9.255 ms | 9.393 ms | +1.5% | +0.2% to +2.4% |
| 8-bit Deflate, to 16-bit | gamut | 10.840 ms | 10.885 ms | +0.4% | -0.5% to +2.5% |
| 8-bit Deflate, to 16-bit | `tiff` | 9.334 ms | 9.502 ms | +1.8% | +1.3% to +2.8% |
| 16-bit LZW | gamut | 32.310 ms | 32.205 ms | -0.3% | -2.6% to +4.8% |
| 16-bit LZW | `tiff` | 32.300 ms | 32.385 ms | +0.3% | -3.5% to +3.6% |

This was the only full run, and the first one the quiet rule accepted. Other processes used at most 0.23
CPUs in any turn (`raw/quiet.csv`).

## Method

`experiments/1401/run.sh`, or `mise run experiment 1401`. It alternates two builds of
`crates/gamut-tiff/benches/codec.rs` for ten rounds: `head`, and `before`, which has the sources of
gamut-core, gamut-deflate and gamut-tiff from `82c7726d`. Every benchmark runs in its own process, for
50 decodes a round. The images are 1024×1024 RGB gradients under noise. gamut writes strips of at most
8 KiB, the `tiff` crate strips of about 1 MB.

The run is abandoned, with no timing printed, if other processes use more than 0.5 CPUs on average in
any turn.

To repeat it, in a clone of the default branch with the oracle submodules checked out
(`git submodule update --init --recursive`) and the build tools of `mise install`:

```bash
experiments/1401/run.sh --check  # proves it runs; records nothing
experiments/1401/run.sh          # about 4 minutes, on a quiet machine
```

`before` is always `82c7726d`, a commit of the default branch, and `head` is whatever is checked out. The
`git_sha` in `run.json` is a commit of the branch this was developed on, which a squash merge leaves
behind. What it measured is identified by content instead: `git rev-parse HEAD:PATH` prints these for the
same sources.

| path | object |
| --- | --- |
| `crates/gamut-core/src` | `17e66a72e9ca` |
| `crates/gamut-deflate/src` | `0f7786b5a19d` |
| `crates/gamut-tiff/src` | `59516e21a771` |
| `crates/gamut-tiff/benches/codec.rs` | `74f4184d956a` |

## Seen before the rule was written

These runs cannot decide anything: the machine was busy (load averages of 7 to 9), and there was no run
of the base commit to compare with. They did inform the 1.10 in the rule. Medians from
`cargo bench -p gamut-tiff --bench codec`, all decoders in one process:

| page | file written by | gamut | `tiff` 0.11.3 |
| --- | --- | ---: | ---: |
| 16-bit uncompressed | gamut | 0.116 ms | 0.175 ms |
| 16-bit uncompressed | `tiff` | 0.106 ms | 0.149 ms |
| 8-bit Deflate, to 8-bit | gamut | 10.36 ms | 10.80 ms |
| 8-bit Deflate, to 8-bit | `tiff` | 8.19 ms | 9.41 ms |
| 8-bit Deflate, to 16-bit | gamut | 10.53 ms | 10.99 ms |
| 8-bit Deflate, to 16-bit | `tiff` | 8.34 ms | 9.54 ms |

`run.sh --check` was also run twice, on a busier machine. It takes one decode per benchmark, to prove
that the script works, and its times were seen while checking that they were read correctly. They
swung too much to mean anything: the `tiff` crate's own times moved by up to 58% between variants.
