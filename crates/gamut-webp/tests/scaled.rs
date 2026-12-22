//! Differential oracle (libwebp) for the scaled decode, `WebpDecoder::with_scaled_size`
//! (issue #1212): gamut's RGBA must be byte-identical to libwebp's `use_scaling` decode
//! (`tooling/libwebp-oracle`'s `libwebp_decode_rgba_scaled`) at the same scaled size.
//!
//! It sits beside `tests/oracle.rs` rather than in it only because that file is at the workspace's
//! file-length cap (`mise run check-file-length`).

use core::num::NonZeroU32;

use gamut_core::{DecodeImage, Dimensions, ImageBuf, Rgb8, Rgba8};
use gamut_webp::{ScaledSize, WebpDecoder};
use libwebp_oracle::fixtures::photo_like_rgba;
use libwebp_oracle::{
    libwebp_decode_rgba_scaled, libwebp_encode_lossless_rgba, libwebp_encode_lossy_rgba,
};

/// The sizes every codestream is checked at: single pixels, rows and columns, odd sides, and a
/// frame spanning several VP8 macroblocks each way.
const SOURCES: &[(u32, u32)] = &[
    (1, 1),
    (2, 3),
    (17, 9),
    (64, 48),
    (49, 33),
    (1, 31),
    (31, 1),
];

/// A `w`×`h` RGBA image with photographic colour and an alpha that sweeps from transparent to
/// opaque, with fully transparent columns — so a rescale has partial, zero and full alpha to mix.
fn sweeping_alpha_rgba(w: u32, h: u32) -> Vec<u8> {
    photo_like_rgba(w, h, 0x1212 ^ w ^ (h << 8))
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let alpha = if x % 7 == 3 {
                0
            } else {
                (x * 13 + y * 5) as u8
            };
            [p[0], p[1], p[2], alpha]
        })
        .collect()
}

/// The target sizes asked of a `w`×`h` source, each with the `(width, height)` libwebp is given
/// (`0` derives that side): a large reduction (libwebp skips the loop filter), a mild one on a
/// single side (it does not), an enlargement, a mixed shrink and stretch, a single column, two
/// columns, and the two aspect-derived forms.
fn targets(w: u32, h: u32) -> Vec<(ScaledSize, (u32, u32))> {
    let nz = |v: u32| NonZeroU32::new(v).unwrap();
    let exact = |tw: u32, th: u32| {
        (
            ScaledSize::exact(Dimensions::new(tw, th).unwrap()),
            (tw, th),
        )
    };
    vec![
        exact(w / 4 + 1, h / 3 + 1),
        exact((w - 1).max(1), h),
        exact(w * 2 + 3, h * 3 / 2 + 1),
        exact(w / 2 + 1, h * 2),
        exact(1, h * 2),
        // Two columns tall: from one column it is libwebp's `x_add == 1` vertical enlargement.
        exact(2, h * 2),
        (ScaledSize::from_width(nz(w / 3 + 1)), (w / 3 + 1, 0)),
        (ScaledSize::from_height(nz(h / 2 + 1)), (0, h / 2 + 1)),
    ]
}

/// Decodes `webp` scaled by gamut and by libwebp at every one of [`targets`] and asserts the RGBA
/// is identical.
fn assert_matches_libwebp(webp: &[u8], w: u32, h: u32, label: &str) {
    for (target, (tw, th)) in targets(w, h) {
        let lib = libwebp_decode_rgba_scaled(webp, tw, th);
        let got: ImageBuf<Rgba8> = WebpDecoder::new()
            .with_scaled_size(target)
            .decode_image(webp)
            .expect("gamut scaled decode");
        let dims = got.dimensions();
        assert_eq!(
            (dims.width(), dims.height()),
            (lib.width, lib.height),
            "{label} {w}x{h} -> {target:?}: size"
        );
        assert!(
            got.as_samples() == lib.rgba.as_slice(),
            "{label} {w}x{h} -> {target:?}: RGBA differs from libwebp's use_scaling decode"
        );
    }
}

#[test]
fn lossless_scaled_decode_matches_libwebp() {
    // VP8L: premultiplied, rescaled as four channels, unpremultiplied.
    for &(w, h) in SOURCES {
        let opaque = libwebp_encode_lossless_rgba(&photo_like_rgba(w, h, 0x51ed ^ w), w, h);
        assert_matches_libwebp(&opaque, w, h, "lossless opaque");
        let alpha = libwebp_encode_lossless_rgba(&sweeping_alpha_rgba(w, h), w, h);
        assert_matches_libwebp(&alpha, w, h, "lossless alpha");
    }
}

#[test]
fn lossy_scaled_decode_matches_libwebp() {
    // VP8: Y, U, V and `ALPH` rescaled as separate planes, the chroma straight from 4:2:0, and the
    // loop filter skipped below three quarters on both sides.
    for &(w, h) in SOURCES {
        let opaque = libwebp_encode_lossy_rgba(&photo_like_rgba(w, h, 0x2ab0 ^ w), w, h, 70.0);
        assert_matches_libwebp(&opaque, w, h, "lossy opaque");
        let alpha = libwebp_encode_lossy_rgba(&sweeping_alpha_rgba(w, h), w, h, 70.0);
        assert_matches_libwebp(&alpha, w, h, "lossy alpha");
    }
}

#[test]
fn scaled_rgb_decode_is_libwebps_scaled_colour() {
    // An opaque file decoded scaled to `Rgb8` is libwebp's scaled RGBA without its alpha.
    let (w, h) = (64, 48);
    let webp = libwebp_encode_lossy_rgba(&photo_like_rgba(w, h, 0x77), w, h, 80.0);
    let lib = libwebp_decode_rgba_scaled(&webp, 20, 15);
    let got: ImageBuf<Rgb8> = WebpDecoder::new()
        .with_scaled_size(ScaledSize::exact(Dimensions::new(20, 15).unwrap()))
        .decode_image(&webp)
        .expect("gamut scaled decode");
    let rgb: Vec<u8> = lib
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    assert_eq!(got.as_samples(), rgb.as_slice());
}
