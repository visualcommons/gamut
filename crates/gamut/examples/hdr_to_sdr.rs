//! Use case: an HDR AVIF needs an ordinary 8-bit copy for a screen without HDR.
//!
//! Highlights stay distinct instead of merging into white, and shadows do not turn black. The tone
//! mapper keeps the BT.2020 primaries, so the copy says so.

use gamut::avif::{AvifDecoder, AvifEncoder, BitDepth, ColorPrimaries, TransferCharacteristics};
use gamut::core::luminance::BT2020_LUMA_WEIGHTS;
use gamut::core::{Cicp, DecodeImage, Dimensions, EncodeImage, ImageBuf, Rgb8, Rgb16};
use gamut::png::{PngDecoder, PngEncoder};
use gamut::tonemap::{CurveToneMapper, Hable, HdrToSdr};

/// PQ signals for about 1, 10, 100, 400 and 1000 cd/m², darkest first.
const PQ_STEPS: [f32; 5] = [0.15, 0.30, 0.51, 0.65, 0.75];
const PATCH: usize = 16;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let hdr = sample_hdr()?;

    // Read what the file says it is before choosing a conversion.
    let colour = AvifDecoder::new().info(&hdr)?.cicp;
    let code_points = (colour.color_primaries, colour.transfer_characteristics);
    assert_eq!(code_points, (9, 16), "BT.2020 primaries, PQ transfer");

    // Mastered at 1000 cd/m², which is 10 times SDR white.
    let mapper =
        CurveToneMapper::new(Hable::default(), 10.0)?.with_luma_weights(BT2020_LUMA_WEIGHTS)?;
    let convert = HdrToSdr::new(TransferCharacteristics::Pq, mapper)?;

    let image: ImageBuf<Rgb16> = AvifDecoder::new().decode_image(&hdr)?;
    let (pixels, _) = image.as_samples().as_chunks::<3>();
    let samples = pixels
        .iter()
        .flat_map(|pixel| convert.convert_rgb(pixel.map(|s| f32::from(s) / 65535.0)))
        .map(|sample| (sample * 255.0).round() as u8)
        .collect();
    let sdr = ImageBuf::<Rgb8>::new(samples, image.dimensions())?;

    // The same primaries, now with the sRGB curve (number 13 in ITU-T H.273).
    let label = Cicp {
        transfer_characteristics: 13,
        ..colour
    }
    .try_into()?;
    let png = PngEncoder::new()
        .with_cicp(label)
        .encode_to_vec(sdr.as_ref())?;

    // What the viewer relies on.
    let shown: ImageBuf<Rgb8> = PngDecoder::new().decode_image(&png)?;
    assert_eq!(PngDecoder::new().metadata(&png)?.cicp, Some(label));
    let steps: Vec<u8> = (0..PQ_STEPS.len())
        .map(|step| shown.as_ref().pixel((step * PATCH + PATCH / 2) as u32, 8)[0])
        .collect();
    assert!(steps[0] > 0, "the shadow turned black: {steps:?}");
    assert!(
        steps.windows(2).all(|pair| pair[1] >= pair[0] + 10),
        "neighbouring steps merged: {steps:?}"
    );
    Ok(())
}

/// Grey steps up to 1000 cd/m², as a 10-bit BT.2020 PQ AVIF.
fn sample_hdr() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let row: Vec<u16> = PQ_STEPS
        .iter()
        .flat_map(|signal| [(signal * 65535.0) as u16; PATCH * 3])
        .collect();
    let size = Dimensions::new((PQ_STEPS.len() * PATCH) as u32, PATCH as u32)?;
    let image = ImageBuf::<Rgb16>::new(row.repeat(PATCH), size)?;
    Ok(AvifEncoder::lossless()
        .with_bit_depth(BitDepth::Ten)
        .with_primaries(ColorPrimaries::Bt2020)
        .with_transfer(TransferCharacteristics::Pq)
        .encode_to_vec(image.as_ref())?)
}
