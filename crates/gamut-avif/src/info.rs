//! [`AvifDecoder::info`]: what a file says about its image, without decoding it.

use gamut_av1::SequenceHeader;
use gamut_color::{BitDepth, ChromaSubsampling};
use gamut_core::{Cicp, Error, Result};
use gamut_heif::{HeifImage, HeifItem, ItemKind};
use gamut_isobmff::ColourInformation;

#[cfg(doc)]
use crate::container::AvifContainer;
use crate::container::sequence_header;
use crate::decoder::AvifDecoder;

/// What [`AvifDecoder::info`] reads about a file without decoding it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvifInfo {
    /// The bit depth the colour samples are coded at.
    pub bit_depth: BitDepth,
    /// Whether the image is coded without chroma, so that decoded pixels are grey.
    pub monochrome: bool,
    /// The bit depth of the alpha auxiliary, which may differ from that of the colour, or `None`
    /// where the image has none. For a `grid` whose tiles have alpha of their own, that of the
    /// first tile.
    pub alpha_bit_depth: Option<BitDepth>,
    /// Whether the colour is declared multiplied by alpha ([`HeifImage::is_premultiplied`]). The
    /// RGBA surfaces divide it back out unless [`AvifDecoder::with_unpremultiply`] turns that off.
    pub premultiplied: bool,
    /// The colour the RGBA surfaces convert with: the `nclx` `colr` property, or else what the AV1
    /// sequence header signals. A backend that reports a colour of its own is not consulted.
    pub cicp: Cicp,
    /// The ICC profile, which describes the decoded RGB where there is one.
    pub icc_profile: Option<Vec<u8>>,
    /// Whether the file holds a gain map, as ISO 21496-1 stores it (a `tmap` item) or as Apple
    /// does (an auxiliary image). Decoding does not apply it.
    pub has_gain_map: bool,
}

/// The `aux_type` of the gain map in Apple's HDR photos.
const APPLE_GAIN_MAP: &str = "urn:com:apple:photo:2020:aux:hdrgainmap";

/// `item`, the first item it is derived from, and so on down to the coded one.
fn lineage<'a>(image: &'a HeifImage, item: HeifItem<'a>) -> Result<Vec<HeifItem<'a>>> {
    let mut lineage = vec![item];
    let mut item = item;
    while matches!(
        item.kind(),
        ItemKind::Grid | ItemKind::Identity | ItemKind::Overlay
    ) {
        let source = item.derivation_target_ids().first();
        item = source
            .and_then(|&id| image.item(id))
            // A chain without a cycle is no longer than the file has items.
            .filter(|_| lineage.len() < image.as_isobmff().items.len())
            .ok_or_else(|| {
                Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "AVIF: a derived item does not lead to a coded one",
                )
            })?;
        lineage.push(item);
    }
    Ok(lineage)
}

/// The sequence header of the coded item that ends `lineage`, which is never empty.
fn coded_header(lineage: &[HeifItem<'_>]) -> Result<SequenceHeader> {
    sequence_header(lineage[lineage.len() - 1])
}

impl AvifDecoder {
    /// What the file's boxes and AV1 sequence headers say about its primary image and the alpha of
    /// it, without decoding any pixels. No backend is involved.
    ///
    /// A derived image is described by the coded one it is made from: the source of an `iden`, the
    /// first tile of a `grid`, the first input of an `iovl`.
    ///
    /// # Errors
    ///
    /// Any error [`AvifContainer::parse`] would return for `data` but those of its byte accounting,
    /// an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a derivation
    /// that names no item or does not end, and the errors of [`AvifContainer::av1_sequence_header`]
    /// for a coded item reached.
    pub fn info(&self, data: &[u8]) -> Result<AvifInfo> {
        let image = Self::parse(data)?;
        let primary = lineage(&image, image.primary_item())?;
        let header = coded_header(&primary)?;
        // The alpha is that of the first item on the way down to have one, as in decoding.
        let alpha = primary
            .iter()
            .find_map(|item| image.alpha_auxiliary_of(item.id()));
        let alpha_bit_depth = match alpha {
            Some(alpha) => Some(coded_header(&lineage(&image, alpha)?)?.color.bit_depth),
            None => None,
        };
        let nclx = primary
            .iter()
            .find_map(|item| match item.presentation_colour() {
                Some(ColourInformation::Nclx(cicp)) => Some(*cicp),
                _ => None,
            });
        Ok(AvifInfo {
            bit_depth: header.color.bit_depth,
            monochrome: header.color.subsampling == ChromaSubsampling::Cs400,
            alpha_bit_depth,
            premultiplied: primary.iter().any(|item| image.is_premultiplied(item.id())),
            cicp: nclx.unwrap_or(header.color.cicp),
            icc_profile: primary
                .iter()
                .find_map(|item| item.icc_profile())
                .map(<[u8]>::to_vec),
            has_gain_map: image.items().any(|item| {
                item.kind() == ItemKind::Unknown(*b"tmap")
                    || item.auxiliary_type() == Some(APPLE_GAIN_MAP)
            }),
        })
    }
}
