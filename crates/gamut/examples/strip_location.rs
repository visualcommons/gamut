//! Use case: a photo-sharing service removes private metadata before it publishes a JPEG.
//!
//! The published file has no location, serial number or thumbnail. It still displays the right way
//! up and in the right colours.

use gamut::core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, Rgb8};
use gamut::exif::{ByteOrder, Exif, ExifTag, Value};
use gamut::icc::{BuiltinProfile, IccProfile};
use gamut::jpeg::{JpegDecoder, JpegEncoder};
use gamut::metadata::{Metadata, MetadataSink, TypedMetadata};

const SERIAL: &str = "SN-0042-PRIVATE";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let original = sample_photo()?;
    let private = JpegDecoder::new().metadata(&original)?.metadata()?;
    let private_exif = private.exif.as_ref().ok_or("the sample has EXIF")?;
    assert!(private_exif.gps().is_some(), "the sample has a location");

    // Copy what may be public instead of deleting what is private. Private data also hides in the
    // thumbnail, the MakerNote and XMP, and a list of things to delete never gets them all.
    let mut public_exif = Exif::new(private_exif.byte_order());
    if let Some(orientation) = private_exif.get_tag(ExifTag::Orientation) {
        public_exif.set_tag(ExifTag::Orientation, orientation.clone());
    }
    let public = Metadata::from_carriers(Some(public_exif), None, private.icc.clone());

    let image: ImageBuf<Rgb8> = JpegDecoder::new().decode_image(&original)?;
    let published = JpegEncoder::new()
        .with_quality(90)
        .with_metadata(&public)?
        .encode_to_vec(image.as_ref())?;

    // What the service relies on.
    let served = JpegDecoder::new().metadata(&published)?.metadata()?;
    let served_exif = served.exif.as_ref().ok_or("EXIF is missing")?;
    assert!(served_exif.gps_ifd().is_none(), "the location is published");
    assert!(
        served_exif.thumbnail().is_none(),
        "a thumbnail is published"
    );
    assert_eq!(served_exif.orientation(), Some(6), "the photo would turn");
    assert_eq!(served.icc, private.icc, "the colours would change");

    // Look for the bytes too, so the check does not depend on how they are parsed.
    let holds_serial = |file: &[u8]| file.windows(SERIAL.len()).any(|w| w == SERIAL.as_bytes());
    assert!(holds_serial(&original), "the sample has a serial number");
    assert!(!holds_serial(&published), "the serial number is published");
    Ok(())
}

/// A 32x24 portrait photo taken at 48.8584 N, 2.2945 E.
fn sample_photo() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let image = ImageBuf::<Rgb8>::new(vec![120; 32 * 24 * 3], Dimensions::new(32, 24)?)?;

    let mut exif = Exif::new(ByteOrder::BigEndian);
    exif.set_tag(ExifTag::Orientation, Value::Short(vec![6]));
    exif.set_tag(ExifTag::BodySerialNumber, Value::Ascii(SERIAL.to_owned()));
    exif.set_tag(ExifTag::GpsLatitudeRef, Value::Ascii("N".to_owned()));
    exif.set_tag(
        ExifTag::GpsLatitude,
        Value::Rational(vec![(48, 1), (51, 1), (3024, 100)]),
    );
    exif.set_tag(ExifTag::GpsLongitudeRef, Value::Ascii("E".to_owned()));
    exif.set_tag(
        ExifTag::GpsLongitude,
        Value::Rational(vec![(2, 1), (17, 1), (4020, 100)]),
    );
    exif.set_thumbnail(JpegEncoder::new().encode_to_vec(image.as_ref())?);

    let profile = IccProfile::builtin(BuiltinProfile::DisplayP3);
    let metadata = Metadata::from_carriers(Some(exif), None, profile);
    Ok(JpegEncoder::new()
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?)
}
