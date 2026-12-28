//! The choices the experiments of `DESIGN.md` compare. Not part of the API: a caller has no use for a
//! choice that lost.

/// How the quantisation of each block follows what the eye can see there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Masking {
    /// The same for every block.
    Flat,
    /// libjxl's model.
    Libjxl,
    /// Coarser by the mean local contrast of the block to this power.
    Contrast(f32),
}

/// How the part of X and B that follows Y is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chroma {
    /// The format's default everywhere.
    Default,
    /// By least squares, for each tile.
    LeastSquares,
    /// By search about the least-squares result, for the lowest estimated size.
    Search,
}

/// One set of choices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// Whether the decoder smooths the picture (Gaborish) and the encoder sharpens it first.
    pub smoothing: bool,
    /// How many passes of the edge-preserving filter the decoder makes, 0 to 3.
    pub edge_passes: u32,
    /// The strength of that filter, 0 to 7.
    pub edge_strength: i32,
    /// The masking model.
    pub masking: Masking,
    /// The chroma-from-luma fit.
    pub chroma: Chroma,
    /// The longest side of a transform, in blocks: 1, 2 or 4.
    pub longest: usize,
    /// What a bit costs when transforms are chosen, in squared steps of error.
    pub bit_price: f32,
    /// Whether coefficient orders are made for the image.
    pub orders: bool,
    /// The width and height, in blocks, of the one transform to use wherever it fits, for tests.
    pub only: Option<(usize, usize)>,
}

impl Tuning {
    /// Everything off: the first stage.
    pub const PLAIN: Self = Self {
        smoothing: false,
        edge_passes: 0,
        edge_strength: 0,
        masking: Masking::Flat,
        chroma: Chroma::Default,
        longest: 1,
        bit_price: 0.12,
        orders: false,
        only: None,
    };
}

impl Default for Tuning {
    fn default() -> Self {
        Self::PLAIN
    }
}
