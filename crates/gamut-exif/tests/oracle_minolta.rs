//! The Minolta `MakerNote` view against exiv2 (issue #988): the same TIFF stream decoded by
//! `MinoltaMakerNote` and by exiv2's `minoltamn_int.cpp`, compared tag by tag through `exif_get`.
//!
//! The note — a bare IFD at byte 0 in the outer byte order, offsets from the TIFF header — is
//! built here from exiv2's `Minolta` table and placed by gamut's own writer; exiv2 then has to find
//! it through `Make` and the Exif sub-IFD exactly as it does in a camera file. The corpus holds no
//! Minolta file, so the note is synthetic. Requires the `third_party/exiv2` +
//! `third_party/expat` submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, MakerNoteDialect, MinoltaMakerNote, SRational,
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

fn long(tag: u16, value: u32, order: ByteOrder) -> Entry {
    entry(tag, FieldType::Long, 1, order.pack_u32(value).to_vec())
}

fn srational(tag: u16, num: i32, den: i32, order: ByteOrder) -> Entry {
    let bytes = [num, den]
        .iter()
        .flat_map(|&v| order.pack_u32(u32::from_ne_bytes(v.to_ne_bytes())))
        .collect();
    entry(tag, FieldType::SRational, 1, bytes)
}

fn undefined(tag: u16, values: &[u8]) -> Entry {
    entry(tag, FieldType::Undefined, values.len(), values.to_vec())
}

/// `count` octets, each distinct from its neighbours and from the other arrays' (`seed` apart).
fn pattern(count: usize, seed: u8) -> Vec<u8> {
    (0..count)
        .map(|i| seed.wrapping_add(u8::try_from(i % 251).expect("small")))
        .collect()
}

/// The camera-settings arrays: `CameraSettingsStdOld`/`StdNew` four `LONG` elements each,
/// `CameraSettings7D` sixty-four `SHORT` elements and `CameraSettings5D` seventy-four, so the 7D's
/// signed elements `0x001e`/`0x003f` and the 5D's `0x0049` are all inside them.
fn camera_settings() -> [(u16, &'static str, usize, Vec<u8>); 4] {
    [
        (0x0001, "MinoltaCsOld", 4, pattern(16, 1)),
        (0x0003, "MinoltaCsNew", 4, pattern(16, 41)),
        (0x0004, "MinoltaCs7D", 2, pattern(128, 81)),
        (0x0114, "MinoltaCs5D", 2, pattern(148, 161)),
    ]
}

/// The twenty-seven typed tags of `references/exif/minolta/README.md`, plus the untyped `0x0103`,
/// with values a Minolta body could write, each distinct from the others.
fn entries(order: ByteOrder, note_at: u32) -> Vec<Entry> {
    let l = |tag, value| long(tag, value, order);
    let mut entries = vec![undefined(0x0000, b"MLT0")];
    let [old, new, seven_d, five_d] = camera_settings();
    entries.push(undefined(old.0, &old.3));
    entries.push(undefined(new.0, &new.3));
    entries.push(undefined(seven_d.0, &seven_d.3));
    entries.extend([
        undefined(0x0018, &[1, 2, 3, 4, 5]),
        undefined(0x0020, &[6, 7, 8, 9, 10, 11]),
        l(0x0040, 1_234_567),
        undefined(0x0081, &[0xFF, 0xD8, 0xFF, 0xD9]),
        // The thumbnail exiv2 locates from these two: the note's own first four bytes.
        l(0x0088, note_at),
        l(0x0089, 4),
        l(0x0100, 2),
        l(0x0101, 3),
        l(0x0102, 4),
        l(0x0103, 5),
        srational(0x0104, -2, 3, order),
        l(0x0105, 72),
        l(0x0107, 6),
        l(0x0109, 1),
        l(0x010a, 7),
        l(0x010b, 8),
        l(0x010c, 25_501),
        l(0x0111, 9),
        l(0x0112, 10),
        l(0x0113, 11),
    ]);
    entries.push(undefined(five_d.0, &five_d.3));
    entries.extend([
        l(0x0115, 12),
        undefined(0x0e00, b"PrintIM\x000300"),
        undefined(0x0f00, &[12, 13, 14, 15, 16]),
    ]);
    entries
}

/// A bare note: an IFD in `order` with a zero next-IFD pointer, then each out-of-line value,
/// addressed from the TIFF header with the note at `note_at`.
fn minolta_note(order: ByteOrder, note_at: u32) -> Vec<u8> {
    let entries = entries(order, note_at);
    let count = u16::try_from(entries.len()).expect("small");
    let mut note = order.pack_u16(count).to_vec();
    let mut data_at = 2 + 12 * u32::from(count) + 4;
    let mut data = Vec::new();
    for entry in &entries {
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

/// A bare TIFF stream in `outer` whose Exif sub-IFD carries a Minolta note under `make`, plus the
/// note's position in it.
///
/// The position is not known until the writer lays the stream out, so a placeholder of the note's
/// length is written first, and the real note is then set into the parsed model, whose pin keeps it
/// at that same position (issue #263).
fn minolta_stream(make: &str, outer: ByteOrder) -> (Vec<u8>, u64) {
    let writer = ExifWriter::new().with_marker(false);
    let mut exif = Exif::new(outer);
    exif.set_tag(ExifTag::Make, Value::Ascii(make.into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("DYNAX 7D".into()));
    let placeholder = vec![0; minolta_note(outer, 0).len()];
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(placeholder));
    let mut parsed = Exif::parse(&writer.write(&exif).expect("write")).expect("parse");
    let note_at = parsed.maker_note_offset().expect("an out-of-line note");
    let note = minolta_note(outer, u32::try_from(note_at).expect("small stream"));
    parsed.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    let stream = writer.write(&parsed).expect("write");
    let reparsed = Exif::parse(&stream).expect("parse");
    assert_eq!(reparsed.maker_note_offset(), Some(note_at), "the pin held");
    (stream, note_at)
}

/// Every stream the checks run on: both `Make` prefixes exiv2 routes, each in outer streams of
/// both byte orders.
fn streams() -> Vec<(String, Vec<u8>, u64)> {
    let mut streams = Vec::new();
    for make in ["KONICA MINOLTA", "Minolta Co., Ltd."] {
        for outer in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            let (stream, note_at) = minolta_stream(make, outer);
            streams.push((format!("{make} {outer:?}"), stream, note_at));
        }
    }
    streams
}

/// The view `MakerNote::minolta` builds from the parsed model.
fn view(stream: &[u8]) -> MinoltaMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.minolta(exif.byte_order(), at)
        .expect("reads")
        .expect("a Minolta note")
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

fn sr(value: Option<SRational>) -> Option<String> {
    value.map(|v| format!("{}/{}", v.num, v.den))
}

/// Each typed accessor but the camera-settings arrays, by the staked exiv2 name.
fn accessors(view: &MinoltaMakerNote) -> Vec<(&'static str, Option<String>)> {
    vec![
        ("Version", view.version().map(joined)),
        (
            "ImageStabilizationData",
            view.image_stabilization_data().map(joined),
        ),
        ("WBInfoA100", view.wb_info_a100().map(joined)),
        ("CompressedImageSize", number(view.compressed_image_size())),
        ("Thumbnail", view.thumbnail().map(joined)),
        ("ThumbnailOffset", number(view.thumbnail_offset())),
        ("ThumbnailLength", number(view.thumbnail_length())),
        ("SceneMode", number(view.scene_mode())),
        ("ColorMode", number(view.color_mode())),
        ("Quality", number(view.quality())),
        ("FlashExposureComp", sr(view.flash_exposure_comp())),
        ("Teleconverter", number(view.teleconverter())),
        ("ImageStabilization", number(view.image_stabilization())),
        ("RawAndJpgRecording", number(view.raw_and_jpg_recording())),
        ("ZoneMatching", number(view.zone_matching())),
        ("ColorTemperature", number(view.color_temperature())),
        ("LensID", number(view.lens_id())),
        (
            "ColorCompensationFilter",
            number(view.color_compensation_filter()),
        ),
        (
            "WhiteBalanceFineTune",
            number(view.white_balance_fine_tune()),
        ),
        (
            "ImageStabilizationA100",
            number(view.image_stabilization_a100()),
        ),
        ("WhiteBalance", number(view.white_balance())),
        ("PrintIM", view.print_im().map(joined)),
        ("CameraSettingsZ1", view.camera_settings_z1().map(joined)),
    ]
}

/// Each accessor against exiv2's key of the staked name, so the names in
/// `references/exif/minolta/README.md` are checked too.
#[test]
fn every_typed_accessor_agrees_with_exiv2() {
    for (label, stream, _) in streams() {
        let view = view(&stream);
        for (name, ours) in accessors(&view) {
            let key = format!("Exif.Minolta.{name}");
            assert_eq!(Some(exiv2(&stream, &key)), ours, "{key} {label}");
        }
    }
}

/// The signed elements of exiv2's 7D and 5D arrays (`tiffimage_int.cpp`'s `minoCs7Def` and
/// `minoCs5Def`), by group and element number.
const SIGNED: [(&str, u16); 3] = [
    ("MinoltaCs7D", 0x001e),
    ("MinoltaCs7D", 0x003f),
    ("MinoltaCs5D", 0x0049),
];

/// An element of a camera-settings array as exiv2 reports it: the big-endian `u32` or `u16` at
/// its slice, read signed where exiv2's definition says so.
fn element(group: &str, number: u16, slice: &[u8]) -> String {
    match slice {
        [a, b, c, d] => u32::from_be_bytes([*a, *b, *c, *d]).to_string(),
        [a, b] if SIGNED.contains(&(group, number)) => i16::from_be_bytes([*a, *b]).to_string(),
        [a, b] => u16::from_be_bytes([*a, *b]).to_string(),
        other => panic!("unexpected element {other:?}"),
    }
}

/// exiv2 reports no `Exif.Minolta.*` key for the four camera-settings arrays, only their
/// elements: each array the view returns is held to every element exiv2 splits it into.
#[test]
fn every_camera_settings_array_agrees_with_exiv2s_elements() {
    for (label, stream, _) in streams() {
        let view = view(&stream);
        let ours = [
            view.camera_settings_std_old(),
            view.camera_settings_std_new(),
            view.camera_settings_7d(),
            view.camera_settings_5d(),
        ];
        for ((tag, group, size, expected), ours) in camera_settings().into_iter().zip(ours) {
            let ours = ours.unwrap_or_else(|| panic!("{tag:#06x} {label}"));
            assert_eq!(ours, &expected[..], "{tag:#06x} {label}");
            assert!(
                exif_get(&stream, &format!("Exif.Minolta.0x{tag:04x}")).is_err(),
                "exiv2 splits {tag:#06x} {label}"
            );
            for (number, slice) in ours.chunks(size).enumerate() {
                let number = u16::try_from(number).expect("small");
                let key = format!("Exif.{group}.0x{number:04x}");
                assert_eq!(
                    exiv2(&stream, &key),
                    element(group, number, slice),
                    "{key} {label}"
                );
            }
        }
    }
}

/// A value as exiv2 writes it.
fn as_exiv2(value: &Value) -> String {
    match value {
        Value::Undefined(values) => joined(values),
        Value::Long(values) => joined(values),
        Value::SRational(values) => joined(
            &values
                .iter()
                .map(|(n, d)| format!("{n}/{d}"))
                .collect::<Vec<_>>(),
        ),
        other => panic!("unexpected value {other:?}"),
    }
}

/// Every entry the view holds that exiv2 does not split is one exiv2 reads with the same value,
/// and none was unreadable.
#[test]
fn every_entry_agrees_with_exiv2() {
    let split: Vec<u16> = camera_settings().iter().map(|array| array.0).collect();
    for (label, stream, _) in streams() {
        let view = view(&stream);
        assert!(view.unreadable_tags().is_empty(), "{label}");
        assert_eq!(view.ifd().fields().len(), 28, "{label}");
        for field in view.ifd().fields() {
            if split.contains(&field.tag) {
                continue;
            }
            let key = format!("Exif.Minolta.0x{:04x}", field.tag);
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
    for (label, stream, note_at) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, MakerNoteDialect::Minolta, "{label}");
        let read = MinoltaMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)), "{label}");
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte.
#[test]
fn an_unmodified_minolta_stream_round_trips_byte_identically() {
    for (label, stream, _) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let _ = view(&stream);
        let rewritten = ExifWriter::new()
            .with_marker(false)
            .write(&exif)
            .expect("write");
        assert_eq!(rewritten, stream, "{label}");
    }
}
