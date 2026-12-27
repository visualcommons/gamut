//! One strip or tile through the page's compression scheme, in both directions: the single place
//! the `Compression` code is dispatched on.

use std::borrow::Cow;

use gamut_core::{DecodeLimits, Error, Result};
use gamut_deflate::Level;
use gamut_ifd::{Ifd, Value};
use gamut_jpeg::ChromaSubsampling;

use crate::compression::{Compression, ccitt, deflate, lzw, packbits};
use crate::ifd::PhotometricInterpretation;
use crate::jpeg::{self, Block};
use crate::tags;

/// Whether [`BlockReader`] has a decoder for `compression`.
pub(crate) fn is_decodable(compression: Compression) -> bool {
    matches!(
        compression,
        Compression::None
            | Compression::PackBits
            | Compression::CcittRle
            | Compression::CcittGroup3Fax
            | Compression::CcittGroup4Fax
            | Compression::Lzw
            | Compression::Jpeg
            | Compression::Deflate
    )
}

/// Whether `compression` codes bilevel rows and nothing else.
pub(crate) fn is_ccitt(compression: Compression) -> bool {
    matches!(
        compression,
        Compression::CcittRle | Compression::CcittGroup3Fax | Compression::CcittGroup4Fax
    )
}

/// Decompresses a page's strips and tiles.
pub(crate) enum BlockReader {
    /// A scheme over the packed bytes: none, PackBits, LZW or Deflate.
    Bytes(Compression),
    /// CCITT Modified Huffman (`Compression = 2`).
    ModifiedHuffman,
    /// CCITT Group 3, with its `T4Options`.
    Group3(u32),
    /// CCITT Group 4.
    Group4,
    /// JPEG datastreams.
    Jpeg(jpeg::Reader),
}

impl BlockReader {
    /// The reader for the page `ifd` describes under `compression`, whose JPEG samples are
    /// converted from YCbCr when `ycbcr`.
    ///
    /// # Errors
    ///
    /// As [`jpeg::Reader::new`].
    pub(crate) fn new(
        ifd: &Ifd,
        compression: Compression,
        ycbcr: bool,
        limits: DecodeLimits,
    ) -> Result<Self> {
        Ok(match compression {
            Compression::CcittRle => Self::ModifiedHuffman,
            Compression::CcittGroup3Fax => Self::Group3(ifd.get_u32(tags::T4_OPTIONS).unwrap_or(0)),
            Compression::CcittGroup4Fax => Self::Group4,
            Compression::Jpeg => Self::Jpeg(jpeg::Reader::new(ifd, ycbcr, limits)?),
            other => Self::Bytes(other),
        })
    }

    /// Decompresses one strip or tile to `block.rows` packed rows of `row_bytes` each. An
    /// uncompressed one is borrowed from `raw`.
    ///
    /// # Errors
    ///
    /// Returns the scheme's own error for data that does not decode to that many bytes.
    pub(crate) fn decode<'a>(
        &self,
        raw: &'a [u8],
        block: Block,
        row_bytes: usize,
    ) -> Result<Cow<'a, [u8]>> {
        let Block { columns, rows, .. } = block;
        match self {
            Self::Bytes(compression) => decompress(raw, rows * row_bytes, *compression),
            Self::ModifiedHuffman => ccitt::mh_decode_strip(raw, rows, columns).map(Cow::Owned),
            Self::Group3(options) => {
                ccitt::g3_decode_strip(raw, rows, columns, *options).map(Cow::Owned)
            }
            Self::Group4 => ccitt::g4_decode_strip(raw, rows, columns).map(Cow::Owned),
            Self::Jpeg(reader) => reader.decode(raw, block).map(Cow::Owned),
        }
    }

    /// [`BlockReader::decode`], onto the end of `page`. Uncompressed and Deflate data goes straight
    /// there; the other schemes decode into a buffer of their own, which becomes the page when
    /// there is none yet.
    ///
    /// # Errors
    ///
    /// As [`BlockReader::decode`].
    pub(crate) fn decode_onto(
        &self,
        raw: &[u8],
        block: Block,
        row_bytes: usize,
        page: &mut Vec<u8>,
    ) -> Result<()> {
        if let Self::Bytes(Compression::Deflate) = self {
            return deflate::decode_onto(raw, block.rows * row_bytes, page);
        }
        match self.decode(raw, block, row_bytes)? {
            Cow::Owned(decoded) if page.is_empty() => *page = decoded,
            decoded => page.extend_from_slice(&decoded),
        }
        Ok(())
    }
}

/// Decompresses one strip/tile of byte-level data (`None`/PackBits/LZW/Deflate) to `want` bytes.
fn decompress(raw: &[u8], want: usize, compression: Compression) -> Result<Cow<'_, [u8]>> {
    match compression {
        Compression::None => raw.get(..want).map(Cow::Borrowed).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: block shorter than expected")
        }),
        Compression::PackBits => packbits::decode(raw, want).map(Cow::Owned),
        Compression::Lzw => lzw::decode(raw, want).map(Cow::Owned),
        Compression::Deflate => deflate::decode(raw, want).map(Cow::Owned),
        _ => Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "TIFF: compression not supported for this layout",
        )),
    }
}

/// The encoder options a scheme reads.
#[derive(Clone, Copy)]
pub(crate) struct Options {
    pub deflate_level: Level,
    pub jpeg_quality: u8,
    pub jpeg_subsampling: ChromaSubsampling,
}

/// Compresses a page's strips and tiles.
pub(crate) enum BlockWriter {
    /// A scheme over the packed bytes.
    Bytes(Compression, Level),
    /// CCITT Modified Huffman (`Compression = 2`).
    ModifiedHuffman,
    /// CCITT Group 3, two-dimensional.
    Group3,
    /// CCITT Group 4.
    Group4,
    /// JPEG datastreams.
    Jpeg(Box<jpeg::Writer>),
}

impl BlockWriter {
    /// The writer for blocks of `spp` samples of `bits` bits under `photometric`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for a scheme
    /// this encoder does not write or one that cannot code the layout.
    pub(crate) fn new(
        compression: Compression,
        spp: usize,
        bits: u16,
        photometric: PhotometricInterpretation,
        options: Options,
    ) -> Result<Self> {
        let bilevel = |writer, message| {
            if bits == 1 {
                Ok(writer)
            } else {
                Err(Error::unsupported(env!("CARGO_PKG_NAME"), message))
            }
        };
        match compression {
            Compression::None | Compression::PackBits | Compression::Lzw | Compression::Deflate => {
                Ok(Self::Bytes(compression, options.deflate_level))
            }
            Compression::CcittRle => bilevel(
                Self::ModifiedHuffman,
                "TIFF: Modified Huffman requires a bilevel image",
            ),
            Compression::CcittGroup3Fax => {
                bilevel(Self::Group3, "TIFF: Group 3 fax requires a bilevel image")
            }
            Compression::CcittGroup4Fax => {
                bilevel(Self::Group4, "TIFF: Group 4 fax requires a bilevel image")
            }
            Compression::Jpeg => Ok(Self::Jpeg(Box::new(jpeg::Writer::new(
                spp,
                bits,
                photometric,
                options.jpeg_quality,
                options.jpeg_subsampling,
            )?))),
            _ => Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "TIFF: unsupported compression for encoding",
            )),
        }
    }

    /// Whether the scheme codes blocks of 16 rows and pads what falls short, so that strips of a
    /// multiple of 16 rows, and tiles whose padding continues the image, cost least.
    pub(crate) fn is_jpeg(&self) -> bool {
        matches!(self, Self::Jpeg(_))
    }

    /// The photometric interpretation the page is written under, where the scheme changes it.
    pub(crate) fn photometric(&self) -> Option<PhotometricInterpretation> {
        match self {
            Self::Jpeg(writer) => writer.photometric(),
            _ => None,
        }
    }

    /// The fields the scheme adds to the page's directory.
    pub(crate) fn fields(&self) -> Vec<(u16, Value)> {
        match self {
            Self::Group3 => vec![(tags::T4_OPTIONS, Value::Long(vec![ccitt::ENCODED_OPTIONS]))],
            Self::Jpeg(writer) => writer.fields().to_vec(),
            _ => Vec::new(),
        }
    }

    /// Compresses one strip or tile of packed rows, `columns` pixels and `row_bytes` bytes each.
    ///
    /// # Errors
    ///
    /// Returns the scheme's own error, e.g. for a block past JPEG's 65535 pixels a side.
    pub(crate) fn encode(&self, raw: &[u8], columns: usize, row_bytes: usize) -> Result<Vec<u8>> {
        match self {
            Self::Bytes(Compression::PackBits, _) => {
                let mut out = Vec::new();
                for row in raw.chunks(row_bytes) {
                    packbits::encode_row(row, &mut out);
                }
                Ok(out)
            }
            Self::Bytes(Compression::Lzw, _) => Ok(lzw::encode(raw)),
            Self::Bytes(Compression::Deflate, level) => Ok(deflate::encode(raw, *level)),
            Self::Bytes(..) => Ok(raw.to_vec()),
            Self::ModifiedHuffman => ccitt::mh_encode_strip(raw, row_bytes, columns),
            Self::Group3 => ccitt::g3_encode_strip(raw, row_bytes, columns),
            Self::Group4 => ccitt::g4_encode_strip(raw, row_bytes, raw.len() / row_bytes, columns),
            Self::Jpeg(writer) => writer.encode(raw, columns),
        }
    }
}
