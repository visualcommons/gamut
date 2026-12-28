//! JPEG bitstream recompression (jbrd) tests against the reference libjxl oracle:
//!
//! - the flagship guarantee: recompressing `fixtures/tiny_baseline.jpg` and reconstructing it with
//!   the reference decoder returns the **original JPEG bytes bit-for-bit**;
//! - the output is always ISO BMFF container framing (the `jbrd` box requires it), regardless of
//!   the configured [`Container`];
//! - the recompressed stream still decodes as ordinary pixels, and gamut's pure-Rust decoder and
//!   the libjxl oracle agree on them within the established lossy tolerance;
//! - a JPEG's own EXIF and XMP, which libjxl stores in Brotli-compressed boxes, read back through
//!   [`JxlDecoder::metadata`];
//! - robustness: malformed and truncated JPEG inputs are typed errors that leave the output buffer
//!   exactly as it was.
//!
//! Uses both codec halves (gamut encodes with libjxl, decodes with jxl-rs); compiled only when both
//! are available.
#![cfg(all(
    feature = "encode",
    feature = "decode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{DecodedSamples, decode, recompress_direct, reconstruct_jpeg};
use gamut_core::{DecodeImage, ErrorKind, Rgb8};
use gamut_jxl::{Container, Effort, FrameSettings, JxlDecoder, JxlEncoder, Toggle};
use gamut_jxl_sys::encode::JxlEncoderFrameSettingId as Id;

/// A tiny deterministic 16x16 baseline JPEG (see `fixtures/README.md` for provenance).
const TINY_BASELINE_JPEG: &[u8] = include_bytes!("fixtures/tiny_baseline.jpg");

/// A 64x48 4:4:4 JPEG of smooth gradients (see `fixtures/README.md`): unlike the 4:2:0 one, libjxl
/// marks its DC for smoothing unless told not to.
const SMOOTH_444_JPEG: &[u8] = include_bytes!("fixtures/smooth_444.jpg");

/// `JXL_ENC_FRAME_SETTING_JPEG_RECON_LFS` in libjxl's `jxl/encode.h`, written as a literal so that a
/// mistyped gamut-jxl-sys constant cannot cancel out of the comparison.
const JPEG_RECON_LFS: Id = Id(42);

/// `JXL_ENC_FRAME_SETTING_JPEG_COMPRESS_BOXES`, a literal for the same reason.
const JPEG_COMPRESS_BOXES: Id = Id(33);

/// The 12-byte ISO BMFF `.jxl` signature box that must open every container-framed stream.
const CONTAINER_SIGNATURE: [u8; 12] = [
    0x00, 0x00, 0x00, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87, 0x0A,
];

#[test]
fn recompress_reconstructs_the_original_jpeg_bit_for_bit() {
    let mut jxl = Vec::new();
    let written = JxlEncoder::new()
        .recompress_jpeg(TINY_BASELINE_JPEG, &mut jxl)
        .expect("recompression failed");
    assert_eq!(
        written,
        jxl.len(),
        "returned count must match bytes written"
    );
    assert!(
        jxl.starts_with(&CONTAINER_SIGNATURE),
        "jbrd output must be container-framed"
    );
    // The recompressed stream is smaller than trivially wrapping the JPEG would be, and the
    // reference decoder reconstructs the exact original bytes from it.
    let reconstructed = reconstruct_jpeg(&jxl);
    assert_eq!(
        reconstructed, TINY_BASELINE_JPEG,
        "reconstructed JPEG differs from the original"
    );
}

#[test]
fn recompress_never_marks_the_dc_for_smoothing() {
    // libjxl decoders before 0.13.0 smooth a marked DC even when they reconstruct the JPEG, so the
    // bytes they give back differ. The linked decoder does not, so only the stream can show it.
    let mut jxl = Vec::new();
    JxlEncoder::new()
        .recompress_jpeg(SMOOTH_444_JPEG, &mut jxl)
        .expect("recompression failed");
    assert!(jxl == recompress_direct(SMOOTH_444_JPEG, &[(JPEG_RECON_LFS, 0)]));
    assert!(jxl != recompress_direct(SMOOTH_444_JPEG, &[]));
    assert_eq!(reconstruct_jpeg(&jxl), SMOOTH_444_JPEG);
}

/// The EXIF (a TIFF stream) and XMP that [`jpeg_with_metadata`] carries.
const EXIF: &[u8] = b"II\x2A\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00";
const XMP: &[u8] = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/">gamut-jxl jbrd</x:xmpmeta>"#;

/// [`TINY_BASELINE_JPEG`] with [`EXIF`] and [`XMP`] in APP1 segments after its SOI marker.
fn jpeg_with_metadata() -> Vec<u8> {
    let (soi, rest) = TINY_BASELINE_JPEG.split_at(2);
    let mut jpeg = soi.to_vec();
    for (signature, payload) in [
        (&b"Exif\0\0"[..], EXIF),
        (b"http://ns.adobe.com/xap/1.0/\0", XMP),
    ] {
        let length = u16::try_from(2 + signature.len() + payload.len()).unwrap();
        jpeg.extend([0xFF, 0xE1]);
        jpeg.extend(length.to_be_bytes());
        jpeg.extend_from_slice(signature);
        jpeg.extend_from_slice(payload);
    }
    jpeg.extend_from_slice(rest);
    jpeg
}

/// The types of a container's top-level boxes, in order; all of them use the 32-bit size form.
fn box_types(mut data: &[u8]) -> Vec<[u8; 4]> {
    let mut types = Vec::new();
    while !data.is_empty() {
        types.push(data[4..8].try_into().unwrap());
        match u32::from_be_bytes(data[..4].try_into().unwrap()) {
            0 => break,
            size => data = &data[size as usize..],
        }
    }
    types
}

#[test]
fn a_recompressed_jpegs_exif_and_xmp_read_back_from_compressed_boxes() {
    let jpeg = jpeg_with_metadata();
    let mut jxl = Vec::new();
    JxlEncoder::new()
        .recompress_jpeg(&jpeg, &mut jxl)
        .expect("recompression failed");
    let brob = box_types(&jxl).iter().filter(|ty| *ty == b"brob").count();
    assert_eq!(brob, 2, "libjxl compresses both boxes by default");

    let metadata = JxlDecoder::new().metadata(&jxl).expect("metadata");
    assert_eq!(metadata.exif.as_deref(), Some(EXIF));
    assert_eq!(metadata.xmp.as_deref(), Some(XMP));
    assert_eq!(reconstruct_jpeg(&jxl), jpeg);
}

#[test]
fn box_compression_follows_the_setting_and_reconstruction_survives_either() {
    let jpeg = jpeg_with_metadata();
    for (toggle, value, types) in [
        (Toggle::Off, 0, [b"Exif", b"xml "]),
        (Toggle::On, 1, [b"brob", b"brob"]),
    ] {
        let mut jxl = Vec::new();
        JxlEncoder::new()
            .with_frame_settings(FrameSettings::default().with_jpeg_compress_boxes(toggle))
            .recompress_jpeg(&jpeg, &mut jxl)
            .expect("recompression failed");
        let direct = [(JPEG_RECON_LFS, 0), (JPEG_COMPRESS_BOXES, value)];
        assert!(jxl == recompress_direct(&jpeg, &direct), "{toggle:?}");

        let mut metadata_boxes = box_types(&jxl);
        metadata_boxes.retain(|ty| [b"Exif", b"xml ", b"brob"].contains(&ty));
        assert_eq!(metadata_boxes, types.map(|ty| *ty), "{toggle:?}");

        let metadata = JxlDecoder::new().metadata(&jxl).expect("metadata");
        assert_eq!(metadata.exif.as_deref(), Some(EXIF), "{toggle:?}");
        assert_eq!(metadata.xmp.as_deref(), Some(XMP), "{toggle:?}");
        assert_eq!(reconstruct_jpeg(&jxl), jpeg, "{toggle:?}");
    }
}

#[test]
fn recompress_forces_container_even_with_codestream_config() {
    // The `jbrd` reconstruction box can only live in the ISO BMFF container, so the configured
    // codestream framing is documented not to apply on this path.
    let mut jxl = Vec::new();
    JxlEncoder::new()
        .with_container(Container::Codestream)
        .recompress_jpeg(TINY_BASELINE_JPEG, &mut jxl)
        .expect("recompression failed");
    assert!(
        jxl.starts_with(&CONTAINER_SIGNATURE),
        "jbrd output must be container-framed even when Codestream is configured"
    );
}

#[test]
fn jbrd_stream_decodes_as_pixels_in_both_decoders() {
    let mut jxl = Vec::new();
    JxlEncoder::new()
        .recompress_jpeg(TINY_BASELINE_JPEG, &mut jxl)
        .expect("recompression failed");

    // The oracle sees a 16x16 3-channel 8-bit image.
    let oracle = decode(&jxl);
    assert_eq!((oracle.width, oracle.height), (16, 16));
    assert_eq!(oracle.num_channels, 3);
    let DecodedSamples::U8(oracle_samples) = oracle.samples else {
        panic!("oracle should decode a JPEG-derived stream at 8 bits");
    };

    // gamut's pure-Rust decoder reads the same container stream, and the two independent decoders
    // agree within the same per-sample tolerance the lossy differential tests use.
    let image = JxlDecoder::new()
        .decode_image(&jxl)
        .expect("gamut decode of the jbrd stream failed");
    let dims = gamut_core::ImageBuf::<Rgb8>::dimensions(&image);
    assert_eq!((dims.width(), dims.height()), (16, 16));
    let gamut_samples = image.as_samples();
    assert_eq!(gamut_samples.len(), oracle_samples.len());
    for (i, (&a, &b)) in gamut_samples.iter().zip(&oracle_samples).enumerate() {
        assert!(
            a.abs_diff(b) <= 2,
            "decoder disagreement at sample {i}: gamut={a} oracle={b}"
        );
    }
}

#[test]
fn recompress_appends_after_existing_data() {
    let mut out = vec![0xAA, 0xBB, 0xCC];
    let written = JxlEncoder::new()
        .recompress_jpeg(TINY_BASELINE_JPEG, &mut out)
        .expect("recompression failed");
    assert_eq!(&out[..3], &[0xAA, 0xBB, 0xCC], "existing prefix clobbered");
    assert_eq!(written, out.len() - 3);
    assert!(out[3..].starts_with(&CONTAINER_SIGNATURE));
}

#[test]
fn malformed_jpeg_is_a_typed_error_and_restores_the_buffer() {
    // Valid SOI marker followed by deterministic junk: not a decodable JPEG.
    let mut junk = vec![0xFF, 0xD8];
    let mut state = 0x12345678u32;
    for _ in 0..256 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        junk.push((state >> 24) as u8);
    }

    let mut out = vec![0x5A; 4];
    let err = JxlEncoder::new()
        .recompress_jpeg(&junk, &mut out)
        .expect_err("malformed JPEG must be rejected");
    assert!(
        matches!(err.kind(), ErrorKind::InvalidInput | ErrorKind::Unsupported),
        "unexpected error class: {err:?}"
    );
    assert_eq!(out, vec![0x5A; 4], "output buffer not restored on error");
}

#[test]
fn truncated_jpeg_is_rejected() {
    let truncated = &TINY_BASELINE_JPEG[..TINY_BASELINE_JPEG.len() / 2];
    let mut out = Vec::new();
    let err = JxlEncoder::new()
        .recompress_jpeg(truncated, &mut out)
        .expect_err("truncated JPEG must be rejected");
    assert!(
        matches!(err.kind(), ErrorKind::InvalidInput | ErrorKind::Unsupported),
        "unexpected error class: {err:?}"
    );
    assert!(out.is_empty(), "output buffer not restored on error");
}

#[test]
fn the_effort_reaches_the_recompression() {
    let recompress = |effort| {
        let mut jxl = Vec::new();
        JxlEncoder::new()
            .with_effort(effort)
            .recompress_jpeg(SMOOTH_444_JPEG, &mut jxl)
            .expect("recompression failed");
        assert_eq!(reconstruct_jpeg(&jxl), SMOOTH_444_JPEG);
        jxl
    };
    assert!(recompress(Effort::Lightning) != recompress(Effort::Kitten));
}
