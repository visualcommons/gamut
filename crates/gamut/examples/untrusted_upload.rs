//! Use case: a server decodes files from strangers.
//!
//! The server sets one size limit for every format. A file past the limit, a cut-off file and a
//! file of another type each give an error the server can handle, and never a panic.

use gamut::avif::{AvifDecoder, AvifEncoder};
use gamut::core::{DecodeImage, DecodeLimits, Dimensions, EncodeImage, Error, ImageBuf, Rgb8};
use gamut::jpeg::{JpegDecoder, JpegEncoder};
use gamut::png::{PngDecoder, PngEncoder};
use gamut::webp::{WebpDecoder, WebpEncoder};

/// The largest upload the server accepts: 4096 pixels in total.
const LIMITS: DecodeLimits = DecodeLimits::new().with_max_pixels(64 * 64);

type Decoder = Box<dyn DecodeImage<Rgb8>>;
type Encoder = Box<dyn EncodeImage<Rgb8>>;

fn main() -> Result<(), Error> {
    // Every codec has the same two traits, so a server can keep them in one table.
    let formats: [(&str, Decoder, Encoder); 4] = [
        (
            "PNG",
            Box::new(PngDecoder::new().with_limits(LIMITS)),
            Box::new(PngEncoder::new()),
        ),
        (
            "JPEG",
            Box::new(JpegDecoder::new().with_limits(LIMITS)),
            Box::new(JpegEncoder::new()),
        ),
        (
            "WebP",
            Box::new(WebpDecoder::new().with_limits(LIMITS)),
            Box::new(WebpEncoder::lossless()),
        ),
        (
            "AVIF",
            Box::new(AvifDecoder::new().with_limits(LIMITS)),
            Box::new(AvifEncoder::lossy(60)),
        ),
    ];

    for (name, decoder, encoder) in &formats {
        let accepted = encoder.encode_to_vec(sample(64, 64)?.as_ref())?;
        let image = decoder.decode_image(&accepted)?;
        assert_eq!(image.dimensions(), Dimensions::new(64, 64)?, "{name}");

        let too_large = encoder.encode_to_vec(sample(65, 64)?.as_ref())?;
        assert!(decoder.decode_image(&too_large).is_err(), "{name}: limit");

        // Cut the file at many places. Some decoders return the part they could read, which is
        // fine. The image must then still have the size the file declares.
        for length in (0..accepted.len()).step_by(accepted.len() / 40 + 1) {
            if let Ok(image) = decoder.decode_image(&accepted[..length]) {
                assert_eq!(image.dimensions(), Dimensions::new(64, 64)?, "{name}: cut");
            }
        }
        assert!(decoder.decode_image(&accepted[..16]).is_err(), "{name}");
        assert!(decoder.decode_image(b"not an image").is_err(), "{name}");
    }
    Ok(())
}

/// A small gradient.
fn sample(width: u32, height: u32) -> Result<ImageBuf<Rgb8>, Error> {
    let pixels = (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [(x * 3) as u8, (y * 3) as u8, 90]))
        .collect();
    ImageBuf::new(pixels, Dimensions::new(width, height)?)
}
