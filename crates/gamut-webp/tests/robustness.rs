//! Decoder robustness corpus: malformed, truncated, and adversarial inputs must yield typed errors
//! (or a valid result), never a panic. gamut ships a `#![forbid(unsafe_code)]` decoder so decoding
//! untrusted input cannot be *memory*-unsafe; this corpus additionally pins that no input drives it
//! to *panic* (which would be a denial-of-service on a server decoding user uploads).
//!
//! This file holds the container-level half, through `WebpDecoder`. The VP8 frame-level half
//! (malformed headers, truncation, bit flips) drives the crate-private frame decoder and lives in
//! `src/vp8/frame/robustness_tests.rs`; the VP8L half is `tests/robustness_vp8l.rs`.

use gamut_core::{DecodeImage, ImageBuf, Rgb8};
use gamut_webp::WebpDecoder;

#[test]
fn webp_decoder_rejects_non_webp_containers() {
    let dec = WebpDecoder::new();
    for bad in [
        &b""[..],
        &b"RIFF"[..],
        &b"RIFF\x04\x00\x00\x00WEBP"[..],
        &b"not a webp file"[..],
        &[0u8; 64][..],
        &[0xffu8; 64][..],
    ] {
        let r: gamut_core::Result<ImageBuf<Rgb8>> = dec.decode_image(bad);
        assert!(r.is_err(), "non-WebP input must be rejected");
    }
}

/// A few hundred bytes of lossy file whose key-frame header declares 4096 × 4096 is refused once
/// its partitions run out, as libwebp refuses it ("Premature end-of-file"), instead of being
/// reconstructed in full from the zero bits read past their end (#1264): the work and the memory
/// it touches stop where the data does.
#[test]
fn a_lossy_header_declaring_more_than_its_data_codes_is_refused() {
    use gamut_core::{Dimensions, EncodeImage, ErrorKind, ImageRef};
    use gamut_riff::{RiffReader, WebpChunkId, write_simple_lossy};
    use gamut_webp::WebpEncoder;

    let rgb: Vec<u8> = (0..16u32 * 16 * 3).map(|i| (i * 37 % 251) as u8).collect();
    let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(16, 16).unwrap()).unwrap();
    let mut file = Vec::new();
    WebpEncoder::lossy(60)
        .encode_image(image, &mut file)
        .unwrap();
    let mut payload = RiffReader::new(&file)
        .unwrap()
        .filter_map(Result::ok)
        .find(|c| matches!(WebpChunkId::from(c.fourcc), WebpChunkId::Vp8))
        .unwrap()
        .payload
        .to_vec();
    // Bytes 6..10 of the key-frame header: 14-bit width and height, little-endian, scale 0.
    payload[6..10].copy_from_slice(&[0x00, 0x10, 0x00, 0x10]);
    let forged = write_simple_lossy(&payload).unwrap();
    let got: gamut_core::Result<ImageBuf<Rgb8>> = WebpDecoder::new().decode_image(&forged);
    let err = got.expect_err("a 4096 x 4096 frame cannot fit in this file");
    assert_eq!(err.kind(), ErrorKind::InvalidInput);
    assert!(err.to_string().contains("premature end"), "{err}");
}
