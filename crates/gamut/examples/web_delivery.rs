//! Use case: a site takes one PNG upload and serves it as AVIF, WebP and JPEG.
//!
//! Every output keeps the size, looks like the upload, and still carries its colour profile and
//! EXIF.

use gamut::avif::{AvifDecoder, AvifEncoder};
use gamut::core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, Rgb8};
use gamut::exif::{ByteOrder, Exif, ExifTag, Value};
use gamut::icc::{BuiltinProfile, IccProfile};
use gamut::jpeg::{JpegDecoder, JpegEncoder};
use gamut::metadata::{Metadata, MetadataSink, TypedMetadata};
use gamut::png::{PngDecoder, PngEncoder};
use gamut::webp::{WebpDecoder, WebpEncoder};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let upload = sample_upload()?;

    // Decode once, then hand the same pixels and metadata to every encoder.
    let image: ImageBuf<Rgb8> = PngDecoder::new().decode_image(&upload)?;
    let metadata = PngDecoder::new().metadata(&upload)?.metadata()?;

    let avif = AvifEncoder::lossy(80)
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?;
    let webp = WebpEncoder::lossy(80)
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?;
    let jpeg = JpegEncoder::new()
        .with_quality(85)
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?;

    // What the site relies on.
    check(
        "AVIF",
        &image,
        &metadata,
        AvifDecoder::new().decode_image(&avif)?,
        AvifDecoder::new().metadata(&avif)?.metadata()?,
    );
    check(
        "WebP",
        &image,
        &metadata,
        WebpDecoder::new().decode_image(&webp)?,
        WebpDecoder::new().metadata(&webp)?.metadata()?,
    );
    check(
        "JPEG",
        &image,
        &metadata,
        JpegDecoder::new().decode_image(&jpeg)?,
        JpegDecoder::new().metadata(&jpeg)?.metadata()?,
    );
    Ok(())
}

fn check(
    format: &str,
    source: &ImageBuf<Rgb8>,
    source_metadata: &Metadata,
    served: ImageBuf<Rgb8>,
    served_metadata: Metadata,
) {
    assert_eq!(served.dimensions(), source.dimensions(), "{format}: size");
    let total: u64 = served
        .as_samples()
        .iter()
        .zip(source.as_samples())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    let mean = total as f64 / source.as_samples().len() as f64;
    assert!(mean < 4.0, "{format}: mean error {mean:.2} of 255");

    assert!(served_metadata.icc.is_some(), "{format}: no ICC profile");
    assert_eq!(served_metadata.icc, source_metadata.icc, "{format}: ICC");
    let camera = served_metadata.exif.as_ref().and_then(Exif::make);
    assert_eq!(camera, Some("Example Camera"), "{format}: EXIF");
}

/// A 64x48 gradient with a Display P3 profile and a camera name.
fn sample_upload() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let (width, height) = (64, 48);
    let pixels = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [(x * 4) as u8, (y * 5) as u8, 128]))
        .collect();
    let image = ImageBuf::<Rgb8>::new(pixels, Dimensions::new(width, height)?)?;

    let mut exif = Exif::new(ByteOrder::LittleEndian);
    exif.set_tag(ExifTag::Make, Value::Ascii("Example Camera".to_owned()));
    let profile = IccProfile::builtin(BuiltinProfile::DisplayP3);
    let metadata = Metadata::from_carriers(Some(exif), None, profile);

    Ok(PngEncoder::new()
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?)
}
