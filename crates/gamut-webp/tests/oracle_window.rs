//! Differential oracle (libwebp) for images larger than the VP8L backward-reference window (issue
//! #1365): a repeat farther back than `2^20 - 120` pixels has no distance code, so the encoder must
//! code it another way. Gamut and libwebp must both decode the file to the source.

use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgba8};
use gamut_webp::{Effort, WebpDecoder, WebpEncoder};
use libwebp_oracle::libwebp_decode_rgba;

const WIDTH: usize = 1100;
const HEIGHT: usize = 1000;

/// An opaque black image whose only detail is one 320-pixel run of noise, in row 10 and again in row
/// 986: 1,073,600 pixels apart, past the window. `paint` writes each noise word into its pixel.
///
/// The run is longer than 256 pixels so that RGB noise has too many colours for a palette. Effort 0
/// tries nothing but the palette where one exists, and a short run's palette indices nearly all hash
/// alike, so its search spends its 32 candidates before it reaches the far copy.
fn far_repeat(paint: impl Fn(&mut [u8; 4], [u8; 4])) -> Vec<u8> {
    let mut rgba = [0, 0, 0, 0xff].repeat(WIDTH * HEIGHT);
    let pixels = rgba.as_chunks_mut::<4>().0;
    let mut state = 0x1365_u32;
    for x in 500..820 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        for row in [10, 986] {
            paint(&mut pixels[row * WIDTH + x], state.to_be_bytes());
        }
    }
    rgba
}

/// Encodes `rgba` with `encoder` and returns gamut's and libwebp's RGBA decodes of the file.
fn decode_both(encoder: &WebpEncoder, rgba: &[u8]) -> [Vec<u8>; 2] {
    let dims = Dimensions::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let file = encoder
        .encode_to_vec(ImageRef::<Rgba8>::new(rgba, dims).unwrap())
        .expect("encode");
    let gamut: ImageBuf<Rgba8> = WebpDecoder::new().decode_image(&file).expect("decode");
    [gamut.as_samples().to_vec(), libwebp_decode_rgba(&file).rgba]
}

/// Every effort finds its copies through the same match search, and so the same distance limit.
/// Effort 0 reaches it from the greedy parse and effort 1 adds the parse by estimated cost; the
/// efforts above repeat both under more plans, each a full encode of this image.
#[test]
fn lossless_repeat_past_the_window_round_trips_at_the_two_fastest_efforts() {
    let rgba = far_repeat(|pixel, noise| pixel[..3].copy_from_slice(&noise[..3]));
    for effort in [Effort::Fastest, Effort::Faster] {
        let [gamut, libwebp] = decode_both(&WebpEncoder::lossless().with_effort(effort), &rgba);
        // Not `assert_eq!`: a failure would print two 4.4 MB buffers.
        assert!(gamut == rgba, "gamut's decode differs at effort {effort:?}");
        assert!(
            libwebp == rgba,
            "libwebp's decode differs at effort {effort:?}"
        );
    }
}

#[test]
fn lossy_alpha_repeat_past_the_window_round_trips() {
    // The `ALPH` plane goes through the same coder, and is lossless at the default alpha quality.
    let rgba = far_repeat(|pixel, noise| pixel[3] = noise[0]);
    let alpha = |image: &[u8]| -> Vec<u8> { image.iter().skip(3).step_by(4).copied().collect() };
    let encoder = WebpEncoder::lossy(75).with_effort(Effort::Faster);
    let [gamut, libwebp] = decode_both(&encoder, &rgba);
    assert!(alpha(&gamut) == alpha(&rgba), "gamut's alpha differs");
    assert!(alpha(&libwebp) == alpha(&rgba), "libwebp's alpha differs");
}
