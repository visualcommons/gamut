//! End-to-end tests for the JPEG XL framing `gamut convert` chooses.
//!
//! These drive the built `gamut` binary (`CARGO_BIN_EXE_gamut`), as `convert_metadata.rs` explains.
//! The framing rules themselves are pinned in `gamut-jxl`; what this file adds is that the command
//! leaves the choice to them unless `--jxl-container` makes it.

use std::process::Command;

/// Converts a black PPM of `width` × 1 pixels to JPEG XL with no framing flag, and returns the
/// stream.
fn convert_line(name: &str, width: usize) -> Vec<u8> {
    let stem = std::env::temp_dir().join(format!("gamut-convert-{}-{name}", std::process::id()));
    let (input, output) = (stem.with_extension("ppm"), stem.with_extension("jxl"));
    let mut ppm = format!("P6\n{width} 1\n255\n").into_bytes();
    ppm.resize(ppm.len() + 3 * width, 0);
    std::fs::write(&input, ppm).unwrap();

    let run = Command::new(env!("CARGO_BIN_EXE_gamut"))
        .arg("convert")
        .args([&input, &output])
        .args(["--jxl-effort", "1"])
        .output()
        .expect("run gamut convert");
    let stream = std::fs::read(&output).ok();
    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&output);

    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "stderr: {stderr}");
    stream.expect("output written")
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
