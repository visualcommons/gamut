//! JPEG-in-TIFF (`Compression = 7`): both directions against libtiff over the same libjpeg-turbo
//! gamut-jpeg is held byte-identical to, so every comparison of two decoders is exact, and the
//! bound JPEG's loss adds is stated once, against the source.

use gamut_core::{
    Cmyk8, DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, GrayAlpha8, ImageBuf, ImageRef,
    Rgb8, Rgb16, Rgba8,
};
use gamut_ifd::{ByteOrder, Value, Variant};
use gamut_tiff::{
    ChromaSubsampling, Compression, PhotometricInterpretation, Predictor, TiffDecoder, TiffEncoder,
    tags,
};
use libtiff_oracle::spec::{self, Codec, Spec};

mod common;

/// Whole MCUs, a partial MCU in each direction, and a page of several strips.
const SIZES: &[(u32, u32)] = &[(1, 1), (16, 16), (37, 21), (60, 150)];

const MINISBLACK: u16 = 1;
const RGB: u16 = 2;
const SEPARATED: u16 = 5;
const YCBCR: u16 = 6;

/// A smooth image of `spp` components, each its own gradient: what JPEG is for, so its loss is a
/// few levels and a swapped plane or a misread colour space is far more.
fn smooth(w: u32, h: u32, spp: u32) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..h {
        for x in 0..w {
            for c in 0..spp {
                v.push((40 + 50 * c + x * (c + 1) / 2 + y / (c + 2)).min(250) as u8);
            }
        }
    }
    v
}

fn image<P: gamut_core::Pixel<Sample = u8>>(samples: &[u8], w: u32, h: u32) -> ImageRef<'_, P> {
    ImageRef::new(samples, Dimensions::new(w, h).unwrap()).unwrap()
}

fn worst(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

/// Every layout libtiff writes and gamut reads as the samples libtiff reads.
fn assert_decodes_as_libtiff<P>(spec: Spec, what: &str)
where
    P: gamut_core::Pixel<Sample = u8>,
    TiffDecoder: DecodeImage<P>,
{
    let source = smooth(spec.width, spec.height, spec.spp.into());
    let tiff = spec::write(&spec, &source).unwrap();
    let want = spec::read(&tiff).unwrap();
    let got: ImageBuf<P> = TiffDecoder::new().decode_image(&tiff).unwrap();
    assert_eq!(got.as_samples(), want.data, "{what} {spec:?}");
}

/// The strip, tile and table layouts of one page.
fn layouts(base: Spec) -> Vec<Spec> {
    let mut all = Vec::new();
    for shared_tables in [true, false] {
        for tile in [None, Some((32, 16))] {
            for rows_per_strip in [Some(16), None] {
                let mut spec = base;
                if let Codec::Jpeg {
                    shared_tables: tables,
                    ..
                } = &mut spec.codec
                {
                    *tables = shared_tables;
                }
                spec.tile = tile;
                spec.rows_per_strip = rows_per_strip;
                all.push(spec);
            }
        }
    }
    all
}

fn jpeg_spec(w: u32, h: u32, spp: u16, photometric: u16, subsampling: (u16, u16)) -> Spec {
    Spec {
        codec: Codec::Jpeg {
            quality: 85,
            subsampling,
            shared_tables: true,
        },
        ..Spec::new(w, h, spp, 8, photometric)
    }
}

#[test]
fn libtiff_ycbcr_jpeg_decodes_to_libtiffs_rgb() {
    for &(w, h) in SIZES {
        for subsampling in [(1, 1), (2, 1), (2, 2)] {
            for spec in layouts(jpeg_spec(w, h, 3, YCBCR, subsampling)) {
                assert_decodes_as_libtiff::<Rgb8>(spec, "YCbCr");
            }
        }
    }
}

/// Components JPEG codes without a transform come back as coded, whatever their number says.
#[test]
fn libtiff_untransformed_jpeg_decodes_to_libtiffs_samples() {
    for &(w, h) in SIZES {
        for spec in layouts(jpeg_spec(w, h, 1, MINISBLACK, (1, 1))) {
            assert_decodes_as_libtiff::<Gray8>(spec, "grey");
        }
        for spec in layouts(jpeg_spec(w, h, 3, RGB, (1, 1))) {
            assert_decodes_as_libtiff::<Rgb8>(spec, "RGB");
        }
        for spec in layouts(jpeg_spec(w, h, 4, SEPARATED, (1, 1))) {
            assert_decodes_as_libtiff::<Cmyk8>(spec, "CMYK");
        }
    }
}

#[test]
fn libtiff_jpeg_planes_decode_to_libtiffs_samples() {
    for &(w, h) in SIZES {
        for mut spec in layouts(jpeg_spec(w, h, 3, RGB, (1, 1))) {
            spec.separate = true;
            assert_decodes_as_libtiff::<Rgb8>(spec, "RGB planes");
        }
    }
}

/// Encodes with gamut and asserts that libtiff reads the page gamut reads, tagged as `photometric`,
/// within `bound` levels of the source.
fn assert_written<P>(encoder: &TiffEncoder, w: u32, h: u32, photometric: u16, bound: u8)
where
    P: gamut_core::Pixel<Sample = u8>,
    TiffEncoder: EncodeImage<P>,
    TiffDecoder: DecodeImage<P>,
{
    let source = smooth(w, h, P::CHANNELS as u32);
    let tiff = encoder.encode_to_vec(image::<P>(&source, w, h)).unwrap();
    let theirs = spec::read(&tiff).unwrap();
    let ours: ImageBuf<P> = TiffDecoder::new().decode_image(&tiff).unwrap();
    assert_eq!(theirs.photometric, photometric);
    assert_eq!(theirs.data, ours.as_samples(), "{w}x{h}");
    let error = worst(&theirs.data, &source);
    assert!(error <= bound, "{w}x{h}: off by {error}");
}

/// Quality 90 on the smooth pattern stays within 6 levels of the source, 4:2:0 included.
#[test]
fn gamut_jpeg_is_read_alike_by_libtiff_and_gamut() {
    let base = TiffEncoder::new()
        .with_compression(Compression::Jpeg)
        .with_jpeg_quality(90);
    for encoder in [
        base.clone(),
        base.clone().with_tiling(32, 16),
        base.clone().with_byte_order(ByteOrder::BigEndian),
        base.with_variant(Variant::Big),
    ] {
        for &(w, h) in SIZES {
            assert_written::<Gray8>(&encoder, w, h, MINISBLACK, 6);
            for subsampling in [
                ChromaSubsampling::Cs444,
                ChromaSubsampling::Cs422,
                ChromaSubsampling::Cs420,
            ] {
                let encoder = encoder.clone().with_jpeg_subsampling(subsampling);
                assert_written::<Rgb8>(&encoder, w, h, YCBCR, 6);
            }
            let planes = encoder.clone().with_separate_planes(true);
            assert_written::<Rgb8>(&planes, w, h, RGB, 6);
            assert_written::<Cmyk8>(&planes, w, h, SEPARATED, 6);
            assert_written::<Rgba8>(&planes, w, h, RGB, 6);
            assert_written::<GrayAlpha8>(&planes, w, h, MINISBLACK, 6);
        }
    }
}

/// The strips are whole MCU rows and share one `JPEGTables`, and the quality reaches them.
#[test]
fn quality_and_strip_rows_are_as_configured() {
    let (w, h) = (100, 100);
    let source = smooth(w, h, 3);
    let encode = |quality| {
        TiffEncoder::new()
            .with_compression(Compression::Jpeg)
            .with_jpeg_quality(quality)
            .encode_to_vec(image::<Rgb8>(&source, w, h))
            .unwrap()
    };
    let (low, high) = (encode(20), encode(95));
    assert!(low.len() < high.len());
    let ifd = &gamut_ifd::read(&high).unwrap().ifds[0];
    // 8192 / 300 is 27 rows, taken up to 32.
    assert_eq!(ifd.get_u32(tags::ROWS_PER_STRIP), Some(32));
    assert!(matches!(
        ifd.get(tags::JPEG_TABLES),
        Some(Value::Undefined(_))
    ));
}

/// A row past the 8 KB strip target still gets strips of whole MCU rows, not one stream per row:
/// chunky RGB, RGB planes and grey.
#[test]
fn rows_wider_than_the_strip_target_keep_whole_mcu_strips() {
    let encoder = TiffEncoder::new()
        .with_compression(Compression::Jpeg)
        .with_jpeg_quality(90);
    let planes = encoder.clone().with_separate_planes(true);
    let rows_per_strip = |tiff: gamut_core::Result<Vec<u8>>| {
        gamut_ifd::read(&tiff.unwrap()).unwrap().ifds[0].get_u32(tags::ROWS_PER_STRIP)
    };
    let (w, h) = (8200, 40);
    let source = vec![128; (w * h * 3) as usize];
    let rgb = image::<Rgb8>(&source, w, h);
    let grey = image::<Gray8>(&source[..(w * h) as usize], w, h);
    assert_eq!(rows_per_strip(encoder.encode_to_vec(rgb)), Some(16));
    assert_eq!(rows_per_strip(planes.encode_to_vec(rgb)), Some(16));
    assert_eq!(rows_per_strip(encoder.encode_to_vec(grey)), Some(16));
    assert_written::<Rgb8>(&encoder, w, h, YCBCR, 6);
}

#[test]
fn layouts_jpeg_cannot_code_are_refused() {
    let encoder = TiffEncoder::new().with_compression(Compression::Jpeg);
    let samples = vec![0u8; 64];
    let mut out = Vec::new();
    let predicted = encoder
        .clone()
        .with_predictor(Predictor::HorizontalDifferencing);
    let results = [
        encoder.encode_image(image::<Rgba8>(&samples, 4, 4), &mut out),
        encoder.encode_image(image::<Cmyk8>(&samples, 4, 4), &mut out),
        encoder.encode_image(image::<GrayAlpha8>(&samples, 8, 4), &mut out),
        encoder.encode_gray4(image::<Gray8>(&samples, 8, 8), &mut out),
        predicted.encode_image(image::<Gray8>(&samples, 8, 8), &mut out),
        encoder.encode_image(
            ImageRef::<Rgb16>::new(&[0; 12], Dimensions::new(2, 2).unwrap()).unwrap(),
            &mut out,
        ),
    ];
    for result in results {
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Unsupported);
    }
    assert!(out.is_empty());
}

/// A gamut JPEG page with one tag replaced.
fn retagged(tag: u16, value: Value) -> Vec<u8> {
    let source = smooth(16, 16, 3);
    let tiff = TiffEncoder::new()
        .with_compression(Compression::Jpeg)
        .encode_to_vec(image::<Rgb8>(&source, 16, 16))
        .unwrap();
    let mut ifd = gamut_ifd::read(&tiff).unwrap().ifds.remove(0);
    ifd.set(tag, value);
    common::relabelled(&tiff, &ifd)
}

/// What the page declares is held against what its stream holds, and the combinations nothing here
/// reads are typed errors rather than misread pixels.
#[test]
fn inconsistent_and_unsupported_jpeg_pages_are_refused() {
    use ErrorKind::{InvalidInput, Unsupported};
    use PhotometricInterpretation as P;
    let photometric = |p: P| Value::Short(vec![p.into()]);
    for (what, tag, value, kind) in [
        (
            "width",
            tags::IMAGE_WIDTH,
            Value::Short(vec![17]),
            InvalidInput,
        ),
        (
            "height",
            tags::IMAGE_LENGTH,
            Value::Short(vec![17]),
            InvalidInput,
        ),
        (
            "no tables",
            tags::JPEG_TABLES,
            Value::Undefined(vec![0xFF, 0xD8, 0xFF, 0xD9]),
            InvalidInput,
        ),
        (
            "tables",
            tags::JPEG_TABLES,
            Value::Undefined(vec![0; 4]),
            InvalidInput,
        ),
        (
            "YCbCr planes",
            tags::PLANAR_CONFIGURATION,
            Value::Short(vec![2]),
            Unsupported,
        ),
        (
            "Lab",
            tags::PHOTOMETRIC_INTERPRETATION,
            photometric(P::CieLab),
            Unsupported,
        ),
        (
            "12-bit",
            tags::BITS_PER_SAMPLE,
            Value::Short(vec![12; 3]),
            Unsupported,
        ),
        (
            "16-bit",
            tags::BITS_PER_SAMPLE,
            Value::Short(vec![16; 3]),
            Unsupported,
        ),
        (
            "predictor",
            tags::PREDICTOR,
            Value::Short(vec![2]),
            Unsupported,
        ),
        // Standalone YCbCr, and the old-style JPEG of TIFF 6.0 §22.
        (
            "uncompressed YCbCr",
            tags::COMPRESSION,
            Value::Short(vec![1]),
            Unsupported,
        ),
        (
            "old-style JPEG",
            tags::COMPRESSION,
            Value::Short(vec![6]),
            Unsupported,
        ),
    ] {
        let decoded: gamut_core::Result<ImageBuf<Rgb8>> =
            TiffDecoder::new().decode_image(&retagged(tag, value));
        assert_eq!(decoded.unwrap_err().kind(), kind, "{what}");
    }
    // The control: the same page, retagged with what it already says.
    let same = retagged(tags::PHOTOMETRIC_INTERPRETATION, photometric(P::YCbCr));
    let decoded: gamut_core::Result<ImageBuf<Rgb8>> = TiffDecoder::new().decode_image(&same);
    assert!(decoded.is_ok());
}

/// A last strip padded to the full `RowsPerStrip` is cropped, as libtiff reads it.
#[test]
fn a_padded_last_strip_is_cropped() {
    let tiff = retagged(tags::IMAGE_LENGTH, Value::Short(vec![10]));
    let got: ImageBuf<Rgb8> = TiffDecoder::new().decode_image(&tiff).unwrap();
    assert_eq!(got.as_samples(), spec::read(&tiff).unwrap().data);
}

#[test]
fn the_configured_subsampling_is_the_one_written() {
    let source = smooth(16, 16, 3);
    let encode = |subsampling, separate| {
        TiffEncoder::new()
            .with_compression(Compression::Jpeg)
            .with_jpeg_subsampling(subsampling)
            .with_separate_planes(separate)
            .encode_to_vec(image::<Rgb8>(&source, 16, 16))
    };
    for (subsampling, want) in [
        (ChromaSubsampling::Cs444, [1, 1]),
        (ChromaSubsampling::Cs422, [2, 1]),
        (ChromaSubsampling::Cs420, [2, 2]),
    ] {
        let tiff = encode(subsampling, false).unwrap();
        let page = gamut_ifd::read(&tiff).unwrap().ifds.remove(0);
        assert_eq!(
            page.get_u32_vec(tags::YCBCR_SUBSAMPLING)
                .unwrap_or(vec![2, 2]),
            want,
            "{subsampling:?}"
        );
    }
    let refused = encode(ChromaSubsampling::Cs440, false).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Unsupported);
    // Planes are coded whole, so there is nothing for the option to change or refuse.
    assert_eq!(
        encode(ChromaSubsampling::Cs440, true).unwrap(),
        encode(ChromaSubsampling::Cs444, true).unwrap()
    );
}
