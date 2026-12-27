//! End-to-end tests for the JPEG XL framing `gamut convert` chooses.
//!
//! These drive the built `gamut` binary (`CARGO_BIN_EXE_gamut`), as `convert_metadata.rs` explains.
//! The framing rules themselves are pinned in `gamut-jxl`; what this file adds is that the command
//! leaves the choice to them unless `--jxl-container` makes it.

use std::process::Command;

use gamut::core::{DecodeImage, ImageBuf, Rgba8};
use gamut::jxl::JxlDecoder;

/// Converts a black PPM of `width` × 1 pixels to JPEG XL with no framing flag, and returns the
/// stream.
fn convert_line(name: &str, width: usize) -> Vec<u8> {
    convert_line_with(name, width, &[]).0
}

/// [`convert_line`] with extra arguments. Returns the stream and what the command printed.
fn convert_line_with(name: &str, width: usize, extra: &[&str]) -> (Vec<u8>, String) {
    let stem = std::env::temp_dir().join(format!("gamut-convert-{}-{name}", std::process::id()));
    let (input, output) = (stem.with_extension("ppm"), stem.with_extension("jxl"));
    let mut ppm = format!("P6\n{width} 1\n255\n").into_bytes();
    ppm.resize(ppm.len() + 3 * width, 0);
    std::fs::write(&input, ppm).unwrap();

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
    assert!(!printed.contains("encoding with libjxl"), "{printed}");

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
    for (name, flags) in [
        ("lossy", &["--jxl-distance", "1"][..]),
        ("container", &["--jxl-container"][..]),
    ] {
        let expected = convert_line_with(name, 16, flags).0;
        let pure = [flags, &["--jxl-encoder", "pure"]].concat();
        let (stream, printed) = convert_line_with(name, 16, &pure);
        assert_eq!(stream, expected, "{name}");
        assert!(printed.contains("encoding with libjxl"), "{printed}");
    }
}
