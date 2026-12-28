//! The entropy layer of JPEG XL (ISO/IEC 18181-1, 9.2 and C), as an encoder writes it: a
//! least-significant-bit-first [`BitWriter`], and streams of integers coded with rANS in clustered
//! contexts.
//!
//! [`write_stream`] writes a stream with its own code. Where several streams share one, count them all
//! in [`Histogram`]s, write the code with [`EntropyCode::write`], then each stream with
//! [`EntropyCode::write_symbols`].
//!
//! Every distribution is over 128 tokens at 12 bits of precision, and any 32-bit integer can be coded.
//! There is no LZ77, no prefix code, and no decoder.

mod ans;
mod bits;
#[cfg(test)]
mod decoder;
mod entropy;

pub use bits::BitWriter;
pub use entropy::{EntropyCode, Histogram, Prices, Symbol, write_stream};
