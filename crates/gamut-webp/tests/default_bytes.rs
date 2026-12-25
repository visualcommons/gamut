//! Byte-identical-default regression: with no backend pushed, every encode path must produce
//! exactly the bytes the built-in `vp8`/`vp8l` tails produced before the backend registries landed
//! (issue #275), and every decode path must produce exactly the same pixels.
//!
//! The fixtures are pinned by length + FNV-1a-64 digest (and, for the smallest case, the full byte
//! vector), so any change to the default output — including one that merely re-orders chunks — fails
//! here rather than silently shipping. The digests were captured from the pre-change encoder.
//!
//! Re-pinning is deliberate, and every re-pin is a commit that says why. The issue-#31 density work
//! moved these twice: first when the encoder began choosing the smallest of the spec's prefix-code
//! description encodings, then when the effort ladder began racing candidate encodings against each
//! other. Cumulatively, for the same pixels:
//!
//! - lossless RGB 696 → 182 bytes, lossless RGBA 690 → 178 (−74%);
//! - the transparent lossy file 932 → 186, because its `ALPH` chunk — a green-only image — now
//!   reaches a transform chain suited to it instead of one that decorrelates channels it does not
//!   have.
//!
//! Issue #1368 moved the lossless ones again, by the run-aware LZ77 match finder and the plans that
//! drop the predictor or parse by estimated cost: RGB 182 → 136 bytes, RGBA 178 → 146.
//!
//! The lossy digests moved once too, when the VP8 effort ladder landed (issue #32): the default
//! rung now derives the frame's coefficient probabilities from what it actually coded, measures the
//! skip probability instead of guessing it from the quantizer, and quantizes with a dead zone.
//! `effort_two_still_reproduces_the_historical_opaque_bytes` keeps the pre-ladder bytes pinned at
//! the rung that still produces them, which is what made the two-pass restructure checkable as a
//! pure refactor.
//!
//! They moved again with issue #1204, when `quality` began following libwebp's
//! `QualityToCompression` curve instead of a straight line: quality 60 now codes at base quantizer
//! 33 rather than 50, so each lossy file is larger and closer to its source (lossy RGB 134 → 152
//! bytes, transparent lossy 184 → 202, the 16×16 opaque file 58 → 62). The historical anchor asks
//! for quality 33, which lands on the old quantizer 50, and its bytes did not move.
//!
//! Issue #1017 moved them once more by turning on libwebp's spatial noise shaping at its default
//! strength 50: up to four quantizer segments and the chroma quantizer deltas (lossy RGB 152 → 158
//! bytes, transparent lossy 192 → 204, the opaque file 62 → 64). Every pre-#1017 pin is kept
//! beside its successor with `with_sns_strength(0)`, which reproduced the old bytes exactly.
//!
//! Issue #1205 moved every lossy pin by deriving the loop-filter level from libwebp's
//! `SetupFilterStrength`, per segment, instead of `quantizer / 2` (lossy RGB 158 → 162 bytes,
//! transparent lossy 204 → 208; the opaque file kept its length and changed one level byte). The
//! single-macroblock files keep their old pins at the filter strength that lands on the old
//! level; a multi-macroblock frame's segments filter at different levels, which no knob undoes.
//!
//! Issue #1284 moved every lossy pin again: the default rung now chooses modes by rate and
//! distortion, as libwebp's `method = 4` does, instead of by prediction error (lossy RGB 162 → 134
//! bytes, transparent lossy 208 → 188, the opaque file 64 → 60). The `with_sns_strength(0)` rows
//! moved with it, so they no longer hold the pre-#1017 bytes; they still pin the encoder without
//! SNS. Rungs 0-3 did not move, which `tests/effort.rs` pins.

use gamut_core::convert::{AlphaPolicy, ConvertPolicy};
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgba8};
use gamut_webp::{
    ChromaUpsampling, Effort, Exact, LosslessPreset, WebpConfig, WebpDecoder, WebpEncoder,
};

/// FNV-1a (64-bit) over `bytes` — a dependency-free digest for pinning fixture bytes.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn dims(width: u32, height: u32) -> Dimensions {
    Dimensions::new(width, height).unwrap()
}

/// A deterministic RGB gradient.
fn rgb_fixture(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 7) as u8, (y * 11) as u8, (x ^ y) as u8]
        })
        .collect()
}

/// A deterministic RGBA gradient with non-trivial alpha.
fn rgba_fixture(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 7) as u8,
                (y * 11) as u8,
                (x ^ y) as u8,
                ((x * 5 + y * 3) & 0xff) as u8,
            ]
        })
        .collect()
}

fn encode_rgb(enc: &WebpEncoder, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    enc.encode_image(ImageRef::<Rgb8>::new(px, d).expect("rgb fixture"), &mut out)
        .expect("encode");
    out
}

fn encode_rgba(enc: &WebpEncoder, px: &[u8], d: Dimensions) -> Vec<u8> {
    let mut out = Vec::new();
    enc.encode_image(
        ImageRef::<Rgba8>::new(px, d).expect("rgba fixture"),
        &mut out,
    )
    .expect("encode");
    out
}

/// Asserts the exact length and digest of a fixture's bytes.
fn assert_bytes(what: &str, bytes: &[u8], len: usize, digest: u64) {
    assert_eq!(bytes.len(), len, "{what}: length changed");
    assert_eq!(fnv1a64(bytes), digest, "{what}: bytes changed");
}

#[test]
fn lossless_rgb_default_bytes_are_unchanged() {
    let file = encode_rgb(&WebpEncoder::lossless(), &rgb_fixture(24, 16), dims(24, 16));
    assert_bytes("lossless rgb", &file, 136, 0x94c7_6948_608a_b568);
}

#[test]
fn lossless_rgba_default_bytes_are_unchanged() {
    let file = encode_rgba(
        &WebpEncoder::lossless(),
        &rgba_fixture(24, 16),
        dims(24, 16),
    );
    assert_bytes("lossless rgba", &file, 146, 0x0c47_c2f6_4e10_8d2b);
}

/// Lossless `quality` drives the VP8L search since issue #1240, and `75` at effort 4 is the
/// default configuration, so the same pins hold when both are spelled out — directly
/// or as `cwebp -z 6`, the preset with that pair.
#[test]
fn lossless_quality_75_at_effort_4_keeps_the_default_bytes() {
    let mut config = WebpConfig::default();
    config.quality = 75;
    config.effort = Effort::Default;
    for (what, config) in [
        ("explicit quality 75", config),
        (
            "preset z6",
            WebpConfig::default().with_lossless_preset(LosslessPreset::Z6),
        ),
    ] {
        let enc = WebpEncoder::from_config(config);
        let rgb = encode_rgb(&enc, &rgb_fixture(24, 16), dims(24, 16));
        assert_bytes(what, &rgb, 136, 0x94c7_6948_608a_b568);
        let rgba = encode_rgba(&enc, &rgba_fixture(24, 16), dims(24, 16));
        assert_bytes(what, &rgba, 146, 0x0c47_c2f6_4e10_8d2b);
    }
}

#[test]
fn lossy_rgb_default_bytes_are_unchanged() {
    // Issue #1017 moved the default: a lossy encode now runs libwebp's spatial noise shaping at
    // strength 50 (152 → 158 bytes here, the segment map and the finer chroma DC quantizer). SNS
    // off reproduced the pre-#1017 bytes, which is what showed SNS was the only thing that moved.
    //
    // Issue #1205 moved both rows (158 → 162, and 152 → 160 with SNS off): libwebp's
    // `SetupFilterStrength` levels per segment replace the frame-wide `quantizer / 2`, and
    // segments that differ only in filter level stay apart, as libwebp keeps them.
    //
    // Issue #1284's rate–distortion decision moved both rows once more (162 → 134, 160 → 128).
    let file = encode_rgb(&WebpEncoder::lossy(60), &rgb_fixture(32, 24), dims(32, 24));
    assert_bytes("lossy rgb", &file, 134, 0x1e38_5124_7702_e3d7);
    let plain = WebpEncoder::lossy(60).with_sns_strength(0);
    let file = encode_rgb(&plain, &rgb_fixture(32, 24), dims(32, 24));
    assert_bytes("lossy rgb without sns", &file, 128, 0xf1d4_c3a7_6cec_63c9);
}

#[test]
fn lossy_rgba_extended_default_bytes_are_unchanged() {
    // The transparent path: VP8X + ALPH + VP8 . `ALPH` stays container-side, so its bytes are
    // pinned here too.
    //
    // Issue #1207 moved the default: a lossy encode now cleans the colour under `alpha = 0` first
    // (libwebp's `exact = 0`), which flattens the fixture's transparent luma (202 → 192 bytes).
    //
    // Issue #1017's spatial noise shaping moved it again (192 → 204); the `Exact::Preserve` row
    // runs with SNS off, so it still pinned the pre-#1207 file until issue #1205's per-segment
    // loop-filter levels moved both rows (204 → 208, and 202 → 210).
    // Issue #1284's rate–distortion decision then moved both (208 → 188, and 210 → 178).
    let file = encode_rgba(&WebpEncoder::lossy(60), &rgba_fixture(32, 24), dims(32, 24));
    assert_bytes("lossy rgba extended", &file, 188, 0x9a7c_2269_df89_235e);
    let exact = WebpEncoder::lossy(60)
        .with_exact(Exact::Preserve)
        .with_sns_strength(0);
    let file = encode_rgba(&exact, &rgba_fixture(32, 24), dims(32, 24));
    assert_bytes(
        "lossy rgba extended exact",
        &file,
        178,
        0x8a37_5fa0_2a1a_ce5b,
    );
}

#[test]
fn lossy_rgba_opaque_default_bytes_are_unchanged() {
    // Small enough to pin every byte of the file, container header included. Issue #1017's
    // spatial noise shaping grew it 62 → 64 bytes: one flat macroblock is one segment, so what
    // moved is the frame's chroma quantizer deltas. Issue #1284's rate–distortion decision shrank
    // it to 60.
    const OPAQUE_FILTER_92: [u8; 60] = [
        0x52, 0x49, 0x46, 0x46, 0x34, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x20, 0x28, 0x00, 0x00, 0x00, 0x70, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x10, 0x00, 0x10, 0x00,
        0x04, 0x00, 0x42, 0x25, 0xa2, 0x02, 0x74, 0xf4, 0x6f, 0x08, 0x00, 0xfe, 0xeb, 0xde, 0x2f,
        0xfc, 0xb3, 0xff, 0xf6, 0x5b, 0xfe, 0xcb, 0x78, 0xcf, 0xe4, 0x73, 0xbd, 0x2a, 0x30, 0x00,
    ];
    const OPAQUE_DEFAULT: [u8; 60] = [
        0x52, 0x49, 0x46, 0x46, 0x34, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x20, 0x28, 0x00, 0x00, 0x00, 0x70, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x10, 0x00, 0x10, 0x00,
        0x02, 0x80, 0x42, 0x25, 0xa2, 0x02, 0x74, 0xf4, 0x6f, 0x08, 0x00, 0xfe, 0xeb, 0xde, 0x2f,
        0xfc, 0xb3, 0xff, 0xf6, 0x5b, 0xfe, 0xcb, 0x78, 0xcf, 0xe4, 0x73, 0xbd, 0x2a, 0x30, 0x00,
    ];
    let px = [120u8, 60, 200, 0xff].repeat(16 * 16);
    let file = encode_rgba(&WebpEncoder::lossy(60), &px, dims(16, 16));
    assert_eq!(file.as_slice(), OPAQUE_DEFAULT.as_slice());
    // Issue #1205 moved only the loop-filter level byte (16 → 10): one flat macroblock is one
    // segment of complexity 0, whose `SetupFilterStrength` level at quantizer 33 (AC step 36) is
    // `⌊9 · 5·strength / 256⌋`, so strength 92 lands on the old `quantizer / 2` again.
    let file = encode_rgba(
        &WebpEncoder::lossy(60).with_filter_strength(92),
        &px,
        dims(16, 16),
    );
    assert_eq!(file.as_slice(), OPAQUE_FILTER_92.as_slice());
}

#[test]
fn default_decode_output_is_unchanged() {
    // Re-pinned once, deliberately, by issue #1016: the default lossy decode now upsamples chroma
    // with libwebp's fancy upsampler (byte-identical to libwebp, gated in `tests/oracle.rs`). The
    // digests from before that change held under `ChromaUpsampling::Nearest`, which is what showed
    // the switch moved only the upsampler. Both rows were re-pinned by issue #1204, which re-coded
    // the files they decode at a finer quantizer. The transparent file is encoded with
    // `Exact::Preserve` since issue #1207, so it is still the very file these digests decode: this
    // pins the decoder, and the encoder's cleanup default is pinned above.
    //
    // Both files are encoded with SNS off since issue #1017 turned it on by default, for the same
    // reason. Issue #1284 changed how the default rung decides modes, so they are encoded at effort
    // 2, the historical anchor, and all four rows were re-pinned to those files; the decoder did
    // not change. Issue #1205 re-pinned them again: it re-coded both files at libwebp's per-segment
    // loop-filter levels, and no knob reproduces the old `quantizer / 2` level for them (see
    // `effort_two_lossy_rgb_bytes_are_pinned`).
    let plain = WebpEncoder::lossy(60)
        .with_sns_strength(0)
        .with_effort(Effort::Fast);
    let lossy = encode_rgb(&plain, &rgb_fixture(32, 24), dims(32, 24));
    let exact = plain.with_exact(Exact::Preserve);
    let ext = encode_rgba(&exact, &rgba_fixture(32, 24), dims(32, 24));
    let nearest = WebpDecoder::new().with_chroma_upsampling(ChromaUpsampling::Nearest);
    for (decoder, rgb_digest, rgba_digest) in [
        (
            WebpDecoder::new(),
            0x1801_1dec_422d_e670,
            0x5766_90c9_459a_8af0,
        ),
        (nearest, 0xa566_11f9_ffe3_e837, 0x9745_3e5e_c98b_70b5),
    ] {
        let rgb: ImageBuf<Rgb8> = decoder.decode_image(&lossy).expect("decode");
        assert_eq!(rgb.dimensions(), dims(32, 24));
        assert_bytes("lossy decode rgb", rgb.as_samples(), 2304, rgb_digest);

        let rgba: ImageBuf<Rgba8> = decoder.decode_image(&ext).expect("decode");
        assert_eq!(rgba.dimensions(), dims(32, 24));
        assert_bytes("extended decode rgba", rgba.as_samples(), 3072, rgba_digest);
    }
}

#[test]
fn effort_two_still_reproduces_the_historical_opaque_bytes() {
    // `Effort::Fast` (level 2) is pinned to the pre-ladder VP8 toolset, which is what made the
    // two-pass restructure checkable: splitting the encoder into a decision pass and a writing
    // pass must not change a single bit, and the bytes below are the ones this file carried
    // before either the restructure or the ladder existed.
    //
    // Keeping the anchor as a test rather than as a comment means a future change to the low rungs
    // has to be deliberate.
    //
    // Those bytes were captured at quality 60, which the old linear mapping sent to base
    // quantizer 50. Since issue #1204 quality follows libwebp's curve, on which 33 is the quality
    // that lands on 50, so the anchor now asks for 33 and the bytes are untouched.
    //
    // Since issue #1017 the lossy default runs spatial noise shaping; the pre-SNS coder is
    // strength 0, so the anchor asks for that too.
    //
    // Issue #1205 replaced the `quantizer / 2` loop-filter level (25 here) with libwebp's
    // `SetupFilterStrength`. One flat macroblock is one segment of complexity 0, whose level at
    // quantizer 50 (AC step 54) is `⌊13 · 5·strength / 256⌋`: strength 100 lands on 25 again.
    // The RGB gradient that used to share this anchor no longer can, and is pinned separately in
    // `effort_two_lossy_rgb_bytes_are_pinned`.
    const HISTORICAL_OPAQUE: [u8; 58] = [
        0x52, 0x49, 0x46, 0x46, 0x32, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x20, 0x26, 0x00, 0x00, 0x00, 0x70, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x10, 0x00, 0x10, 0x00,
        0x06, 0x40, 0x64, 0x08, 0x00, 0x2b, 0x82, 0x64, 0x34, 0xc7, 0xdc, 0xfe, 0x6d, 0x4c, 0x7f,
        0xff, 0x57, 0x7e, 0x76, 0xfd, 0x4f, 0x7b, 0x1f, 0xc1, 0x96, 0xdb, 0x04, 0x00,
    ];
    let e2 = WebpEncoder::lossy(33)
        .with_effort(Effort::Fast)
        .with_sns_strength(0)
        .with_filter_strength(100);
    let px = [120u8, 60, 200, 0xff].repeat(16 * 16);
    let opaque = encode_rgba(&e2, &px, dims(16, 16));
    assert_eq!(opaque.as_slice(), HISTORICAL_OPAQUE.as_slice());
}

#[test]
fn effort_two_lossy_rgb_bytes_are_pinned() {
    // The RGB gradient at the historical anchor's settings (`Effort::Fast`, quality 33, SNS 0) was
    // historical until issue #1205, which re-pinned it (136 → 144 bytes): the gradient's six
    // macroblocks fall into segments of different complexity, which libwebp's
    // `SetupFilterStrength` filters at different levels, so even at SNS 0 the frame is segmented
    // by filter level, and no filter strength gives every segment the old `quantizer / 2`. These
    // bytes are therefore re-derived, not historical; the pin keeps a change to the low rungs
    // deliberate.
    let e2 = WebpEncoder::lossy(33)
        .with_effort(Effort::Fast)
        .with_sns_strength(0);
    let rgb = encode_rgb(&e2, &rgb_fixture(32, 24), dims(32, 24));
    assert_bytes("lossy rgb @ effort 2", &rgb, 144, 0x21f3_6a65_4302_158c);
}

/// The policy set by `convert_policy` must reach the typed decode.
///
/// A file that genuinely carries transparency cannot be presented as RGB without discarding it, so
/// the default decoder refuses; naming an `AlphaPolicy` permits it. A decoder that dropped the
/// setter would refuse both times.
#[test]
fn convert_policy_reaches_the_typed_decode() {
    let dims = Dimensions::new(2, 2).unwrap();
    // Alpha varies, so the file is genuinely transparent rather than opaque-and-therefore-lossless.
    #[rustfmt::skip]
    let rgba = [
        0x10u8, 0x20, 0x30, 0x00,
        0x40,   0x50, 0x60, 0x80,
        0x70,   0x80, 0x90, 0xc0,
        0xa0,   0xb0, 0xc0, 0xff,
    ];
    let webp = WebpEncoder::lossless()
        .encode_to_vec(ImageRef::<Rgba8>::new(&rgba, dims).unwrap())
        .expect("encode");

    let refused = DecodeImage::<Rgb8>::decode_image(&WebpDecoder::new(), &webp)
        .expect_err("alpha must not be discarded silently");
    assert_eq!(refused.kind(), gamut_core::ErrorKind::Unsupported);

    let dropped: ImageBuf<Rgb8> = WebpDecoder::new()
        .with_convert_policy(ConvertPolicy::lossless().with_alpha(AlphaPolicy::Drop))
        .decode_image(&webp)
        .expect("drop decode");
    let expected: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    assert_eq!(dropped.as_samples(), expected.as_slice());

    // Compositing is a different answer to the same question, so it must not agree with dropping
    // on the pixels that are actually transparent.
    let composited: ImageBuf<Rgb8> = WebpDecoder::new()
        .with_convert_policy(
            ConvertPolicy::lossless()
                .with_alpha(AlphaPolicy::CompositeOver)
                .with_background([u16::MAX; 3]),
        )
        .decode_image(&webp)
        .expect("composite decode");
    assert_eq!(&composited.as_samples()[0..3], &[255, 255, 255]);
    assert_ne!(composited.as_samples(), dropped.as_samples());
}
