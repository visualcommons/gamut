//! The `tRNS` colour key reduction (issue #224, axis 3): dropping a binary alpha channel by
//! naming one colour "transparent" (§11.3.1.1).
//!
//! This is a *lossless* reduction, so the claim is exact: libpng must decode the keyed file to
//! byte-identical RGBA. That is the only assertion that matters, and it is why every test here
//! goes through the oracle rather than round-tripping gamut against itself — the key is written
//! by gamut and interpreted by libpng, so a round trip could agree on a wrong convention.
//!
//! A key competes with a palette for the same images, so the palette's side of the auto-reduce race
//! is pinned here too, against a key and against the encodings that carry no chunk.

mod common;

use std::collections::BTreeSet;

use gamut_core::{
    Dimensions, EncodeImage, Gray8, Gray16, GrayAlpha8, ImageRef, Pixel, Rgb8, Rgba8,
};
use gamut_png::{PngEncoder, deconstruct};

/// 128, not something smaller, and the reason is the whole design of the reduction.
///
/// A colour key costs a flat 18-byte `tRNS` chunk that DEFLATE cannot touch, and buys an alpha
/// plane that usually compresses very well. So whether it wins is size-dependent, exactly as the
/// palette is: measured on this fixture the analysis offers `Rgb8Keyed` at every size, but
/// `write_reduced_or_native` only takes it once the chunk is amortised. Through [`encoder`], keyed
/// against plain RGBA: 32 declines it (294 against 292), 48 takes it (379 against 383), and by 128
/// it is worth about 4% (1014 against 1057).
///
/// That also matters for the *negative* tests below. Asserting "stayed RGBA" at a size where the
/// key would never have been taken anyway proves nothing; at 128 a valid key is taken, so RGBA
/// there is real evidence the reduction declined. The one test that needs the *losing* side of
/// that race says so and picks its own size.
const SIDE: u32 = 128;

/// The 18 bytes a truecolour `tRNS` adds to an encoding: 4 length + 4 type + 6 payload + 4 CRC.
const TRNS_RGB_CHUNK: usize = 18;

/// The 14 bytes a greyscale `tRNS` adds: the same framing over a single 16-bit sample.
const TRNS_GRAY_CHUNK: usize = 14;

/// The encoder every test here starts from: a default one, at `Level::Default`.
///
/// Every claim in this file is about which reduction the encoder takes and whether libpng renders
/// it losslessly, and that analysis and race run the same at every compression level and filter
/// strategy; only the byte counts behind the race move. `Level::Best` with `BruteForce` is two to
/// three orders of magnitude slower per encode (#959 measures it) and reached nothing more of the
/// reduction, so it made this file most of half an hour of the coverage lane for no extra reach.
fn encoder() -> PngEncoder {
    PngEncoder::new()
}

fn encode(samples: &[u8]) -> Vec<u8> {
    encode_at(SIDE, samples)
}

fn encode_at(side: u32, samples: &[u8]) -> Vec<u8> {
    let dims = Dimensions::new(side, side).expect("valid dimensions");
    let image = ImageRef::<Rgba8>::new(samples, dims).expect("buffer matches dimensions");
    let mut out = Vec::new();
    encoder()
        .with_auto_reduce(true)
        .encode_image(image, &mut out)
        .expect("encode");
    out
}

/// Whether this pixel is outside the visible shape.
///
/// A **contiguous** region, and that was measured rather than assumed. Scattering the
/// transparency instead — an avalanche hash over the pixel index — makes the key a net *loss*:
/// the invisible colour then interleaves with the visible gradient and wrecks the RGB channels'
/// compressibility, so `RGB + tRNS` came out at 14 886 bytes against plain RGBA's 14 319 and the
/// race correctly declined it. A solid transparent region keeps the colour channels smooth, which
/// is the shape real sprites and icons have and the shape where dropping the alpha plane pays.
fn outside(x: u32, y: u32) -> bool {
    outside_at(x, y, SIDE)
}

fn outside_at(x: u32, y: u32, side: u32) -> bool {
    let cx = i64::from(x) - i64::from(side) / 2;
    let cy = i64::from(y) - i64::from(side) / 2;
    cx * cx + cy * cy >= (i64::from(side) * i64::from(side)) / 9
}

/// Binary alpha, one shared invisible colour, and enough distinct visible colours that a palette
/// is not on the table — so the colour key is the only reduction available.
fn keyable_rgba() -> Vec<u8> {
    keyable_rgba_at(SIDE)
}

fn keyable_rgba_at(side: u32) -> Vec<u8> {
    let mut buf = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            if outside_at(x, y, side) {
                // Invisible, all sharing one colour no visible pixel below can produce.
                buf.extend_from_slice(&[1, 2, 3, 0]);
            } else {
                buf.extend_from_slice(&[(x * 2) as u8, (y * 2) as u8, 200, 255]);
            }
        }
    }
    buf
}

#[test]
fn a_colour_key_drops_the_alpha_channel_losslessly() {
    let src = keyable_rgba();
    let png = encode(&src);
    let report = deconstruct(&png).expect("deconstruct");

    assert_eq!(
        libpng_oracle::decode(&png).color_type,
        libpng_oracle::COLOR_RGB,
        "the alpha channel is gone"
    );
    assert!(
        report.chunk(b"tRNS").is_some(),
        "and a colour key replaced it"
    );

    // The whole claim: libpng renders the key, and every pixel comes back exactly.
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    assert_eq!(rgba, src, "the colour key resolves losslessly");
}

#[test]
fn the_key_is_written_as_sixteen_bit_big_endian_samples() {
    // §11.3.1.1: truecolour tRNS is three 16-bit big-endian samples, not three bytes. At depth 8
    // the high byte of each is zero — a decoder reading it as bytes would key on the wrong
    // colour, and libpng's round trip above would fail rather than this, so pin the bytes too.
    let png = encode(&keyable_rgba());
    let trns = read_chunk(&png, b"tRNS").expect("tRNS present");
    assert_eq!(trns, vec![0, 1, 0, 2, 0, 3], "the key is (1, 2, 3)");
}

#[test]
fn partial_transparency_keeps_the_alpha_channel() {
    // A key can only say "fully transparent"; anything in between must keep a real alpha channel.
    let mut src = keyable_rgba();
    src[7] = 128; // one pixel's alpha, neither 0 nor 255
    let png = encode(&src);

    assert_eq!(
        libpng_oracle::decode(&png).color_type,
        libpng_oracle::COLOR_RGBA,
        "partial alpha is not expressible as a key"
    );
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    assert_eq!(rgba, src);
}

#[test]
fn a_colour_a_visible_pixel_uses_cannot_be_the_key() {
    // The invisible pixels all share (0, 0, 200) — but so does a visible one. Keying on it would
    // erase a pixel a viewer should see, so the reduction must decline.
    let mut buf = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            if outside(x, y) {
                buf.extend_from_slice(&[0, 0, 200, 0]);
            } else {
                buf.extend_from_slice(&[(x * 2) as u8, (y * 2) as u8, 200, 255]);
            }
        }
    }
    // Plant the collision on a pixel that is definitely visible: the centre.
    let centre = ((SIDE / 2) * SIDE + SIDE / 2) as usize * 4;
    buf[centre..centre + 4].copy_from_slice(&[0, 0, 200, 255]);

    let png = encode(&buf);
    assert_eq!(
        libpng_oracle::decode(&png).color_type,
        libpng_oracle::COLOR_RGBA,
        "the only candidate key is in use by a visible pixel"
    );
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    assert_eq!(rgba, buf);
}

#[test]
fn two_different_invisible_colours_have_no_single_key() {
    let mut src = keyable_rgba();
    // A second transparent colour: no one key can stand for both.
    src[0..4].copy_from_slice(&[9, 9, 9, 0]);
    let png = encode(&src);

    assert_eq!(
        libpng_oracle::decode(&png).color_type,
        libpng_oracle::COLOR_RGBA,
        "two invisible colours cannot share one key"
    );
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    assert_eq!(rgba, src);
}

#[test]
fn cleanup_makes_an_unkeyable_image_keyable() {
    // The compounding case the cleanup pass exists for: transparent pixels carrying different
    // unseen colours have no key, until cleaning collapses them to one.
    let src = common::corpus::sprite_rgba(SIDE);
    let dims = Dimensions::new(SIDE, SIDE).expect("valid dimensions");

    let mut plain = Vec::new();
    encoder()
        .with_auto_reduce(true)
        .encode_image(
            ImageRef::<Rgba8>::new(&src, dims).expect("buffer"),
            &mut plain,
        )
        .expect("encode");

    let mut cleaned = Vec::new();
    encoder()
        .with_auto_reduce(true)
        .with_transparent_cleanup(true)
        .encode_image(
            ImageRef::<Rgba8>::new(&src, dims).expect("buffer"),
            &mut cleaned,
        )
        .expect("encode");

    // Whatever each lands on, the visible pixels must survive both.
    for png in [&plain, &cleaned] {
        let (_, _, rgba) = libpng_oracle::decode_rgba8(png);
        for (a, b) in rgba.as_chunks::<4>().0.iter().zip(src.as_chunks::<4>().0) {
            if b[3] != 0 {
                assert_eq!(a, b, "a visible pixel changed");
            }
            assert_eq!(a[3], b[3], "alpha changed");
        }
    }
    assert!(
        cleaned.len() <= plain.len(),
        "cleaning must not cost bytes: {} vs {}",
        cleaned.len(),
        plain.len()
    );
}

/// The payload of the first chunk of this type, if present.
fn read_chunk(png: &[u8], want: &[u8; 4]) -> Option<Vec<u8>> {
    let mut at = 8usize;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]) as usize;
        let ty = &png[at + 4..at + 8];
        if ty == want {
            return Some(png[at + 8..at + 8 + len].to_vec());
        }
        at += 12 + len;
    }
    None
}

/// Binary alpha over a grey ramp: the greyscale twin of [`keyable_rgba`]. Grey 7 stands for
/// "invisible" and the visible ramp starts at 8, so no opaque pixel can collide with the key, and
/// 200 distinct visible levels keep a palette out of the race.
fn keyable_grey_alpha() -> Vec<u8> {
    let mut buf = Vec::with_capacity((SIDE * SIDE * 2) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            if outside(x, y) {
                buf.extend_from_slice(&[7, 0]);
            } else {
                buf.extend_from_slice(&[8 + ((x + y) % 200) as u8, 255]);
            }
        }
    }
    buf
}

/// The greyscale twin of [`a_colour_key_drops_the_alpha_channel_losslessly`], covering
/// `Reduced::GrayKeyed` -- reachable and correct, but produced by nothing else in the suite, so
/// the encoder's arm for it (the `ColorType::Grayscale` choice, and the single 16-bit big-endian
/// `tRNS` sample) had no test that could see it.
///
/// The win is thinner here than for truecolour: dropping the alpha plane saves one byte per pixel
/// rather than three, while the `tRNS` chunk still costs a flat 14. It is a win regardless --
/// measured at `SIDE` through [`encoder`], 529 bytes keyed against 685 as `GrayAlpha8`, about 23%
/// -- and it was a win at 32 and 64 too, so no size threshold is needed on this side.
///
/// The key is grey 7 rather than 0 deliberately: a `tRNS` written little-endian would read
/// `[7, 0]`, which a key of 0 could not tell from the correct `[0, 7]`.
#[test]
fn a_greyscale_colour_key_drops_the_alpha_channel_losslessly() {
    let src = keyable_grey_alpha();
    let dims = Dimensions::new(SIDE, SIDE).expect("valid dimensions");
    let mut png = Vec::new();
    encoder()
        .with_auto_reduce(true)
        .encode_image(
            ImageRef::<GrayAlpha8>::new(&src, dims).expect("buffer matches dimensions"),
            &mut png,
        )
        .expect("encode");

    let dec = libpng_oracle::decode(&png);
    assert_eq!(
        dec.color_type,
        libpng_oracle::COLOR_GRAY,
        "the alpha plane is gone"
    );
    assert_eq!(dec.bit_depth, 8, "a keyed grey is always depth 8");
    assert_eq!(
        read_chunk(&png, b"tRNS").expect("tRNS present"),
        vec![0, 7],
        "one 16-bit big-endian sample naming grey 7"
    );

    // The whole claim: libpng renders the key, and every pixel comes back exactly.
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    let expected: Vec<u8> = src
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|px| {
            let grey = if px[1] == 0 { 7 } else { px[0] };
            [grey, grey, grey, px[1]]
        })
        .collect();
    assert_eq!(rgba, expected, "the grey colour key resolves losslessly");
}

/// The greyscale twin of [`a_colour_key_that_would_cost_bytes_is_declined`], and the only test
/// that can see `reduce::analyze8` hand a `GrayKeyed` winner over as `Reductions::Chunked` -- the
/// variant `write_reduced_or_native` races -- rather than as a `Reductions::ChunkFree` it writes
/// unraced.
///
/// [`a_greyscale_colour_key_drops_the_alpha_channel_losslessly`] proves `GrayKeyed` is *reachable*,
/// but its fixture wins at every size, so routing `GrayKeyed` through `Reductions::ChunkFree` --
/// emitting the keyed file with no race -- would not change its result. Losing needs a thinner saving: the
/// `tRNS` costs a flat 14 bytes while dropping the alpha plane saves only one byte per pixel, so a
/// mostly-opaque image is where the fixed cost wins. A quarter-width transparent border at 16x16
/// measures 91 bytes as `GrayAlpha8` against 99 for the key, and the encoder must emit the 91.
#[test]
fn a_greyscale_colour_key_that_would_cost_bytes_is_declined() {
    const SMALL: u32 = 16;
    // Mostly opaque, so the alpha plane the key removes is cheap to keep. Grey 7 is the invisible
    // colour and the visible ramp starts at 8, so the key is valid -- only its cost declines it.
    let mut src = Vec::with_capacity((SMALL * SMALL * 2) as usize);
    for y in 0..SMALL {
        for x in 0..SMALL {
            if x < SMALL / 4 || y < SMALL / 4 {
                src.extend_from_slice(&[7, 0]);
            } else {
                src.extend_from_slice(&[8 + ((x + y) % 200) as u8, 255]);
            }
        }
    }
    let dims = Dimensions::new(SMALL, SMALL).expect("valid dimensions");
    let mut chosen = Vec::new();
    encoder()
        .with_auto_reduce(true)
        .encode_image(
            ImageRef::<GrayAlpha8>::new(&src, dims).expect("buffer matches dimensions"),
            &mut chosen,
        )
        .expect("encode");
    assert_eq!(
        libpng_oracle::decode(&chosen).color_type,
        libpng_oracle::COLOR_GRAY_ALPHA,
        "the key is valid at this size, so only its cost can have declined it"
    );

    // What the key would have cost: the grey plane alone through the same configuration, plus the
    // flat `tRNS`. Reproducible from outside exactly as the truecolour twin does it.
    let grey: Vec<u8> = src.as_chunks::<2>().0.iter().map(|px| px[0]).collect();
    let mut keyed = Vec::new();
    encoder()
        .with_auto_reduce(false)
        .encode_image(
            ImageRef::<Gray8>::new(&grey, dims).expect("buffer matches dimensions"),
            &mut keyed,
        )
        .expect("encode");
    let keyed_len = keyed.len() + TRNS_GRAY_CHUNK;
    assert!(
        keyed_len > chosen.len(),
        "the declined candidate must really be the larger one: keyed {keyed_len} vs GrayAlpha8 {}",
        chosen.len()
    );
}

/// The *losing* side of the race in `write_reduced_or_native`, which `reduce::Reductions::Chunked`
/// exists to request.
///
/// The other negative tests here stay RGBA because no key was ever *offered* -- partial alpha, two
/// invisible colours, a collision with a visible pixel. This one offers a perfectly valid key and
/// has it declined on size alone, which is the only way `reduce::analyze8` handing an `Rgb8Keyed`
/// winner over as `Reductions::Chunked` is observable: hand it over as `Reductions::ChunkFree`
/// instead and the encoder would emit the larger keyed file without racing it.
///
/// Measured on `keyable_rgba_at(32)` through [`encoder`]: plain RGBA is 292 bytes and `RGB + tRNS`
/// is 294 (276 for the RGB stream plus the flat 18-byte chunk). By 48 the key wins, 379 against
/// 383. The 2-byte margin is accepted rather than chased to a smaller side: at 16 the key loses by
/// 12, but the fixture's ~90 visible colours put a palette in the race, so `Rgb8Keyed` would no
/// longer be the winner handed over and the test would stop observing it. A drift that flips the
/// margin fails the `COLOR_RGBA` assertion loudly rather than passing silently.
#[test]
fn a_colour_key_that_would_cost_bytes_is_declined() {
    const SMALL: u32 = 32;
    let src = keyable_rgba_at(SMALL);
    let chosen = encode_at(SMALL, &src);
    assert_eq!(
        libpng_oracle::decode(&chosen).color_type,
        libpng_oracle::COLOR_RGBA,
        "the key is valid at this size, so only its cost can have declined it"
    );

    // What the key would have cost. The encoder's `Rgb8Keyed` arm is the RGB stream through this
    // same configuration plus one `tRNS`, so the losing candidate is reproducible from outside.
    let rgb: Vec<u8> = src
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| [px[0], px[1], px[2]])
        .collect();
    let dims = Dimensions::new(SMALL, SMALL).expect("valid dimensions");
    let mut keyed = Vec::new();
    encoder()
        .with_auto_reduce(false)
        .encode_image(
            ImageRef::<Rgb8>::new(&rgb, dims).expect("buffer matches dimensions"),
            &mut keyed,
        )
        .expect("encode");
    let keyed_len = keyed.len() + TRNS_RGB_CHUNK;
    assert!(
        keyed_len > chosen.len(),
        "the declined candidate must really be the larger one: keyed {keyed_len} vs RGBA {}",
        chosen.len()
    );
}

/// The key wins a race the raw estimate had already given to the palette.
///
/// About 120 visible colours and one invisible one fit a palette, which stores one byte a pixel
/// against the key's three, so the estimate ranks the palette first. The colours lie on a smooth diagonal
/// ramp, so DEFLATE takes the three channels almost for free and `PLTE` is the larger cost. RGB is
/// reachable only through the key: with a palette the file is indexed, and unreduced it is RGBA.
#[test]
fn a_colour_key_beats_a_palette_the_raw_estimate_preferred() {
    let mut src = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            if outside(x, y) {
                src.extend_from_slice(&[1, 2, 3, 0]);
            } else {
                let t = (x + y) as u8;
                src.extend_from_slice(&[t, t.wrapping_mul(2), 200, 255]);
            }
        }
    }
    let colours: BTreeSet<_> = src.as_chunks::<4>().0.iter().collect();
    assert!(colours.len() <= 256, "a palette is lawful too");

    let png = encode(&src);
    assert_eq!(
        libpng_oracle::decode(&png).color_type,
        libpng_oracle::COLOR_RGB,
        "the key is the smaller file"
    );
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    assert_eq!(rgba, src, "the colour key resolves losslessly");
}

/// `count` greys at 21 unevenly spaced levels, each one level away from the one before.
fn uneven_grey_walk(count: usize) -> Vec<u8> {
    let mut walk = 0x2545_F491u32;
    let mut level = 10u32;
    (0..count)
        .map(|_| {
            // xorshift32 decides the direction; the walk turns back at either end of 0..=20.
            walk ^= walk << 13;
            walk ^= walk >> 17;
            walk ^= walk << 5;
            let up = level == 0 || (level < 20 && walk & 0x100 != 0);
            level = if up { level + 1 } else { level - 1 };
            // Triangular numbers: 21 levels, no two gaps equal, the lowest 8.
            (8 + level * (level + 1) / 2) as u8
        })
        .collect()
}

/// The reverse: the palette wins a race the raw estimate had already given to the key.
///
/// More than 16 greys need 8-bit indices, so palette and key both store one byte a pixel and
/// `PLTE` alone makes the palette raw-larger. But the greys are unevenly spaced and each pixel is
/// one level away from its neighbour, so grey deltas take many values where index deltas take two,
/// and that saves far more than `PLTE` costs.
#[test]
fn a_palette_beats_a_colour_key_the_raw_estimate_preferred() {
    // The key's grey 7 is below every level of the walk.
    let mut greys = uneven_grey_walk((SIDE * SIDE) as usize).into_iter();
    let mut src = Vec::with_capacity((SIDE * SIDE * 2) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            if outside(x, y) {
                src.extend_from_slice(&[7, 0]);
            } else {
                src.extend_from_slice(&[greys.next().expect("a grey per pixel"), 255]);
            }
        }
    }
    let dims = Dimensions::new(SIDE, SIDE).expect("valid dimensions");
    let mut png = Vec::new();
    encoder()
        .with_auto_reduce(true)
        .encode_image(
            ImageRef::<GrayAlpha8>::new(&src, dims).expect("buffer matches dimensions"),
            &mut png,
        )
        .expect("encode");

    assert_eq!(
        libpng_oracle::decode(&png).color_type,
        libpng_oracle::COLOR_PALETTE,
        "the palette is the smaller file"
    );
    let (_, _, rgba) = libpng_oracle::decode_rgba8(&png);
    let expected: Vec<u8> = src
        .as_chunks::<2>()
        .0
        .iter()
        .flat_map(|&[grey, alpha]| [grey, grey, grey, alpha])
        .collect();
    assert_eq!(rgba, expected, "the palette resolves losslessly");
}

/// The palette also wins where the raw estimate gave the image to an encoding that carries no
/// chunk: the input itself for `Gray8`, the greyscale reduction for the wider layouts, the 16→8
/// demotion for `Gray16`.
///
/// The greys are those of [`a_palette_beats_a_colour_key_the_raw_estimate_preferred`] without the
/// transparent region, so there is no key to compete and the grey file is the one to beat.
#[test]
fn a_palette_beats_the_chunk_free_encoding_the_raw_estimate_preferred() {
    fn encode_as<P: Pixel>(samples: &[P::Sample], auto_reduce: bool) -> Vec<u8>
    where
        PngEncoder: EncodeImage<P>,
    {
        let dims = Dimensions::new(SIDE, SIDE).expect("valid dimensions");
        let mut png = Vec::new();
        encoder()
            .with_auto_reduce(auto_reduce)
            .encode_image(
                ImageRef::<P>::new(samples, dims).expect("buffer matches dimensions"),
                &mut png,
            )
            .expect("encode");
        png
    }

    let greys = uneven_grey_walk((SIDE * SIDE) as usize);
    let grey_alpha: Vec<u8> = greys.iter().flat_map(|&v| [v, 255]).collect();
    let rgb: Vec<u8> = greys.iter().flat_map(|&v| [v; 3]).collect();
    let rgba: Vec<u8> = greys.iter().flat_map(|&v| [v, v, v, 255]).collect();
    let wide: Vec<u16> = greys.iter().map(|&v| u16::from(v) * 257).collect();
    let as_grey = encode_as::<Gray8>(&greys, false).len();

    for (name, png) in [
        ("Gray8", encode_as::<Gray8>(&greys, true)),
        ("GrayAlpha8", encode_as::<GrayAlpha8>(&grey_alpha, true)),
        ("Rgb8", encode_as::<Rgb8>(&rgb, true)),
        ("Rgba8", encode_as::<Rgba8>(&rgba, true)),
        ("Gray16", encode_as::<Gray16>(&wide, true)),
    ] {
        assert_eq!(
            libpng_oracle::decode(&png).color_type,
            libpng_oracle::COLOR_PALETTE,
            "{name}: the palette is the smaller file"
        );
        assert!(
            png.len() < as_grey,
            "{name}: indexed {} against {as_grey} as grey",
            png.len()
        );
        let (_, _, decoded) = libpng_oracle::decode_rgba8(&png);
        assert_eq!(decoded, rgba, "{name}: the palette resolves losslessly");
    }
}
