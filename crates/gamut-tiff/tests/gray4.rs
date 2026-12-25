//! 4-bit grayscale: pixel-exact in both directions against libtiff, even and odd widths.

use gamut_core::{DecodeImage, Dimensions, ErrorKind, Gray8, ImageBuf, ImageRef};
use gamut_tiff::{Compression, Predictor, TiffDecoder, TiffEncoder};
use libtiff_oracle::spec::{self, Codec, Spec};

const SIZES: &[(u32, u32)] = &[(1, 1), (2, 3), (7, 5), (300, 90)];

/// 4-bit levels, every one of them, as nibbles 0..=15.
fn levels(w: u32, h: u32) -> Vec<u8> {
    (0..w * h).map(|i| ((i * 7 + i / 5) % 16) as u8).collect()
}

/// Packs nibbles two to a byte, each row padded with a zero one.
fn packed(levels: &[u8], w: u32) -> Vec<u8> {
    levels
        .chunks(w as usize)
        .flat_map(|row| {
            row.chunks(2)
                .map(|p| p[0] << 4 | p.get(1).copied().unwrap_or(0))
        })
        .collect()
}

#[test]
fn libtiff_4_bit_grey_decodes_exactly() {
    use libtiff_oracle::Compression as C;
    for &(w, h) in SIZES {
        let levels = levels(w, h);
        for compression in [C::None, C::PackBits, C::Lzw, C::Deflate] {
            for (photometric, white) in [(1, 0), (0, 15)] {
                let spec = Spec {
                    codec: Codec::Plain(compression),
                    ..Spec::new(w, h, 1, 4, photometric)
                };
                let tiff = spec::write(&spec, &packed(&levels, w)).unwrap();
                let got: ImageBuf<Gray8> = TiffDecoder::new().decode_image(&tiff).unwrap();
                let want: Vec<u8> = levels.iter().map(|v| v.abs_diff(white) * 17).collect();
                assert_eq!(got.as_samples(), want, "{w}x{h} {compression:?}");
            }
        }
    }
}

#[test]
fn gamut_4_bit_grey_is_read_exactly_by_libtiff() {
    use Compression as C;
    for &(w, h) in SIZES {
        let levels = levels(w, h);
        let grey: Vec<u8> = levels.iter().map(|v| v * 17).collect();
        let image = ImageRef::<Gray8>::new(&grey, Dimensions::new(w, h).unwrap()).unwrap();
        for compression in [C::None, C::PackBits, C::Lzw, C::Deflate] {
            let mut tiff = Vec::new();
            TiffEncoder::new()
                .with_compression(compression)
                .encode_gray4(image, &mut tiff)
                .unwrap();
            let theirs = spec::read(&tiff).unwrap();
            assert_eq!((theirs.bits, theirs.photometric), (4, 1));
            assert_eq!(theirs.data, packed(&levels, w), "{w}x{h} {compression:?}");
        }
    }
}

/// A level 4 bits cannot hold is the caller's error; layouts the format path does not carry at this
/// depth are unsupported.
#[test]
fn encode_gray4_refuses_what_it_would_have_to_round() {
    let dims = Dimensions::new(2, 1).unwrap();
    let refused = |encoder: TiffEncoder, samples: [u8; 2]| {
        let mut out = Vec::new();
        let image = ImageRef::<Gray8>::new(&samples, dims).unwrap();
        let kind = encoder.encode_gray4(image, &mut out).unwrap_err().kind();
        assert!(out.is_empty());
        kind
    };
    assert_eq!(
        refused(TiffEncoder::new(), [17, 18]),
        ErrorKind::InvalidInput
    );
    for encoder in [
        TiffEncoder::new().with_tiling(16, 16),
        TiffEncoder::new().with_predictor(Predictor::HorizontalDifferencing),
        TiffEncoder::new().with_compression(Compression::CcittGroup3Fax),
    ] {
        assert_eq!(refused(encoder, [0, 17]), ErrorKind::Unsupported);
    }
}
