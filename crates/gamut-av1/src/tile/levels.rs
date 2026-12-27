//! Rate–distortion coefficient selection: which level each quantized coefficient of a transform
//! block is coded at, weighing what the level costs to code against what it brings back.
//!
//! Rounding to the nearest level is the least distortion, whatever it costs. A level one lower is
//! often much cheaper — a lone 1 far down the scan keeps the end-of-block position, every zero
//! before it and its own sign in the stream — so [`FrameEncoder::select_levels`] trades it away
//! where `D + λ·R` falls. Any levels reconstruct bit-exactly: this is a quality decision only.

use super::FrameEncoder;
use super::coder::RATE_ONE;
use super::coeff::{CoeffJob, CoeffSyntax, Tally};
use super::recon::LAMBDA_DIV;

/// The squared scale of the forward transform: a coefficient times its `dqDenom` is 8 times the
/// orthonormal one, so squared coefficient errors are 64 times the squared sample errors they leave.
const COEFF_GAIN: u64 = 64;

/// No coded coefficient after the current one: what the contexts of a block's last coefficient read.
const NONE_AFTER: [i32; 1024] = [0; 1024];

/// The coefficients kept so far, from the end of the block back.
#[derive(Clone, Copy)]
struct Kept {
    /// The coded coefficient count: one past the last kept coefficient's scan index.
    eob: usize,
    /// What the kept coefficients' distortion and rate cost.
    coefficients: u64,
    /// What coding their positions costs: `tx_type` and the end of the block.
    position: u64,
}

impl Kept {
    fn cost(self) -> u64 {
        self.coefficients + self.position
    }
}

impl FrameEncoder<'_> {
    /// Lowers the magnitudes in `levels`, the nearest levels of a transform block's coefficients,
    /// where that lowers the block's rate–distortion cost at `λ = lambda_q2 / LAMBDA_DIV` (see
    /// [`Self::rd_cost`]).
    ///
    /// `coeffs[i]` is the coefficient at position `i` times `dqDenom`, and `step(i)` its quantizer
    /// step, so `levels[i] * step(i)` is what it dequantizes to on the same scale.
    ///
    /// One pass in reverse scan order, the order the levels are coded in. Each coefficient is
    /// priced at its nearest level and at one less, against the contexts the already chosen later
    /// ones leave it, and the cheaper is kept; what it does to the contexts of the coefficients
    /// before it is not weighed. At each non-zero coefficient the block is also priced as if it
    /// ended there, every later one zeroed, and at the end as if it coded nothing. Ties keep the
    /// nearer level and the longer block.
    ///
    /// Returns the cost of the levels it leaves, [`COEFF_GAIN`] times [`Self::rd_cost`]'s, less the
    /// distortion of the coefficients past the last non-zero nearest level: they are zero whatever
    /// is chosen.
    ///
    /// Time: a non-zero coefficient is priced up to four times where [`Self::coeff_rate`] prices it
    /// once, a zero one time.
    pub(super) fn select_levels(
        &self,
        job: &CoeffJob,
        lambda_q2: u64,
        coeffs: &[i32],
        step: impl Fn(usize) -> i32,
        levels: &mut [i32],
    ) -> u64 {
        let syntax = CoeffSyntax::new(job);
        // Costs are `rd_cost`'s, times COEFF_GAIN.
        let priced = |tally: Tally| u64::from(tally.rate) * lambda_q2 * COEFF_GAIN;
        let tally = || Tally {
            cdfs: &self.cdfs,
            rate: 0,
        };
        let distortion = |pos: usize, magnitude: i32| {
            let error = i64::from(coeffs[pos].abs()) - i64::from(magnitude) * i64::from(step(pos));
            error.unsigned_abs().pow(2) * u64::from(RATE_ONE) * LAMBDA_DIV
        };
        // The magnitudes chosen after the current scan index, as the contexts read them.
        let mut chosen = vec![0i32; levels.len()];
        // What zeroing the current coefficient and every later one leaves.
        let mut dropped = 0u64;
        let mut kept: Option<Kept> = None;
        let last = syntax.scan.iter().rposition(|&pos| levels[pos] != 0);
        for c in (0..last.map_or(0, |last| last + 1)).rev() {
            let pos = syntax.scan[c];
            let nearest = levels[pos];
            // The cost of the coefficient at magnitude `m`, as the block's last one or not.
            let cost = |m: i32, is_last: bool, after: &[i32]| {
                let mut tally = tally();
                syntax.magnitude(&mut tally, c, is_last, m, after);
                syntax.sign_and_golomb(&mut tally, c, m * nearest.signum());
                priced(tally) + distortion(pos, m)
            };
            let nearest = nearest.abs();
            // The magnitudes tried, the nearer first so that it wins ties: down to 0, except for a
            // last coefficient, which is never 0.
            let cheapest = |floor: i32, is_last: bool, after: &[i32]| {
                (floor.max(nearest - 1)..=nearest)
                    .rev()
                    .map(|m| (cost(m, is_last, after), m))
                    .min_by_key(|&(cost, _)| cost)
            };
            let longer = kept.and_then(|k| {
                let (cost, m) = cheapest(0, false, &chosen)?;
                let coefficients = k.coefficients + cost;
                Some((Kept { coefficients, ..k }, m))
            });
            // `1..=nearest` is empty for a zero coefficient: no block ends at one.
            let ending = cheapest(1, true, &NONE_AFTER).map(|(cost, m)| {
                let mut tally = tally();
                syntax.tx_type_and_eob(&mut tally, c + 1);
                let kept = Kept {
                    eob: c + 1,
                    coefficients: dropped + cost,
                    position: priced(tally),
                };
                (kept, m)
            });
            dropped += distortion(pos, 0);
            let best = longer
                .into_iter()
                .chain(ending)
                .min_by_key(|(kept, _)| kept.cost());
            if let Some((best, m)) = best {
                if best.eob == c + 1 {
                    chosen.fill(0);
                }
                chosen[pos] = m;
                kept = Some(best);
            }
        }
        let mut coded = tally();
        syntax.all_zero(&mut coded, false);
        // Only an all-zero block keeps nothing, and its levels have no other coding.
        let coded = kept.map_or(u64::MAX, |kept| priced(coded) + kept.cost());
        let mut empty = tally();
        syntax.all_zero(&mut empty, true);
        let empty = priced(empty) + dropped;
        if empty < coded {
            chosen.fill(0);
        }
        for (level, &magnitude) in levels.iter_mut().zip(&chosen) {
            *level = magnitude * level.signum();
        }
        empty.min(coded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quant::{dequant, quantize};
    use crate::tile::tests::grey4x4;
    use crate::transform::{TxSize, TxType, forward_transform_2d, inverse_transform_2d};

    /// The 4×4 luma block at the origin, `DCT_DCT`, of a frame at `qindex` 90.
    const STEP: i32 = 90;

    /// What coding `coeffs` as `levels` spends and leaves, as [`FrameEncoder::select_levels`]
    /// reports it.
    fn cost(e: &FrameEncoder<'_>, coeffs: &[i32; 16], levels: &[i32; 16], lambda_q2: u64) -> u64 {
        let job = e.coeff_job(0, 0, 0, 4, 4, TxSize::Tx4x4, 1, 0);
        let scan = CoeffSyntax::new(&job).scan;
        let last = scan
            .iter()
            .rposition(|&pos| quantize(coeffs[pos], STEP) != 0);
        let error: i64 = scan[..last.map_or(0, |c| c + 1)]
            .iter()
            .map(|&pos| i64::from(coeffs[pos] - levels[pos] * STEP).pow(2))
            .sum();
        let rate = u64::from(e.coeff_rate(&job, levels).0);
        error as u64 * u64::from(RATE_ONE) * LAMBDA_DIV + rate * lambda_q2 * COEFF_GAIN
    }

    /// The levels chosen for `coeffs` at a flat [`STEP`] and `λ·LAMBDA_DIV` of `lambda_q2`, after
    /// checking that their reported cost is what they cost.
    fn select(coeffs: &[i32; 16], lambda_q2: u64) -> [i32; 16] {
        let p = grey4x4();
        let e = FrameEncoder::new(&p, 90);
        let job = e.coeff_job(0, 0, 0, 4, 4, TxSize::Tx4x4, 1, 0);
        let mut levels = coeffs.map(|c| quantize(c, STEP));
        let reported = e.select_levels(&job, lambda_q2, coeffs, |_| STEP, &mut levels);
        assert_eq!(reported, cost(&e, coeffs, &levels, lambda_q2), "{levels:?}");
        levels
    }

    /// `16` coefficients, zero but for `(position, value)`s.
    fn sparse<const N: usize>(at: [(usize, i32); N]) -> [i32; 16] {
        let mut coeffs = [0; 16];
        for (pos, value) in at {
            coeffs[pos] = value;
        }
        coeffs
    }

    #[test]
    fn coefficient_errors_are_the_sample_errors_times_the_gain() {
        // What makes a coefficient-domain error comparable with a rate priced against sample SSE.
        // A 64-sample transform drops its high frequencies, so it has no such ratio.
        for tx in TxSize::ALL {
            let (w, h, denom) = (tx.width(), tx.height(), tx.dq_denom());
            if w.max(h) == 64 {
                continue;
            }
            let res: Vec<i32> = (0..w * h)
                .map(|i| (i * 7919 % 61) as i32 - 30 + (i % w) as i32)
                .collect();
            let coeffs = forward_transform_2d(&res, tx, TxType::DctDct);
            let levels: Vec<i32> = coeffs.iter().map(|c| quantize(c * denom, STEP)).collect();
            let error: f64 = std::iter::zip(&coeffs, &levels)
                .map(|(c, level)| f64::from(c * denom - level * STEP).powi(2))
                .sum();
            let dequantized: Vec<i32> = levels
                .iter()
                .map(|&level| dequant(level, STEP, denom, 8))
                .collect();
            let back = inverse_transform_2d(&dequantized, tx, TxType::DctDct, 8);
            let sse: f64 = std::iter::zip(&res, &back)
                .map(|(a, b)| f64::from(a - b).powi(2))
                .sum();
            let gain = error / sse;
            assert!(
                (gain / COEFF_GAIN as f64 - 1.0).abs() < 0.1,
                "{tx:?}: {gain}"
            );
        }
    }

    #[test]
    fn free_rate_keeps_every_nearest_level() {
        let coeffs = std::array::from_fn(|i| (i as i32 * 157) % 1700 - 800);
        assert_eq!(select(&coeffs, 0), coeffs.map(|c| quantize(c, STEP)));
        assert_eq!(select(&[0; 16], 0), [0; 16]);
        // Half a step away from both 0 and 1, zeroing the block ties with coding it.
        assert_eq!(select(&sparse([(0, STEP / 2)]), 0), sparse([(0, 1)]));
    }

    #[test]
    fn a_marginal_coefficient_is_dropped_and_a_large_one_kept() {
        let q2 = (STEP * STEP) as u64;
        // Barely past the rounding threshold, at the end of the scan: a level of 1 there saves
        // almost no distortion and costs the end-of-block position and a sign.
        let levels = select(&sparse([(0, 20 * STEP), (15, STEP / 2 + 2)]), q2);
        assert_eq!(levels, sparse([(0, 20)]));
        // The same position holding an exact level is worth its rate.
        let levels = select(&sparse([(0, 20 * STEP), (15, -6 * STEP)]), q2);
        assert_eq!(levels, sparse([(0, 20), (15, -6)]));
        // On its own the marginal coefficient takes the whole block with it.
        let levels = select(&sparse([(5, -(STEP / 2) - 2)]), q2);
        assert_eq!(levels, [0; 16]);
    }

    #[test]
    fn a_kept_level_is_the_nearest_or_one_less_and_saves_cost_overall() {
        // Not on every block: one pass does not see what a lowered level does to the contexts of
        // the levels before it.
        let q2 = (STEP * STEP) as u64;
        let p = grey4x4();
        let e = FrameEncoder::new(&p, 90);
        let (mut selected, mut rounded) = (0, 0);
        for seed in 1..200i32 {
            let coeffs: [i32; 16] = std::array::from_fn(|i| {
                (seed * 7919 + i as i32 * 104_729) % 997 * 3 / (i as i32 + 3) - 150 / (i as i32 + 1)
            });
            let levels = select(&coeffs, q2);
            let nearest = coeffs.map(|c| quantize(c, STEP));
            for (level, nearest) in std::iter::zip(levels, nearest) {
                let less = nearest - nearest.signum();
                assert!([nearest, less, 0].contains(&level), "{nearest} to {level}");
            }
            selected += cost(&e, &coeffs, &levels, q2);
            rounded += cost(&e, &coeffs, &nearest, q2);
        }
        assert!(
            selected * 100 < rounded * 99,
            "{selected} against {rounded}"
        );
    }
}
