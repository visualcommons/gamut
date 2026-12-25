//! CCITT Group 3 (T.4) bilevel compression, one- and two-dimensional: pixel-exact in both
//! directions against libtiff.

use gamut_core::{Bilevel, DecodeImage, Dimensions, EncodeImage, ErrorKind, ImageBuf, ImageRef};
use gamut_tiff::{Compression, TiffDecoder, TiffEncoder, tags};
use libtiff_oracle::spec::{self, Codec, Spec};

// Includes widths > 64 and > 2560 (make-up codes), not multiples of 8 (row bit-padding), and a
// page of several strips.
const SIZES: &[(u32, u32)] = &[(1, 1), (8, 3), (13, 9), (100, 7), (3000, 5), (1700, 90)];

/// Rows that resemble the one above, so every two-dimensional mode fires, some starting black, and
/// one row in five all of one colour.
fn pattern(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let run = 3 + y % 4 * 40;
            let white = match y % 5 {
                4 => y % 2 == 0,
                _ => (x + y % 7) / run % 2 == 0,
            };
            v.push(if white { 255 } else { 0 });
        }
    }
    v
}

/// Packs 0/255 pixels as `MINISBLACK` bits.
fn packed(pixels: &[u8], w: u32) -> Vec<u8> {
    pixels
        .chunks(w as usize)
        .flat_map(|row| {
            row.chunks(8).map(|bits| {
                bits.iter()
                    .enumerate()
                    .fold(0u8, |byte, (i, &p)| byte | (u8::from(p != 0) << (7 - i)))
            })
        })
        .collect()
}

#[test]
fn libtiff_group3_decodes_exactly_under_every_option() {
    for &(w, h) in SIZES {
        let pixels = pattern(w, h);
        // One- and two-dimensional, each with and without byte-aligned End-of-Line codes.
        for options in [0, 1, 4, 5] {
            for photometric in [0, 1] {
                let spec = Spec {
                    codec: Codec::Group3 { options },
                    ..Spec::new(w, h, 1, 1, photometric)
                };
                let tiff = spec::write(&spec, &packed(&pixels, w)).unwrap();
                let got: ImageBuf<Bilevel> = TiffDecoder::new().decode_image(&tiff).unwrap();
                let want: Vec<u8> = pixels
                    .iter()
                    .map(|p| if photometric == 0 { 255 - p } else { *p })
                    .collect();
                assert_eq!(got.as_samples(), want, "{w}x{h} options {options}");
            }
        }
    }
}

#[test]
fn gamut_group3_is_read_exactly_by_libtiff() {
    for &(w, h) in SIZES {
        let pixels = pattern(w, h);
        let image = ImageRef::<Bilevel>::new(&pixels, Dimensions::new(w, h).unwrap()).unwrap();
        let tiff = TiffEncoder::new()
            .with_compression(Compression::CcittGroup3Fax)
            .encode_to_vec(image)
            .unwrap();
        let ifd = &gamut_ifd::read(&tiff).unwrap().ifds[0];
        assert_eq!(ifd.get_u32(tags::T4_OPTIONS), Some(1), "two-dimensional");
        assert_eq!(
            spec::read(&tiff).unwrap().data,
            packed(&pixels, w),
            "{w}x{h}"
        );
        let ours: ImageBuf<Bilevel> = TiffDecoder::new().decode_image(&tiff).unwrap();
        assert_eq!(ours.as_samples(), pixels);
    }
}

#[test]
fn group3_codes_bilevel_images_only() {
    let image = ImageRef::<gamut_core::Gray8>::new(&[0; 4], Dimensions::new(2, 2).unwrap());
    let error = TiffEncoder::new()
        .with_compression(Compression::CcittGroup3Fax)
        .encode_to_vec(image.unwrap())
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
}
