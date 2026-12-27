# Experiment #423: gamut-cmm throughput, by optimization level and precision tier

**Result: `PrecalculateFixed16` is the throughput tier.** Its CLUT is within 1.13× of lcms2's default
path on an RGB → CMYK pair, and the 8-bit matrix-shaper (#992) is at parity with lcms2's on an
RGB → RGB pair. The `f32` tier is a negative result for speed: it is slower than `f64`.

Three runs, moved from `crates/gamut-cmm/STATUS.md`, which keeps the table that currently holds. Each
was taken when its work landed: the optimization levels (P8, #372), the precision tiers (#423), and
the 8-bit matrix-shaper (#992). The host's load differed between them, so compare within a run only.
No raw output or run script was kept; each section names its command.
[#1395](../1395/RESULTS.md) has since made the fixed-point CLUT about 1.6 times faster.

## P8 (#372): optimization levels

`cargo bench -p gamut-cmm` (`benches/pipeline.rs`, divan; 256×256 interleaved `u8` buffer,
median of 100 samples; one machine, so read the ratios, not the absolute times):

| scenario | `None` | `Collapse` | `Precalculate` | lcms2 default | lcms2 `NOOPTIMIZE` |
|----------|--------|------------|----------------|---------------|--------------------|
| sRGB → Display P3 | 8.53 ms (7.7 Mpx/s) | 8.19 ms (8.0) | **3.03 ms (21.6)** | 0.46 ms (141) | 8.15 ms (8.0) |
| sRGB → CMYK `prtr` (grid-9) | 15.04 ms (4.4) | 14.93 ms (4.4) | **3.26 ms (20.1)** | 1.22 ms (53.7) | 15.06 ms (4.4) |

So: `Precalculate` is **2.8×/4.6×** the default path's throughput, `Collapse` alone is worth
a few percent (it removes stages, not `powf` calls), and this crate's stage-by-stage
evaluation sits right on lcms2's own stage-by-stage baseline. The remaining gap to lcms2's
default path is representational, not structural — lcms2 runs a `u16` fixed-point CLUT under
8-bit formatters where this crate interpolates `f64` (the precision tiers #423 added — see
the next section). Building the resampled transform costs 4.8 ms against 0.16 ms
unoptimized (35 937 pipeline evaluations for a 33³ grid), so the tier pays off from roughly
one 256×256 buffer onward; its `f64` node table is 35 937 × 3 × 8 B ≈ 0.86 MB at 3×3 channels
(this line said ~6.9 MB until #423 re-derived it; the `f32` and 16-bit tables are 0.43 MB
and 0.22 MB).

## #423: precision tiers

`cargo bench -p gamut-cmm --bench pipeline -- shaper_ --sample-count 60` (256×256 interleaved
`u8`, **fastest** of 60 samples, every bar in one run). The host was heavily loaded (load
average ≈ 37 on 16 cores), so absolute times sit above the P8 table's and only the ratios
within this table are meaningful:

| scenario | `None` | `Precalculate` | `PrecalculateF32` | `PrecalculateFixed16` | lcms2 default | lcms2 `NOOPTIMIZE` |
|----------|--------|----------------|-------------------|-----------------------|---------------|--------------------|
| sRGB → Display P3 | 12.76 ms (5.1 Mpx/s) | 4.59 ms (14.3) | 5.01 ms (13.1) | **2.26 ms (29.1)** | 0.67 ms (97.5) | 8.22 ms (8.0) |
| sRGB → CMYK `prtr` (grid-9) | 15.61 ms (4.2) | 3.14 ms (20.9) | 3.82 ms (17.1) | **1.79 ms (36.6)** | 1.59 ms (41.1) | 16.36 ms (4.0) |

So the fixed-point tier is **2.0×/1.75×** `Precalculate`'s throughput, and on the CLUT
scenario it is within **1.13×** of lcms2's default path — the same representation lcms2 runs
there (`OptimizeByResampling` → `TetrahedralInterp16` between `FROM_8_TO_16` and
`FROM_16_TO_8`), so what is left is per-pixel overhead, not arithmetic. The shaper pair stays
**3.4×** behind because lcms2 does not use a CLUT there at all: its 8-bit `OptimizeMatrixShaper`
path is a different construction, which #992 added (the next section). The `f32` tier is *slower* than `f64`
(0.92×/0.82×): scalar `f32` arithmetic costs the same as `f64` on this hardware and the tier
adds an input narrowing and an output widening per pixel. What it buys is lcms2's float
arithmetic bit for bit and half the node memory — not speed — which is why the fixed-point
tier, not the `f32` one, is the throughput tier.

## #992: 8-bit matrix-shaper

`cargo bench -p gamut-cmm --bench pipeline -- shaper_ --sample-count 60` (256×256 interleaved
`u8`, **fastest** of 60 samples, one run; load average ≈ 23 on 16 cores, so read the ratios):

| scenario | `None` | `PrecalculateFixed16` CLUT (`precalculate_fixed16`) | 8-bit matrix-shaper (`mat_shaper_8`) | lcms2 default | lcms2 `NOOPTIMIZE` |
|----------|--------|------------------------------------------------------|--------------------------------------|---------------|--------------------|
| sRGB → Display P3 | 13.01 ms (5.0 Mpx/s) | 2.23 ms (29.3) | **0.52 ms (126.3)** | 0.63 ms (103.5) | 12.87 ms (5.1) |

So the matrix-shaper is **4.3×** the fixed-point CLUT on the shaper pair and closes the 3.4× gap
#423 left: it now runs **1.22×** lcms2's default path. Part of that margin is the harness, not the
arithmetic — `lcms2_oracle`'s `apply_u8` allocates its output per call, which the gamut bars do
not (`benches/pipeline.rs`) — so read it as parity. Building it costs 256 + 16 385 curve
evaluations per channel on top of the resampling. The `precalculate_fixed16` bar of the shaper
pair now times a bare `Pipeline` (which carries no matrix-shaper), so it keeps measuring the
CLUT the #423 table measured.
