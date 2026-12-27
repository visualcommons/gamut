//! End-to-end tests for the JPEG XL framing `gamut convert` chooses.
//!
//! These drive the built `gamut` binary (`CARGO_BIN_EXE_gamut`), as `convert_metadata.rs` explains.
//! The framing rules themselves are pinned in `gamut-jxl`; what this file adds is that the command
//! leaves the choice to them unless `--jxl-container` makes it.

use std::process::Command;

use gamut::core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgba8};
use gamut::icc::{BuiltinProfile, IccProfile};
use gamut::jxl::JxlDecoder;
use gamut::png::PngEncoder;

/// Converts a black PPM of `width` × 1 pixels to JPEG XL with no framing flag, and returns the
/// stream.
fn convert_line(name: &str, width: usize) -> Vec<u8> {
    convert_line_with(name, width, &[]).0
}

/// [`convert_line`] with extra arguments. Returns the stream and what the command printed.
fn convert_line_with(name: &str, width: usize, extra: &[&str]) -> (Vec<u8>, String) {
    let mut ppm = format!("P6\n{width} 1\n255\n").into_bytes();
    ppm.resize(ppm.len() + 3 * width, 0);
    convert(name, &ppm, extra)
}

/// Converts the image file `bytes` to JPEG XL with `extra` arguments. Returns the stream and what
/// the command printed.
fn convert(name: &str, bytes: &[u8], extra: &[&str]) -> (Vec<u8>, String) {
    let stem = std::env::temp_dir().join(format!("gamut-convert-{}-{name}", std::process::id()));
    let (input, output) = (stem.with_extension("in"), stem.with_extension("jxl"));
    std::fs::write(&input, bytes).unwrap();

    let run = Command::new(env!("CARGO_BIN_EXE_gamut"))
        .arg("convert")
        .args([&input, &output])
        .args(["--jxl-effort", "1"])
        .args(extra)
        .output()
        .expect("run gamut convert");
    let stream = std::fs::read(&output).ok();
    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);

    let printed = [run.stdout, run.stderr].concat();
    let printed = String::from_utf8_lossy(&printed).into_owned();
    assert!(run.status.success(), "{printed}");
    (stream.expect("output written"), printed)
}

#[test]
fn jxl_output_is_a_bare_codestream_by_default() {
    assert!(convert_line("jxl-bare", 16).starts_with(&[0xFF, 0x0A]));
}

/// A side above 2^18 needs codestream level 10, which only the container can signal.
#[test]
fn an_image_too_wide_for_a_bare_codestream_gets_the_container() {
    let stream = convert_line("jxl-wide", (1 << 18) + 1);
    assert!(stream.starts_with(b"\0\0\0\x0CJXL "));
}

/// `--jxl-encoder` picks the implementation, and `libjxl` is what the command uses without it.
#[test]
fn the_encoder_flag_picks_the_implementation() {
    let libjxl = convert_line("jxl-default", 300);
    let named = convert_line_with("jxl-named", 300, &["--jxl-encoder", "libjxl"]).0;
    let (pure, printed) = convert_line_with("jxl-pure", 300, &["--jxl-encoder", "pure"]);
    assert_eq!(named, libjxl);
    assert_ne!(pure, libjxl);
    assert!(!printed.contains("encoded with libjxl"), "{printed}");

    for stream in [libjxl, pure] {
        let image: ImageBuf<Rgba8> = JxlDecoder::new().decode_image(&stream).unwrap();
        let dimensions = image.dimensions();
        assert_eq!((dimensions.width(), dimensions.height()), (300, 1));
        assert_eq!(image.as_samples(), [0, 0, 0, 255].repeat(300));
    }
}

/// What the pure encoder does not code still converts, and the command says libjxl did it.
#[test]
fn the_pure_encoder_hands_what_it_does_not_code_to_libjxl() {
    let expected = convert_line_with("lossy", 16, &["--jxl-distance", "1"]).0;
    let flags = ["--jxl-distance", "1", "--jxl-encoder", "pure"];
    let (stream, printed) = convert_line_with("lossy-pure", 16, &flags);
    assert_eq!(stream, expected);
    assert!(printed.contains("encoded with libjxl"), "{printed}");
}

/// The container is written around the pure encoder's codestream, without libjxl.
#[test]
fn the_pure_encoder_keeps_an_image_that_goes_in_the_container() {
    let bare = convert_line_with("pure-bare", 16, &["--jxl-encoder", "pure"]).0;
    let flags = ["--jxl-container", "--jxl-encoder", "pure"];
    let (stream, printed) = convert_line_with("pure-container", 16, &flags);
    assert!(stream.starts_with(b"\0\0\0\x0CJXL "));
    assert!(stream.ends_with(&bare));
    assert!(!printed.contains("encoded with libjxl"), "{printed}");
}

/// A 2×2 PNG that carries `icc`.
fn png_with_icc(icc: &[u8]) -> Vec<u8> {
    let image = ImageRef::<Rgb8>::new(&[40; 12], Dimensions::new(2, 2).unwrap()).unwrap();
    PngEncoder::new()
        .with_icc_profile_name("test")
        .with_icc_profile(icc)
        .encode_to_vec(image)
        .unwrap()
}

/// An ICC profile carried from the input is one more thing the pure encoder leaves to libjxl.
#[test]
fn the_pure_encoder_hands_an_icc_profile_to_libjxl() {
    let profile = IccProfile::builtin(BuiltinProfile::DisplayP3).unwrap();
    let png = png_with_icc(&profile.to_bytes().unwrap());
    let expected = convert("icc", &png, &[]).0;
    let (stream, printed) = convert("icc-pure", &png, &["--jxl-encoder", "pure"]);
    assert_eq!(stream, expected);
    assert!(printed.contains("encoded with libjxl"), "{printed}");
}

/// Where libjxl refuses the profile, the image is encoded again without it. The pure encoder does
/// that, so the command must not name libjxl, unless a flag asks for what only libjxl codes.
#[test]
fn a_refused_icc_profile_leaves_the_image_to_the_encoder_asked_for() {
    // A profile of a header and an empty tag table: it parses, but describes no colour space.
    let profile = IccProfile::builtin(BuiltinProfile::DisplayP3).unwrap();
    let mut header = profile.to_bytes().unwrap()[..128].to_vec();
    header[..4].copy_from_slice(&132u32.to_be_bytes());
    header.extend([0; 4]);
    let png = png_with_icc(&header);

    let libjxl = convert("bad-icc", &png, &[]).0;
    let (stream, printed) = convert("bad-icc-pure", &png, &["--jxl-encoder", "pure"]);
    assert_ne!(stream, libjxl);
    assert!(printed.contains("refused it"), "{printed}");
    assert!(!printed.contains("encoded with libjxl"), "{printed}");

    let lossy = ["--jxl-distance", "1"];
    let libjxl = convert("bad-icc-lossy", &png, &lossy).0;
    let pure = [&lossy[..], &["--jxl-encoder", "pure"]].concat();
    let (stream, printed) = convert("bad-icc-lossy-pure", &png, &pure);
    assert_eq!(stream, libjxl);
    assert!(printed.contains("refused it"), "{printed}");
    assert!(printed.contains("encoded with libjxl"), "{printed}");
}
