# Meridian: design

What Meridian will be, what will be tried, and what each trial has to show. [`STATUS.md`](STATUS.md) says how
far it has come.

Section numbers are those of *The JPEG XL Image Coding System* ([arXiv:2506.05987][paper]). A claim enters
this design only from the standard, the reference source, a published paper, or an experiment recorded in
[`experiments/`](../../experiments). Blog posts and project READMEs are leads to test. The sources, and how
each was checked, are in [`references/jxl`](../../references/jxl/README.md).

[paper]: https://arxiv.org/abs/2506.05987

## Goal

The fewest bytes at equal perceptual quality, for photographs from cameras, against libjxl 0.13.0 at effort
7, in up to ten times its CPU time on one core. Whether that much time is practical is decided at the end, on
evidence.

## Where it plugs in

`MeridianEncoder` implements `gamut_jxl::JxlCodestreamEncoder` and is added with `JxlEncoder::with_backend`.
It uses what already exists once:

| Part | From |
| --- | --- |
| Container, level, Exif, XMP | `gamut-jxl`, around any backend's codestream (#1405) |
| Pixel format, size and colour of the request | `JxlEncodeRequest` (#1438) |
| Image header, table of contents, Modular sub-streams | `gamut_jxl::codestream` (#1439) |
| Bit writer, clustering, rANS | `gamut_bitstream::jxl` (#1439) |

It is written from the format's description, with libjxl as the reference, and is not a port of another
encoder. Code derived from libjxl keeps its BSD notice and cites the file and the tag.

## Pipeline

1. **Linear light, then XYB.** From the source's own primaries and curve.
2. **Inverse Gaborish.** A sharpening that the decoder's 3 × 3 blur undoes, which hides block edges (7.2.1).
3. **Adaptive quantisation.** A weight for each block (6.3.3, 6.4.5).
4. **Transform choice.** A segmentation into blocks that do not cross a 256 × 256 group (6.1, 6.3.2).
5. **Chroma from luma.** Two multipliers for each 64 × 64 area (6.3.1, 6.4.6).
6. **Quantisation** of the high-frequency coefficients (6.4.1).
7. **LF image.** The 1:8 image, as a Modular sub-stream (6.2). The high-frequency metadata is another (6.3).
8. **HF tokens.** A count of non-zero coefficients for each block and then the coefficients, in contexts from
   the block, the position and what is left (6.4.3, 6.4.4).
9. **ANS**, over clustered contexts.

The decoder's edge-preserving filter (7.2.2) is steered by the weights of step 3 and a sharpness map.

## Stages

| Stage | Content | Done when |
| --- | --- | --- |
| M1 | DCT8x8, flat quantisation, default contexts | Every stream decodes in libjxl and in jxl-rs |
| M2 | Gaborish, edge-preserving filter, adaptive quantisation, chroma from luma, transforms to 32x32, coefficient orders | BD-rate within 10% of libjxl effort 7, on the tuning set |
| M3 | Rate-distortion search | Beats effort 7, on the tuning set |
| M4 | Perceptual feedback on the quantisation field | It passes on metrics it was **not** driven by |
| M5 | Speed, then the practicality review | Gate 2 |
| M6 | Every constant adjustable, and fitted by search | It is smaller than M5 on whole photographs, and the gap to `jixel` is known part by part |

libjxl's effort 7 already has all of M2 as well as error diffusion and patches; effort 8 adds iterations on
Butteraugli ([effort levels][effort]). M2 was expected only to catch up. It passed effort 7 by SSIMULACRA 2 and
ColorVideoVDP, and is behind by Butteraugli (experiments 1461 and 1462). M3 is 10.7 to 10.9% smaller
by SSIMULACRA 2 and about level by Butteraugli (experiments 1472 and 1474).

[effort]: https://github.com/libjxl/libjxl/blob/v0.13.0/doc/encode_effort.md

## Experiments

One change each, in this order. The bar and the arms are written in the experiment's `record.pkl` before the
run. Each is a hypothesis; a rejected one is archived like the others. Sizes are by the primary metric.

| # | Stage | Question | Compared with | Result |
| --- | --- | --- | --- | --- |
| 1 | M2 | Does Gaborish, with its inverse, lower the rate at distances this low? | Off | No: 8.0% larger (1450), and 4.9% with the rest of M2 (1461) |
| 2 | M2 | Does the edge-preserving filter, and at how many iterations (0 to 3)? | Off | 3 passes, 2.3% smaller (1451) |
| 3 | M2 | Which masking model sets the adaptive quantisation weights best? | Flat weights | None: flat is best (1452) |
| 4 | M2 | Is a chroma-from-luma multiplier fitted by least squares good enough? | Off, and exhaustive search | No: search, 2.2% smaller, against 1.7% (1453) |
| 5 | M2 | What do 16x16 and 32x32 transforms save on photographs at high quality? | 8x8 only | 7.2% to 16x16, 7.9% to 32x32 (1454) |
| 6 | M2 | Do signalled coefficient orders pay for themselves? | The default order | Yes: 1.0% smaller (1455) |
| 7 | M3 | Is it better to choose coefficients at the real entropy coder's prices? | Plain rounding | Yes: 2.1% smaller (1463) |
| 8 | M3 | Is a merge search over blocks, at the same prices, better than a heuristic? | M2's choice | Yes, a little: 0.4% smaller, for 1.7 times the time (1464) |
| 9 | M3 | What does choosing the block context map and the clusters together save? | The default map | Nothing: 0.0 to 0.4% larger (1465) |
| 10 | M3 | Do 64x64 and the small 8 × 8 transforms (DCT4x4, DCT4x8, AFV) earn their search time? | Without each | No: 0.1% smaller, within the noise, for 1.25 to 1.6 times the time (1466) |
| 12 | M3 | Is another balance of the LF image, X and B better? | libjxl's | An LF image 1.4 times finer: 2.7% smaller (1468) |
| 13 | M3 | Does the weighted predictor suit the LF image better? | The clamped gradient | Yes: 0.7% smaller (1470) |
| 11 | M4 | Does feedback from one metric improve the metrics that did not drive it? | M3 | No: 1.4% smaller by Butteraugli, which drives it, and nothing by the others (1473) |
| 14 | M5 | Does each technique still earn its place? | Without each | All but the edge-preserving filter, as it was then (1475) |
| 15 | M5 | Does the finished encoder pass on held-out photographs? | libjxl effort 7 | Not by Butteraugli, by the other two everywhere (1477) |
| 16 | M6 | Do constants fitted together on squares hold on whole photographs? | Those of Gate 2 | Yes: 6.9% smaller (1480) |
| 17 | M6 | Do they hold on the held-out photographs? | libjxl effort 7 | Yes, by all three metrics: 18 to 23% smaller (1483) |
| 18 | M6 | Do half blocks, a filter that reaches further and a finer B close the gap to `jixel`? | The fitted constants | A little: 0.7% smaller on small held-out photographs (1484) |
| 19 | M6 | Does a dearer zero mend the search for coefficients, which loses to fixed thresholds on small photographs? | The fitted constants | Not alone: 0.6% smaller, but 1.2% larger by Butteraugli. It beats the thresholds (1539) |

## A second look, after Gate 2

At Gate 2 Meridian passed libjxl and was well behind `jixel`. The maintainer's verdict was that this is no
limit of the format: it had not been approached correctly. Three questions followed.

**Could the code do every optimisation?** No. These were built in, so that no experiment could reach past
them:

| Limit | What takes its place |
| --- | --- |
| Only the format's default quantisation tables and LF factors could be written | A gain at each band of each table and for each LF channel (`Balance`) |
| How visible an error is was libjxl's 8 × 8 table, so it changed with the steps | Weights of its own, for each band and for each size of transform |
| Squared error only, though a lost coefficient is seen more than a gained one | `Loss`: errors that shrink a coefficient, or leave nothing of it, count more |
| The LF image, 15 to 30% of a file, had libjxl's fixed tree and plain rounding | `ContextTree::learned`, and a choice of steps by error and bits |
| A square of 32 pixels was tiled with one shape, or quartered | Any division that halving leads to, from 64 pixels down |
| Transforms were judged by plain rounding, and coded by a search | Both by the search |
| A context stayed in the cluster it was first put in | Contexts move for as long as that saves bits |

Still built in: one set of histograms for the whole image, the default map of block contexts, one split of
integers into tokens, no choice that sees the decoded picture, one strength of the edge-preserving filter for
all blocks, and the same constants at every distance. Transforms of half a block and how far that filter
reaches can be set since #1484, and are off.

**What was tried?** The 15 experiments above. Each changed one thing and left the rest at libjxl's values.

**What guided it?** libjxl's list of features, in its order. That was the mistake. Nobody asked where the
bytes went against the best opponent, constants that depend on each other were changed one at a time, and
some ideas failed for want of what they need: 64 × 64 transforms were tried only with the format's tables
(1466), and a context map only with clusters that never moved (1465).

### The method from here on

1. **Look first.** Decode the best opponent's files at equal score and split the difference by part: LF
   image, X, Y, B, metadata, and the mix of transforms. Only its output is read, never its source.
2. **Remove the limit** that the largest part points to, behind a setting that is off.
3. **Probe** it with `meridian-lab serve`, which scores a setting on a square of every tuning photograph at
   three distances in seconds. This decides what to keep working on, and is never cited as a result.
4. **Fit all constants together.** The score is the mean change of bytes at equal score, half by SSIMULACRA 2,
   35% by Butteraugli and 15% by ColorVideoVDP. The last has the least weight because Meridian leads by it
   already, at the cost of the other two.
5. **Confirm** by an experiment with its plan committed first, on whole tuning photographs. The held-out
   photographs still serve once per stage.

### What the second look found

- **The fit is most of the gain** (1480). The gap to `jixel` went from 8.8 to 1.5% by SSIMULACRA 2.
- **Quantisation tables are nearly used up.** Fitted apart, the tables of 8 × 8, 16 × 8, 32 × 16 and 64 × 64
  arrived at about the same steps for Y at the same frequency. One curve for all sizes scored within 0.2% of
  the separate ones, on squares.
- **A search can switch off what it is to tune.** Once a size costs more than the others no block has it, so
  its table no longer matters and nothing brings it back. That happened to 16 × 16, 32 × 32 and 32 × 8.
  Starting again with them saved about 0.3% on whole photographs and lost 1.2% by ColorVideoVDP, for 27%
  more time, so they are still nearly unused.
- **Squares overstate the fixed parts of a file:** tables, headers and trees. A score on them must charge
  every arm for these alike.
- **A fit moves the meaning of a distance.** Scores at equal quality do not show it, so `Balance::all` sets it
  back to libjxl's by hand.
- **Tried, and of no use:** steps and prices by how busy a block is (0.1% at most), several steps tried for each
  transform, and smoothing the LF image at the larger distances. Each on squares only.
- **Open:** what closes the gap to `jixel`. The next section has what is known.

### Why `jixel` pulls ahead

Experiment 1484 took the files of both apart at equal score, on the 45 tuning photographs of experiment 1216:
512 pixels a side, and none of them fitted a constant before. The gap is wider there than at 2048 pixels, so its
shape counts and not its size.

- **There is no distance at which it starts.** By SSIMULACRA 2 it grows evenly as quality falls, from 4.4% at
  `jixel`'s distance 0.5 to 14.0% at its 2. At 1.4 it grew past the noise on the large photographs.
- **One step is real.** From distance 1.25 `jixel` quantises X 1.25 times finer, and its lead by ColorVideoVDP jumps
  from 6.7 to 11.7%. That trades one metric for another and is no gain.
- **By part, at its distance 1.4:** Meridian's files are 8.7% larger in all. Y's coefficients are 5.5 of it, the tables
  and histograms 2.9 and the LF image 2.5, while X, B and the headers are smaller. Most of the 2.9 was the context map,
  which weighed about eight times less at 2048 pixels.
- **The context map is shorter since (#1537).** That saves about 4,700 bits a file at 512 pixels, nearly all of the
  5,100 by which the tables were longer than `jixel`'s, or 1.4% of the file. At 2048 to 2500 pixels it saves 0.28%. The
  other numbers of this section are from before it, and the files were not compared with `jixel`'s again.
- **Two of Meridian's own choices lose there.** The format's tables with fixed rounding thresholds, which is what
  `jixel`'s files show, beat the fitted tables with the coefficient search at every distance, by all three metrics.
  With `jixel`'s division into transforms too, that takes back 4.0 of 10.6% at its distance 1.4. This was a pilot. On
  large photographs both choices were confirmed (1463, 1480), so they are not undone.
- **The search loses by its constants, and not by what it is** (1539). The fit made an error that leaves nothing of a
  coefficient count 0.79 times as much as one that makes it larger, so faint texture goes. At 1.18 times
  (`zeroed` at 0.5) the search is ahead of the thresholds on photographs that did not choose it. Alone that loses too
  much by Butteraugli. With halved blocks and a filter of 1.4 times the reach, which gain there, all three metrics
  do. The format's tables are no better than the fitted ones, with either. On 5 photographs at 2048 pixels the
  thresholds lose by all three metrics and the dearer zero gains by all three, which is too few to decide.
- **`jixel` uses three sizes that Meridian does not:** 16 × 16, 32 × 32 and 32 × 8 cover 41% of its blocks at distance 1, and
  1.6% of Meridian's. Making them cheaper, or giving them the format's tables, made files 0.2 to 1.6% larger in
  pilots, so they wait for a fit of all tables together.
- **Constants by distance are of no use.** Every one tried gained or lost alike at 0.6, 1 and 1.9.
- **Transforms of half a block are worth it with a table of their own.** 1466 tried them with the format's and found
  nothing. With a filter that reaches 1.5 times as far and a finer B they save 0.7% on held-out photographs, less than
  on those the table was fitted on, and nothing where the gap is widest. They are off.

## How it is measured

- **Primary:** BD-rate by SSIMULACRA 2 over distances 0.5, 0.75, 1, 1.4 and 2. Per image, then the mean, with a
  paired bootstrap 95% interval.
- **Guards:** Butteraugli 3-norm and ColorVideoVDP, each no worse than +1%. One metric alone could mislead:
  libjxl is itself tuned towards Butteraugli. ColorVideoVDP gets a display model that matches the colour
  space.
- **Fair comparison:** the same source samples, the same decoder (libjxl, 16-bit output in the source's colour
  space), the size of the bare codestream, one thread. Always at equal score, never at equal distance.
- **Opponents:** libjxl effort 7 is the bar. Efforts 5 and 9, and a pinned release of `jixel`, are context.
- **Images:** the raws of `experiments/1440/corpus.tsv`, developed once. Full resolution and 2048 px are
  reported separately and never averaged.
- **Sets:** every choice is made on the tuning set. The held-out set is used once per stage, and each use is
  logged.
- **Compute:** three images are timed first and the CPU-hours projected. A sweep above 100 CPU-hours needs the
  maintainer's agreement.

**Success:** on the held-out raws the whole primary interval is below 0% in **each** colour space, the guards
hold, and the time is within ten times libjxl's. This may not be reachable.

## Testing

Unit tests beside the code; every stream decoded by libjxl and jxl-rs; a fuzz target, `jxl_meridian_encode`,
under which any image decodes in both, the two decoders agree within 2 levels of 8 bits, and the error stays
within a bound that grows with the distance (`invariants.rs` has the numbers and the pictures behind them); mutation testing. The file must
not depend on the number of threads.

## Gates

1. **Before any encoder code:** the maintainer reviews this design and approves the corpus images.
2. **After M5:** bytes saved against CPU time, for each technique and stage. The maintainer decides which costs
   are worth keeping, and whether to go on to web quality.

   *Answered on 2026-12-28:* the recommended decisions stand, among them the edge-preserving filter off. The
   photographs in Display P3 and Adobe RGB are approved for now, and may still be replaced. Work goes on, to
   beat `jixel`; web quality waits.

   *Changed by the fit of stage M6:* that filter was three passes at strength 4. The fit chose one pass at
   strength 7, and that is on. Without it files are 1.3% larger by Butteraugli (1.0 to 1.6%) and the same within
   the noise by the other two metrics, on the tuning photographs (1480). Its files decode as fast as libjxl's,
   where the old filter took 1.66 times as long.
