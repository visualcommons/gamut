//! Differential oracle (libwebp) for the colour under fully transparent pixels — [`Exact`],
//! libwebp's `exact` (issues #1207 and #1282): a cleaned file's visible pixels decode alike in gamut
//! and libwebp, and cleaning makes the file smaller. Split out of `oracle.rs` by concern when #1282
//! pushed that file over the file-length gate.

use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgba8};
use gamut_webp::{Exact, WebpDecoder, WebpEncoder};
use libwebp_oracle::fixtures::photo_like_rgba;
use libwebp_oracle::libwebp_decode_rgba;

/// A 64×64 fixture for the transparent-colour cleanup (issue #1207): a photo-like opaque band down
/// the left 20 columns, a soft edge of partial alpha, and a large fully transparent region whose
/// RGB is per-pixel noise — colour that is invisible yet costs bits unless it is cleaned.
fn noisy_transparent_rgba() -> (Vec<u8>, u32, u32) {
    let (w, h) = (64u32, 64u32);
    let photo = photo_like_rgba(w, h, 0x1207);
    let mut state = 0x1207_u32;
    let mut noise = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    };
    let rgba = photo
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(i, p)| match i as u32 % w {
            0..20 => [p[0], p[1], p[2], 0xff],
            20..24 => [p[0], p[1], p[2], 0x40],
            _ => [noise(), noise(), noise(), 0],
        })
        .collect();
    (rgba, w, h)
}

/// Encodes `rgba` with `enc` and returns the file plus its gamut and libwebp RGBA decodes.
fn encode_and_decode_both(enc: &WebpEncoder, rgba: &[u8], w: u32, h: u32) -> [Vec<u8>; 3] {
    let file = enc
        .encode_to_vec(ImageRef::<Rgba8>::new(rgba, Dimensions::new(w, h).unwrap()).unwrap())
        .expect("gamut rgba encode");
    let gamut: ImageBuf<Rgba8> = WebpDecoder::new()
        .decode_image(&file)
        .expect("gamut decode");
    let lib = libwebp_decode_rgba(&file).rgba;
    [file, gamut.as_samples().to_vec(), lib]
}

/// The pixels of `decoded` that are visible in `source` (`alpha > 0` there), flattened.
fn visible(decoded: &[u8], source: &[u8]) -> Vec<u8> {
    decoded
        .as_chunks::<4>()
        .0
        .iter()
        .zip(source.as_chunks::<4>().0)
        .filter(|(_, s)| s[3] != 0)
        .flat_map(|(d, _)| *d)
        .collect()
}

#[test]
fn cleaned_lossless_keeps_visible_pixels_exact_in_both_decoders_and_shrinks() {
    // Cleaning sets only the colour under `alpha = 0`; every visible pixel still round-trips
    // bit-exactly, in gamut's decoder and in libwebp's, and the invisible noise stops costing bits.
    let (rgba, w, h) = noisy_transparent_rgba();
    let [exact, exact_gamut, exact_lib] =
        encode_and_decode_both(&WebpEncoder::lossless(), &rgba, w, h);
    let [clean, clean_gamut, clean_lib] = encode_and_decode_both(
        &WebpEncoder::lossless().with_exact(Exact::Clean),
        &rgba,
        w,
        h,
    );
    assert_eq!(exact_gamut, rgba, "lossless preserves by default");
    assert_eq!(
        exact_lib, rgba,
        "libwebp decodes the preserved file to the source"
    );
    assert_eq!(
        clean_gamut, clean_lib,
        "gamut and libwebp decode the cleaned file alike"
    );
    assert_eq!(visible(&clean_gamut, &rgba), visible(&rgba, &rgba));
    // Since issue #1282 the colour under `alpha = 0` is the predictor's, not black: only the
    // alpha is pinned there.
    assert!(
        clean_gamut
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rgba.as_chunks::<4>().0)
            .all(|(d, s)| s[3] != 0 || d[3] == 0),
        "every fully transparent pixel stays fully transparent"
    );
    assert!(
        clean.len() < exact.len(),
        "cleaned lossless {} bytes must be below exact {}",
        clean.len(),
        exact.len()
    );
}

#[test]
fn cleaned_lossless_is_smaller_than_the_host_side_clear_alone() {
    // Issue #1282: cleaning zeroes the predictor's colour residual under `alpha = 0` on top of
    // libwebp's host-side `WebPReplaceTransparentPixels(pic, 0)`. The clear alone is reproduced by
    // clearing the source by hand and preserving it, so the two files differ only in the predictor.
    // When this landed the fixture coded 2784 bytes cleaned against 2860 for the clear alone.
    // The bound is strict: were `Exact::Clean` never to reach the VP8L predictor, both encodes
    // would code the same pixels and the files would be identical, so `<=` would still pass. The
    // fixture and encoder are deterministic, so the strict gap is reproducible run to run.
    let (rgba, w, h) = noisy_transparent_rgba();
    let cleared: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| if p[3] == 0 { [0; 4] } else { *p })
        .collect();
    let [clear_only, ..] = encode_and_decode_both(&WebpEncoder::lossless(), &cleared, w, h);
    let [clean, ..] = encode_and_decode_both(
        &WebpEncoder::lossless().with_exact(Exact::Clean),
        &rgba,
        w,
        h,
    );
    assert!(
        clean.len() < clear_only.len(),
        "cleaned lossless {} bytes must be below the clear alone, {}",
        clean.len(),
        clear_only.len()
    );
}

#[test]
fn cleaned_lossy_keeps_visible_pixels_in_both_decoders_and_shrinks() {
    // Lossy cleans by default. Both decoders read the cleaned file identically, its visible pixels
    // stay as close to the source as the uncleaned file's (cleaning moves only samples under
    // transparency, though VP8's transform and loop filter let that reach the visible edge
    // slightly), and the invisible noise stops costing bits. #1207 asks for "the same visible
    // pixels"; for lossy that is not attainable bit for bit, so the bound here is a visible MAE
    // within 0.5 of the uncleaned file's — the lossless test above stays exact.
    //
    // Spatial noise shaping (issue #1017) is off in both encodes: cleaning flattens the
    // transparent macroblocks, which moves them between SNS segments and so re-spreads the
    // frame's quantizers over the visible ones too. That is SNS working as designed, but it
    // would make this bound measure the segmentation rather than the cleanup.
    let (rgba, w, h) = noisy_transparent_rgba();
    let lossy = WebpEncoder::lossy(75).with_sns_strength(0);
    let [exact, exact_gamut, exact_lib] =
        encode_and_decode_both(&lossy.clone().with_exact(Exact::Preserve), &rgba, w, h);
    let [clean, clean_gamut, clean_lib] = encode_and_decode_both(&lossy, &rgba, w, h);
    assert_eq!(
        exact_gamut, exact_lib,
        "both decoders agree on the preserved file"
    );
    assert_eq!(
        clean_gamut, clean_lib,
        "both decoders agree on the cleaned file"
    );
    let source = visible(&rgba, &rgba);
    let mae = |decoded: &[u8]| -> f64 {
        visible(decoded, &rgba)
            .iter()
            .zip(&source)
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum::<f64>()
            / source.len() as f64
    };
    let (clean_mae, exact_mae) = (mae(&clean_gamut), mae(&exact_gamut));
    assert!(
        clean_mae <= exact_mae + 0.5,
        "cleaned visible MAE {clean_mae:.3} strays from uncleaned {exact_mae:.3}"
    );
    assert!(
        clean.len() < exact.len(),
        "cleaned lossy {} bytes must be below exact {}",
        clean.len(),
        exact.len()
    );
}
