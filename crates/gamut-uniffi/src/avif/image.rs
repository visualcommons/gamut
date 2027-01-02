//! The parsed-container object: what a caller needs to drive an AV1 decoder of its own.

use gamut::avif::{AvifContainer, HeifImage, HeifItem, ItemKind};

use crate::GamutError;

/// The size of an image in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ImageDimensions {
    /// The number of columns.
    pub width: u32,
    /// The number of rows.
    pub height: u32,
}

/// A parsed AVIF file. It owns what it holds, so it outlives the bytes it was parsed from.
#[derive(Debug, uniffi::Object)]
pub struct AvifImage {
    inner: HeifImage,
}

/// The AV1 codestream of `item`, if it is a coded AV1 item: a derived one has no single
/// codestream.
fn av1_payload(item: HeifItem<'_>) -> Result<&[u8], GamutError> {
    if item.kind() == (ItemKind::CodedImage { codec: *b"av01" }) {
        Ok(&item.as_isobmff_item().payload)
    } else {
        Err(GamutError::Unsupported(format!(
            "image item {} is not a single AV1 codestream",
            item.id()
        )))
    }
}

#[uniffi::export]
impl AvifImage {
    /// Parses an AVIF file.
    ///
    /// # Errors
    ///
    /// [`GamutError::InvalidInput`] for a malformed file, [`GamutError::Unsupported`] for one out
    /// of scope, such as an image sequence.
    #[uniffi::constructor]
    pub fn parse(data: Vec<u8>) -> Result<Self, GamutError> {
        Ok(Self {
            inner: AvifContainer::parse(&data)?.image().clone(),
        })
    }

    /// The primary image's stored size, before any rotation, mirroring or cropping a reader
    /// applies for display.
    ///
    /// # Errors
    ///
    /// [`GamutError::InvalidInput`] when the file does not state one.
    pub fn dimensions(&self) -> Result<ImageDimensions, GamutError> {
        match self.inner.primary_item().dimensions() {
            Some(size) => Ok(ImageDimensions {
                width: size.width(),
                height: size.height(),
            }),
            None => Err(GamutError::InvalidInput(
                "the primary image states no dimensions".into(),
            )),
        }
    }

    /// The primary image's AV1 codestream, a low-overhead OBU stream.
    ///
    /// # Errors
    ///
    /// [`GamutError::Unsupported`] when the primary image is derived (a grid or an overlay) or is
    /// not AV1.
    pub fn primary_codestream(&self) -> Result<Vec<u8>, GamutError> {
        av1_payload(self.inner.primary_item()).map(<[u8]>::to_vec)
    }

    /// The AV1 codestream of the primary image's alpha, if it has one.
    ///
    /// # Errors
    ///
    /// [`GamutError::Unsupported`] when the alpha image is derived or is not AV1.
    pub fn alpha_codestream(&self) -> Result<Option<Vec<u8>>, GamutError> {
        self.inner
            .alpha_auxiliary_of(self.inner.primary_item().id())
            .map(|alpha| av1_payload(alpha).map(<[u8]>::to_vec))
            .transpose()
    }

    /// The body of the primary image's `av1C` codec-configuration record, if it carries one.
    ///
    /// # Errors
    ///
    /// As [`primary_codestream`](Self::primary_codestream).
    pub fn av1c(&self) -> Result<Option<Vec<u8>>, GamutError> {
        let primary = self.inner.primary_item();
        av1_payload(primary)?;
        Ok(primary
            .codec_configuration()
            .filter(|(kind, _)| *kind == b"av1C")
            .map(|(_, body)| body.to_vec()))
    }

    /// The Exif payload describing the primary image, if any. It is raw: a 4-byte big-endian
    /// offset comes first, and the TIFF stream starts that many bytes after it.
    pub fn exif(&self) -> Option<Vec<u8>> {
        self.inner
            .exif()
            .map(|item| item.as_isobmff_item().payload.to_vec())
    }

    /// The XMP packet describing the primary image, if any.
    pub fn xmp(&self) -> Option<Vec<u8>> {
        self.inner
            .xmp()
            .map(|item| item.as_isobmff_item().payload.to_vec())
    }

    /// The primary image's ICC profile, if any.
    pub fn icc_profile(&self) -> Option<Vec<u8>> {
        self.inner.primary_item().icc_profile().map(<[u8]>::to_vec)
    }

    /// Whether the primary image's colour is premultiplied by its alpha.
    pub fn is_premultiplied(&self) -> bool {
        self.inner.is_premultiplied(self.inner.primary_item().id())
    }
}

#[cfg(test)]
mod tests {
    //! Files come from the Rust `AvifEncoder`, and `AvifContainer` says what is in them; the shapes
    //! that encoder never writes are edits of its parsed model.

    use gamut::avif::{AlphaMode, AvifEncoder};
    use gamut::core::{Dimensions, EncodeImage, ImageRef, Pixel, Rgb8, Rgba8};

    use super::*;

    /// A 6×4 file the Rust encoder writes for a ramp of `P` samples.
    fn fixture<P: Pixel<Sample = u8>>(encoder: &AvifEncoder) -> Vec<u8>
    where
        AvifEncoder: EncodeImage<P>,
    {
        let samples: Vec<u8> = (0..24 * P::CHANNELS)
            .map(|i| (i * 13 % 256) as u8)
            .collect();
        let image = ImageRef::<P>::new(&samples, Dimensions::new(6, 4).unwrap()).unwrap();
        encoder.encode_to_vec(image).unwrap()
    }

    /// The image an edit makes of the parsed file; the edit names the item list, primary first.
    macro_rules! edited {
        ($file:expr, $items:ident => $edit:expr) => {{
            let mut model = AvifImage::parse($file).unwrap().inner.as_isobmff().clone();
            let primary = model.primary_item_id;
            model.items.sort_by_key(|item| item.id != primary);
            let $items = &mut model.items;
            $edit;
            AvifImage {
                inner: HeifImage::new(model).unwrap(),
            }
        }};
    }

    #[test]
    fn accessors_return_what_the_file_holds() {
        let file = fixture::<Rgba8>(
            &AvifEncoder::new()
                .with_exif(b"MM\0\x2a\0\0\0\x08\0\0")
                .with_xmp(b"<x:xmpmeta/>")
                .with_icc_profile(b"icc bytes")
                .with_alpha_mode(AlphaMode::Premultiplied),
        );
        let container = AvifContainer::parse(&file).unwrap();
        let primary = container.image().primary_item();
        let alpha = container.image().alpha_auxiliary_of(primary.id()).unwrap();
        let payload = |item: HeifItem<'_>| item.as_isobmff_item().payload.to_vec();
        assert_ne!(payload(primary), payload(alpha));

        let image = AvifImage::parse(file.clone()).unwrap();
        assert_eq!(
            image.dimensions(),
            Ok(ImageDimensions {
                width: 6,
                height: 4
            })
        );
        assert_eq!(image.primary_codestream(), Ok(payload(primary)));
        assert_eq!(image.alpha_codestream(), Ok(Some(payload(alpha))));
        let (_, record) = primary.codec_configuration().unwrap();
        assert_eq!(image.av1c(), Ok(Some(record.to_vec())));
        assert_eq!(
            image.exif().unwrap(),
            b"\0\0\0\0MM\0\x2a\0\0\0\x08\0\0",
            "the raw payload keeps HEIF's offset prefix"
        );
        assert_eq!(image.xmp().unwrap(), b"<x:xmpmeta/>");
        assert_eq!(image.icc_profile().unwrap(), b"icc bytes");
        assert!(image.is_premultiplied());
    }

    #[test]
    fn absent_payloads_are_none() {
        let image = AvifImage::parse(fixture::<Rgb8>(&AvifEncoder::new())).unwrap();
        assert_eq!(image.alpha_codestream(), Ok(None));
        assert_eq!(image.exif(), None);
        assert_eq!(image.xmp(), None);
        assert_eq!(image.icc_profile(), None);
        assert!(!image.is_premultiplied());
    }

    #[test]
    fn a_primary_item_without_properties_has_no_size_and_no_record() {
        let file = fixture::<Rgb8>(&AvifEncoder::new());
        let image = edited!(file, items => items[0].properties.clear());
        assert!(matches!(
            image.dimensions(),
            Err(GamutError::InvalidInput(_))
        ));
        assert_eq!(image.av1c(), Ok(None));
    }

    #[test]
    fn items_without_a_single_av1_codestream_are_unsupported() {
        let unsupported = |result| matches!(result, Err(GamutError::Unsupported(_)));
        let file = fixture::<Rgba8>(&AvifEncoder::new());
        for item_type in [*b"grid", *b"hvc1"] {
            let image = edited!(file.clone(), items => items[0].item_type =
                item_type);
            assert!(unsupported(image.primary_codestream().map(Some)));
            assert!(unsupported(image.av1c()));
            assert!(!unsupported(image.alpha_codestream()));
        }
        let image = edited!(file, items => items[1].item_type = *b"grid");
        assert!(unsupported(image.alpha_codestream()));
    }

    #[test]
    fn a_malformed_file_is_invalid_input() {
        assert!(matches!(
            AvifImage::parse(vec![0; 16]),
            Err(GamutError::InvalidInput(_))
        ));
    }
}
