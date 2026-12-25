//! What an [`AvifEncoder`] writes beside the coded picture to say how to show it: the `pasp`
//! pixel aspect ratio, the `clap` clean aperture and the `thmb` thumbnail item (ISO/IEC 14496-12
//! §12.1.4, ISO/IEC 23008-12, MIAF §7.3.6.7).
//!
//! libavif (the `libavif-oracle` dev-dependency) reads the two properties back. It has no
//! thumbnail API, so gamut's own reader finds that item and libavif only has to accept the file.

use std::sync::{Arc, Mutex};

use gamut_avif::{
    Av1CodestreamEncoder, Av1EncodeRequest, AvifContainer, AvifDecoder, AvifEncoder, CleanAperture,
    HeifItem, Orientation, PixelAspectRatio,
};
use gamut_color::{BitDepth, Planar8};
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, ImageBuf, ImageRef, Pixel, Result,
    Rgb8, Rgba8,
};
use gamut_isobmff::PropertyKind;

const W: u32 = 6;
const H: u32 = 4;

fn dims(width: u32, height: u32) -> Dimensions {
    Dimensions::new(width, height).unwrap()
}

/// `n` distinct samples.
fn samples(n: u32) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + 3) as u8).collect()
}

fn rgb() -> Vec<u8> {
    samples(W * H * 3)
}

fn encode<P: Pixel>(encoder: &AvifEncoder, px: &[P::Sample]) -> Result<Vec<u8>>
where
    AvifEncoder: EncodeImage<P>,
{
    encoder.encode_to_vec(ImageRef::<P>::new(px, dims(W, H)).unwrap())
}

const PASP: PixelAspectRatio = PixelAspectRatio {
    h_spacing: 4,
    v_spacing: 3,
};

/// The 3x2 crop whose top-left pixel is (2, 1): centred would start at (1.5, 1).
const CLAP: CleanAperture = CleanAperture {
    width_n: 3,
    width_d: 1,
    height_n: 2,
    height_d: 1,
    horiz_off_n: 1,
    horiz_off_d: 2,
    vert_off_n: 0,
    vert_off_d: 1,
};

fn thumbnail() -> ImageBuf<Rgb8> {
    ImageBuf::new(samples(3 * 2 * 3), dims(3, 2)).unwrap()
}

/// The four-CC-like name and essential flag of each property of `item`, in order.
fn properties(item: &HeifItem<'_>) -> Vec<(&'static str, bool)> {
    item.as_isobmff_item()
        .properties
        .iter()
        .map(|p| {
            let name = match &*p.kind {
                PropertyKind::CodecConfiguration { .. } => "av1C",
                PropertyKind::ImageSpatialExtents { .. } => "ispe",
                PropertyKind::PixelInformation { .. } => "pixi",
                PropertyKind::Colour(_) => "colr",
                PropertyKind::ContentLightLevel(_) => "clli",
                PropertyKind::PixelAspectRatio(_) => "pasp",
                PropertyKind::CleanAperture(_) => "clap",
                PropertyKind::Rotation(_) => "irot",
                PropertyKind::Mirror(_) => "imir",
                other => panic!("unexpected property {other:?}"),
            };
            (name, p.essential)
        })
        .collect()
}

#[test]
fn both_properties_read_back_through_gamut_and_libavif() {
    let bare = encode::<Rgb8>(&AvifEncoder::lossless(), &rgb()).unwrap();
    let avif = encode::<Rgb8>(
        &AvifEncoder::lossless()
            .with_pixel_aspect_ratio(PASP)
            .with_clean_aperture(CLAP),
        &rgb(),
    )
    .unwrap();

    let (with, without) = (
        AvifContainer::parse(&avif).unwrap(),
        AvifContainer::parse(&bare).unwrap(),
    );
    let (with, without) = (with.image().primary_item(), without.image().primary_item());
    assert_eq!(with.pixel_aspect_ratio(), Some(PASP));
    assert_eq!(with.clean_aperture(), Some(CLAP));
    assert_eq!(
        with.dimensions(),
        Some(dims(W, H)),
        "the whole image is coded"
    );
    assert_eq!(
        with.as_isobmff_item().payload,
        without.as_isobmff_item().payload,
        "neither property touches the codestream"
    );

    let theirs = libavif_oracle::introspect(&avif).unwrap();
    assert_eq!(theirs.pasp, Some([4, 3]));
    assert_eq!(theirs.clap, Some([3, 1, 2, 1, 1, 2, 0, 1]));
    // Under libavif's strict flags, which check the `clap` against the image.
    libavif_oracle::decode_avif(&avif).expect("libavif decodes");

    let theirs = libavif_oracle::introspect(&bare).unwrap();
    assert_eq!((theirs.pasp, theirs.clap), (None, None));
    assert_eq!(
        (without.pixel_aspect_ratio(), without.clean_aperture()),
        (None, None)
    );
}

#[test]
fn the_transforms_follow_the_descriptive_properties_in_miaf_order() {
    let avif = encode::<Rgb8>(
        &AvifEncoder::lossless()
            .with_orientation(Orientation::Transpose)
            .with_clean_aperture(CLAP)
            .with_pixel_aspect_ratio(PASP)
            .with_thumbnail(thumbnail()),
        &rgb(),
    )
    .unwrap();
    let container = AvifContainer::parse(&avif).unwrap();
    let image = container.image();
    let described = [
        ("av1C", true),
        ("ispe", false),
        ("pixi", false),
        ("colr", false),
        ("pasp", false),
    ];
    let turned = [("irot", true), ("imir", true)];
    assert_eq!(
        properties(&image.primary_item()),
        [&described[..], &[("clap", true)], &turned].concat()
    );
    // The thumbnail is shown as its master is, but is already cropped.
    assert_eq!(
        properties(&image.thumbnails_of(1)[0]),
        [&described[..], &turned].concat()
    );
    libavif_oracle::decode_avif(&avif).expect("libavif decodes");
}

#[test]
fn a_decode_shows_the_clean_aperture() {
    let rgba: Vec<u8> = samples(W * H * 4);
    // The rows and columns the aperture keeps.
    let cropped: Vec<u8> = (1..3)
        .flat_map(|y| (2..5).map(move |x| (y * W + x) as usize * 4))
        .flat_map(|at| rgba[at..at + 4].to_vec())
        .collect();
    let encoder = AvifEncoder::lossless().with_clean_aperture(CLAP);
    let shown: ImageBuf<Rgba8> = AvifDecoder::new()
        .decode_image(&encode::<Rgba8>(&encoder, &rgba).unwrap())
        .unwrap();
    assert_eq!(shown.dimensions(), dims(3, 2));
    assert_eq!(shown.as_samples(), cropped);
}

#[test]
fn a_clean_aperture_may_start_on_an_odd_pixel_at_subsampled_chroma() {
    // The 3x2 crop whose top-left pixel is (1, 1), inside a 4:2:0 chroma sample on both axes.
    let clap = CleanAperture {
        horiz_off_n: (-1_i32).cast_unsigned(),
        ..CLAP
    };
    let encoder = AvifEncoder::lossy(90);
    let bare = encode::<Rgb8>(&encoder, &rgb()).unwrap();
    let avif = encode::<Rgb8>(&encoder.with_clean_aperture(clap), &rgb()).unwrap();

    let theirs = libavif_oracle::decode_avif(&avif).expect("libavif's strict decode accepts it");
    assert_eq!(theirs.yuv_format, 3, "AVIF_PIXEL_FORMAT_YUV420");

    let decode = |avif: &[u8]| -> ImageBuf<Rgb8> { AvifDecoder::new().decode_image(avif).unwrap() };
    // Chroma is upsampled over the whole picture first, so the crop is the full decode's own.
    let whole = decode(&bare);
    let cropped: Vec<u8> = (1..3)
        .flat_map(|y| (1..4).map(move |x| (y * W + x) as usize * 3))
        .flat_map(|at| whole.as_samples()[at..at + 3].to_vec())
        .collect();
    let shown = decode(&avif);
    assert_eq!(shown.dimensions(), dims(3, 2));
    assert_eq!(shown.as_samples(), cropped);
}

#[test]
fn a_thumbnail_is_the_rgb_encode_of_its_picture_linked_to_the_primary() {
    let px = thumbnail();
    for encoder in [
        AvifEncoder::lossless().with_exif(b"MM\0*\0\0\0\x08\0\0\0\0\0\0"),
        AvifEncoder::lossy(70).with_xmp(b"<x/>"),
        AvifEncoder::lossy(70)
            .with_bit_depth(BitDepth::Ten)
            .with_icc_profile(b"profile"),
    ] {
        let standalone = encoder.encode_to_vec(px.as_ref()).unwrap();
        let standalone = AvifContainer::parse(&standalone).unwrap();
        let rgba = samples(W * H * 4);
        let bare = encode::<Rgba8>(&encoder, &rgba).unwrap();
        let bare = AvifContainer::parse(&bare).unwrap();
        let avif = encode::<Rgba8>(&encoder.with_thumbnail(px.clone()), &rgba).unwrap();
        let container = AvifContainer::parse(&avif).unwrap();
        let image = container.image();

        let [thumb] = &image.thumbnails_of(1)[..] else {
            panic!("one thumbnail");
        };
        let own = standalone.image().primary_item();
        assert_eq!(
            thumb.as_isobmff_item().payload,
            own.as_isobmff_item().payload
        );
        assert_eq!(
            thumb.as_isobmff_item().properties,
            own.as_isobmff_item().properties
        );
        assert!(!thumb.as_isobmff_item().hidden);

        // Every other item is what it is without one, under the id it has without one.
        let count = bare.image().items().count();
        assert_eq!(image.items().count(), count + 1);
        for (a, b) in image.items().zip(bare.image().items()) {
            assert_eq!(a.as_isobmff_item(), b.as_isobmff_item());
        }
        assert_eq!(thumb.id() as usize, count + 1);

        libavif_oracle::decode_avif(&avif).expect("libavif decodes");
    }
}

#[test]
fn a_thumbnail_decodes_to_its_own_pixels() {
    let encoder = AvifEncoder::lossless().with_thumbnail(thumbnail());
    // A greyscale image takes a colour thumbnail; the profile brand is then lost.
    let avif = encode::<Gray8>(&encoder, &samples(W * H)).unwrap();
    let container = AvifContainer::parse(&avif).unwrap();
    let image = container.image();
    assert_eq!(image.compatible_brands(), [*b"avif", *b"mif1", *b"miaf"]);

    // The item alone, rewritten as the primary of a file of its own.
    let mut item = image.thumbnails_of(1)[0].as_isobmff_item().clone();
    item.references.clear();
    let id = item.id;
    let alone = gamut_isobmff::IsoBmffImage::new(*b"avif", vec![*b"avif"], id, vec![item])
        .to_bytes()
        .unwrap();
    let shown: ImageBuf<Rgb8> = AvifDecoder::new().decode_image(&alone).unwrap();
    assert_eq!(shown, thumbnail());
}

#[test]
fn a_thumbnail_is_offered_to_the_pushed_backends() {
    /// Notes the size of each job and declines it.
    struct Sizes(Arc<Mutex<Vec<(u32, u32)>>>);
    impl Av1CodestreamEncoder for Sizes {
        fn supports(&mut self, req: &Av1EncodeRequest) -> bool {
            let size = req.dimensions();
            self.0.lock().unwrap().push((size.width(), size.height()));
            false
        }
        fn encode_still(&mut self, _: &Av1EncodeRequest, _: &Planar8) -> Result<Vec<u8>> {
            unreachable!("declined")
        }
    }
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let encoder = AvifEncoder::lossless()
        .with_backend(Sizes(Arc::clone(&sizes)))
        .with_thumbnail(thumbnail());
    encode::<Rgb8>(&encoder, &rgb()).unwrap();
    assert_eq!(*sizes.lock().unwrap(), [(W, H), (3, 2)]);
}

#[test]
fn the_last_call_of_each_builder_wins() {
    let square = PixelAspectRatio {
        h_spacing: 1,
        v_spacing: 1,
    };
    let encoder = AvifEncoder::lossless()
        .with_pixel_aspect_ratio(square)
        .with_pixel_aspect_ratio(PASP)
        .with_clean_aperture(CleanAperture { width_n: 1, ..CLAP })
        .with_clean_aperture(CLAP)
        .with_thumbnail(ImageBuf::new(vec![0; 3], dims(1, 1)).unwrap())
        .with_thumbnail(thumbnail());
    let avif = encode::<Rgb8>(&encoder, &rgb()).unwrap();
    let container = AvifContainer::parse(&avif).unwrap();
    let primary = container.image().primary_item();
    assert_eq!(primary.pixel_aspect_ratio(), Some(PASP));
    assert_eq!(primary.clean_aperture(), Some(CLAP));
    let thumbs = container.image().thumbnails_of(1);
    assert_eq!(thumbs.len(), 1);
    assert_eq!(thumbs[0].dimensions(), Some(dims(3, 2)));
}

#[test]
fn a_request_no_reader_could_honour_is_refused_before_anything_is_written() {
    let lossless = AvifEncoder::lossless;
    let pasp = |h_spacing, v_spacing| {
        lossless().with_pixel_aspect_ratio(PixelAspectRatio {
            h_spacing,
            v_spacing,
        })
    };
    let thumb = |w: u32, h: u32| {
        lossless().with_thumbnail(ImageBuf::new(samples(w * h * 3), dims(w, h)).unwrap())
    };
    let spacing = "AVIF: a pixel aspect ratio needs two non-zero spacings";
    let aperture =
        "AVIF: the clean aperture is not a whole-pixel crop inside the image (MIAF \u{a7}7.3.6.7)";
    let size = "AVIF: the thumbnail is larger than the image it stands for";
    for (encoder, message) in [
        (pasp(0, 1), spacing),
        (pasp(1, 0), spacing),
        // Each axis on its own: 3 wide centred in 6 starts on half a pixel, 3 high in 4 likewise.
        (
            lossless().with_clean_aperture(CleanAperture {
                horiz_off_n: 0,
                ..CLAP
            }),
            aperture,
        ),
        (
            lossless().with_clean_aperture(CleanAperture {
                height_n: 3,
                ..CLAP
            }),
            aperture,
        ),
        (thumb(W + 1, 1), size),
        (thumb(1, H + 1), size),
    ] {
        let mut out = vec![0xAA];
        let image = rgb();
        let error = encoder
            .encode_image(ImageRef::<Rgb8>::new(&image, dims(W, H)).unwrap(), &mut out)
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(error.static_message(), Some(message));
        assert_eq!(out, [0xAA]);
    }
    // As large as the image is allowed.
    encode::<Rgb8>(&thumb(W, H), &rgb()).unwrap();
}
