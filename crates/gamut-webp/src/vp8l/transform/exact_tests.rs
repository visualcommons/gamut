//! The forward predictor's `exact` handling (issue #1282): with `exact` off an `alpha = 0` pixel
//! codes a zero colour residual and takes its prediction's colour, as libwebp's predictor does at
//! `exact = 0`. It reads the private [`predict_residuals`] seam, so it lives inline; it is a file of
//! its own only to keep `transform.rs` under the file-length gate.

use super::*;

/// Noise whose alpha is `0` on a third of the pixels (column 0 and the rightmost column included,
/// for the top-right wrap), `0x80` on a third and opaque on the rest, the colour noisy under every
/// alpha.
fn transparent_noise(w: usize, h: usize) -> Vec<u32> {
    let mut state = 0x1282_u32;
    (0..w * h)
        .map(|i| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a: u32 = [0, 0x80, 0xff][(i % w + i / w) % 3];
            (state & 0x00ff_ffff) + (a << 24)
        })
        .collect()
}

/// With `exact` on, the colour under `alpha = 0` round-trips like any other.
#[test]
fn exact_forward_predictor_keeps_transparent_colour() {
    let (w, h) = (6u32, 4u32);
    let orig = transparent_noise(6, 4);
    let mut work = orig.clone();
    let (mut recon, sub) = forward_predictor(&mut work, w, h, 2, true, None);
    inverse_predictor(&mut recon, w, h, 2, &sub);
    assert_eq!(recon, orig);
    assert_eq!(work, orig, "the working image is the source");
}

/// With `exact` off the decoder rebuilds the working image `forward_predictor` leaves behind, which
/// differs from the source only in the colour under `alpha = 0`.
#[test]
fn inexact_forward_predictor_rebuilds_its_working_image() {
    let (w, h) = (6u32, 4u32);
    let orig = transparent_noise(6, 4);
    let mut work = orig.clone();
    let (mut recon, sub) = forward_predictor(&mut work, w, h, 2, false, None);
    inverse_predictor(&mut recon, w, h, 2, &sub);
    assert_eq!(recon, work);
    let visible = |img: &[u32]| -> Vec<u32> {
        img.iter()
            .map(|&p| if alpha(p) == 0 { 0 } else { p })
            .collect()
    };
    assert_eq!(
        visible(&work),
        visible(&orig),
        "alpha and visible pixels kept"
    );
    assert_ne!(work, orig, "some transparent colour took its prediction");
}

/// A quantizer moves the image, and the decoder rebuilds what the forward pass left behind: each
/// colour sample within half its step of the source, and alpha exact.
#[test]
fn a_quantized_forward_predictor_rebuilds_its_working_image() {
    let (w, h) = (6u32, 4u32);
    let orig = transparent_noise(6, 4);
    // The odd pixels take a step of 16, and the even ones stay exact.
    let steps: Vec<u8> = (0..orig.len()).map(|i| [1, 16][i % 2]).collect();
    let quantizer = ResidualQuantizer {
        steps: &steps,
        subtract_green: false,
    };
    let mut work = orig.clone();
    let (mut recon, sub) = forward_predictor(&mut work, w, h, 2, true, Some(quantizer));
    inverse_predictor(&mut recon, w, h, 2, &sub);
    assert_eq!(recon, work);
    assert_ne!(work, orig, "the fixture must be quantized");
    for (i, (&got, &source)) in work.iter().zip(&orig).enumerate() {
        assert_eq!(alpha(got), alpha(source));
        for channel in [red, green, blue] {
            let error = channel(got).abs_diff(channel(source));
            assert!(error <= steps[i] / 2, "pixel {i} moved {error}");
        }
    }
}

/// Under libwebp's own mode image, the residuals are libwebp's `VP8LResidualImage` output word for
/// word, with `exact` off (colour residual zeroed under `alpha = 0`, the working rows updated) and
/// on.
#[test]
fn predict_residuals_match_libwebps_predictor() {
    let (w, h) = (23usize, 17usize);
    let argb = transparent_noise(w, h);
    for exact in [false, true] {
        let lib = libwebp_oracle::libwebp_predictor_residuals(&argb, w as u32, h as u32, 2, exact);
        let got = predict_residuals(&mut argb.clone(), w, h, lib.bits, &lib.modes, exact, None);
        assert_eq!(got, lib.residuals, "exact = {exact}");
    }
}
