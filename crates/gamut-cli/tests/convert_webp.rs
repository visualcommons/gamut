//! End-to-end tests for `gamut convert` to WebP (issue #1210): the `--webp-*` flags reach the
//! encoder, and without them the command writes the bytes the library's own defaults do.
//!
//! These drive the built `gamut` binary for the reason `convert_metadata.rs` gives: `gamut-cli` is
//! outside the mutation globs and the coverage regex, so only an end-to-end run pins the wiring.
//! What each flag sets is pinned on the configuration the flags build, in `convert/webp.rs`'s unit
//! tests; what each setting does to the file is pinned in `gamut-webp`.

use std::process::Command;

use gamut::core::{Dimensions, EncodeImage, ImageRef, Rgba8};
use gamut::png::PngEncoder;
use gamut::webp::{Exact, LosslessPreset, LossyPreset, WebpConfig, WebpEncoder};

/// The side of [`rgba`] in pixels.
const SIDE: u32 = 32;

/// A textured image whose alpha runs from transparent to opaque, with colour hidden under the
/// transparent pixels, so that every alpha setting has something to act on.
fn rgba() -> Vec<u8> {
    (0..SIDE)
        .flat_map(|y| (0..SIDE).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let texture = (x * 37 + y * 91) % 64;
            [
                (x * 6 + texture) as u8,
                (y * 6 + texture) as u8,
                ((x + y) * 3) as u8,
                (x * 9).saturating_sub(24).min(255) as u8,
            ]
        })
        .collect()
}

/// `samples` encoded by `encoder`, as `gamut convert` hands the image to it.
fn encode(encoder: &impl EncodeImage<Rgba8>) -> Vec<u8> {
    let dims = Dimensions::new(SIDE, SIDE).unwrap();
    encoder
        .encode_to_vec(ImageRef::<Rgba8>::new(&rgba(), dims).unwrap())
        .unwrap()
}

/// Converts [`rgba`] to WebP with `flags`; returns the output file and what was printed on stderr.
/// Both temp files are removed before the assertion runs.
fn convert(name: &str, flags: &[&str]) -> (Vec<u8>, String) {
    let dir = std::env::temp_dir();
    let stem = format!("gamut-convert-webp-{}-{name}", std::process::id());
    let in_path = dir.join(format!("{stem}-in.png"));
    let out_path = dir.join(format!("{stem}-out.webp"));
    std::fs::write(&in_path, encode(&PngEncoder::new())).unwrap();

    let run = Command::new(env!("CARGO_BIN_EXE_gamut"))
        .arg("convert")
        .arg(&in_path)
        .arg(&out_path)
        .args(flags)
        .output()
        .expect("run gamut convert");
    let encoded = std::fs::read(&out_path).ok();
    let _ = std::fs::remove_file(&in_path);
    let _ = std::fs::remove_file(&out_path);

    let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(run.status.success(), "stderr: {stderr}");
    (encoded.expect("output written"), stderr)
}

/// Asserts that `flags` write exactly what an encoder of `config` does, and nothing on stderr.
fn assert_writes(name: &str, flags: &[&str], config: WebpConfig) {
    let (webp, stderr) = convert(name, flags);
    assert!(
        webp == encode(&WebpEncoder::from_config(config)),
        "{flags:?} did not write the bytes of {config:?}"
    );
    assert_eq!(stderr, "", "{flags:?}");
}

#[test]
fn without_webp_flags_the_lossless_default_is_written() {
    assert_writes("lossless", &[], WebpEncoder::lossless().config());
}

/// `--quality` without `--lossy` stays a lossy-only setting, as it was before
/// `--webp-lossless-quality` existed.
#[test]
fn quality_alone_does_not_move_a_lossless_file() {
    assert_writes(
        "lossless-quality",
        &["--quality", "10"],
        WebpEncoder::lossless().config(),
    );
}

#[test]
fn without_webp_flags_lossy_is_the_encoder_default_at_the_quality() {
    assert_writes(
        "lossy",
        &["--lossy", "--quality", "60"],
        WebpEncoder::lossy(60).config(),
    );
}

#[test]
fn lossless_flags_reach_the_encoder() {
    let mut config = WebpConfig::default().with_lossless_preset(LosslessPreset::Z1);
    config.exact = Exact::Clean;
    assert_writes(
        "lossless-flags",
        &[
            "--webp-lossless-preset",
            "1",
            "--webp-transparent-colour",
            "clean",
            "--webp-threads",
            "2",
        ],
        config,
    );
}

#[test]
fn lossy_flags_reach_the_encoder() {
    let mut config = WebpEncoder::lossy(75)
        .config()
        .with_lossy_preset(LossyPreset::Photo);
    config.alpha_quality = 20;
    config.target_size = Some(700);
    assert_writes(
        "lossy-flags",
        &[
            "--lossy",
            "--webp-preset",
            "photo",
            "--webp-alpha-quality",
            "20",
            "--webp-target-size",
            "700",
        ],
        config,
    );
}

#[test]
fn a_flag_of_the_other_mode_is_ignored_with_a_warning() {
    let (webp, stderr) = convert("ignored", &["--webp-sharp-yuv"]);
    assert!(webp == encode(&WebpEncoder::lossless()));
    assert!(
        stderr.contains("--webp-sharp-yuv applies to lossy WebP only; ignoring"),
        "{stderr}"
    );
}
