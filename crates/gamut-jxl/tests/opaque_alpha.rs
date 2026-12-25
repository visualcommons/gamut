//! Pins that a lossy encode keeps a fully opaque alpha channel (issue #1376), against a **direct
//! libjxl C-API encode**: libjxl drops such a channel unless `STRIP_ALPHA` tells it not to, and
//! gamut's stream must be byte-identical to the one a plain C client gets by setting it to `0`.
//!
//! Compiled wherever the libjxl encoder and the built-in decoder both are.
#![cfg(all(
    feature = "encode",
    feature = "decode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{DirectEncode, decode, encode_direct, gen_u8};
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgba8};
use gamut_jxl::{Distance, Effort, JxlDecoder, JxlEncoder};
use gamut_jxl_sys::encode::JxlEncoderFrameSettingId as Id;

/// `JXL_ENC_FRAME_SETTING_STRIP_ALPHA` in libjxl's `jxl/encode.h`, written as a literal so that a
/// mistyped gamut-jxl-sys constant cannot cancel out of the comparison.
const STRIP_ALPHA: Id = Id(41);

#[test]
fn a_fully_opaque_alpha_channel_survives_a_lossy_encode() {
    let (width, height) = (64, 48);
    let mut pixels = gen_u8(width, height, 4);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let direct = |options: &[(Id, i64)]| {
        encode_direct(&DirectEncode {
            width,
            height,
            alpha: true,
            pixels: &pixels,
            distance: Some(1.0),
            alpha_distance: None,
            effort: i64::from(Effort::default().level()),
            options,
            float_options: &[],
        })
    };
    // The premise of sending the option at all: left to itself, libjxl drops the channel.
    assert_eq!(decode(&direct(&[])).num_channels, 3);

    let image = ImageRef::<Rgba8>::new(&pixels, Dimensions::new(width, height).unwrap()).unwrap();
    let stream = JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .encode_to_vec(image)
        .unwrap();
    assert_eq!(decode(&stream).num_channels, 4);
    assert!(JxlDecoder::new().info(&stream).unwrap().has_alpha);
    assert!(stream == direct(&[(STRIP_ALPHA, 0)]));
}
