//! Use case: an archive replaces its 16-bit TIFF masters with smaller lossless JPEG XL files.
//!
//! Every sample comes back exactly, and so does the EXIF. The pure-Rust encoder does it, so the
//! archive needs no C++ toolchain.

use gamut::core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, Rgb16};
use gamut::exif::{ByteOrder, Exif, ExifTag, Value};
use gamut::jxl::{JxlDecoder, JxlEncoder, PureJxlEncoder};
use gamut::metadata::{Metadata, MetadataSink, TypedMetadata};
use gamut::tiff::{TiffDecoder, TiffEncoder};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let master = sample_master()?;
    let image: ImageBuf<Rgb16> = TiffDecoder::new().decode_image(&master)?;
    let metadata = TiffDecoder::new().metadata(&master)?.metadata()?;

    let archived = JxlEncoder::lossless()
        .with_backend(PureJxlEncoder::new())
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?;

    // What the archive relies on before it deletes the TIFF.
    let restored: ImageBuf<Rgb16> = JxlDecoder::new().decode_image(&archived)?;
    assert_eq!(restored.dimensions(), image.dimensions());
    assert!(
        restored.as_samples() == image.as_samples(),
        "a sample changed"
    );
    let restored_metadata = JxlDecoder::new().metadata(&archived)?.metadata()?;
    let artist = |metadata: &Metadata| {
        let exif = metadata.exif.as_ref()?;
        exif.get_tag(ExifTag::Artist).cloned()
    };
    assert_eq!(
        artist(&restored_metadata),
        Some(Value::Ascii("A. Photographer".to_owned()))
    );
    assert!(
        archived.len() < master.len(),
        "the archive grew: {} to {} bytes",
        master.len(),
        archived.len()
    );
    Ok(())
}

/// A 96x64 gradient that uses all 16 bits, credited to its photographer.
fn sample_master() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let (width, height) = (96_u32, 64_u32);
    let pixels = (0..height)
        .flat_map(|y| {
            (0..width).flat_map(move |x| [(x * 677) as u16, (y * 1021) as u16, (x * y + 1) as u16])
        })
        .collect();
    let image = ImageBuf::<Rgb16>::new(pixels, Dimensions::new(width, height)?)?;

    let mut exif = Exif::new(ByteOrder::LittleEndian);
    exif.set_tag(ExifTag::Artist, Value::Ascii("A. Photographer".to_owned()));
    let metadata = Metadata::from_carriers(Some(exif), None, None);
    Ok(TiffEncoder::new()
        .with_metadata(&metadata)?
        .encode_to_vec(image.as_ref())?)
}
