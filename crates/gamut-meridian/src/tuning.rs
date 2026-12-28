//! The choices the experiments of `DESIGN.md` compare. Not part of the API: a caller has no use for a
//! choice that lost.

pub use crate::quant::Balance;

/// One set of choices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// Whether the decoder smooths the picture (Gaborish) and the encoder sharpens it first.
    pub smoothing: bool,
    /// How many passes of the edge-preserving filter the decoder makes, 0 to 3.
    pub edge_passes: u32,
    /// The strength of that filter, 0 to 7.
    pub edge_strength: i32,
    /// Whether the part of X and B that follows Y is searched for, or the format's default taken.
    pub chroma: bool,
    /// The longest side of a transform, in blocks: 1, 2, 4 or 8.
    pub longest: usize,
    /// Whether the transforms that divide a block are tried too.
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
    /// How many ranges of the LF image have block contexts of their own in a map made for the image, 1 to
    /// 16, or 0 for the default map.
    pub contexts: usize,
    /// How often the coefficients are searched for at the prices of the last result, 0 for rounding.
    pub searches: usize,
    /// What a bit costs in that search, in squared steps of error.
    pub coefficient_price: f32,
    /// Whether the transforms are then chosen again too.
    pub divide_again: bool,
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
        chroma: false,
        longest: 1,
        small: false,
        bit_price: 0.12,
        orders: false,
        weighted: false,
        balance: Balance::USUAL,
        contexts: 0,
        searches: 0,
        coefficient_price: 0.05,
        divide_again: false,
        uneven: false,
        only: None,
    };
}

impl Default for Tuning {
    /// What the experiments on the tuning photographs chose.
    fn default() -> Self {
        Self {
            edge_passes: 3,
            edge_strength: 4,
            chroma: true,
            longest: 4,
            orders: true,
            ..Self::PLAIN
        }
    }
}
