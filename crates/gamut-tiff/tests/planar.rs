//! `PlanarConfiguration = 2`: pixel-exact in both directions against libtiff, over every lossless
//! compression, 8 and 16 bits, strips and tiles, and the predictor.

use gamut_core::{
    Cmyk8, DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, GrayAlpha8, ImageBuf, ImageRef,
    Pixel, Rgb8, Rgb16, Rgba8, Rgba16,
};
use gamut_ifd::ByteOrder;
use gamut_tiff::{Compression, Predictor, TiffDecoder, TiffEncoder, tags};
use libtiff_oracle::spec::{self, Codec, Spec};

mod common;

/// One strip a plane, several (8 KB of a plane is 40 rows of 200), and an edge tile each way.
const SIZES: &[(u32, u32)] = &[(1, 1), (17, 13), (200, 90)];
const SCHEMES: &[(Compression, libtiff_oracle::Compression)] = &[
    (Compression::None, libtiff_oracle::Compression::None),
    (Compression::PackBits, libtiff_oracle::Compression::PackBits),
    (Compression::Lzw, libtiff_oracle::Compression::Lzw),
    (Compression::Deflate, libtiff_oracle::Compression::Deflate),
];

/// Samples that differ between components at every pixel, so a swapped plane shows.
fn samples8(w: u32, h: u32, spp: u32) -> Vec<u8> {
    common::gray_pattern(w * spp, h)
}

/// [`samples8`] over the 16-bit range, both bytes of a sample varying.
fn samples16(w: u32, h: u32, spp: u32) -> Vec<u16> {
    samples8(w, h, spp)
        .into_iter()
        .map(|v| u16::from(v) * 201 + 7)
        .collect()
}

/// Encodes `source` as planes, asserts libtiff reads it back exactly and as planes, and returns
/// the file.
fn written<P: Pixel>(encoder: &TiffEncoder, source: &[P::Sample], w: u32, h: u32) -> Vec<u8>
where
    TiffEncoder: EncodeImage<P>,
    TiffDecoder: DecodeImage<P>,
    P::Sample: PartialEq + std::fmt::Debug,
{
    let image = ImageRef::<P>::new(source, Dimensions::new(w, h).unwrap()).unwrap();
    let encoder = encoder.clone().with_separate_planes(true);
    let tiff = encoder.encode_to_vec(image).unwrap();
    let ours: ImageBuf<P> = TiffDecoder::new().decode_image(&tiff).unwrap();
    assert_eq!(ours.as_samples(), source, "{w}x{h} {encoder:?}");
    tiff
}

fn encoders() -> Vec<TiffEncoder> {
    let mut all = Vec::new();
    for &(scheme, _) in SCHEMES {
        let base = TiffEncoder::new().with_compression(scheme);
        all.push(base.clone());
        all.push(base.clone().with_byte_order(ByteOrder::BigEndian));
        all.push(base.clone().with_tiling(32, 16));
        all.push(
            base.clone()
                .with_predictor(Predictor::HorizontalDifferencing),
        );
        if scheme == Compression::Deflate {
            all.push(
                base.with_tiling(16, 32)
                    .with_predictor(Predictor::HorizontalDifferencing),
            );
        }
    }
    all
}

/// libtiff honours `Predictor` only under LZW and Deflate, so files that set it elsewhere are left
/// to the gamut round trip.
fn libtiff_reads_the_predictor(tiff: &[u8]) -> bool {
    let ifd = &gamut_ifd::read(tiff).unwrap().ifds[0];
    ifd.get_u32(tags::PREDICTOR).is_none() || matches!(ifd.get_u32(tags::COMPRESSION), Some(5 | 8))
}

#[test]
fn gamut_planes_are_read_exactly_by_libtiff() {
    for encoder in encoders() {
        for &(w, h) in SIZES {
            let (ga, rgb, four) = (samples8(w, h, 2), samples8(w, h, 3), samples8(w, h, 4));
            for (tiff, source) in [
                (written::<GrayAlpha8>(&encoder, &ga, w, h), &ga),
                (written::<Rgb8>(&encoder, &rgb, w, h), &rgb),
                (written::<Rgba8>(&encoder, &four, w, h), &four),
                (written::<Cmyk8>(&encoder, &four, w, h), &four),
            ] {
                if libtiff_reads_the_predictor(&tiff) {
                    let theirs = spec::read(&tiff).unwrap();
                    assert!(theirs.separate);
                    assert_eq!(&theirs.data, source, "{w}x{h} {encoder:?}");
                }
            }
            let (rgb, rgba) = (samples16(w, h, 3), samples16(w, h, 4));
            for (tiff, source) in [
                (written::<Rgb16>(&encoder, &rgb, w, h), &rgb),
                (written::<Rgba16>(&encoder, &rgba, w, h), &rgba),
            ] {
                if libtiff_reads_the_predictor(&tiff) {
                    let theirs = spec::read(&tiff).unwrap();
                    let native = libtiff_oracle::native_u16_bytes(source);
                    assert_eq!(theirs.data, native, "{w}x{h} {encoder:?}");
                }
            }
        }
    }
}

#[test]
fn libtiff_planes_are_read_exactly_by_gamut() {
    for &(_, scheme) in SCHEMES {
        for &(w, h) in SIZES {
            for tile in [None, Some((16, 32))] {
                for predictor in [1, 2] {
                    let honoured = matches!(
                        scheme,
                        libtiff_oracle::Compression::Lzw | libtiff_oracle::Compression::Deflate
                    );
                    if predictor == 2 && !honoured {
                        continue;
                    }
                    let spec = |spp, bits, photometric| Spec {
                        codec: Codec::Plain(scheme),
                        predictor,
                        separate: true,
                        tile,
                        ..Spec::new(w, h, spp, bits, photometric)
                    };
                    let rgb = samples8(w, h, 3);
                    let tiff = spec::write(&spec(3, 8, 2), &rgb).unwrap();
                    let got: ImageBuf<Rgb8> = TiffDecoder::new().decode_image(&tiff).unwrap();
                    assert_eq!(got.as_samples(), rgb);

                    let cmyk = samples8(w, h, 4);
                    let tiff = spec::write(&spec(4, 8, 5), &cmyk).unwrap();
                    let got: ImageBuf<Cmyk8> = TiffDecoder::new().decode_image(&tiff).unwrap();
                    assert_eq!(got.as_samples(), cmyk);

                    let deep = samples16(w, h, 3);
                    let native = libtiff_oracle::native_u16_bytes(&deep);
                    let tiff = spec::write(&spec(3, 16, 2), &native).unwrap();
                    let got: ImageBuf<Rgb16> = TiffDecoder::new().decode_image(&tiff).unwrap();
                    assert_eq!(got.as_samples(), deep);
                }
            }
        }
    }
}

/// A one-component image has no planes to separate: the option changes no byte of it, and a file
/// that says 2 anyway reads as one that says 1.
#[test]
fn one_component_is_the_same_either_way() {
    let source = common::gray_pattern(20, 5);
    let image = ImageRef::<Gray8>::new(&source, Dimensions::new(20, 5).unwrap()).unwrap();
    let chunky = TiffEncoder::new().encode_to_vec(image).unwrap();
    let separate = TiffEncoder::new().with_separate_planes(true);
    assert_eq!(separate.encode_to_vec(image).unwrap(), chunky);

    let spec = Spec {
        separate: true,
        ..Spec::new(20, 5, 1, 8, 1)
    };
    let tiff = spec::write(&spec, &source).unwrap();
    let ifd = &gamut_ifd::read(&tiff).unwrap().ifds[0];
    assert_eq!(ifd.get_u32(tags::PLANAR_CONFIGURATION), Some(2));
    let got: ImageBuf<Gray8> = TiffDecoder::new().decode_image(&tiff).unwrap();
    assert_eq!(got.as_samples(), source);
}

/// Pages of a multi-page document take the option too.
#[test]
fn pages_are_written_as_planes() {
    let source = samples8(9, 7, 3);
    let page = ImageRef::<Rgb8>::new(&source, Dimensions::new(9, 7).unwrap()).unwrap();
    let mut tiff = Vec::new();
    TiffEncoder::new()
        .with_separate_planes(true)
        .encode_pages(&[page, page], &mut tiff)
        .unwrap();
    for ifd in gamut_ifd::read(&tiff).unwrap().ifds {
        assert_eq!(ifd.get_u32(tags::PLANAR_CONFIGURATION), Some(2));
    }
    let second = TiffDecoder::new().decode_page(&tiff, 1).unwrap();
    assert_eq!(second.as_samples(), source);
}

/// A plane short of its strips, a chunky page relabelled as planes, and a configuration TIFF does
/// not define are typed errors.
#[test]
fn mislabelled_planes_are_refused() {
    let source = samples8(9, 7, 3);
    let image = ImageRef::<Rgb8>::new(&source, Dimensions::new(9, 7).unwrap()).unwrap();
    for (separate, declared, kind) in [
        (false, 2, ErrorKind::InvalidInput),
        (true, 1, ErrorKind::InvalidInput),
        (false, 0, ErrorKind::Unsupported),
        (false, 3, ErrorKind::Unsupported),
    ] {
        for tiled in [false, true] {
            let mut encoder = TiffEncoder::new().with_separate_planes(separate);
            if tiled {
                encoder = encoder.with_tiling(16, 16);
            }
            let tiff = encoder.encode_to_vec(image).unwrap();
            let mut ifd = gamut_ifd::read(&tiff).unwrap().ifds.remove(0);
            ifd.set(
                tags::PLANAR_CONFIGURATION,
                gamut_ifd::Value::Short(vec![declared]),
            );
            let relabelled = common::relabelled(&tiff, &ifd);
            let got = TiffDecoder::new().decode_page(&relabelled, 0);
            assert_eq!(got.unwrap_err().kind(), kind, "{separate} {declared}");
        }
    }
}
