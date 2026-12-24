//! AVIF: the encoder ([`AvifEncoder`], configured by [`AvifEncoderSettings`]) and the parsed
//! container ([`AvifImage`]).

mod encoder;
mod image;

pub use encoder::{
    AvifAlphaMode, AvifC2pa, AvifEncoder, AvifEncoderSettings, AvifOpaqueAlpha, ByteRange,
    ChromaSubsampling, EncodedAvif,
};
pub use image::{AvifImage, ImageDimensions};
