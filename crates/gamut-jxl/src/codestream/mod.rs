//! The parts of a JPEG XL codestream that any encoder writes, for one that has its own way of coding
//! the image: a [backend](crate::JxlCodestreamEncoder) need not write these again.
//!
//! - [`ImageHeader`] opens the codestream.
//! - [`table_of_contents`] goes between a frame's header and its sections.
//! - [`ContextTree::encode`] writes a Modular sub-stream, the form JPEG XL gives every plane of
//!   integers: a lossless image, and the low-frequency and side information of a lossy one.
//!
//! [`PureJxlEncoder`](crate::PureJxlEncoder) is written on them. The frame header is the encoder's own.
//! [`BitString`] is what a part that ends inside a byte is returned as.

mod header;
mod learn;
mod modular;
mod weighted;

pub use self::header::{ImageHeader, table_of_contents};
pub use self::modular::{Channel, ContextTree, Predictor, TreeProperty};
pub(crate) use self::modular::{FlatTree, residuals};

/// A run of bits, packed from the low bit of each byte upward as the codestream is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitString {
    /// The bits, padded with zeros to a byte.
    bytes: Vec<u8>,
    /// How many there are.
    len: usize,
}

impl BitString {
    /// The bytes that hold the bits. Those past [`bit_len`](Self::bit_len) are zero.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The number of bits.
    #[must_use]
    pub const fn bit_len(&self) -> usize {
        self.len
    }
}
