# Experiment #1537: what shorter context maps save

**Result: adopted.** Every one of the 350 files is smaller, and each decodes to the same pixels as before. Photographs
of 512 and 576 pixels become 1.4 and 1.5% smaller on average, and those of 2048 to 2500 pixels 0.28%.

Mean change of a file in percent, by distance; less is better (`raw/summary.csv`):

| set | files | 0.5 | 0.75 | 1 | 1.4 | 2 | all | least saved | most saved | mean bytes saved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tuning, 512 × 512 | 225 | −1.14 | −1.29 | −1.40 | −1.58 | −1.82 | −1.44 | −0.34 | −3.71 | 593 |
| held-out, 576 × 576 | 105 | −1.08 | −1.37 | −1.46 | −1.70 | −1.87 | −1.50 | −0.23 | −3.37 | 629 |
| large, 2048 to 2500 wide | 20 | −0.19 | −0.25 | −0.29 | −0.32 | −0.36 | −0.28 | −0.09 | −0.50 | 919 |

The pictures are the same, so these are also the changes at equal score, by any metric.

- **The saving is nearly fixed**, 500 to 1,050 bytes a file on average, so it matters less the larger the picture.
- **At 512 pixels it is about 4,700 bits**, nearly all of the 5,100 by which issue 1484 found the tables longer
  than `jixel`'s. The tables were not compared with `jixel`'s again.

## What each step saves

A prototype on the tuning set, which is not in `raw/`:

| Step, each with those before it | Mean change |
| --- | ---: |
| The move-to-front transform, where it is shorter | −0.45% |
| A context that saw nothing takes the cluster of the one before it | −0.74% |
| A context leaves the cluster of the one before only for more bits than that takes to name | −1.44% |

Numbering the clusters by how many contexts they have, rather than by which comes first, changed nothing.

## What this cannot show

- **The photographs of #1440 at 2048 pixels**, which Meridian was fitted on. Their server did not answer. Four
  photographs of experiment 1036 stand in for them. They are JPEG files, so their finest detail was coarser to
  begin with, and four are few.
- **Runs.** The format can also state a long run of one cluster in a few bits, with LZ77. That was not tried.

## Method

8-bit sRGB at distances 0.5, 0.75, 1, 1.4 and 2, by Meridian with its shipped settings, built from the commit
of `master` named in `run.pkl` and from the change. jxl-rs decodes both files of each pair to 8 bits, and the run
fails if a pixel differs. The change was written with the tuning set in view, before the plan. The held-out
set was first coded for this run. `EXPERIMENT_JOBS=10 mise run experiment 1537`, about a
quarter of an hour of CPU time by an estimate, builds left out.

Writing the code of an image takes 18 ms rather than 10 for 7,425 synthetic contexts of which a third are in use.
That was timed apart, as the least of 15 runs beside other work.
