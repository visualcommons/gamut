//! The corpus images, and the refusal of any that is not opaque 8-bit sRGB: a metric fed samples it
//! takes for sRGB and that are not would score something else.

use std::path::{Path, PathBuf};

use gamut_cmm::{IccTransform, transform_in_place};
use gamut_core::{Dimensions, ImageBuf, Rgb8};
use gamut_icc::IccProfile;
use gamut_png::{PngDecoder, PngImage, PngMetadata};

/// One corpus image, as interleaved sRGB.
pub struct Source {
    pub name: String,
    pub rgb: Vec<u8>,
    pub dims: Dimensions,
}

/// Every `*.png` of `dir`, in name order.
///
/// # Errors
///
/// A message naming the first file that is not opaque 8-bit sRGB, or that cannot be read.
pub fn load(dir: &Path) -> Result<Vec<Source>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries
        .map(|entry| entry.map(|e| e.path()).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    paths.retain(|path| path.extension().is_some_and(|e| e == "png"));
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no PNG in {}", dir.display()));
    }
    paths
        .iter()
        .map(|path| {
            let png = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let (rgb, dims) = read(&png).map_err(|e| format!("{}: {e}", path.display()))?;
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            Ok(Source {
                name: name.into_owned(),
                rgb,
                dims,
            })
        })
        .collect()
}

/// The samples of `png`, which must be stored as opaque 8-bit sRGB.
fn read(png: &[u8]) -> Result<(Vec<u8>, Dimensions), String> {
    let decoded = PngDecoder::new().decode(png).map_err(|e| e.to_string())?;
    if decoded.transparency.is_some() {
        return Err("not opaque: it has a transparent colour".to_owned());
    }
    let PngImage::Rgb8(image) = decoded.image else {
        return Err("not opaque 8-bit RGB".to_owned());
    };
    check_srgb(&decoded.metadata)?;
    let dims = image.dimensions();
    Ok((image.into_samples(), dims))
}

/// Refuses colour information that says anything but sRGB. An untagged image passes: sRGB is what
/// an untagged PNG is shown as. Chunks are read in the order PNG gives them precedence (3rd edition,
/// §4.3): cICP, iCCP, sRGB, then gAMA with cHRM.
fn check_srgb(metadata: &PngMetadata) -> Result<(), String> {
    if let Some(cicp) = metadata.cicp {
        // H.273: BT.709 primaries, the sRGB transfer function, full range.
        return match (
            cicp.color_primaries,
            cicp.transfer_function,
            cicp.full_range,
        ) {
            (1, 13, true) => Ok(()),
            _ => Err("its cICP chunk is not sRGB".to_owned()),
        };
    }
    if let Some(icc) = &metadata.icc_profile {
        return check_profile(&icc.profile);
    }
    if metadata.srgb.is_none() && (metadata.gamma.is_some() || metadata.chromaticities.is_some()) {
        return Err("it states a gamma or primaries and not sRGB".to_owned());
    }
    Ok(())
}

/// Refuses a profile that moves any colour of a 17-level grid by more than one code value on the
/// way to sRGB: sRGB profiles from different makers differ in the last bit of their curves.
fn check_profile(icc: &[u8]) -> Result<(), String> {
    let profile = IccProfile::parse(icc).map_err(|e| format!("its ICC profile: {e}"))?;
    let to_srgb = IccTransform::embedded_to_srgb(&profile).map_err(|e| e.to_string())?;
    let level = |i: u32| (i * 255 / 16) as u8;
    let grid: Vec<u8> = (0..17 * 17 * 17)
        .flat_map(|i| [level(i / 289), level(i / 17 % 17), level(i % 17)])
        .collect();
    let dims = Dimensions::new(17 * 17, 17).map_err(|e| e.to_string())?;
    let mut shown = ImageBuf::<Rgb8>::new(grid.clone(), dims).map_err(|e| e.to_string())?;
    transform_in_place(&to_srgb, &mut shown).map_err(|e| e.to_string())?;
    let moved = grid
        .iter()
        .zip(shown.as_samples())
        .map(|(a, b)| a.abs_diff(*b))
        .max();
    match moved {
        Some(0 | 1) => Ok(()),
        _ => Err(format!(
            "its ICC profile is not sRGB: it moves a colour by {} code values",
            moved.unwrap_or_default()
        )),
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{EncodeImage, Gray8, ImageRef, Pixel, Rgb16, Rgba8};
    use gamut_icc::BuiltinProfile;
    use gamut_png::{Cicp, PngEncoder, SrgbIntent};

    use super::*;

    fn png<P: Pixel>(encoder: PngEncoder, samples: &[P::Sample]) -> Vec<u8>
    where
        PngEncoder: EncodeImage<P>,
    {
        let image = ImageRef::<P>::new(samples, Dimensions::new(2, 1).unwrap()).unwrap();
        encoder.encode_to_vec(image).unwrap()
    }

    const RGB: [u8; 6] = [10, 20, 30, 200, 100, 0];

    fn rgb(encoder: PngEncoder) -> Result<(Vec<u8>, Dimensions), String> {
        read(&png::<Rgb8>(encoder, &RGB))
    }

    /// An RGB8 file whose `tRNS` chunk makes one colour transparent: a disc of more colours than a
    /// palette holds, on a transparent ground large enough for the encoder to pay for the chunk.
    fn colour_keyed() -> Vec<u8> {
        const SIDE: u8 = 128;
        let samples: Vec<u8> = (0..SIDE)
            .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let (dx, dy) = (i32::from(x) - 64, i32::from(y) - 64);
                if dx * dx + dy * dy < 42 * 42 {
                    [x * 2, y * 2, 200, 255]
                } else {
                    [1, 2, 3, 0]
                }
            })
            .collect();
        let dims = Dimensions::new(SIDE.into(), SIDE.into()).unwrap();
        let image = ImageRef::<Rgba8>::new(&samples, dims).unwrap();
        let file = PngEncoder::new()
            .with_auto_reduce(true)
            .encode_to_vec(image)
            .unwrap();
        let decoded = PngDecoder::new().decode(&file).unwrap();
        assert!(matches!(decoded.image, PngImage::Rgb8(_)) && decoded.transparency.is_some());
        file
    }

    fn profile(builtin: BuiltinProfile) -> Vec<u8> {
        IccProfile::builtin(builtin).unwrap().to_bytes().unwrap()
    }

    #[test]
    fn opaque_eight_bit_srgb_is_read_as_stored() {
        for encoder in [
            PngEncoder::new(),
            PngEncoder::new().with_srgb(SrgbIntent::Perceptual),
            PngEncoder::new().with_icc_profile(&profile(BuiltinProfile::Srgb)),
            PngEncoder::new().with_cicp(Cicp::new(1, 13, true)),
        ] {
            assert_eq!(rgb(encoder).unwrap().0, RGB);
        }
    }

    #[test]
    fn another_pixel_layout_is_refused() {
        let encoder = PngEncoder::new;
        for file in [
            png::<Gray8>(encoder(), &[1, 200]),
            png::<Rgb16>(encoder(), &[1, 2, 3, 4, 5, 60_001]),
            png::<Rgba8>(encoder(), &[10, 20, 30, 40, 50, 60, 70, 80]),
            colour_keyed(),
        ] {
            assert!(read(&file).unwrap_err().contains("not opaque"));
        }
    }

    #[test]
    fn another_colour_space_is_refused() {
        for encoder in [
            PngEncoder::new().with_icc_profile(&profile(BuiltinProfile::DisplayP3)),
            PngEncoder::new().with_cicp(Cicp::new(12, 13, true)),
            PngEncoder::new().with_cicp(Cicp::new(1, 13, false)),
            PngEncoder::new().with_gamma(100_000),
        ] {
            assert!(rgb(encoder).is_err());
        }
    }
}
