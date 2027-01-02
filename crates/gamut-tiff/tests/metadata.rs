//! The metadata seam end to end: what `TiffEncoder::with_tiff_metadata` puts in a file, on every
//! layout the encoder writes, and what `TiffDecoder::metadata` gets back out of it.
//!
//! Each test pins one encode path's use of the seam, so a path that stopped embedding metadata
//! fails on its own rather than hiding behind another.

use gamut_core::{
    Bilevel, Cmyk8, DecodeImage, Dimensions, EncodeImage, Gray8, Gray16, ImageBuf, ImageRef,
    Indexed8, Rgb8, Rgb16, Rgba8, Rgba16,
};
use gamut_tiff::{
    Anomaly, Ifd, MetadataNotice, Palette, Severity, TiffDecoder, TiffEncoder, TiffMetadata, Value,
    deconstruct, tags,
};

mod common;
use gamut_ifd::read;

/// Distinct payloads per carrier, so a block written under the wrong tag is visible.
const XMP: &[u8] = b"<x:xmpmeta><rdf:RDF/></x:xmpmeta>";
const IPTC: &[u8] = &[0x1c, 0x02, 0x05, 0x00, 0x04, b't', b'e', b's', b't'];
const ICC: &[u8] = &[0, 0, 0, 12, b'a', b'c', b's', b'p', 1, 2, 3, 4];

/// An Exif sub-IFD with one recognisable field (`ExposureTime`, 33434).
fn exif() -> Ifd {
    let mut ifd = Ifd::new();
    ifd.set(33434, Value::Rational(vec![(1, 250)]));
    ifd
}

/// Exif 0th-IFD fields: a `Make` and an `Orientation`, both page tags of IFD 0 itself.
fn ifd0() -> Ifd {
    let mut ifd = Ifd::new();
    ifd.set(tags::MAKE, Value::Ascii("gamut".into()));
    ifd.set(tags::ORIENTATION, Value::Short(vec![6]));
    ifd
}

/// A GPS sub-IFD with one recognisable field (`GPSLatitudeRef`, 1).
fn gps() -> Ifd {
    let mut ifd = Ifd::new();
    ifd.set(1, Value::Ascii("N".into()));
    ifd
}

fn metadata() -> TiffMetadata {
    TiffMetadata::new()
        .with_xmp(XMP.to_vec())
        .with_iptc(IPTC.to_vec())
        .with_icc(ICC.to_vec())
        .with_exif(common::exif_model(Some(ifd0()), Some(exif()), Some(gps())))
}

fn rgb(w: u32, h: u32) -> Vec<u8> {
    (0..w * h * 3).map(|i| (i % 251) as u8).collect()
}

fn image(pixels: &[u8], w: u32, h: u32) -> ImageRef<'_, Rgb8> {
    ImageRef::<Rgb8>::new(pixels, Dimensions::new(w, h).unwrap()).expect("image")
}

/// Asserts that `ifd` carries every block of [`metadata`] under its own tag and field type.
fn assert_carries_every_block(ifd: &Ifd) {
    assert_eq!(ifd.get(tags::XMP), Some(&Value::Byte(XMP.to_vec())));
    assert_eq!(ifd.get(tags::IPTC_NAA), Some(&Value::Byte(IPTC.to_vec())));
    assert_eq!(
        ifd.get(tags::ICC_PROFILE),
        Some(&Value::Undefined(ICC.to_vec()))
    );
    for field in ifd0().fields() {
        assert_eq!(ifd.get(field.tag), Some(&field.value), "tag {}", field.tag);
    }
    // The Exif and GPS sub-IFDs are written as pointer fields, so a plain `read` sees the offsets
    // rather than the directories; that they are present at all is this assertion's claim.
    assert!(ifd.get(tags::EXIF_IFD).is_some());
    assert!(ifd.get(tags::GPS_INFO).is_some());
}

#[test]
fn the_strip_path_embeds_the_metadata_in_ifd_0() {
    let pixels = rgb(8, 4);
    let bytes = TiffEncoder::new()
        .with_tiff_metadata(metadata())
        .encode_to_vec(image(&pixels, 8, 4))
        .expect("encode");
    assert_carries_every_block(&read(&bytes).expect("read").ifds[0]);
}

#[test]
fn the_tile_path_embeds_the_metadata_in_ifd_0() {
    // Tiling builds its own directory rather than going through `build_strip_image`, so it needs
    // its own claim: a tiled encode that forgot the seam would pass the strip test above.
    let pixels = rgb(32, 32);
    let bytes = TiffEncoder::new()
        .with_tiling(16, 16)
        .with_tiff_metadata(metadata())
        .encode_to_vec(image(&pixels, 32, 32))
        .expect("encode");
    let file = read(&bytes).expect("read");
    assert!(file.ifds[0].get(tags::TILE_WIDTH).is_some(), "tiled");
    assert_carries_every_block(&file.ifds[0]);
}

#[test]
fn a_multipage_document_carries_the_metadata_on_page_0_only() {
    // The blocks describe the document, so exactly one page holds them — duplicating an ICC
    // profile onto every page would inflate the file and contradict that.
    let pixels = rgb(4, 4);
    let page = image(&pixels, 4, 4);
    let mut bytes = Vec::new();
    TiffEncoder::new()
        .with_tiff_metadata(metadata())
        .encode_pages(&[page, page], &mut bytes)
        .expect("encode");
    let file = read(&bytes).expect("read");
    assert_eq!(file.ifds.len(), 2);
    assert_carries_every_block(&file.ifds[0]);
    for tag in [
        tags::XMP,
        tags::IPTC_NAA,
        tags::ICC_PROFILE,
        tags::EXIF_IFD,
        tags::GPS_INFO,
        tags::MAKE,
        tags::ORIENTATION,
    ] {
        assert_eq!(file.ifds[1].get(tag), None, "tag {tag} on page 1");
    }
}

#[test]
fn the_decoder_returns_every_block_verbatim() {
    let pixels = rgb(8, 4);
    let bytes = TiffEncoder::new()
        .with_tiff_metadata(metadata())
        .encode_to_vec(image(&pixels, 8, 4))
        .expect("encode");
    let read_back = TiffDecoder::new().metadata(&bytes).expect("metadata");
    assert_eq!(read_back.xmp.as_deref(), Some(XMP));
    assert_eq!(read_back.iptc.as_deref(), Some(IPTC));
    assert_eq!(read_back.icc.as_deref(), Some(ICC));
    assert_eq!(common::exif_dir(&read_back), Some(exif()));
    assert_eq!(
        read_back.exif.as_ref().map(|e| e.image().clone()),
        Some(ifd0())
    );
    assert_eq!(
        read_back.exif.as_ref().and_then(|e| e.gps_ifd().cloned()),
        Some(gps())
    );
}

#[test]
fn ifd0_fields_the_encoder_writes_itself_are_left_behind_with_a_notice() {
    // `ImageWidth` among the 0th-IFD fields would overwrite the page's own: it is left behind and
    // named, the carried fields are still written, and the page keeps its own width.
    let mut layout = ifd0();
    layout.set(tags::IMAGE_WIDTH, Value::Short(vec![1]));
    let pixels = rgb(8, 4);
    let encoder = TiffEncoder::new().with_tiff_metadata(
        TiffMetadata::new().with_exif(common::exif_model(Some(layout), None, None)),
    );
    assert_eq!(
        encoder.metadata_notices(),
        vec![MetadataNotice::ExifImageField {
            tag: tags::IMAGE_WIDTH
        }]
    );
    let bytes = encoder
        .encode_to_vec(image(&pixels, 8, 4))
        .expect("left behind, not refused");
    let page = &read(&bytes).expect("read").ifds[0];
    assert_eq!(page.get_u32(tags::IMAGE_WIDTH), Some(8));
    let read_back = TiffDecoder::new().metadata(&bytes).expect("metadata");
    assert_eq!(
        read_back.exif.as_ref().map(|e| e.image().clone()),
        Some(ifd0())
    );
}

#[test]
fn a_decoded_exif_sub_ifd_re_encodes_into_a_fully_classified_file() {
    // An `InteroperabilityIFD` (40965) *inside* the Exif directory is near-universal in camera
    // EXIF, and it is a pointer: its value is an absolute file offset. A decoder that returned it
    // as a raw `Long` rather than as a parsed child directory would hand the caller the *source*
    // file's offset, and re-encoding would write it verbatim into a file laid out differently —
    // a dangling pointer. The crate's own judge is the test: gamut-tiff's v1 guarantee is that
    // every file it writes is fully classified by `deconstruct`.
    let mut interop = Ifd::new();
    interop.set(1, Value::Ascii("R98".into())); // InteroperabilityIndex
    let mut exif = exif();
    exif.set(37500, Value::Undefined(vec![0xAB; 6])); // MakerNote, so the directory is not tiny
    exif.set_sub_ifd(tags::INTEROPERABILITY_IFD, vec![interop.clone()]);

    let pixels = rgb(8, 4);
    let first = TiffEncoder::new()
        .with_tiff_metadata(TiffMetadata::new().with_exif(common::exif_model(
            None,
            Some(exif),
            None,
        )))
        .encode_to_vec(image(&pixels, 8, 4))
        .expect("encode");

    // Decode the metadata back and feed it straight into a new encode — the round trip a caller
    // makes when rewriting a file.
    let decoded = TiffDecoder::new().metadata(&first).expect("metadata");
    let exif_back = common::exif_dir(&decoded).expect("an Exif sub-IFD");
    assert_eq!(
        exif_back
            .sub_ifds()
            .iter()
            .find(|group| group.tag == tags::INTEROPERABILITY_IFD)
            .map(|group| group.ifds.as_slice()),
        Some(&[interop][..]),
        "the Interop directory must come back parsed, not as a raw offset"
    );
    assert_eq!(
        exif_back.get(tags::INTEROPERABILITY_IFD),
        None,
        "a parsed pointer is consumed into the sub-IFD group, not left as a stale offset"
    );

    let second = TiffEncoder::new()
        .with_tiff_metadata(decoded)
        .encode_to_vec(image(&pixels, 8, 4))
        .expect("re-encode");
    let report = deconstruct(&second).expect("deconstruct");
    assert!(
        report.segments.is_fully_classified(),
        "unclassified after a metadata round trip: {:?}",
        report.segments.unclassified
    );
    assert!(
        !report.anomalies.iter().any(
            |a| matches!(a, Anomaly::Structure { severity, .. } if *severity == Severity::Error)
        ),
        "structural errors after a metadata round trip: {:?}",
        report.anomalies
    );
}

#[test]
fn every_standard_pointer_inside_the_exif_directory_survives_a_round_trip() {
    // A pointer *inside* the Exif directory is a file offset, and that directory is the one the
    // seam hands back — so a pointer the reader leaves unresolved is returned to the caller as an
    // absolute offset into the source file, and re-encoding it writes that offset into a file laid
    // out differently. `InteroperabilityIFD` is covered by
    // `a_decoded_exif_sub_ifd_re_encodes_into_a_fully_classified_file` above; the reader once
    // resolved only that one and `ExifIFD`, so a `SubIFDs` or `GPSInfo` group under `ExifIFD`
    // encoded cleanly, came back as a raw `Long`, and re-encoded into a file this crate's own
    // judge graded `Severity::Error`. Every standard pointer tag is swept, because which of the
    // four a caller's directory happens to carry is not something the reader can know.
    //
    // The judge is the assertion, not a round-trip equality: gamut-tiff's v1 guarantee is that
    // every file it writes is fully classified by `deconstruct`.
    for tag in [
        tags::SUB_IFDS,
        tags::EXIF_IFD,
        tags::GPS_INFO,
        tags::INTEROPERABILITY_IFD,
    ] {
        let mut child = Ifd::new();
        child.set(1, Value::Byte(vec![2, 3, 0, 0]));
        let mut exif = exif();
        exif.set(37500, Value::Undefined(vec![0xAB; 6])); // MakerNote, so the directory is not tiny
        exif.set_sub_ifd(tag, vec![child]);

        let pixels = rgb(8, 4);
        let first = TiffEncoder::new()
            .with_tiff_metadata(TiffMetadata::new().with_exif(common::exif_model(
                None,
                Some(exif),
                None,
            )))
            .encode_to_vec(image(&pixels, 8, 4))
            .unwrap_or_else(|e| panic!("tag {tag}: encode: {e}"));
        let decoded = TiffDecoder::new()
            .metadata(&first)
            .unwrap_or_else(|e| panic!("tag {tag}: metadata: {e}"));
        assert_eq!(
            common::exif_dir(&decoded)
                .unwrap_or_else(|| panic!("tag {tag}: an Exif directory"))
                .get(tag),
            None,
            "tag {tag}: handed back as a stale offset instead of a parsed group"
        );

        let second = TiffEncoder::new()
            .with_tiff_metadata(decoded)
            .encode_to_vec(image(&pixels, 8, 4))
            .unwrap_or_else(|e| panic!("tag {tag}: re-encode: {e}"));
        let report = deconstruct(&second).expect("deconstruct");
        assert!(
            report.segments.is_fully_classified(),
            "tag {tag}: unclassified after a round trip: {:?}",
            report.segments.unclassified
        );
        assert!(
            !report.anomalies.iter().any(
                |a| matches!(a, Anomaly::Structure { severity, .. } if *severity == Severity::Error)
            ),
            "tag {tag}: structural errors after a round trip: {:?}",
            report.anomalies
        );
    }
}

#[test]
fn every_public_encode_surface_refuses_an_exif_tree_its_own_decoder_could_not_read_back() {
    // The encoder used to write any nesting a caller built while `metadata()` refused a third
    // level of it, so this crate emitted a well-formed file it could not itself read — the one
    // shape a seam whose contract is "what the file holds is what the caller gets" must not have.
    // The refusal is taken once, at the chokepoint every entry point shares, and *that* is why
    // this test is table-driven over the entry points rather than over the chokepoint: an entry
    // point that stops calling the checked form still refuses a bad C2PA store, so nothing but a
    // per-surface claim can see it go. Reverting one surface to the unchecked form used to fail
    // no test in this crate.
    //
    // Every public surface that encodes pixels is here: the eight `EncodeImage` impls, reached
    // both by `encode_image` and by the two wrappers that are separate entry points
    // (`encode_to_vec`, `encode_with_report`), plus the two inherent ones. The *message* is the
    // claim, not `is_err`, so a surface refusing for some unrelated reason is not mistaken for a
    // surface honouring the bound. The reader's side of that bound is
    // `a_directory_below_the_exif_interop_pair_is_too_deep` (src/metadata.rs) and the depth this
    // pair does reach round-trips in
    // `a_decoded_exif_sub_ifd_re_encodes_into_a_fully_classified_file` above.
    let mut interop = Ifd::new();
    interop.set(1, Value::Ascii("R98".into())); // InteroperabilityIndex
    let mut inner = exif();
    inner.set_sub_ifd(tags::INTEROPERABILITY_IFD, vec![interop]);
    let mut deeper = exif();
    deeper.set_sub_ifd(tags::INTEROPERABILITY_IFD, vec![inner]);
    let enc = TiffEncoder::new().with_tiff_metadata(
        TiffMetadata::new().with_exif(common::exif_model(None, Some(deeper), None)),
    );

    let dims = Dimensions::new(2, 2).unwrap();
    let palette = Palette::new(&[[0u8; 3]; 256]).expect("palette");
    let rgb8 = ImageRef::<Rgb8>::new(&[0u8; 12], dims).expect("rgb8");
    let mut out = Vec::new();
    let refusals = [
        (
            "encode_image::<Gray8>",
            enc.encode_image(
                ImageRef::<Gray8>::new(&[0u8; 4], dims).expect("gray8"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_image::<Rgb8>",
            enc.encode_image(rgb8, &mut out).map(|_| ()),
        ),
        (
            "encode_image::<Cmyk8>",
            enc.encode_image(
                ImageRef::<Cmyk8>::new(&[0u8; 16], dims).expect("cmyk8"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_image::<Rgba8>",
            enc.encode_image(
                ImageRef::<Rgba8>::new(&[0u8; 16], dims).expect("rgba8"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_image::<Gray16>",
            enc.encode_image(
                ImageRef::<Gray16>::new(&[0u16; 4], dims).expect("gray16"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_image::<Rgb16>",
            enc.encode_image(
                ImageRef::<Rgb16>::new(&[0u16; 12], dims).expect("rgb16"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_image::<Rgba16>",
            enc.encode_image(
                ImageRef::<Rgba16>::new(&[0u16; 16], dims).expect("rgba16"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_image::<Bilevel>",
            enc.encode_image(
                ImageRef::<Bilevel>::new(&[0u8; 4], dims).expect("bilevel"),
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_indexed8",
            enc.encode_indexed8(
                ImageRef::<Indexed8>::new(&[0u8; 4], dims).expect("indexed8"),
                &palette,
                &mut out,
            )
            .map(|_| ()),
        ),
        (
            "encode_pages",
            enc.encode_pages(&[rgb8], &mut out).map(|_| ()),
        ),
        ("encode_to_vec", enc.encode_to_vec(rgb8).map(|_| ())),
        (
            "encode_with_report",
            enc.encode_with_report(rgb8, &mut out).map(|_| ()),
        ),
    ];
    for (surface, result) in refusals {
        let err = result.expect_err(surface);
        assert!(
            err.to_string().contains("nests deeper"),
            "{surface} refused for the wrong reason: {err}"
        );
    }
    assert!(out.is_empty(), "a refused encode writes nothing");
}

/// The uncompressed 2×2 RGB directory every hand-built page below starts from: enough fields for
/// the pixels to decode, and nothing that feeds [`TiffMetadata`].
fn page_ifd() -> Ifd {
    let mut ifd = Ifd::new();
    ifd.set(tags::IMAGE_WIDTH, Value::Short(vec![2]));
    ifd.set(tags::IMAGE_LENGTH, Value::Short(vec![2]));
    ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8, 8, 8]));
    ifd.set(tags::COMPRESSION, Value::Short(vec![1]));
    ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![2]));
    ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![3]));
    ifd.set(tags::ROWS_PER_STRIP, Value::Short(vec![2]));
    ifd
}

/// The one strip [`page_ifd`]'s directory describes.
fn page_strips() -> Vec<Vec<u8>> {
    vec![vec![0u8; 2 * 2 * 3]]
}

/// A well-formed single-strip RGB file carrying XMP, plus one extra IFD-0 field.
///
/// Used to hand `metadata()` a file whose *pixels* are perfectly readable but whose IFD 0 carries
/// a pointer tag feeding no field of [`TiffMetadata`].
fn file_with_extra_ifd0_field(tag: u16, value: Value) -> Vec<u8> {
    let mut ifd = page_ifd();
    ifd.set(tags::XMP, Value::Byte(XMP.to_vec()));
    ifd.set(tag, value);
    common::write_image(
        gamut_tiff::ByteOrder::LittleEndian,
        gamut_tiff::Variant::Classic,
        &ifd,
        &page_strips(),
    )
    .expect("write")
}

/// Serialises `pages` as a multi-page classic TIFF, every page carrying [`page_strips`].
fn multipage(pages: &[Ifd]) -> Vec<u8> {
    let pages: Vec<(Ifd, Vec<Vec<u8>>)> = pages
        .iter()
        .map(|ifd| (ifd.clone(), page_strips()))
        .collect();
    common::write_pages(
        gamut_tiff::ByteOrder::LittleEndian,
        gamut_tiff::Variant::Classic,
        &pages,
    )
    .expect("write")
}

#[test]
fn a_broken_pointer_the_metadata_does_not_use_does_not_hide_the_blocks() {
    // An IFD-0 `SubIFDs` (330) group feeds no field of `TiffMetadata` — a thumbnail directory is
    // not XMP, IPTC, ICC, C2PA, the Exif 0th-IFD fields or the Exif or GPS sub-IFD. So following
    // it can only add failure modes: a dangling one would make every block unreachable because of
    // a pointer nobody asked for. The pixels of this file decode fine, which is exactly what makes
    // losing the metadata indefensible. (`GPSInfo` was on this side until `TiffMetadata::gps` gave
    // its target a field; `a_broken_gps_pointer_is_an_error` is its side now.)
    let dangling = Value::Long(vec![0xFFFF_FF00]);
    let bytes = file_with_extra_ifd0_field(tags::SUB_IFDS, dangling);
    let meta = TiffDecoder::new()
        .metadata(&bytes)
        .unwrap_or_else(|e| panic!("metadata must survive a dangling SubIFDs pointer: {e}"));
    assert_eq!(meta.xmp.as_deref(), Some(XMP));
    // The same property keeps a multi-page file whose pages share one thumbnail directory
    // readable: an offset that is never followed cannot trip the cross-chain loop guard.
}

#[test]
fn a_broken_gps_pointer_is_an_error() {
    // The GPS directory is returned (`TiffMetadata::gps`), so a dangling `GPSInfo` fails the read
    // as a dangling `ExifIFD` does, rather than reporting `gps: None` for a directory the file
    // declares. What this stopped accepting is exactly such a file.
    let bytes = file_with_extra_ifd0_field(tags::GPS_INFO, Value::Long(vec![0xFFFF_FF00]));
    let err = TiffDecoder::new()
        .metadata(&bytes)
        .expect_err("a dangling GPSInfo is the caller's business");
    assert!(err.to_string().contains("read out of bounds"), "{err}");
}

#[test]
fn a_broken_exif_pointer_is_still_an_error() {
    // The other half of the scoping rule. The Exif sub-IFD's content *is* returned, so reporting
    // `exif: None` for a directory the file declares would be silent loss — this is the one
    // pointer whose failure the caller must hear about. The *message* is the claim, not merely
    // `is_err`: the file also carries a dangling offset the reader must not have followed for any
    // other reason, so a refusal naming something else would mean the wrong pointer failed.
    //
    // The file is single-page, so the refusal also withholds its XMP — and would withhold a C2PA
    // store, IFD 0 being the last IFD too — while the same pointer on page 1 of a two-page file
    // fails nothing (`a_broken_pointer_on_a_page_the_metadata_discards_does_not_fail_the_read`).
    // That asymmetry is the documented contract of `TiffDecoder::metadata`, kept on purpose
    // (#581): the alternatives need a partial-result shape or a read-order-dependent error.
    let bytes = file_with_extra_ifd0_field(tags::EXIF_IFD, Value::Long(vec![0xFFFF_FF00]));
    let err = TiffDecoder::new()
        .metadata(&bytes)
        .expect_err("a dangling ExifIFD is the caller's business");
    assert!(err.to_string().contains("read out of bounds"), "{err}");
}

#[test]
fn a_broken_pointer_on_a_page_the_metadata_discards_does_not_fail_the_read() {
    // The same rule that keeps `SubIFDs` and `GPSInfo` out of `IFD0_POINTER_TAGS`, applied to whole
    // *pages*: the blocks come from IFD 0 and the C2PA store from the last IFD, so a pointer
    // anywhere else feeds nothing this returns and following it can only add failure modes. A
    // dangling `ExifIFD` on page 1 of a two-page document used to fail the whole call.
    //
    // Only that: which directory a store comes from is
    // `read_metadata_takes_the_store_from_the_last_ifd_of_the_chain` (src/metadata.rs), and
    // whether these pixels decode is the strip decoder's business, not this rule's.
    let mut page0 = page_ifd();
    page0.set(tags::XMP, Value::Byte(XMP.to_vec()));
    let mut page1 = page_ifd();
    page1.set(tags::EXIF_IFD, Value::Long(vec![0xFFFF_FF00]));
    let bytes = multipage(&[page0, page1]);

    let meta = TiffDecoder::new()
        .metadata(&bytes)
        .expect("a pointer on a discarded page must not fail the read");
    assert_eq!(meta.xmp.as_deref(), Some(XMP), "IFD 0's blocks");
}

/// A two-page file whose pages point their `ExifIFD` at **one** directory.
///
/// Built in two passes: the offset the writer gives page 0's Exif directory is not known until it
/// has laid the file out, so pass 1 carries a same-sized `LONG` placeholder on page 1 and pass 2
/// substitutes the real offset into a byte-identical layout.
fn two_pages_sharing_one_exif_directory() -> Vec<u8> {
    let build = |offset: u32| {
        let mut page0 = page_ifd();
        page0.set_sub_ifd(tags::EXIF_IFD, vec![exif()]);
        let mut page1 = page_ifd();
        page1.set(tags::EXIF_IFD, Value::Long(vec![offset]));
        multipage(&[page0, page1])
    };
    let laid_out = read(&build(0)).expect("read").ifds[0]
        .get_u32(tags::EXIF_IFD)
        .expect("page 0's Exif pointer");
    let bytes = build(laid_out);
    let pages = read(&bytes).expect("read").ifds;
    assert_eq!(
        (
            pages[0].get_u32(tags::EXIF_IFD),
            pages[1].get_u32(tags::EXIF_IFD)
        ),
        (Some(laid_out), Some(laid_out)),
        "the two pages must end up sharing one directory for this to be the file under test"
    );
    bytes
}

#[test]
fn two_pages_naming_one_exif_directory_do_not_trip_the_loop_guard() {
    // A cross-page pointer graph the reader walked with a single `visited` set: page 1's
    // `ExifIFD` looked like a second pointer claiming page 0's directory and failed the call —
    // for a page whose Exif is discarded. Page 0's Exif is the one that is returned, so it is
    // what the assertion reads.
    let bytes = two_pages_sharing_one_exif_directory();
    let meta = TiffDecoder::new()
        .metadata(&bytes)
        .expect("a shared directory on a discarded page must not fail the read");
    assert_eq!(common::exif_dir(&meta), Some(exif()));
}

#[test]
fn a_latin1_artist_decodes_and_is_written_back_byte_for_byte() {
    // TIFF 6.0 §2 wants 7-bit codes in an `ASCII` field; writers put Latin-1 there all the same.
    assert_written_back(Value::NonUtf8Ascii(b"Jos\xE9 \xC1lvarez\0".to_vec()));
}

#[test]
fn a_utf8_artist_that_is_not_utf8_decodes_and_is_written_back_byte_for_byte() {
    assert_written_back(Value::InvalidUtf8(b"Jos\xE9 \xC1lvarez\0".to_vec()));
}

/// A file whose `Artist` is `artist`, a value holding the bytes `Jos\xE9 \xC1lvarez\0`, decodes, and
/// its metadata carries that value and writes the same file again.
fn assert_written_back(artist: Value) {
    let mut fields = Ifd::new();
    fields.set(tags::ARTIST, artist.clone());
    let pixels = rgb(8, 4);
    let encode = |meta: TiffMetadata| {
        TiffEncoder::new()
            .with_tiff_metadata(meta)
            .encode_to_vec(image(&pixels, 8, 4))
            .expect("encode")
    };
    let bytes = encode(TiffMetadata::new().with_exif(common::exif_model(Some(fields), None, None)));
    assert!(
        bytes
            .windows(13)
            .any(|window| window == b"Jos\xE9 \xC1lvarez\0"),
        "the file under test holds the Latin-1 bytes"
    );

    let decoded: ImageBuf<Rgb8> = TiffDecoder::new()
        .decode_image(&bytes)
        .expect("the field must not fail the image");
    assert_eq!(decoded.as_samples(), pixels);
    let meta = TiffDecoder::new().metadata(&bytes).expect("metadata");
    let exif = meta.exif.as_ref().expect("the 0th-IFD field");
    assert_eq!(exif.image().get(tags::ARTIST), Some(&artist));
    assert_eq!(encode(meta), bytes, "re-encoding changes no byte");
}

#[test]
fn a_file_without_metadata_decodes_to_an_empty_set() {
    let pixels = rgb(8, 4);
    let bytes = TiffEncoder::new()
        .encode_to_vec(image(&pixels, 8, 4))
        .expect("encode");
    assert!(
        TiffDecoder::new()
            .metadata(&bytes)
            .expect("metadata")
            .is_empty()
    );
}
