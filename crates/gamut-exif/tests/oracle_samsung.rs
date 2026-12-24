//! The Samsung `MakerNote` view against exiv2 (issue #985): the same TIFF stream decoded by
//! `SamsungMakerNote` and by exiv2's `samsungmn_int.cpp`, compared tag by tag through `exif_get`.
//!
//! The note — a bare IFD at byte 0 whose value offsets count from the note's own start, with a
//! `Preview` sub-IFD, as a genuine Samsung body writes it — is built here and placed by gamut's
//! own writer; exiv2 then has to find it through `Make` and the Exif sub-IFD exactly as it does in
//! a camera file. The corpus's one Samsung file, a GX10 DNG, carries a Pentax-format note
//! instead, so this note is synthetic. Requires the `third_party/exiv2` + `third_party/expat`
//! submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, MakerNoteDialect, Rational, SRational,
    SamsungMakerNote, Value,
};

/// One IFD entry: tag, field type, count, and the value's bytes in the note's order.
struct Entry {
    tag: u16,
    ty: FieldType,
    count: u32,
    bytes: Vec<u8>,
}

fn entry(tag: u16, ty: FieldType, count: usize, bytes: Vec<u8>) -> Entry {
    Entry {
        tag,
        ty,
        count: u32::try_from(count).expect("small"),
        bytes,
    }
}

fn shorts(tag: u16, values: &[u16], order: ByteOrder) -> Entry {
    let bytes = values.iter().flat_map(|&v| order.pack_u16(v)).collect();
    entry(tag, FieldType::Short, values.len(), bytes)
}

fn longs(tag: u16, values: &[u32], order: ByteOrder) -> Entry {
    let bytes = values.iter().flat_map(|&v| order.pack_u32(v)).collect();
    entry(tag, FieldType::Long, values.len(), bytes)
}

fn slongs(tag: u16, values: &[i32], order: ByteOrder) -> Entry {
    let bytes = values
        .iter()
        .flat_map(|&v| order.pack_u32(v.cast_unsigned()))
        .collect();
    entry(tag, FieldType::SLong, values.len(), bytes)
}

fn rational(tag: u16, num: u32, den: u32, order: ByteOrder) -> Entry {
    let bytes = [order.pack_u32(num), order.pack_u32(den)].concat();
    entry(tag, FieldType::Rational, 1, bytes)
}

fn srational(tag: u16, num: i32, den: i32, order: ByteOrder) -> Entry {
    let bytes = [
        order.pack_u32(num.cast_unsigned()),
        order.pack_u32(den.cast_unsigned()),
    ]
    .concat();
    entry(tag, FieldType::SRational, 1, bytes)
}

fn undefined(tag: u16, values: &[u8]) -> Entry {
    entry(tag, FieldType::Undefined, values.len(), values.to_vec())
}

fn ascii(tag: u16, text: &[u8]) -> Entry {
    entry(tag, FieldType::Ascii, text.len(), text.to_vec())
}

/// The `Preview` tag, which points at the preview IFD.
const PREVIEW: u16 = 0x0035;

/// The thirty typed tags of `references/exif/samsung/README.md` plus the `Preview` pointer at
/// `preview_at`, with values a Samsung body could write (negative where the type is signed, so a
/// sign error is visible).
fn entries(order: ByteOrder, preview_at: u32) -> Vec<Entry> {
    vec![
        undefined(0x0001, b"0100"),
        shorts(0x0021, &[1, 65_535, 5, 3, 6], order),
        ascii(0x0030, b"Seoul\0"),
        ascii(0x0031, b"Korea\0\0\0"),
        longs(PREVIEW, &[preview_at], order),
        srational(0x0043, -15, 10, order),
        ascii(0xa001, b"GH1144F\0"),
        shorts(0xa003, &[2], order),
        ascii(0xa004, b"01.10\0"),
        longs(0xa010, &[0, 0, 5_536, 3_656], order),
        shorts(0xa011, &[1], order),
        shorts(0xa012, &[1], order),
        srational(0xa013, -2, 3, order),
        longs(0xa014, &[400], order),
        rational(0xa018, 1, 250, order),
        rational(0xa019, 56, 10, order),
        longs(0xa01a, &[825], order),
        longs(0xa020, &[0x1234_5678], order),
        longs(0xa021, &[11, 12, 13, 14], order),
        longs(0xa022, &[21, 22, 23, 24], order),
        longs(0xa023, &[31, 32, 33, 34], order),
        longs(0xa024, &[41, 42, 43, 44], order),
        slongs(0xa028, &[-1, 2, -3, 4], order),
        slongs(0xa030, &[1, -2, 3, -4, 5, -6, 7, -8, 9], order),
        slongs(0xa031, &[-11, 12, -13, 14, -15, 16, -17, 18, -19], order),
        slongs(0xa032, &[-21, 22, -23, 24, -25, 26, -27, 28, -29], order),
        longs(0xa040, &[101, 102, 103], order),
        longs(0xa041, &[201, 202, 203], order),
        longs(0xa042, &[301, 302, 303], order),
        longs(0xa043, &[401, 402, 403], order),
    ]
}

/// An IFD at `at` in note space: entry count, entries, a zero next-IFD pointer, then each
/// out-of-line value, addressed from the note's start.
fn ifd_at(entries: &[Entry], order: ByteOrder, at: u32) -> Vec<u8> {
    let count = u16::try_from(entries.len()).expect("small");
    let mut data_at = at + 2 + 12 * u32::from(count) + 4;
    let mut ifd = order.pack_u16(count).to_vec();
    let mut data = Vec::new();
    for entry in entries {
        ifd.extend_from_slice(&order.pack_u16(entry.tag));
        ifd.extend_from_slice(&order.pack_u16(entry.ty.code()));
        ifd.extend_from_slice(&order.pack_u32(entry.count));
        if entry.bytes.len() <= 4 {
            let mut word = entry.bytes.clone();
            word.resize(4, 0);
            ifd.extend_from_slice(&word);
        } else {
            ifd.extend_from_slice(&order.pack_u32(data_at));
            data.extend_from_slice(&entry.bytes);
            data_at += u32::try_from(entry.bytes.len()).expect("small");
        }
    }
    ifd.extend_from_slice(&[0; 4]);
    ifd.extend_from_slice(&data);
    ifd
}

/// A stand-in preview JPEG: SOI, then EOI.
const PREVIEW_JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xD9];

/// A Samsung note as a body writes it: the IFD at byte 0 with its values, then the preview IFD
/// (`0x0201`/`0x0202`, the preview JPEG's offset and length), then the preview JPEG, every
/// offset counted from the note's start.
fn samsung_note(order: ByteOrder) -> Vec<u8> {
    let preview_at = u32::try_from(ifd_at(&entries(order, 0), order, 0).len()).expect("small");
    let mut note = ifd_at(&entries(order, preview_at), order, 0);
    // Two inline entries and the pointer: the JPEG follows the preview IFD directly.
    let jpeg_at = preview_at + 2 + 2 * 12 + 4;
    let preview = [
        longs(0x0201, &[jpeg_at], order),
        longs(
            0x0202,
            &[u32::try_from(PREVIEW_JPEG.len()).expect("small")],
            order,
        ),
    ];
    note.extend(ifd_at(&preview, order, preview_at));
    note.extend_from_slice(PREVIEW_JPEG);
    note
}

/// A bare TIFF stream whose Exif sub-IFD carries the Samsung note. Its offsets count from the
/// note itself, so it needs no position and is written in one pass.
fn samsung_stream(order: ByteOrder) -> Vec<u8> {
    let mut exif = Exif::new(order);
    exif.set_tag(ExifTag::Make, Value::Ascii("SAMSUNG".into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("NX1".into()));
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(samsung_note(order)));
    ExifWriter::new()
        .with_marker(false)
        .write(&exif)
        .expect("write")
}

/// The view `MakerNote::samsung` builds from the parsed model.
fn view(stream: &[u8]) -> SamsungMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.samsung(exif.byte_order(), at)
        .expect("reads")
        .expect("a Samsung note")
}

/// exiv2's value for `key` in `stream`.
fn exiv2(stream: &[u8], key: &str) -> String {
    exif_get(stream, key).unwrap_or_else(|error| panic!("exiv2 {key}: {error}"))
}

/// An array as exiv2 writes it: space-separated decimals.
fn joined<T: ToString>(values: &[T]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn number<T: ToString>(value: Option<T>) -> Option<String> {
    value.map(|n| n.to_string())
}

fn r(value: Option<Rational>) -> Option<String> {
    value.map(|v| format!("{}/{}", v.num, v.den))
}

fn s(value: Option<SRational>) -> Option<String> {
    value.map(|v| format!("{}/{}", v.num, v.den))
}

/// Each accessor against exiv2's key of the staked name, so the names in
/// `references/exif/samsung/README.md` are checked too.
#[test]
fn every_typed_accessor_agrees_with_exiv2() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let stream = samsung_stream(order);
        let view = view(&stream);
        let ours = [
            ("Version", view.version().map(joined)),
            (
                "LocalLocationName",
                view.local_location_name().map(str::to_owned),
            ),
            ("LocationName", view.location_name().map(str::to_owned)),
            ("CameraTemperature", s(view.camera_temperature())),
            ("FirmwareName", view.firmware_name().map(str::to_owned)),
            ("LensType", number(view.lens_type())),
            ("LensFirmware", view.lens_firmware().map(str::to_owned)),
            ("SensorAreas", view.sensor_areas().map(joined)),
            ("ColorSpace", number(view.color_space())),
            ("SmartRange", number(view.smart_range())),
            ("ExposureBiasValue", s(view.exposure_bias_value())),
            ("ISO", number(view.iso())),
            ("ExposureTime", r(view.exposure_time())),
            ("FNumber", r(view.f_number())),
            (
                "FocalLengthIn35mmFormat",
                number(view.focal_length_in_35mm_format()),
            ),
            ("EncryptionKey", number(view.encryption_key())),
            (
                "WB_RGGBLevelsUncorrected",
                view.wb_rggb_levels_uncorrected().map(joined),
            ),
            ("WB_RGGBLevelsAuto", view.wb_rggb_levels_auto().map(joined)),
            (
                "WB_RGGBLevelsIlluminator1",
                view.wb_rggb_levels_illuminator1().map(joined),
            ),
            (
                "WB_RGGBLevelsIlluminator2",
                view.wb_rggb_levels_illuminator2().map(joined),
            ),
            (
                "WB_RGGBLevelsBlack",
                view.wb_rggb_levels_black().map(joined),
            ),
            ("ColorMatrix", view.color_matrix().map(joined)),
            ("ColorMatrixSRGB", view.color_matrix_srgb().map(joined)),
            (
                "ColorMatrixAdobeRGB",
                view.color_matrix_adobe_rgb().map(joined),
            ),
            ("ToneCurve1", view.tone_curve1().map(joined)),
            ("ToneCurve2", view.tone_curve2().map(joined)),
            ("ToneCurve3", view.tone_curve3().map(joined)),
            ("ToneCurve4", view.tone_curve4().map(joined)),
        ];
        for (name, ours) in ours {
            let key = format!("Exif.Samsung2.{name}");
            assert_eq!(Some(exiv2(&stream, &key)), ours, "{key} {order:?}");
        }
        let wizard = view.picture_wizard().expect("a picture wizard");
        let fields = [
            ("Mode", wizard.mode),
            ("Color", wizard.color),
            ("Saturation", wizard.saturation),
            ("Sharpness", wizard.sharpness),
            ("Contrast", wizard.contrast),
        ];
        for (name, ours) in fields {
            let key = format!("Exif.SamsungPictureWizard.{name}");
            assert_eq!(exiv2(&stream, &key), ours.to_string(), "{key} {order:?}");
        }
    }
}

/// A value as exiv2 writes it.
fn as_exiv2(value: &Value) -> String {
    match value {
        Value::Byte(values) | Value::Undefined(values) => joined(values),
        Value::Short(values) => joined(values),
        Value::Long(values) => joined(values),
        Value::SLong(values) => joined(values),
        Value::Rational(values) => joined(
            &values
                .iter()
                .map(|(n, d)| format!("{n}/{d}"))
                .collect::<Vec<_>>(),
        ),
        Value::SRational(values) => joined(
            &values
                .iter()
                .map(|(n, d)| format!("{n}/{d}"))
                .collect::<Vec<_>>(),
        ),
        Value::Ascii(text) => text.split('\0').next().unwrap_or_default().to_owned(),
        other => panic!("unexpected value {other:?}"),
    }
}

/// Every entry the view holds — the preview IFD's included — is one exiv2 reads with the same
/// value, and none was unreadable. `PictureWizard` and `Preview` are compared through the array
/// and the sub-IFD exiv2 builds from them, above and below.
#[test]
fn every_entry_agrees_with_exiv2() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let stream = samsung_stream(order);
        let view = view(&stream);
        assert!(view.unreadable_tags().is_empty());
        assert_eq!(view.ifd().fields().len(), 30);
        for field in view.ifd().fields() {
            if matches!(field.tag, 0x0021 | PREVIEW) {
                continue;
            }
            let key = format!("Exif.Samsung2.0x{:04x}", field.tag);
            assert_eq!(
                exiv2(&stream, &key),
                as_exiv2(&field.value),
                "{key} {order:?}"
            );
        }
        let preview = view.preview().expect("a preview IFD");
        assert_eq!(preview.fields().len(), 2);
        for field in preview.fields() {
            let key = format!("Exif.SamsungPreview.0x{:04x}", field.tag);
            assert_eq!(
                exiv2(&stream, &key),
                as_exiv2(&field.value),
                "{key} {order:?}"
            );
        }
    }
}

/// Reading through the whole stream, as exiv2 does, yields the view the note's bytes alone give.
#[test]
fn the_stream_and_the_note_alone_give_the_same_view() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let stream = samsung_stream(order);
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, MakerNoteDialect::Samsung);
        let note_at = exif.maker_note_offset().expect("an offset");
        let read = SamsungMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)));
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte.
#[test]
fn an_unmodified_samsung_stream_round_trips_byte_identically() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let stream = samsung_stream(order);
        let exif = Exif::parse(&stream).expect("parse");
        let _ = view(&stream);
        let rewritten = ExifWriter::new()
            .with_marker(false)
            .write(&exif)
            .expect("write");
        assert_eq!(rewritten, stream);
    }
}
