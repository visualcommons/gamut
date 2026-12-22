//! The Panasonic `MakerNote` view against exiv2 (issue #983): the same TIFF stream decoded by
//! `PanasonicMakerNote` and by exiv2's `panasonicmn_int.cpp`, compared tag by tag through
//! `exif_get`.
//!
//! The note — `Panasonic\0\0\0`, then an IFD with no next-IFD pointer whose value offsets count
//! from the TIFF header, as a Lumix body writes it — is built here and placed by gamut's own
//! writer; exiv2 then has to find it through `Make` and the Exif sub-IFD exactly as it does in a
//! camera file. The corpus holds no Panasonic file, so the note is synthetic. Requires the
//! `third_party/exiv2` + `third_party/expat` submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, MakerNoteDialect, PanasonicMakerNote, Value,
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

fn short(tag: u16, value: u16, order: ByteOrder) -> Entry {
    entry(tag, FieldType::Short, 1, order.pack_u16(value).to_vec())
}

fn sshort(tag: u16, value: i16, order: ByteOrder) -> Entry {
    let bytes = order.pack_u16(value.cast_unsigned()).to_vec();
    entry(tag, FieldType::SShort, 1, bytes)
}

fn long(tag: u16, value: u32, order: ByteOrder) -> Entry {
    entry(tag, FieldType::Long, 1, order.pack_u32(value).to_vec())
}

fn bytes(tag: u16, values: &[u8]) -> Entry {
    entry(tag, FieldType::Byte, values.len(), values.to_vec())
}

fn undefined(tag: u16, values: &[u8]) -> Entry {
    entry(tag, FieldType::Undefined, values.len(), values.to_vec())
}

fn ascii(tag: u16, text: &[u8]) -> Entry {
    entry(tag, FieldType::Ascii, text.len(), text.to_vec())
}

/// The twenty-four typed tags of `references/exif/panasonic/README.md`, with values a Lumix body
/// could write (negative where the type is signed, so a sign error is visible).
fn entries(order: ByteOrder) -> Vec<Entry> {
    vec![
        short(0x0001, 2, order),
        undefined(0x0002, &[0, 1, 0, 2]),
        short(0x0003, 3, order),
        short(0x0007, 4, order),
        bytes(0x000f, &[16, 1]),
        short(0x001a, 5, order),
        short(0x001c, 6, order),
        short(0x001f, 7, order),
        sshort(0x0023, -3, order),
        sshort(0x0024, -6, order),
        undefined(0x0025, b"F541908190127\0\0\0"),
        short(0x0028, 8, order),
        long(0x0029, 123_456, order),
        long(0x002b, 9, order),
        short(0x002c, 10, order),
        short(0x002d, 11, order),
        short(0x0030, 12, order),
        short(0x0044, 5_200, order),
        long(0x004b, 5_184, order),
        long(0x004c, 3_888, order),
        ascii(0x0051, b"LUMIX G VARIO 12-60/F3.5-5.6\0"),
        ascii(0x0052, b"XA1234567\0"),
        short(0x0089, 13, order),
        undefined(0x8000, b"0130"),
    ]
}

/// The note's 12-byte header.
const HEADER: &[u8] = b"Panasonic\0\0\0";

/// A Panasonic note as a body writes it: the header, an IFD that ends at its last entry, and
/// every out-of-line value after it, addressed from the TIFF header with the note standing at
/// `note_at`.
fn panasonic_note(order: ByteOrder, note_at: u32) -> Vec<u8> {
    let entries = entries(order);
    let count = u16::try_from(entries.len()).expect("small");
    let header = u32::try_from(HEADER.len()).expect("small");
    let mut data_at = header + 2 + 12 * u32::from(count);
    let mut note = HEADER.to_vec();
    note.extend_from_slice(&order.pack_u16(count));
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
    note.extend_from_slice(&data);
    note
}

/// A bare TIFF stream whose Exif sub-IFD carries the Panasonic note, plus the note's position in
/// it.
///
/// The position is not known until the writer lays the stream out, so a placeholder of the note's
/// length is written first, and the real note is then set into the parsed model, whose pin keeps it
/// at that same position (issue #263).
fn panasonic_stream(order: ByteOrder) -> (Vec<u8>, u64) {
    let writer = ExifWriter::new().with_marker(false);
    let mut exif = Exif::new(order);
    exif.set_tag(ExifTag::Make, Value::Ascii("Panasonic".into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("DC-G9".into()));
    let placeholder = vec![0; panasonic_note(order, 0).len()];
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(placeholder));
    let mut parsed = Exif::parse(&writer.write(&exif).expect("write")).expect("parse");
    let note_at = parsed.maker_note_offset().expect("an out-of-line note");
    let note = panasonic_note(order, u32::try_from(note_at).expect("small stream"));
    parsed.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    let stream = writer.write(&parsed).expect("write");
    let reparsed = Exif::parse(&stream).expect("parse");
    assert_eq!(reparsed.maker_note_offset(), Some(note_at), "the pin held");
    (stream, note_at)
}

/// The view `MakerNote::panasonic` builds from the parsed model.
fn view(stream: &[u8]) -> PanasonicMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.panasonic(exif.byte_order(), at)
        .expect("reads")
        .expect("a Panasonic note")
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

/// Each accessor against exiv2's key of the staked name, so the names in
/// `references/exif/panasonic/README.md` are checked too.
#[test]
fn every_typed_accessor_agrees_with_exiv2() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let (stream, _) = panasonic_stream(order);
        let view = view(&stream);
        let number = |n: Option<u32>| n.map(|n| n.to_string());
        let ours = [
            ("Quality", number(view.quality().map(u32::from))),
            ("FirmwareVersion", view.firmware_version().map(joined)),
            ("WhiteBalance", number(view.white_balance().map(u32::from))),
            ("FocusMode", number(view.focus_mode().map(u32::from))),
            ("AFMode", view.af_mode().map(joined)),
            (
                "ImageStabilization",
                number(view.image_stabilization().map(u32::from)),
            ),
            ("Macro", number(view.macro_mode().map(u32::from))),
            ("ShootingMode", number(view.shooting_mode().map(u32::from))),
            (
                "WhiteBalanceBias",
                view.white_balance_bias().map(|n| n.to_string()),
            ),
            ("FlashBias", view.flash_bias().map(|n| n.to_string())),
            (
                "InternalSerialNumber",
                view.internal_serial_number().map(joined),
            ),
            ("ColorEffect", number(view.color_effect().map(u32::from))),
            ("TimeSincePowerOn", number(view.time_since_power_on())),
            ("SequenceNumber", number(view.sequence_number())),
            ("Contrast", number(view.contrast().map(u32::from))),
            (
                "NoiseReduction",
                number(view.noise_reduction().map(u32::from)),
            ),
            ("Rotation", number(view.rotation().map(u32::from))),
            (
                "ColorTempKelvin",
                number(view.color_temp_kelvin().map(u32::from)),
            ),
            ("ImageWidth", number(view.image_width())),
            ("ImageHeight", number(view.image_height())),
            ("LensType", view.lens_type().map(str::to_owned)),
            (
                "LensSerialNumber",
                view.lens_serial_number().map(str::to_owned),
            ),
            ("PhotoStyle", number(view.photo_style().map(u32::from))),
            ("MakerNoteVersion", view.maker_note_version().map(joined)),
        ];
        for (name, ours) in ours {
            let key = format!("Exif.Panasonic.{name}");
            assert_eq!(Some(exiv2(&stream, &key)), ours, "{key} {order:?}");
        }
    }
}

/// Every entry the view holds is one exiv2 reads with the same value, and none was unreadable.
#[test]
fn every_entry_agrees_with_exiv2() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let (stream, _) = panasonic_stream(order);
        let view = view(&stream);
        assert!(view.unreadable_tags().is_empty());
        assert_eq!(view.ifd().fields().len(), 24);
        for field in view.ifd().fields() {
            let ours = match &field.value {
                Value::Byte(values) | Value::Undefined(values) => joined(values),
                Value::Short(values) => joined(values),
                Value::SShort(values) => joined(values),
                Value::Long(values) => joined(values),
                Value::Ascii(text) => text.split('\0').next().unwrap_or_default().to_owned(),
                other => panic!("unexpected value {other:?}"),
            };
            let key = format!("Exif.Panasonic.0x{:04x}", field.tag);
            assert_eq!(exiv2(&stream, &key), ours, "{key} {order:?}");
        }
    }
}

/// Reading through the whole stream, as exiv2 does, yields the view the note's bytes alone give.
#[test]
fn the_stream_and_the_note_alone_give_the_same_view() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let (stream, note_at) = panasonic_stream(order);
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, MakerNoteDialect::Panasonic);
        let read = PanasonicMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)));
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte.
#[test]
fn an_unmodified_panasonic_stream_round_trips_byte_identically() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let (stream, _) = panasonic_stream(order);
        let exif = Exif::parse(&stream).expect("parse");
        let _ = view(&stream);
        let rewritten = ExifWriter::new()
            .with_marker(false)
            .write(&exif)
            .expect("write");
        assert_eq!(rewritten, stream);
    }
}
