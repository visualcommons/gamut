//! DCT-coded JPEG in DNG, against the Adobe DNG SDK over the libjpeg-turbo gamut-jpeg is held
//! byte-identical to: lossy JPEG raws (`Compression = 34892`) and the JPEG previews the encoder
//! writes.

use gamut_core::{DecodeLimits, Dimensions, EncodeImage, ErrorKind, Gray8, ImageRef, Rgb8};
use gamut_dng::{
    DigestCheck, DngCompression, DngDecoder, DngEncoder, DngPreview, RawImage, SubImage,
    SubImageData, SubImageKind, tags,
};
use gamut_ifd::{BlockRun, ByteOrder, Ifd, Value, Variant, read, write_with_blocks};
use gamut_jpeg::{ChromaSubsampling, JpegEncoder};

mod common;

/// A smooth 8-bit linear RGB raw: what JPEG is for, with a gradient of its own in each plane.
fn smooth_raw(width: u32, height: u32) -> RawImage {
    let samples = (0..width * height * 3)
        .map(|i| {
            let (x, y, c) = (i / 3 % width, i / 3 / width, i % 3);
            (30 + 60 * c + x * (c + 1) / 3 + y / (c + 1)).min(250) as u16
        })
        .collect();
    RawImage::new_linear_raw(Dimensions::new(width, height).unwrap(), 8, 3, samples)
        .and_then(|raw| raw.with_white_level(255.0))
        .expect("raw")
        .with_active_area([0, 0, height, width])
}

/// How a lossy raw is stored: tiles of a size or strips of a row count, with the tables in
/// `JPEGTables` or in each stream.
#[derive(Debug, Clone, Copy)]
struct Storage {
    tile: Option<(u32, u32)>,
    rows_per_strip: u32,
    shared_tables: bool,
    subsampling: ChromaSubsampling,
}

const ONE_STRIP: Storage = Storage {
    tile: None,
    rows_per_strip: u32::MAX,
    shared_tables: false,
    subsampling: ChromaSubsampling::Cs444,
};

/// `raw` as a lossy JPEG DNG, the raw image being IFD 0: gamut's own uncompressed file with its
/// strip replaced, since the encoder does not write this compression.
fn lossy_dng(raw: &RawImage, storage: Storage) -> Vec<u8> {
    let mut dng = Vec::new();
    DngEncoder::new()
        .with_compression(DngCompression::Uncompressed)
        .with_preview(DngPreview::None)
        .encode(raw, &common::sample_profile(), &mut dng)
        .expect("encode");
    let mut ifd = read(&dng).expect("read").ifds.remove(0);
    let (width, height) = (raw.dimensions().width(), raw.dimensions().height());
    ifd.set(tags::COMPRESSION, Value::Short(vec![34892]));
    // Lossy JPEG needs a 1.4 reader (DNG 1.7.1, Compatibility Issue 11).
    ifd.set(tags::DNG_BACKWARD_VERSION, Value::Byte(vec![1, 4, 0, 0]));
    let (columns, rows) = storage
        .tile
        .unwrap_or((width, storage.rows_per_strip.min(height)));
    if storage.tile.is_some() {
        ifd.remove(tags::ROWS_PER_STRIP);
        ifd.remove(tags::STRIP_OFFSETS);
        ifd.remove(tags::STRIP_BYTE_COUNTS);
        ifd.set(tags::TILE_WIDTH, Value::Long(vec![columns]));
        ifd.set(tags::TILE_LENGTH, Value::Long(vec![rows]));
    } else {
        ifd.set(tags::ROWS_PER_STRIP, Value::Long(vec![rows]));
    }
    let encoder = JpegEncoder::new()
        .with_quality(90)
        .with_subsampling(storage.subsampling);
    if storage.shared_tables {
        let tables = encoder.table_specification::<Rgb8>().expect("tables");
        ifd.set(tags::JPEG_TABLES, Value::Undefined(tables));
    }
    let mut blocks = Vec::new();
    for top in (0..height).step_by(rows as usize) {
        // Tiles are stored whole; the last strip holds the rows that remain.
        let block_rows = match storage.tile {
            Some(_) => rows,
            None => rows.min(height - top),
        };
        for left in (0..width).step_by(columns as usize) {
            let samples: Vec<u8> = (0..block_rows)
                .flat_map(|y| (0..columns).map(move |x| (x, y)))
                .flat_map(|(x, y)| {
                    let (x, y) = ((left + x).min(width - 1), (top + y).min(height - 1));
                    let at = ((y * width + x) * 3) as usize;
                    [0, 1, 2].map(|c| raw.samples()[at + c] as u8)
                })
                .collect();
            let dims = Dimensions::new(columns, block_rows).unwrap();
            let image = ImageRef::<Rgb8>::new(&samples, dims).unwrap();
            let mut stream = Vec::new();
            if storage.shared_tables {
                encoder.encode_abbreviated(image, &mut stream)
            } else {
                encoder.encode_image(image, &mut stream)
            }
            .expect("encode");
            blocks.push(stream);
        }
    }
    let run = match storage.tile {
        Some(_) => BlockRun::tiles(&blocks),
        None => BlockRun::strips(&blocks),
    };
    let stored = |ifd: &Ifd| {
        write_with_blocks(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &[run],
            |placed| {
                let mut ifd = ifd.clone();
                placed[0].install(&mut ifd);
                vec![ifd]
            },
        )
        .expect("write")
    };
    // The digest the encoder wrote is the uncompressed samples'. `validate_dng` below holds the one
    // stored in its place to the SDK's own.
    let DigestCheck::Mismatch { computed, .. } = DngDecoder::new()
        .verify_new_raw_image_digest(&stored(&ifd))
        .expect("digest")
    else {
        panic!("the digest of the uncompressed samples cannot match");
    };
    ifd.set(tags::NEW_RAW_IMAGE_DIGEST, Value::Byte(computed.to_vec()));
    stored(&ifd)
}

/// Lossy raws decode to exactly the SDK's samples and the SDK validates the files, whose digest
/// covers the stored streams and the shared tables.
#[test]
fn lossy_jpeg_raws_decode_to_the_sdks_samples() {
    let raw = smooth_raw(70, 50);
    for tile in [None, Some((32, 16)), Some((80, 64))] {
        for rows_per_strip in [16, u32::MAX] {
            for shared_tables in [false, true] {
                for subsampling in [ChromaSubsampling::Cs444, ChromaSubsampling::Cs420] {
                    let storage = Storage {
                        tile,
                        rows_per_strip,
                        shared_tables,
                        subsampling,
                    };
                    let dng = lossy_dng(&raw, storage);
                    gamut_dng_oracle::validate_dng(&dng)
                        .unwrap_or_else(|e| panic!("{storage:?}: {e}"));
                    let theirs = gamut_dng_oracle::read_raw_dng(&dng).expect("SDK decode");
                    let ours = DngDecoder::new().decode(&dng).expect("decode").raw;
                    assert_eq!(ours.samples(), theirs.samples, "{storage:?}");
                    assert_eq!(ours.bits_per_sample(), 8);
                    let worst = ours.samples().iter().zip(raw.samples());
                    let worst = worst.map(|(a, b)| a.abs_diff(*b)).max();
                    assert!(worst <= Some(8), "{storage:?}: off by {worst:?}");
                }
            }
        }
    }
}

/// `dng` with one tag of IFD 0 replaced.
fn retagged(dng: &[u8], tag: u16, value: Value) -> Vec<u8> {
    let mut rewrite = gamut_dng::DngRewrite::open(dng).expect("open");
    rewrite.file_mut().ifds[0].set(tag, value);
    rewrite.write().expect("write").bytes
}

/// The SDK does check the digest over the shared tables, so its acceptance above says something:
/// a stored digest that is not theirs is refused by it, and reported by gamut.
#[test]
fn a_wrong_digest_of_a_lossy_raw_with_shared_tables_is_noticed() {
    let storage = Storage {
        shared_tables: true,
        ..ONE_STRIP
    };
    let dng = lossy_dng(&smooth_raw(20, 12), storage);
    let verify = |dng: &[u8]| DngDecoder::new().verify_new_raw_image_digest(dng);
    assert_eq!(verify(&dng).expect("digest"), DigestCheck::Match);
    let wrong = retagged(&dng, tags::NEW_RAW_IMAGE_DIGEST, Value::Byte(vec![9; 16]));
    assert!(gamut_dng_oracle::validate_dng(&wrong).is_err());
    assert!(matches!(
        verify(&wrong).expect("digest"),
        DigestCheck::Mismatch { .. }
    ));
}

#[test]
fn lossy_raws_that_do_not_fit_their_ifd_are_refused() {
    let raw = smooth_raw(20, 12);
    let dng = lossy_dng(
        &raw,
        Storage {
            shared_tables: true,
            ..ONE_STRIP
        },
    );
    let decode = |dng: &[u8]| DngDecoder::new().decode(dng);
    assert!(decode(&dng).is_ok());
    for (what, tag, value, kind) in [
        (
            "width",
            tags::IMAGE_WIDTH,
            Value::Long(vec![21]),
            ErrorKind::InvalidInput,
        ),
        (
            "height",
            tags::IMAGE_LENGTH,
            Value::Long(vec![11]),
            ErrorKind::InvalidInput,
        ),
        (
            "tables",
            tags::JPEG_TABLES,
            Value::Undefined(vec![0; 4]),
            ErrorKind::InvalidInput,
        ),
        (
            "depth",
            tags::BITS_PER_SAMPLE,
            Value::Short(vec![16; 3]),
            ErrorKind::Unsupported,
        ),
    ] {
        let error = decode(&retagged(&dng, tag, value)).expect_err(what);
        assert_eq!(error.kind(), kind, "{what}");
    }
    let limited = DngDecoder::new().with_limits(DecodeLimits::new().with_max_image_bytes(1439));
    let error = limited.decode(&dng).expect_err("20 x 12 x 3 x 2 is 1440");
    assert_eq!(error.kind(), ErrorKind::Unsupported);
}

/// `raw` encoded under `preview`, and its one sub-image as gamut decodes it.
fn with_preview(raw: &RawImage, preview: DngPreview) -> (Vec<u8>, SubImage) {
    let mut dng = Vec::new();
    DngEncoder::new()
        .with_preview(preview)
        .encode(raw, &common::sample_profile(), &mut dng)
        .expect("encode");
    let decoded = DngDecoder::new().decode(&dng).expect("decode");
    assert_eq!(decoded.raw.samples(), raw.samples());
    let [preview] = <[SubImage; 1]>::try_from(decoded.sub_images).expect("one sub-image");
    (dng, preview)
}

fn samples(sub: &SubImage) -> &[u16] {
    match &sub.data {
        SubImageData::Decoded(samples) => samples,
        other => panic!("undecoded: {other:?}"),
    }
}

/// The SDK validates a JPEG preview and reads it as the pixels gamut does, which are the
/// uncompressed preview's within JPEG's loss.
#[test]
fn a_jpeg_preview_is_the_sdks_and_close_to_the_uncompressed_one() {
    let raw = smooth_raw(300, 170);
    for max_dimension in [None, Some(64), Some(1)] {
        let (plain_dng, plain) = with_preview(&raw, DngPreview::Uncompressed { max_dimension });
        let (dng, preview) = with_preview(
            &raw,
            DngPreview::Jpeg {
                quality: 90,
                max_dimension,
            },
        );
        gamut_dng_oracle::validate_dng(&dng).expect("SDK accepts the preview");
        let theirs = gamut_dng_oracle::read_preview_dng(&dng).expect("SDK preview");
        assert_eq!(preview.dimensions, plain.dimensions);
        assert_eq!(
            (theirs.width, theirs.height, theirs.planes),
            (
                preview.dimensions.width(),
                preview.dimensions.height(),
                u32::from(preview.samples_per_pixel)
            )
        );
        assert_eq!(samples(&preview), theirs.samples);
        assert_eq!(
            (preview.kind, preview.photometric),
            (SubImageKind::Preview, 2)
        );
        let worst = samples(&preview).iter().zip(samples(&plain));
        let worst = worst.map(|(a, b)| a.abs_diff(*b)).max();
        assert!(worst <= Some(8), "{max_dimension:?}: off by {worst:?}");
        if max_dimension.is_none() {
            assert!(dng.len() < plain_dng.len());
        }
    }
}

/// The quality reaches the stream, and IFD 0 describes what it holds: the tags the SDK writes for
/// its own JPEG previews.
#[test]
fn a_jpeg_preview_ifd_describes_its_stream() {
    let raw = smooth_raw(200, 120);
    let jpeg = |quality| DngPreview::Jpeg {
        quality,
        max_dimension: None,
    };
    let (low, _) = with_preview(&raw, jpeg(20));
    let (high, _) = with_preview(&raw, jpeg(95));
    assert!(low.len() < high.len());
    let ifd0 = &read(&high).expect("read").ifds[0];
    assert_eq!(ifd0.get_u32(tags::NEW_SUBFILE_TYPE), Some(1));
    assert_eq!(ifd0.get_u32(tags::COMPRESSION), Some(7));
    assert_eq!(ifd0.get_u32(tags::PHOTOMETRIC_INTERPRETATION), Some(6));
    assert_eq!(ifd0.get_u32_vec(tags::YCBCR_SUB_SAMPLING), Some(vec![2, 2]));
}

/// A grey JPEG preview, which `BlackIsZero` declares, decodes as its one plane; the same bytes
/// under a planar layout stay verbatim, and the fields that explain them stay in the extras.
#[test]
fn a_grey_jpeg_preview_decodes_and_an_unreadable_one_keeps_its_layout_fields() {
    let grey: Vec<u8> = (0..200 * 60).map(|i| (i % 200) as u8).collect();
    let image = ImageRef::<Gray8>::new(&grey, Dimensions::new(200, 60).unwrap()).unwrap();
    let encoder = JpegEncoder::new();
    let tables = encoder.table_specification::<Gray8>().expect("tables");
    let mut stream = Vec::new();
    encoder.encode_abbreviated(image, &mut stream).unwrap();

    let mut dng = Vec::new();
    DngEncoder::new()
        .with_compression(DngCompression::Uncompressed)
        .encode(
            &common::sample_raw(8, 6, 8),
            &common::sample_profile(),
            &mut dng,
        )
        .expect("encode");
    let mut rewrite = gamut_dng::DngRewrite::open(&dng).expect("open");
    let file = rewrite.file_mut();
    let raw_ifd = file.ifds[0].sub_ifds()[0].ifds[0].clone();
    let raw_at = raw_ifd.get_u32(tags::STRIP_OFFSETS).unwrap() as usize;
    let raw_strip = dng[raw_at..raw_at + 48].to_vec();
    let preview = |planar: u16| {
        let mut ifd = Ifd::new();
        ifd.set(tags::NEW_SUBFILE_TYPE, Value::Long(vec![1]));
        ifd.set(tags::IMAGE_WIDTH, Value::Long(vec![200]));
        ifd.set(tags::IMAGE_LENGTH, Value::Long(vec![60]));
        ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8]));
        ifd.set(tags::COMPRESSION, Value::Short(vec![7]));
        ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![1]));
        ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![1]));
        ifd.set(tags::ROWS_PER_STRIP, Value::Long(vec![60]));
        ifd.set(tags::PLANAR_CONFIGURATION, Value::Short(vec![planar]));
        ifd.set(tags::JPEG_TABLES, Value::Undefined(tables.clone()));
        ifd
    };
    let raw_blocks = [raw_strip];
    let jpeg_blocks = [stream.clone()];
    let runs = [
        BlockRun::strips(&raw_blocks),
        BlockRun::strips(&jpeg_blocks),
    ];
    let mut ifd0 = file.ifds.remove(0);
    for tag in [
        tags::STRIP_OFFSETS,
        tags::STRIP_BYTE_COUNTS,
        tags::IMAGE_WIDTH,
    ] {
        ifd0.remove(tag);
    }
    let dng = write_with_blocks(ByteOrder::LittleEndian, Variant::Classic, &runs, |placed| {
        let mut raw_ifd = raw_ifd.clone();
        placed[0].install(&mut raw_ifd);
        let mut subs = vec![raw_ifd];
        for planar in [1, 2] {
            let mut ifd = preview(planar);
            placed[1].install(&mut ifd);
            subs.push(ifd);
        }
        let mut ifd0 = ifd0.clone();
        ifd0.set_sub_ifd(tags::SUB_IFDS, subs);
        vec![ifd0]
    })
    .expect("write");

    let subs = DngDecoder::new().decode(&dng).expect("decode").sub_images;
    let [decoded, verbatim] = &subs[..] else {
        panic!("two previews: {subs:?}");
    };
    assert_eq!(decoded.photometric, 1);
    let worst = samples(decoded).iter().zip(&grey);
    assert!(worst.map(|(a, b)| a.abs_diff(u16::from(*b))).max() <= Some(12));
    assert_eq!(decoded.extra_tags, []);

    assert_eq!(
        verbatim.data,
        SubImageData::Undecoded {
            compression: 7,
            chunks: vec![stream].into()
        }
    );
    let extras: Vec<u16> = verbatim.extra_tags.iter().map(|t| t.tag).collect();
    assert_eq!(
        extras,
        [
            tags::ROWS_PER_STRIP,
            tags::PLANAR_CONFIGURATION,
            tags::JPEG_TABLES
        ]
    );
}
