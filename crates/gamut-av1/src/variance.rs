//! Variance-adaptive quantization: a finer quantizer for the superblocks whose content is flat,
//! where the eye sees a coding error best (#1217).
//!
//! The curve is SVT-AV1's still-picture one, which libaom's `--deltaq-mode=6` shares: a superblock
//! of variance `v` is quantized at `q / (0.15 · strength · (10 − log2 v) + 1)`, so nothing changes
//! from `v = 1024` up. What the formula leaves open is fixed here as those encoders fix it: `v` is
//! the variance of 8×8 luma blocks in 8-bit sample units, read near the middle of the superblock's
//! sorted ones, and `q` is the quantizer step.
//!
//! A block of variance 0, rounded down, is left out (#1402). It has next to no detail for a coarse quantizer
//! to lose, so a finer one only spends bits on the blocks around it: text on a plain ground would take the
//! largest boost of all.
//!
//! Everything is integer arithmetic, so the superblocks' quantizers are the same on every target.

use crate::quant::ac_q;
use crate::tile::log2_rate;

/// How a frame's superblocks trade variance for quantizer step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct VarianceCurve {
    /// `strength`, in hundredths.
    pub(crate) strength: u32,
    /// Which eighth of the sorted 8×8 variances stands for the superblock, `1..=8`.
    pub(crate) octile: usize,
    /// `delta_q_res` (§5.9.17): deltas are coded in units of `1 << res` quantizer indices.
    pub(crate) res: u32,
}

impl Default for VarianceCurve {
    /// What a lossy encode codes with, chosen on photographs (`experiments/1217/RESULTS.md`).
    fn default() -> Self {
        Self {
            strength: 150,
            octile: 5,
            res: 2,
        }
    }
}

/// The largest step ratio the curve may ask for, and the most quantizer indices it may take off.
const MAX_RATIO: u64 = 8;
const MAX_BOOST: i32 = 80;

impl VarianceCurve {
    /// `CurrentQIndex` of a superblock whose 8×8 blocks have `variances`, in a frame at
    /// `base_q_idx = base`: `base` less a multiple of `1 << res`, and at least 1. It is `base` where
    /// no block varies.
    pub(crate) fn qindex(self, base: u8, bit_depth: u32, variances: &mut [u32]) -> u8 {
        variances.sort_unstable();
        let variances = &variances[variances.partition_point(|&v| v == 0)..];
        if variances.is_empty() {
            return base;
        }
        // The last block of the octile, and its neighbours an octile either side, weighed 1:2:1.
        let n = variances.len();
        let at = |octile: usize| u64::from(variances[(octile.clamp(1, 8) * n).div_ceil(8) - 1]);
        let v = (at(self.octile - 1) + 2 * at(self.octile) + at(self.octile + 1) + 2) / 4;
        let base = i32::from(base);
        let target = finer_qindex(base, bit_depth, self.ratio(v as u32));
        // The boost is scaled down at fine quantizers, as libaom scales it: to at most five eighths of
        // the way from `base` to 1, so the index never gets there.
        let boost = ((base + 544) * (base - target) + 639) / 1279;
        let steps = boost.min(MAX_BOOST) >> self.res;
        (base - (steps << self.res)) as u8
    }

    /// `0.15 · strength · (10 − log2 v) + 1` in 1/65536ths, in `1..=MAX_RATIO`.
    fn ratio(self, v: u32) -> u64 {
        const ONE: u64 = 1 << 16;
        // log2 comes in 1/256ths, `strength` in hundredths: 0.15/100 · 65536/256 = 48/125.
        let below = u64::from((10u32 << 8).saturating_sub(log2_rate(v)));
        (ONE + below * u64::from(self.strength) * 48 / 125).min(MAX_RATIO * ONE)
    }
}

/// The coarsest quantizer index up to `base` whose AC step is at most `base`'s divided by `ratio`
/// (in 1/65536ths), or 1 when even that is coarser.
fn finer_qindex(base: i32, bit_depth: u32, ratio: u64) -> i32 {
    let step = |q: i32| u64::from(ac_q(bit_depth, q).unsigned_abs());
    let wanted = step(base) << 16;
    (1..=base)
        .rev()
        .find(|&q| step(q) * ratio <= wanted)
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CURVE: VarianceCurve = VarianceCurve {
        strength: 300,
        octile: 5,
        res: 2,
    };

    /// The index `curve` gives a superblock whose 8×8 blocks all have variance `v`.
    fn flat(curve: VarianceCurve, base: u8, v: u32) -> u8 {
        curve.qindex(base, 8, &mut [v; 64])
    }

    #[test]
    fn a_ratio_follows_the_still_picture_curve() {
        // 0.15 · 3 · (10 − log2 v) + 1, in 1/65536ths, to the precision of `log2_rate`.
        for (v, ratio) in [
            (1u32, 5.5f64),
            (2, 5.05),
            (32, 3.25),
            (512, 1.45),
            (1024, 1.0),
        ] {
            let got = CURVE.ratio(v) as f64 / 65536.0;
            assert!((got - ratio).abs() < 1e-3, "v {v}: {got} for {ratio}");
        }
        assert_eq!(CURVE.ratio(5000), 1 << 16, "nothing is coarsened");
        let strong = VarianceCurve {
            strength: 1000,
            ..CURVE
        };
        assert_eq!(strong.ratio(1), MAX_RATIO << 16);
    }

    #[test]
    fn the_finer_index_is_the_coarsest_whose_step_is_divided_by_the_ratio() {
        let step = |q: i32| ac_q(8, q);
        for base in [10, 100, 255] {
            assert_eq!(finer_qindex(base, 8, 1 << 16), base);
            let halved = finer_qindex(base, 8, 2 << 16);
            assert!(2 * step(halved) <= step(base) && 2 * step(halved + 1) > step(base));
        }
        assert_eq!(
            finer_qindex(3, 8, 8 << 16),
            1,
            "no step is an eighth of this one"
        );
    }

    #[test]
    fn a_flat_superblock_is_finer_and_a_busy_one_at_the_frames_quantizer() {
        for base in [40, 114, 191, 255] {
            assert_eq!(flat(CURVE, base, 1024), base);
            assert_eq!(flat(CURVE, base, u32::MAX), base);
            let boosts: Vec<u8> = [1, 16, 256].map(|v| base - flat(CURVE, base, v)).into();
            assert!(boosts.is_sorted_by(|a, b| a >= b), "{base}: {boosts:?}");
            assert!(boosts[0] > boosts[2] && boosts[2] > 0, "{base}: {boosts:?}");
            assert!(boosts.iter().all(|b| b % 4 == 0 && *b <= 80), "{boosts:?}");
        }
    }

    #[test]
    fn a_block_of_no_variance_does_not_count() {
        assert_eq!(flat(CURVE, 114, 0), 114, "none is left");
        // Sixty constant blocks around four of text, and around four of faint shading.
        for v in [3000, 4] {
            let mut around = [[0; 60].as_slice(), &[v; 4]].concat();
            assert_eq!(CURVE.qindex(114, 8, &mut around), flat(CURVE, 114, v));
        }
    }

    #[test]
    fn the_index_never_reaches_lossless() {
        for base in 1..=255 {
            let q = flat(CURVE, base, 1);
            assert!((1..=base).contains(&q), "{base} to {q}");
        }
    }

    #[test]
    fn the_index_is_pinned() {
        // The largest boost, scaled down with the base: (base + 544) / 1279 of the index the ratio
        // alone would take off, rounded up from a half, then to a multiple of 4.
        let got = [20u8, 60, 114, 165, 191, 255].map(|base| flat(CURVE, base, 4));
        assert_eq!(got, [12, 36, 70, 113, 143, 207]);
    }

    #[test]
    fn the_octile_picks_the_variance_and_weighs_its_neighbours() {
        // Half the blocks flat, half busy: octile 3 reads flat ones on both sides, octile 6 busy
        // ones, and octile 4 has a busy neighbour. The order the blocks come in does not matter.
        let mut mixed: Vec<u32> = (0..64)
            .map(|i| if i % 2 == 0 { 16 } else { 2000 })
            .collect();
        let at = |octile, v: &mut [u32]| VarianceCurve { octile, ..CURVE }.qindex(150, 8, v);
        assert_eq!(at(3, &mut mixed.clone()), flat(CURVE, 150, 16));
        assert_eq!(at(6, &mut mixed.clone()), 150);
        assert_eq!(at(4, &mut mixed), flat(CURVE, 150, (3 * 16 + 2000 + 2) / 4));
        let mut lower = [[16; 32], [400; 32]].concat();
        assert_eq!(at(5, &mut lower), flat(CURVE, 150, (16 + 3 * 400 + 2) / 4));
        assert_ne!(at(5, &mut lower), flat(CURVE, 150, 400));
        // The first and the last octile are their own neighbours on the side that has none, and a
        // superblock cut by the frame edge has fewer blocks.
        assert_eq!(at(1, &mut [16, 2000]), flat(CURVE, 150, 16));
        assert_eq!(at(8, &mut [16, 2000]), 150);
    }

    #[test]
    fn a_deeper_frame_reads_its_own_step_table() {
        let q = |depth| CURVE.qindex(200, depth, &mut [4; 64]);
        assert!(q(8).abs_diff(q(10)) <= 8 && q(8).abs_diff(q(12)) <= 8);
    }
}
