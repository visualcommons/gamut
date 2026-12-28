//! Use case: a phone photo in Display P3 becomes an sRGB JPEG for software that ignores profiles.
//!
//! Dropping the profile without converting is the common mistake: the colours look washed out.
//! Only the `cmm`, `jpeg` and `png` features are on, so this also shows that `cmm` alone gives a
//! caller everything a transform needs.

use gamut::cmm::{IccTransform, TransformOptions, transform_in_place};
use gamut::core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, Rgb8};
use gamut::icc::{BuiltinProfile, IccProfile, RenderingIntent};
use gamut::jpeg::{ChromaSubsampling, JpegDecoder, JpegEncoder};
use gamut::png::{PngDecoder, PngEncoder};

/// Colours in Display P3, and the same colours in sRGB.
///
/// The sRGB values are computed from the two colour spaces' definitions, not taken from gamut. The
/// last is outside sRGB, so its red and green channels stop at the limits.
const COLOURS: [([u8; 3], [u8; 3]); 4] = [
    ([255, 255, 255], [255, 255, 255]),
    ([128, 128, 128], [128, 128, 128]),
    ([180, 120, 90], [190, 117, 84]),
    ([255, 0, 0], [255, 0, 0]),
];

/// Each colour fills a square this wide.
const PATCH: usize = 16;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let photo = sample_photo()?;

    let embedded = PngDecoder::new()
        .metadata(&photo)?
        .icc_profile
        .ok_or("the photo has no profile")?;
    let source = IccProfile::parse(&embedded.profile)?;
    let srgb = IccProfile::builtin(BuiltinProfile::Srgb).ok_or("sRGB is built in")?;
    let options =
        TransformOptions::default().with_intent(RenderingIntent::MediaRelativeColorimetric);

    let mut image: ImageBuf<Rgb8> = PngDecoder::new().decode_image(&photo)?;
    transform_in_place(&IccTransform::between(&source, &srgb, options)?, &mut image)?;
    let jpeg = JpegEncoder::new()
        .with_quality(95)
        .with_subsampling(ChromaSubsampling::Cs444)
        .encode_to_vec(image.as_ref())?;

    // What the reader of the JPEG relies on: each patch shows the right sRGB colour.
    let shown: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&jpeg)?;
    for (index, (p3, expected)) in COLOURS.iter().enumerate() {
        let centre = (index * PATCH + PATCH / 2) as u32;
        let actual = shown.as_ref().pixel(centre, PATCH as u32 / 2);
        let close = actual
            .iter()
            .zip(expected)
            .all(|(a, e)| a.abs_diff(*e) <= 3);
        assert!(close, "P3 {p3:?} shows as {actual:?}, not {expected:?}");
    }
    Ok(())
}

/// A row of colour patches, stored as a PNG with a Display P3 profile.
fn sample_photo() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let row: Vec<u8> = COLOURS
        .iter()
        .flat_map(|(p3, _)| p3.repeat(PATCH))
        .collect();
    let size = Dimensions::new((COLOURS.len() * PATCH) as u32, PATCH as u32)?;
    let image = ImageBuf::<Rgb8>::new(row.repeat(PATCH), size)?;
    let profile = IccProfile::builtin(BuiltinProfile::DisplayP3).ok_or("P3 is built in")?;
    Ok(PngEncoder::new()
        .with_icc_profile(&profile.to_bytes()?)
        .encode_to_vec(image.as_ref())?)
}
