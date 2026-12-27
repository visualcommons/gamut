//! The ISO BMFF `.jxl` container (ISO/IEC 18181-2) around a bare codestream: [`JxlContainer`], the
//! one writer of it here, whichever encoder made the codestream.
//!
//! The box order and the `ftyp` contents are libjxl's (v0.13.0, `lib/jxl/encode.cc` and
//! `encode_internal.h`): the signature box, `ftyp`, `jxll` for level 10 only, the metadata boxes,
//! then the codestream. libjxl splits the codestream around metadata that comes first, into two
//! `jxlp` boxes; here it stays whole, in one `jxlc`.

use gamut_core::{Error, Result};
use gamut_isobmff::append_box;
#[cfg(any(
    test,
    feature = "test-support",
    all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    )
))]
use gamut_isobmff::{BoxReader, RawBox};

use crate::backend::JxlFraming;

/// The codestream level a container states: which decoders are sure to support the image.
///
/// The discriminants are the levels themselves, and permanent. The enum is `#[non_exhaustive]` so
/// that a level the format adds can be appended.
#[repr(u8)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CodestreamLevel {
    /// Level 5, which every decoder supports. It is what a file that states no level has.
    #[default]
    Five = 5,
    /// Level 10, for an image past
    /// [the limits of level 5](crate::Container#which-images-need-the-container).
    Ten = 10,
}

/// Writes the ISO BMFF `.jxl` container around a bare codestream, with optional Exif and XMP.
///
/// [`JxlEncoder`](crate::JxlEncoder) uses it for every container it writes, so it is needed directly
/// only for a codestream from elsewhere. It does not read the codestream beyond its signature: a
/// caller whose image is past level 5 has to say so with [`with_level`](Self::with_level).
///
/// ```
/// use gamut_jxl::JxlContainer;
///
/// # let codestream = [0xFF, 0x0A, 0x00];
/// let mut file = Vec::new();
/// JxlContainer::new()
///     .with_xmp(b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>")
///     .write(&codestream, &mut file)?;
/// assert!(file.starts_with(b"\0\0\0\x0CJXL "));
/// # Ok::<(), gamut_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JxlContainer<'a> {
    /// The level to state.
    pub(crate) level: CodestreamLevel,
    /// The TIFF-structured EXIF data for an `Exif` box.
    pub(crate) exif: Option<&'a [u8]>,
    /// The XMP packet for an `xml ` box.
    pub(crate) xmp: Option<&'a [u8]>,
}

impl<'a> JxlContainer<'a> {
    /// A container for a level 5 codestream, with no metadata.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the codestream's level. Returns the updated container for chaining.
    #[must_use]
    pub fn with_level(mut self, level: CodestreamLevel) -> Self {
        self.level = level;
        self
    }

    /// Adds an `Exif` box holding `exif`, the TIFF-structured data that starts with the `II` or `MM`
    /// byte-order mark. The offset field the box format puts before it is added when writing.
    #[must_use]
    pub fn with_exif(mut self, exif: &'a [u8]) -> Self {
        self.exif = Some(exif);
        self
    }

    /// Adds an `xml ` box holding the XMP packet `xmp` as it is.
    #[must_use]
    pub fn with_xmp(mut self, xmp: &'a [u8]) -> Self {
        self.xmp = Some(xmp);
        self
    }

    /// The level the container states.
    #[must_use]
    pub fn level(&self) -> CodestreamLevel {
        self.level
    }

    /// The EXIF data, if any.
    #[must_use]
    pub fn exif(&self) -> Option<&'a [u8]> {
        self.exif
    }

    /// The XMP packet, if any.
    #[must_use]
    pub fn xmp(&self) -> Option<&'a [u8]> {
        self.xmp
    }

    /// Refuses a metadata payload of no bytes, which no reader could tell from a damaged box.
    pub(crate) fn validate(&self) -> Result<()> {
        if self.exif.is_some_and(<[u8]>::is_empty) || self.xmp.is_some_and(<[u8]>::is_empty) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: empty metadata payload",
            ));
        }
        Ok(())
    }

    /// Appends the container around `codestream` to `out`, and returns the number of bytes added.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if `codestream`
    /// does not start with the codestream signature `FF 0A`, as a file already in the container does
    /// not, or if a metadata payload is empty. `out` is then unchanged.
    pub fn write(&self, codestream: &[u8], out: &mut Vec<u8>) -> Result<usize> {
        self.validate()?;
        if JxlFraming::detect(codestream) != JxlFraming::Codestream {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JXL: the container takes a bare codestream (signature FF 0A)",
            ));
        }
        let start = out.len();
        append_box(out, b"JXL ", b"\r\n\x87\n");
        // The major brand, a minor version of 0, and the one compatible brand.
        append_box(out, b"ftyp", b"jxl \0\0\0\0jxl ");
        if self.level != CodestreamLevel::Five {
            append_box(out, b"jxll", &[self.level as u8]);
        }
        if let Some(exif) = self.exif {
            // The payload opens with the offset from its end to the TIFF header, which follows here
            // at once (ISO/IEC 23008-12 §A.2.1).
            append_box(out, b"Exif", &[&[0; 4], exif].concat());
        }
        if let Some(xmp) = self.xmp {
            append_box(out, b"xml ", xmp);
        }
        append_box(out, b"jxlc", codestream);
        Ok(out.len() - start)
    }
}

/// Takes the codestream and its level back out of `file`, a bare codestream or a container: libjxl
/// writes its own container for an image that needs level 10, whatever it is asked.
///
/// A codestream split over `jxlp` boxes is joined, provided they are in order.
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a malformed box, a
/// level other than 5 and 10, `jxlp` boxes that are out of order, or a file with no complete
/// codestream.
#[cfg(any(
    test,
    feature = "test-support",
    all(
        feature = "encode",
        any(not(target_arch = "wasm32"), target_os = "emscripten")
    )
))]
pub(crate) fn into_codestream(file: Vec<u8>) -> Result<(Vec<u8>, CodestreamLevel)> {
    let malformed = || Error::invalid_input(env!("CARGO_PKG_NAME"), "JXL: malformed container");
    if JxlFraming::detect(&file) == JxlFraming::Codestream {
        return Ok((file, CodestreamLevel::Five));
    }
    let mut level = CodestreamLevel::Five;
    let mut parts = Vec::new();
    // Each part opens with its index, from 0, whose top bit marks the last one.
    let mut indices = 0u32..;
    for next in BoxReader::new(&file) {
        let RawBox { ty, body, .. } = next?;
        match &ty {
            b"jxll" => {
                level = match body {
                    [5] => CodestreamLevel::Five,
                    [10] => CodestreamLevel::Ten,
                    _ => return Err(malformed()),
                }
            }
            b"jxlc" => return Ok((body.to_vec(), level)),
            b"jxlp" => {
                let (stated, part) = body.split_first_chunk().ok_or_else(malformed)?;
                let stated = u32::from_be_bytes(*stated);
                if indices.next() != Some(stated % (1 << 31)) {
                    return Err(malformed());
                }
                parts.extend_from_slice(part);
                if stated >= 1 << 31 {
                    return Ok((parts, level));
                }
            }
            _ => {}
        }
    }
    Err(malformed())
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::{CodestreamLevel, JxlContainer, append_box, into_codestream};

    /// Any bytes behind the signature: the container does not read further.
    const CODESTREAM: &[u8] = &[0xFF, 0x0A, 0x55];

    #[test]
    fn every_box_is_written_in_order() {
        let mut out = vec![0xEE];
        let container = JxlContainer::new()
            .with_level(CodestreamLevel::Ten)
            .with_exif(b"II*\0")
            .with_xmp(b"<x/>");
        let written = container.write(CODESTREAM, &mut out).unwrap();
        let expected: &[&[u8]] = &[
            b"\0\0\0\x0CJXL \r\n\x87\n",
            b"\0\0\0\x14ftypjxl \0\0\0\0jxl ",
            b"\0\0\0\x09jxll\x0A",
            b"\0\0\0\x10Exif\0\0\0\0II*\0",
            b"\0\0\0\x0Cxml <x/>",
            b"\0\0\0\x0Bjxlc\xFF\x0A\x55",
        ];
        assert_eq!(out[1..], expected.concat());
        assert_eq!((out[0], written), (0xEE, out.len() - 1));
    }

    #[test]
    fn level_5_without_metadata_is_the_three_boxes_every_file_has() {
        let mut out = Vec::new();
        JxlContainer::new().write(CODESTREAM, &mut out).unwrap();
        assert_eq!(
            out,
            b"\0\0\0\x0CJXL \r\n\x87\n\0\0\0\x14ftypjxl \0\0\0\0jxl \0\0\0\x0Bjxlc\xFF\x0A\x55"
        );
    }

    #[test]
    fn the_accessors_report_the_configuration() {
        assert_eq!(JxlContainer::new().level(), CodestreamLevel::Five);
        assert_eq!(JxlContainer::new().exif(), None);
        assert_eq!(JxlContainer::new().xmp(), None);
        let container = JxlContainer::new()
            .with_level(CodestreamLevel::Ten)
            .with_exif(&[1])
            .with_xmp(&[2]);
        assert_eq!(container.level(), CodestreamLevel::Ten);
        assert_eq!(container.exif(), Some(&[1][..]));
        assert_eq!(container.xmp(), Some(&[2][..]));
    }

    #[test]
    fn what_cannot_be_wrapped_is_refused_and_writes_nothing() {
        let bare = "JXL: the container takes a bare codestream (signature FF 0A)";
        let empty = "JXL: empty metadata payload";
        let mut wrapped = Vec::new();
        JxlContainer::new().write(CODESTREAM, &mut wrapped).unwrap();
        for (container, codestream, message) in [
            (JxlContainer::new(), &[][..], bare),
            (JxlContainer::new(), &[0xFF], bare),
            (JxlContainer::new(), &wrapped, bare),
            (JxlContainer::new().with_exif(&[]), CODESTREAM, empty),
            (JxlContainer::new().with_xmp(&[]), CODESTREAM, empty),
        ] {
            let mut out = vec![0xEE];
            let error = container.write(codestream, &mut out).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
            assert_eq!(error.static_message(), Some(message));
            assert_eq!(out, [0xEE]);
        }
    }

    /// A file of `boxes` alone.
    fn file(boxes: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (ty, payload) in boxes {
            append_box(&mut out, ty, payload);
        }
        out
    }

    #[test]
    fn a_codestream_is_read_back_bare_whole_or_in_parts() {
        let (five, ten) = (CodestreamLevel::Five, CodestreamLevel::Ten);
        for (file, level) in [
            (CODESTREAM.to_vec(), five),
            (file(&[(b"free", b""), (b"jxlc", CODESTREAM)]), five),
            (file(&[(b"jxll", &[5]), (b"jxlc", CODESTREAM)]), five),
            (file(&[(b"jxll", &[10]), (b"jxlc", CODESTREAM)]), ten),
            (
                file(&[
                    (b"jxll", &[10]),
                    (b"jxlp", b"\0\0\0\0\xFF"),
                    (b"xml ", b"<x/>"),
                    (b"jxlp", b"\0\0\0\x01\x0A"),
                    (b"jxlp", b"\x80\0\0\x02\x55"),
                ]),
                ten,
            ),
        ] {
            assert_eq!(into_codestream(file).unwrap(), (CODESTREAM.to_vec(), level));
        }
    }

    #[test]
    fn a_container_without_a_whole_codestream_is_malformed() {
        for boxes in [
            &[(b"free", &b""[..])][..],
            // A level that does not exist.
            &[(b"jxll", &[7]), (b"jxlc", CODESTREAM)],
            // No room for the index.
            &[(b"jxlp", b"\x80\0\0")],
            // Starts at the second part, and stops before the last.
            &[(b"jxlp", b"\x80\0\0\x01\xFF\x0A")],
            &[(b"jxlp", b"\0\0\0\0\xFF\x0A")],
        ] {
            let error = into_codestream(file(boxes)).unwrap_err();
            assert_eq!(error.static_message(), Some("JXL: malformed container"));
        }
        // A box that overruns the file is the box reader's own error.
        assert!(into_codestream(b"\0\0\0\x0Ajxlc\xFF".to_vec()).is_err());
    }
}
