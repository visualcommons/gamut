//! Integer bit-cost tables for VP8 encoder decisions (RFC 6386 §7.3).
//!
//! Every encoder decision that weighs "is this worth the bits" needs the cost of coding a bool at a
//! given probability. That cost is `-log2(p / 256)` bits, which is a logarithm — and **no encoder
//! decision in this crate is allowed to touch floating point**. A float would make the encoder's
//! output depend on the target's FMA contraction, x87 excess precision, and the optimiser's
//! reassociation, so the same input could produce different bytes on different machines. The
//! ladder's determinism test would surface that as flakiness rather than as the portability bug it
//! is.
//!
//! So the logarithm is precomputed into a table, in units of **1/256 of a bit**, and every cost is
//! integer arithmetic from there.
//!
//! [`LevelCosts`] prices whole coefficient blocks for the rate–distortion search
//! ([`super::rate_distortion`]). It is libwebp's `VP8CalculateLevelCosts` / `VP8GetResidualCost`
//! (`src/enc/cost_enc.c`), except that every price is the exact sum of its bits' [`bit_cost`]s
//! where libwebp's `VP8EntropyCost` table is coarser at the small probabilities.

use super::bool_coder::{Prob, Tree, walk_tree};
use super::tokens::{self, BlockSink, CoeffProbs};

/// Cost of coding the *zero* branch at probability `p`, in 1/256 of a bit: `-256 * log2(p / 256)`,
/// rounded to nearest. Index 0 is unused — probability 0 cannot be coded.
#[rustfmt::skip]
const BIT_COST: [u16; 256] = [
    0, 2048, 1792, 1642, 1536, 1454, 1386, 1329,
    1280, 1236, 1198, 1162, 1130, 1101, 1073, 1048,
    1024, 1002, 980, 961, 942, 924, 906, 890,
    874, 859, 845, 831, 817, 804, 792, 780,
    768, 757, 746, 735, 724, 714, 705, 695,
    686, 676, 668, 659, 650, 642, 634, 626,
    618, 611, 603, 596, 589, 582, 575, 568,
    561, 555, 548, 542, 536, 530, 524, 518,
    512, 506, 501, 495, 490, 484, 479, 474,
    468, 463, 458, 453, 449, 444, 439, 434,
    430, 425, 420, 416, 412, 407, 403, 399,
    394, 390, 386, 382, 378, 374, 370, 366,
    362, 358, 355, 351, 347, 343, 340, 336,
    333, 329, 326, 322, 319, 315, 312, 309,
    305, 302, 299, 296, 292, 289, 286, 283,
    280, 277, 274, 271, 268, 265, 262, 259,
    256, 253, 250, 247, 245, 242, 239, 236,
    234, 231, 228, 226, 223, 220, 218, 215,
    212, 210, 207, 205, 202, 200, 197, 195,
    193, 190, 188, 185, 183, 181, 178, 176,
    174, 171, 169, 167, 164, 162, 160, 158,
    156, 153, 151, 149, 147, 145, 143, 140,
    138, 136, 134, 132, 130, 128, 126, 124,
    122, 120, 118, 116, 114, 112, 110, 108,
    106, 104, 102, 101, 99, 97, 95, 93,
    91, 89, 87, 86, 84, 82, 80, 78,
    77, 75, 73, 71, 70, 68, 66, 64,
    63, 61, 59, 58, 56, 54, 53, 51,
    49, 48, 46, 44, 43, 41, 40, 38,
    36, 35, 33, 32, 30, 28, 27, 25,
    24, 22, 21, 19, 18, 16, 15, 13,
    12, 10, 9, 7, 6, 4, 3, 1,
];

/// The cost, in 1/256 of a bit, of coding `bit` at probability `p`.
///
/// `p` is the probability of the **zero** branch, as everywhere in RFC 6386, so the one branch
/// costs what `256 - p` would cost as a zero. `p` is clamped into `1..=255` because a probability
/// at either extreme cannot code the opposite branch at all.
#[must_use]
pub fn bit_cost(bit: bool, p: u8) -> u32 {
    let p = u32::from(p).clamp(1, 255);
    let chance = if bit { 256 - p } else { p };
    u32::from(BIT_COST[chance as usize])
}

/// The cost, in 1/256 of a bit, of coding `value` in `tree` under `probs`.
#[must_use]
pub fn tree_cost(tree: &Tree, probs: &[Prob], value: usize) -> u32 {
    let mut cost = 0;
    walk_tree(tree, value, 0, |node, bit| {
        cost += bit_cost(bit, probs[node]);
    });
    cost
}

/// A [`BlockSink`] that prices bits instead of writing them.
struct CostSink<'p> {
    probs: &'p CoeffProbs,
    cost: u32,
}

impl BlockSink for CostSink<'_> {
    fn tree_bit(&mut self, plane: usize, band: usize, ctx: usize, node: usize, bit: bool) {
        self.cost += bit_cost(bit, self.probs[plane][band][ctx][node]);
    }

    fn fixed_bit(&mut self, prob: Prob, bit: bool) {
        self.cost += bit_cost(bit, prob);
    }
}

/// Coefficient magnitudes priced by table; larger ones, all `dct_cat6`, are priced bit by bit.
const TABLED_LEVELS: usize = 67;

/// The cost of every coefficient level under one set of coefficient probabilities.
pub struct LevelCosts {
    probs: CoeffProbs,
    /// `[plane][band][ctx][|level|]`, the sign bit included. A nonzero context can be followed by
    /// an end-of-block, so its entries include the "not end-of-block" bit; context `0` follows a
    /// zero token, which cannot, so its entries do not ([`Self::start`] adds the bit where context
    /// `0` is a block's own).
    levels: Vec<[[[u32; TABLED_LEVELS]; 3]; tokens::COEFF_BANDS]>,
}

impl LevelCosts {
    /// Prices every level under `probs`.
    #[must_use]
    pub fn new(probs: &CoeffProbs) -> Self {
        let levels = (0..tokens::PLANE_TYPES)
            .map(|plane| {
                core::array::from_fn(|band| {
                    core::array::from_fn(|ctx| {
                        core::array::from_fn(|level| {
                            walk_cost(probs, plane, band, ctx, level as i32)
                        })
                    })
                })
            })
            .collect();
        Self {
            probs: *probs,
            levels,
        }
    }

    /// The cost of ending a `plane` block before scan position `i` in context `ctx`: nothing past
    /// the last position, where the end is implied.
    #[must_use]
    pub fn end(&self, plane: usize, i: usize, ctx: usize) -> u32 {
        tokens::COEFF_BANDS_MAP
            .get(i)
            .map_or(0, |&band| bit_cost(false, self.probs[plane][band][ctx][0]))
    }

    /// What starting a non-empty `plane` block in neighbour context `ctx` costs beyond its first
    /// level's own price: the "not end-of-block" bit where [`Self::level`] leaves it out.
    #[must_use]
    pub fn start(&self, plane: usize, ctx: usize) -> u32 {
        let band = tokens::COEFF_BANDS_MAP[tokens::first_coeff(plane)];
        match ctx {
            0 => bit_cost(true, self.probs[plane][band][ctx][0]),
            _ => 0,
        }
    }

    /// The cost of coding `magnitude` at scan position `i` in context `ctx`, its sign included.
    #[must_use]
    pub fn level(&self, plane: usize, i: usize, ctx: usize, magnitude: i32) -> u32 {
        let band = tokens::COEFF_BANDS_MAP[i];
        self.levels[plane][band][ctx]
            .get(magnitude as usize)
            .copied()
            .unwrap_or_else(|| walk_cost(&self.probs, plane, band, ctx, magnitude))
    }

    /// The cost of a whole `plane` block of raster-order `levels` in neighbour context `ctx`
    /// (`VP8GetResidualCost`): exactly the bits [`tokens::encode_block`] would write.
    #[must_use]
    pub fn block(&self, levels: &[i16; 16], plane: usize, ctx: usize) -> u32 {
        let first = tokens::first_coeff(plane);
        let Some(last) = (first..16).rev().find(|&i| levels[tokens::ZIGZAG[i]] != 0) else {
            return self.end(plane, first, ctx);
        };
        let mut cost = self.start(plane, ctx);
        let mut ctx = ctx;
        for i in first..=last {
            let magnitude = i32::from(levels[tokens::ZIGZAG[i]]).abs();
            cost += self.level(plane, i, ctx, magnitude);
            ctx = tokens::complexity(magnitude);
        }
        cost + self.end(plane, last + 1, ctx)
    }
}

/// One level's price under `probs`, walked bit by bit.
fn walk_cost(probs: &CoeffProbs, plane: usize, band: usize, ctx: usize, level: i32) -> u32 {
    let mut sink = CostSink { probs, cost: 0 };
    tokens::walk_level(level, plane, band, ctx, ctx == 0, &mut sink);
    sink.cost
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every block price equals the price of the bits the tokenizer hands out for that block, in
    /// every plane and neighbour context: empty blocks, blocks ending early and at the last
    /// position, zero runs, and magnitudes on both sides of the table's edge.
    #[test]
    fn a_block_costs_exactly_the_bits_it_is_coded_with() {
        let probs = tokens::DEFAULT_COEFF_PROBS;
        let costs = LevelCosts::new(&probs);
        let mut blocks = vec![[0i16; 16], [1; 16], [-3; 16]];
        for magnitude in [1i16, 2, 4, 5, 10, 34, 66, 67, 68, 300, 2047] {
            for i in 0..16 {
                let mut block = [0i16; 16];
                block[tokens::ZIGZAG[i]] = -magnitude;
                blocks.push(block);
                block[tokens::ZIGZAG[i / 2]] = 1;
                blocks.push(block);
            }
        }
        for block in &blocks {
            for plane in 0..tokens::PLANE_TYPES {
                for ctx in 0..3 {
                    let mut sink = CostSink {
                        probs: &probs,
                        cost: 0,
                    };
                    tokens::walk_block(block, plane, ctx, &mut sink);
                    assert_eq!(
                        costs.block(block, plane, ctx),
                        sink.cost,
                        "plane {plane} ctx {ctx} {block:?}"
                    );
                }
            }
        }
    }

    /// The whole-block luma mode costs libwebp hardcodes (`VP8FixedCostsI16`,
    /// `src/enc/cost_enc.c`) are these tree costs, up to its coarser entropy table's rounding.
    /// (Two of its four chroma costs, `VP8FixedCostsUV`, are not what the tree spends.)
    #[test]
    fn tree_costs_match_libwebps_luma_mode_costs() {
        use super::super::prediction::{
            DC_PRED, H_PRED, KF_YMODE_PROB, KF_YMODE_TREE, TM_PRED, V_PRED,
        };
        for (mode, libwebp) in [(DC_PRED, 663), (TM_PRED, 919), (V_PRED, 872), (H_PRED, 919)] {
            let cost = tree_cost(KF_YMODE_TREE, &KF_YMODE_PROB, mode);
            assert!(
                cost.abs_diff(libwebp) <= 10,
                "mode {mode}: {cost} vs {libwebp}"
            );
        }
    }

    #[test]
    fn the_table_matches_the_logarithm_it_stands_in_for() {
        // The table exists only so no encoder decision touches floating point. The float reference
        // is therefore confined to this test, where reproducibility does not matter.
        for (p, &entry) in BIT_COST.iter().enumerate().skip(1) {
            let want = -256.0 * (p as f64 / 256.0).log2();
            let got = f64::from(entry);
            assert!(
                (got - want).abs() <= 0.5,
                "BIT_COST[{p}] = {got}, want {want}"
            );
        }
    }

    #[test]
    fn costs_are_symmetric_and_anchored() {
        // An even probability costs exactly one bit either way; the two branches are mirror images.
        assert_eq!(bit_cost(false, 128), 256);
        assert_eq!(bit_cost(true, 128), 256);
        for p in 1..=255u8 {
            assert_eq!(
                bit_cost(true, p),
                bit_cost(false, 255 - p + 1),
                "asymmetry at p = {p}"
            );
        }
        // A near-certain branch is nearly free; its complement is expensive.
        assert!(bit_cost(false, 255) <= 2);
        assert!(bit_cost(true, 255) >= 2000);
    }

    #[test]
    fn cost_falls_as_the_branch_becomes_more_likely() {
        // Monotonicity is what makes the adopt/reject comparison meaningful; a table typo would
        // most likely break it here.
        for p in 2..=255u8 {
            assert!(
                bit_cost(false, p) <= bit_cost(false, p - 1),
                "cost rose from p = {} to p = {p}",
                p - 1
            );
        }
    }

    #[test]
    fn extremes_are_clamped_rather_than_indexing_out_of_range() {
        // Probability 0 is not codable; clamping keeps a stray value from panicking the encoder.
        assert_eq!(bit_cost(false, 0), bit_cost(false, 1));
        assert_eq!(bit_cost(true, 0), bit_cost(true, 1));
    }
}
