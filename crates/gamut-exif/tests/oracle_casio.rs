//! The Casio `MakerNote` view against exiv2 (issue #987): the same TIFF stream decoded by
//! `CasioMakerNote` and by exiv2's `casiomn_int.cpp`, compared tag by tag through `exif_get`.
//!
//! Both dialects are built here — a type 1 note (a bare IFD at byte 0 in the outer byte order)
//! and a type 2 note (`QVC\0\0\0`, its IFD at byte 6, big-endian), each with offsets from the TIFF
//! header — and placed by gamut's own writer; exiv2 then has to find the note through `Make` and
//! the Exif sub-IFD exactly as it does in a camera file. The corpus holds no Casio file, so the
//! notes are synthetic. Requires the `third_party/exiv2` + `third_party/expat` submodules and a
//! C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, CasioMakerNote, Exif, ExifTag, ExifWriter, FieldType, MakerNoteDialect, Rational,
    Value,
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

fn long(tag: u16, value: u32, order: ByteOrder) -> Entry {
    entry(tag, FieldType::Long, 1, order.pack_u32(value).to_vec())
}

fn rational(tag: u16, num: u32, den: u32, order: ByteOrder) -> Entry {
    let bytes = [order.pack_u32(num), order.pack_u32(den)].concat();
    entry(tag, FieldType::Rational, 1, bytes)
}

fn octets(tag: u16, ty: FieldType, values: &[u8]) -> Entry {
    entry(tag, ty, values.len(), values.to_vec())
}

fn ascii(tag: u16, text: &[u8]) -> Entry {
    octets(tag, FieldType::Ascii, text)
}

/// The twenty typed tags of the type 1 table in `references/exif/casio/README.md`, with values a
/// Casio body could write, each distinct from the others.
fn type1_entries(order: ByteOrder) -> Vec<Entry> {
    let s = |tag, value| shorts(tag, &[value], order);
    vec![
        s(0x0001, 2),
        s(0x0002, 3),
        s(0x0003, 4),
        s(0x0004, 5),
        s(0x0005, 11),
        long(0x0006, 1_234_567, order),
        s(0x0007, 6),
        long(0x000a, 0x1_3333, order),
        s(0x000b, 16),
        s(0x000c, 17),
        s(0x000d, 18),
        s(0x0014, 100),
        ascii(0x0015, b"0012260911\0"),
        s(0x0016, 19),
        s(0x0017, 20),
        s(0x0018, 21),
        s(0x0019, 22),
        s(0x0020, 125),
        octets(0x0e00, FieldType::Undefined, b"PrintIM\x000300"),
    ]
}

/// The forty-nine typed tags of the type 2 table, likewise; `ArtModeParameters` as the `BYTE`
/// array ExifTool records, the other octet tags as `UNDEFINED`.
fn type2_entries() -> Vec<Entry> {
    let order = ByteOrder::BigEndian;
    let s = |tag, value| shorts(tag, &[value], order);
    vec![
        shorts(0x0002, &[640, 480], order),
        long(0x0003, 20_001, order),
        long(0x0004, 20_002, order),
        s(0x0008, 201),
        s(0x0009, 202),
        s(0x000d, 203),
        s(0x0014, 204),
        s(0x0019, 205),
        rational(0x001d, 63, 10, order),
        s(0x001f, 206),
        s(0x0020, 207),
        s(0x0021, 208),
        octets(0x0e00, FieldType::Undefined, b"PrintIM\x000250"),
        octets(0x2000, FieldType::Undefined, &[0xFF, 0xD8, 0xFF, 0xD9]),
        ascii(0x2001, b"0703150800\0"),
        shorts(0x2011, &[209, 210], order),
        s(0x2012, 211),
        shorts(0x2021, &[1, 2, 3, 4], order),
        long(0x2022, 2_345_678, order),
        s(0x2034, 212),
        octets(0x2076, FieldType::Byte, &[5, 6, 7]),
        octets(0x2089, FieldType::Undefined, &[8, 9, 10, 11, 12]),
        octets(0x211c, FieldType::Byte, &[13]),
        s(0x3000, 213),
        s(0x3001, 214),
        s(0x3002, 215),
        s(0x3003, 216),
        ascii(0x3006, b"Tokyo\0"),
        s(0x3007, 217),
        s(0x3008, 218),
        s(0x3009, 219),
        octets(0x3011, FieldType::Undefined, &[14, 15]),
        octets(0x3012, FieldType::Undefined, &[16, 17]),
        octets(0x3013, FieldType::Undefined, &[18, 19]),
        s(0x3014, 220),
        s(0x3015, 221),
        s(0x3016, 222),
        s(0x3017, 223),
        s(0x301b, 224),
        s(0x301c, 225),
        s(0x3020, 226),
        s(0x302a, 227),
        s(0x302b, 228),
        s(0x3030, 229),
        s(0x3031, 230),
        s(0x3103, 231),
        octets(0x310b, FieldType::Byte, &[20, 21, 22]),
        shorts(0x4001, &[232, 233], order),
        s(0x4003, 234),
    ]
}

/// A note: `header`, then an IFD in `order` with a zero next-IFD pointer, then each out-of-line
/// value, addressed from the TIFF header with the note at `note_at`.
fn casio_note(header: &[u8], entries: &[Entry], order: ByteOrder, note_at: u32) -> Vec<u8> {
    let count = u16::try_from(entries.len()).expect("small");
    let mut note = header.to_vec();
    let header_len = u32::try_from(note.len()).expect("small");
    let mut data_at = header_len + 2 + 12 * u32::from(count) + 4;
    note.extend_from_slice(&order.pack_u16(count));
    let mut data = Vec::new();
    for entry in entries {
        note.extend_from_slice(&order.pack_u16(entry.tag));
        note.extend_from_slice(&order.pack_u16(entry.ty.code()));
        note.extend_from_slice(&order.pack_u32(entry.count));
        if entry.bytes.len() <= 4 {
            let mut word = entry.bytes.clone();
            word.resize(4, 0);
            note.extend_from_slice(&word);
        } else {
            note.extend_from_slice(&order.pack_u32(note_at + data_at));
            data.extend_from_slice(&entry.bytes);
            data_at += u32::try_from(entry.bytes.len()).expect("small");
        }
    }
    note.extend_from_slice(&[0; 4]);
    note.extend_from_slice(&data);
    note
}

/// The note of `dialect` for an outer stream in `outer`, with the note at `note_at`.
fn note_of(dialect: MakerNoteDialect, outer: ByteOrder, note_at: u32) -> Vec<u8> {
    if dialect == MakerNoteDialect::Casio1 {
        casio_note(&[], &type1_entries(outer), outer, note_at)
    } else {
        casio_note(
            b"QVC\0\0\0",
            &type2_entries(),
            ByteOrder::BigEndian,
            note_at,
        )
    }
}

/// A bare TIFF stream in `outer` whose Exif sub-IFD carries a Casio note of `dialect`, plus the
/// note's position in it.
///
/// The position is not known until the writer lays the stream out, so a placeholder of the note's
/// length is written first, and the real note is then set into the parsed model, whose pin keeps it
/// at that same position (issue #263).
fn casio_stream(dialect: MakerNoteDialect, outer: ByteOrder) -> (Vec<u8>, u64) {
    let writer = ExifWriter::new().with_marker(false);
    let mut exif = Exif::new(outer);
    exif.set_tag(
        ExifTag::Make,
        Value::Ascii("CASIO COMPUTER CO.,LTD.".into()),
    );
    exif.set_tag(ExifTag::Model, Value::Ascii("EX-Z750".into()));
    let placeholder = vec![0; note_of(dialect, outer, 0).len()];
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(placeholder));
    let mut parsed = Exif::parse(&writer.write(&exif).expect("write")).expect("parse");
    let note_at = parsed.maker_note_offset().expect("an out-of-line note");
    let note = note_of(
        dialect,
        outer,
        u32::try_from(note_at).expect("small stream"),
    );
    parsed.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    let stream = writer.write(&parsed).expect("write");
    let reparsed = Exif::parse(&stream).expect("parse");
    assert_eq!(reparsed.maker_note_offset(), Some(note_at), "the pin held");
    (stream, note_at)
}

/// Every stream the checks run on: both dialects, each in outer streams of both byte orders.
fn streams() -> Vec<(String, MakerNoteDialect, Vec<u8>, u64)> {
    let mut streams = Vec::new();
    for dialect in [MakerNoteDialect::Casio1, MakerNoteDialect::Casio2] {
        for outer in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            let (stream, note_at) = casio_stream(dialect, outer);
            streams.push((format!("{dialect:?} {outer:?}"), dialect, stream, note_at));
        }
    }
    streams
}

/// The view `MakerNote::casio` builds from the parsed model.
fn view(stream: &[u8]) -> CasioMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.casio(exif.byte_order(), at)
        .expect("reads")
        .expect("a Casio note")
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

fn owned(value: Option<&str>) -> Option<String> {
    value.map(str::to_owned)
}

/// Each type 1 accessor, by the staked exiv2 name.
fn type1_accessors(view: &CasioMakerNote) -> Vec<(&'static str, Option<String>)> {
    let t = view.casio1().expect("type 1 tags");
    vec![
        ("RecodingMode", number(t.recording_mode())),
        ("Quality", number(t.quality())),
        ("FocusMode", number(t.focus_mode())),
        ("FlashMode", number(t.flash_mode())),
        ("FlashIntensity", number(t.flash_intensity())),
        ("ObjectDistance", number(t.object_distance())),
        ("WhiteBalance", number(t.white_balance())),
        ("DigitalZoom", number(t.digital_zoom())),
        ("Sharpness", number(t.sharpness())),
        ("Contrast", number(t.contrast())),
        ("Saturation", number(t.saturation())),
        ("ISO", number(t.iso())),
        ("FirmwareDate", owned(t.firmware_date())),
        ("Enhancement", number(t.enhancement())),
        ("ColorFilter", number(t.color_filter())),
        ("AFPoint", number(t.af_point())),
        ("FlashIntensity2", number(t.flash_intensity2())),
        ("CCDSensitivity", number(t.ccd_sensitivity())),
        ("PrintIM", t.print_im().map(joined)),
    ]
}

/// Each type 2 accessor, by the staked exiv2 name.
fn type2_accessors(view: &CasioMakerNote) -> Vec<(&'static str, Option<String>)> {
    let t = view.casio2().expect("type 2 tags");
    vec![
        ("PreviewImageSize", t.preview_image_size().map(joined)),
        ("PreviewImageLength", number(t.preview_image_length())),
        ("PreviewImageStart", number(t.preview_image_start())),
        ("QualityMode", number(t.quality_mode())),
        ("ImageSize", number(t.image_size())),
        ("FocusMode", number(t.focus_mode())),
        ("ISOSpeed", number(t.iso_speed())),
        ("WhiteBalance", number(t.white_balance())),
        ("FocalLength", r(t.focal_length())),
        ("Saturation", number(t.saturation())),
        ("Contrast", number(t.contrast())),
        ("Sharpness", number(t.sharpness())),
        ("PrintIM", t.print_im().map(joined)),
        ("PreviewImage", t.preview_image().map(joined)),
        ("FirmwareDate", owned(t.firmware_date())),
        ("WhiteBalanceBias", t.white_balance_bias().map(joined)),
        ("WhiteBalance2", number(t.white_balance2())),
        ("AFPointPosition", t.af_point_position().map(joined)),
        ("ObjectDistance", number(t.object_distance())),
        ("FlashDistance", number(t.flash_distance())),
        ("SpecialEffectMode", t.special_effect_mode().map(joined)),
        ("FaceInfo", t.face_info().map(joined)),
        ("FacesDetected", number(t.faces_detected())),
        ("RecordMode", number(t.record_mode())),
        ("ReleaseMode", number(t.release_mode())),
        ("Quality", number(t.quality())),
        ("FocusMode2", number(t.focus_mode2())),
        ("HometownCity", owned(t.hometown_city())),
        ("BestShotMode", number(t.best_shot_mode())),
        ("AutoISO", number(t.auto_iso())),
        ("AFMode", number(t.af_mode())),
        ("Sharpness2", t.sharpness2().map(joined)),
        ("Contrast2", t.contrast2().map(joined)),
        ("Saturation2", t.saturation2().map(joined)),
        ("ISO", number(t.iso())),
        ("ColorMode", number(t.color_mode())),
        ("Enhancement", number(t.enhancement())),
        ("ColorFilter", number(t.color_filter())),
        ("ArtMode", number(t.art_mode())),
        ("SequenceNumber", number(t.sequence_number())),
        ("ImageStabilization", number(t.image_stabilization())),
        ("LightingMode", number(t.lighting_mode())),
        ("PortraitRefiner", number(t.portrait_refiner())),
        ("SpecialEffectLevel", number(t.special_effect_level())),
        ("SpecialEffectSetting", number(t.special_effect_setting())),
        ("DriveMode", number(t.drive_mode())),
        ("ArtModeParameters", t.art_mode_parameters().map(joined)),
        ("CaptureFrameRate", t.capture_frame_rate().map(joined)),
        ("VideoQuality", number(t.video_quality())),
    ]
}

/// exiv2's group for `dialect`.
fn group(dialect: MakerNoteDialect) -> &'static str {
    if dialect == MakerNoteDialect::Casio1 {
        "Casio"
    } else {
        "Casio2"
    }
}

/// Each accessor against exiv2's key of the staked name, so the names in
/// `references/exif/casio/README.md` are checked too.
#[test]
fn every_typed_accessor_agrees_with_exiv2() {
    for (label, dialect, stream, _) in streams() {
        let view = view(&stream);
        assert_eq!(view.dialect(), dialect, "{label}");
        let ours = if dialect == MakerNoteDialect::Casio1 {
            type1_accessors(&view)
        } else {
            type2_accessors(&view)
        };
        for (name, ours) in ours {
            let key = format!("Exif.{}.{name}", group(dialect));
            assert_eq!(Some(exiv2(&stream, &key)), ours, "{key} {label}");
        }
    }
}

/// A value as exiv2 writes it.
fn as_exiv2(value: &Value) -> String {
    match value {
        Value::Byte(values) | Value::Undefined(values) => joined(values),
        Value::Short(values) => joined(values),
        Value::Long(values) => joined(values),
        Value::Rational(values) => joined(
            &values
                .iter()
                .map(|(n, d)| format!("{n}/{d}"))
                .collect::<Vec<_>>(),
        ),
        Value::Ascii(text) => text.split('\0').next().unwrap_or_default().to_owned(),
        other => panic!("unexpected value {other:?}"),
    }
}

/// Every entry the view holds is one exiv2 reads with the same value, and none was unreadable.
#[test]
fn every_entry_agrees_with_exiv2() {
    for (label, dialect, stream, _) in streams() {
        let view = view(&stream);
        assert!(view.unreadable_tags().is_empty(), "{label}");
        let expected = if dialect == MakerNoteDialect::Casio1 {
            19
        } else {
            49
        };
        assert_eq!(view.ifd().fields().len(), expected, "{label}");
        for field in view.ifd().fields() {
            let key = format!("Exif.{}.0x{:04x}", group(dialect), field.tag);
            assert_eq!(
                exiv2(&stream, &key),
                as_exiv2(&field.value),
                "{key} {label}"
            );
        }
    }
}

/// Reading through the whole stream, as exiv2 does, yields the view the note's bytes alone give.
#[test]
fn the_stream_and_the_note_alone_give_the_same_view() {
    for (label, dialect, stream, note_at) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, dialect, "{label}");
        let read = CasioMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)), "{label}");
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte.
#[test]
fn an_unmodified_casio_stream_round_trips_byte_identically() {
    for (label, _, stream, _) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let _ = view(&stream);
        let rewritten = ExifWriter::new()
            .with_marker(false)
            .write(&exif)
            .expect("write");
        assert_eq!(rewritten, stream, "{label}");
    }
}
