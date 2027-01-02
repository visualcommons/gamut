//! The choices the experiments of `DESIGN.md` compare. Not part of the API: a caller has no use for a
//! choice that lost.

pub use crate::quant::{Balance, Loss};
pub use crate::search::Thresholds;

/// One set of choices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// Whether the decoder smooths the picture (Gaborish) and the encoder sharpens it first.
    pub smoothing: bool,
    /// How many passes of the edge-preserving filter the decoder makes, 0 to 3.
    pub edge_passes: u32,
    /// The strength of that filter, 0 to 7.
    pub edge_strength: i32,
    /// How far that filter reaches, against what the format takes by default.
    pub edge_reach: f32,
    /// Whether the part of X and B that follows Y is searched for, or the format's default taken.
    pub chroma: bool,
    /// The longest side of a transform, in blocks: 1, 2, 4 or 8.
    pub longest: usize,
    /// Whether a block of 8 × 8 pixels may be two transforms, of 8 × 4 or 4 × 8.
    pub small: bool,
    /// What a bit costs when transforms are chosen, in squared steps of error.
    pub bit_price: f32,
    /// Whether coefficient orders are made for the image.
    pub orders: bool,
    /// Whether the LF image is predicted by the weighted predictor, and the kinds of the transforms by the
    /// ones before them, rather than both by the gradient.
    pub weighted: bool,
    /// How finely the parts of the image are quantised against each other.
    pub balance: Balance,
    /// How often the coefficients are searched for at the prices of the last result, 0 for rounding.
    pub searches: usize,
    /// What a bit costs in that search, in squared steps of error.
    pub coefficient_price: f32,
    /// Fixed thresholds to round by instead, where the search would be. Only its prices still serve, to choose
    /// the transforms.
    pub thresholds: Option<Thresholds>,
    /// Whether the transforms are then chosen again too.
    pub divide_again: bool,
    /// How much more a bit costs in a block for each unit of each of its traits
    /// (`Xyb::traits`), as a base-2 logarithm.
    pub trait_prices: [f32; 4],
    /// How much coarser such a block is quantised, in the same way.
    pub trait_steps: [f32; 4],
    /// How many finer and coarser steps are tried for each transform, on each side of the usual.
    pub trials: u32,
    /// Whether the share of Y in X and B of the LF image is fitted too.
    pub fit_lf: bool,
    /// Whether the contexts of the LF image and of what goes with the transforms are made for the image.
    pub learned: bool,
    /// Whether the decoder is told not to smooth the LF image.
    pub rough_lf: bool,
    /// How errors count against each other.
    pub loss: Loss,
    /// Whether transforms are judged, the second time, by the coefficients that a search finds.
    pub thorough: bool,
    /// What a bit costs in the LF image, in squared steps of error.
    pub lf_price: f32,
    /// Whether neighbouring blocks are quantised up to 4 times finer than usual, in turn, for tests.
    pub uneven: bool,
    /// The format's number for the one transform to use wherever it fits, for tests.
    pub only: Option<i32>,
}

impl Tuning {
    /// Everything off: the first stage.
    pub const PLAIN: Self = Self {
        smoothing: false,
        edge_passes: 0,
        edge_strength: 0,
        edge_reach: 1.0,
        chroma: false,
        longest: 1,
        small: false,
        bit_price: 0.12,
        orders: false,
        weighted: false,
        balance: Balance::USUAL,
        searches: 0,
        coefficient_price: 0.05,
        thresholds: None,
        divide_again: false,
        trait_prices: [0.0; 4],
        trait_steps: [0.0; 4],
        trials: 0,
        fit_lf: false,
        learned: false,
        rough_lf: false,
        loss: Loss {
            shrunk: 0.0,
            zeroed: 0.0,
        },
        thorough: false,
        lf_price: 0.0,
        uneven: false,
        only: None,
    };
}

impl Default for Tuning {
    /// What the experiments on the tuning photographs chose, and then a joint search over all constants.
    fn default() -> Self {
        Self {
            edge_passes: 1,
            edge_strength: 7,
            chroma: true,
            longest: 8,
            bit_price: 0.074,
            orders: true,
            weighted: true,
            balance: Balance::FITTED,
            searches: 1,
            coefficient_price: 0.065,
            divide_again: true,
            trait_prices: [0.0, 0.111, 0.0, 0.0],
            trait_steps: [0.023, 0.003, 0.0, -0.008],
            fit_lf: true,
            learned: true,
            rough_lf: true,
            loss: Loss {
                shrunk: -0.263,
                zeroed: -0.074,
            },
            thorough: true,
            lf_price: 0.148,
            ..Self::PLAIN
        }
    }
}
