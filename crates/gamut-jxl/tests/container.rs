//! Which framing the libjxl encoder writes for each [`Container`]: [`Container::Auto`] switches to
//! the container, and an explicit [`Container::Codestream`] starts to be refused, exactly where the
//! pinned libjxl needs codestream level 10 (issue #1406).
//!
//! The limit of 2^28 pixels is not reached here, since libjxl would have to encode an image that
//! size; it is tested on the predicate alone, in `encoder.rs`.
//!
//! The container itself, which gamut writes, is compared with libjxl's box by box (issue #1405).
//!
//! Uses both codec halves and the libjxl oracle, so it is compiled only when both are available.
#![cfg(all(
    feature = "encode",
    feature = "decode",
    any(not(target_arch = "wasm32"), target_os = "emscripten")
))]

mod common;

use common::{
    DecodedSamples, DirectEncode, decode, encode_direct, encode_direct_framed, gen_u8, gen_u16,
    icc_profile,
};
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, Gray16, GrayAlpha16, ImageBuf,
    ImageRef, Pixel, Rgb8,
};
use gamut_isobmff::BoxReader;
use gamut_jxl::{BitDepth, Container, Distance, Effort, JxlDecoder, JxlEncoder};

/// The signature of a bare codestream.
const BARE: &[u8] = &[0xFF, 0x0A];
/// The signature box that opens the ISO BMFF container.
const BOXED: &[u8] = b"\0\0\0\x0CJXL \r\n\x87\n";

/// Asserts that `encoder` codes `image` at level 10, so that `Auto` writes the container and an
/// explicit `Codestream` is refused.
fn assert_needs_container<P: Pixel>(encoder: &JxlEncoder, image: ImageRef<'_, P>)
where
    JxlEncoder: EncodeImage<P>,
{
    let auto = encoder.encode_to_vec(image).unwrap();
    assert!(auto.starts_with(BOXED), "Auto: {:02X?}", &auto[..12]);

    let mut out = Vec::new();
    let error = encoder
        .clone()
        .with_container(Container::Codestream)
        .encode_image(image, &mut out)
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert_eq!(
        error.static_message(),
        Some("JXL: the image needs codestream level 10, which requires the ISO BMFF container")
    );
    assert!(out.is_empty());
}

/// Asserts that `encoder` codes `image` within level 5, so that `Auto` and an explicit `Codestream`
/// both write the same bare codestream.
fn assert_stays_bare<P: Pixel>(encoder: &JxlEncoder, image: ImageRef<'_, P>)
where
    JxlEncoder: EncodeImage<P>,
{
    let auto = encoder.encode_to_vec(image).unwrap();
    assert!(auto.starts_with(BARE), "Auto: {:02X?}", &auto[..12]);
    let codestream = encoder
        .clone()
        .with_container(Container::Codestream)
        .encode_to_vec(image)
        .unwrap();
    assert_eq!(auto, codestream);
}

/// A 64×64 16-bit gray raster, as issue #1406 reports it.
fn gray16_pixels() -> Vec<u16> {
    gen_u16(64, 64, 1)
}

/// The dimensions of [`gray16_pixels`].
fn dims_64() -> Dimensions {
    Dimensions::new(64, 64).unwrap()
}

#[test]
fn lossless_16_bit_needs_the_container() {
    let pixels = gray16_pixels();
    let image = ImageRef::<Gray16>::new(&pixels, dims_64()).unwrap();
    assert_needs_container(&JxlEncoder::lossless(), image);
}

#[test]
fn a_16_bit_auto_container_decodes_bit_exact_in_both_decoders() {
    let pixels = gray16_pixels();
    let image = ImageRef::<Gray16>::new(&pixels, dims_64()).unwrap();
    let stream = JxlEncoder::lossless().encode_to_vec(image).unwrap();
    let gamut: ImageBuf<Gray16> = JxlDecoder::new().decode_image(&stream).unwrap();
    assert_eq!(gamut.as_samples(), pixels);
    assert_eq!(decode(&stream).samples, DecodedSamples::U16(pixels));
}

#[test]
fn lossless_12_bit_in_a_16_bit_buffer_stays_bare() {
    let pixels: Vec<u16> = gray16_pixels().iter().map(|v| v >> 4).collect();
    let image = ImageRef::<Gray16>::new(&pixels, dims_64()).unwrap();
    let encoder = JxlEncoder::lossless().with_bit_depth(BitDepth::Twelve);
    assert_stays_bare(&encoder, image);
}

#[test]
fn lossless_8_bit_stays_bare() {
    let pixels = [0x5A; 64];
    let image = ImageRef::<Gray8>::new(&pixels, Dimensions::new(8, 8).unwrap()).unwrap();
    assert_stays_bare(&JxlEncoder::lossless(), image);
}

#[test]
fn lossy_16_bit_without_alpha_stays_bare() {
    let pixels = gray16_pixels();
    let image = ImageRef::<Gray16>::new(&pixels, dims_64()).unwrap();
    assert_stays_bare(&JxlEncoder::lossy(Distance::new(1.0).unwrap()), image);
}

#[test]
fn lossy_16_bit_alpha_needs_the_container() {
    let pixels = gen_u16(64, 64, 2);
    let image = ImageRef::<GrayAlpha16>::new(&pixels, dims_64()).unwrap();
    assert_needs_container(&JxlEncoder::lossy(Distance::new(1.0).unwrap()), image);
}

#[test]
fn lossy_12_bit_alpha_stays_bare() {
    let pixels: Vec<u16> = gen_u16(64, 64, 2).iter().map(|v| v >> 4).collect();
    let image = ImageRef::<GrayAlpha16>::new(&pixels, dims_64()).unwrap();
    let encoder = JxlEncoder::lossy(Distance::new(1.0).unwrap()).with_bit_depth(BitDepth::Twelve);
    assert_stays_bare(&encoder, image);
}

#[test]
fn a_side_above_2_pow_18_needs_the_container() {
    const LIMIT: u32 = 1 << 18;
    let pixels = vec![0x5A; LIMIT as usize + 1];
    let encoder = JxlEncoder::lossless().with_effort(Effort::Lightning);
    let line = |width, height| {
        let dims = Dimensions::new(width, height).unwrap();
        ImageRef::<Gray8>::new(&pixels[..(width * height) as usize], dims).unwrap()
    };
    assert_stays_bare(&encoder, line(LIMIT, 1));
    assert_stays_bare(&encoder, line(1, LIMIT));
    assert_needs_container(&encoder, line(LIMIT + 1, 1));
    assert_needs_container(&encoder, line(1, LIMIT + 1));
}

/// libjxl's own sRGB profile, padded with zeros to `len` bytes.
fn padded_srgb_profile(len: usize) -> Vec<u8> {
    let image = ImageRef::<Rgb8>::new(&[0; 3], Dimensions::new(1, 1).unwrap()).unwrap();
    let mut icc = icc_profile(&JxlEncoder::lossless().encode_to_vec(image).unwrap()).unwrap();
    icc.resize(len, 0);
    // The header opens with the profile's own size.
    icc[..4].copy_from_slice(&u32::try_from(len).unwrap().to_be_bytes());
    icc
}

#[test]
fn an_icc_profile_above_4_mib_needs_the_container() {
    const LIMIT: usize = 1 << 22;
    let pixels = [0x5A; 3];
    let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(1, 1).unwrap()).unwrap();
    let with_profile = |len| JxlEncoder::lossless().with_icc_profile(&padded_srgb_profile(len));
    assert_stays_bare(&with_profile(LIMIT), image);
    assert_needs_container(&with_profile(LIMIT + 1), image);
}

#[test]
fn a_profile_libjxl_drops_from_a_lossy_image_leaves_auto_bare_and_codestream_refused() {
    // sRGB has a structured encoding, so a lossy stream states that and carries no profile. Only
    // libjxl's colour management can tell, so an explicit `Codestream` is refused on the size alone.
    let image = ImageRef::<Rgb8>::new(&[0x5A; 3], Dimensions::new(1, 1).unwrap()).unwrap();
    let encoder = JxlEncoder::lossy(Distance::new(1.0).unwrap())
        .with_icc_profile(&padded_srgb_profile((1 << 22) + 1));
    assert!(encoder.encode_to_vec(image).unwrap().starts_with(BARE));
    let error = encoder
        .with_container(Container::Codestream)
        .encode_to_vec(image)
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
}

/// The boxes of a container, with a codestream that libjxl split into `jxlp` boxes joined into the
/// one `jxlc` it stands for, in the place of the last part.
fn boxes(file: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let (mut boxes, mut codestream) = (Vec::new(), Vec::new());
    for next in BoxReader::new(file) {
        let next = next.unwrap();
        if &next.ty == b"jxlp" {
            let (index, part) = next.body.split_first_chunk::<4>().unwrap();
            codestream.extend_from_slice(part);
            if index[0] & 0x80 != 0 {
                boxes.push((*b"jxlc", std::mem::take(&mut codestream)));
            }
        } else {
            boxes.push((next.ty, next.body.to_vec()));
        }
    }
    boxes
}

#[test]
fn the_container_is_libjxls_box_by_box() {
    let (exif, xmp): (&[u8], &[u8]) = (b"II*\0exif", b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>");
    let exif_payload = [&[0; 4], exif].concat();
    let metadata: &[(&[u8; 4], &[u8])] = &[(b"Exif", &exif_payload), (b"xml ", xmp)];
    // The second image is past level 5 by its width.
    for (width, height, distance) in [
        (24, 17, None),
        ((1 << 18) + 1, 1, None),
        (24, 17, Some(1.0)),
    ] {
        let pixels = gen_u8(width, height, 3);
        let image =
            ImageRef::<Rgb8>::new(&pixels, Dimensions::new(width, height).unwrap()).unwrap();
        let ours = distance
            .map_or_else(JxlEncoder::lossless, |d| {
                JxlEncoder::lossy(Distance::new(d).unwrap())
            })
            .with_effort(Effort::Lightning)
            .with_container(Container::IsoBmff);
        let job = DirectEncode {
            width,
            height,
            alpha: false,
            pixels: &pixels,
            distance,
            alpha_distance: None,
            effort: 1,
            options: &[],
            float_options: &[],
        };
        for (ours, theirs) in [
            (ours.clone(), encode_direct_framed(&job, Some(&[]))),
            (
                ours.with_exif(exif).with_xmp(xmp),
                encode_direct_framed(&job, Some(metadata)),
            ),
        ] {
            let ours = ours.encode_to_vec(image).unwrap();
            assert!(
                boxes(&ours) == boxes(&theirs),
                "{width}x{height} {distance:?}"
            );
            // Without metadata libjxl does not split the codestream, and the files are the same.
            assert_eq!(ours == theirs, !theirs.windows(4).any(|ty| ty == b"jxlp"));
            assert!(decode(&ours).samples == decode(&theirs).samples);
        }
        // And what is inside is the bare codestream, where libjxl would write one.
        if width < 1 << 18 {
            let bare = encode_direct(&job);
            assert_eq!(
                boxes(&encode_direct_framed(&job, Some(&[])))
                    .last()
                    .unwrap()
                    .1,
                bare
            );
        }
    }
}
