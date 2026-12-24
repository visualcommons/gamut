//! The Pentax `MakerNote` view against exiv2 (issue #984): the same TIFF stream decoded by
//! `PentaxMakerNote` and by exiv2's `pentaxmn_int.cpp`, compared tag by tag through `exif_get`.
//!
//! The note — `AOC\0` with its IFD at byte 6 and offsets from the TIFF header, or `PENTAX \0` with
//! its IFD at byte 10 and offsets from the note's start — is built here and placed by gamut's own
//! writer; exiv2 then has to find it through `Make` and the Exif sub-IFD exactly as it does in a
//! camera file. Each note's byte-order mark agrees with the outer stream, because exiv2 ignores
//! the mark (`references/exif/README.md`). No corpus file carries a Pentax-format note in `0x927C`,
//! so the note is synthetic. A `PENTAX \0` note placed as an in-camera DNG's whole `DNGPrivateData`
//! (issue #1306) is held to exiv2's `PentaxDng` group the same way; the corpus's own such note, in
//! its Pentax K-50 DNG, is held to exiv2 by `tooling/gamut-dng-real-conformance`. Requires the
//! `third_party/exiv2` + `third_party/expat` submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, IfdKind, MakerNoteDialect, PentaxMakerNote,
    Value,
};

/// `DNGPrivateData` (DNG 1.7.1 Chapter 4), the 0th-IFD tag an in-camera DNG's note fills.
const DNG_PRIVATE_DATA: u16 = 0xc634;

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

fn long(tag: u16, value: u32, order: ByteOrder) -> Entry {
    entry(tag, FieldType::Long, 1, order.pack_u32(value).to_vec())
}

fn slong(tag: u16, value: i32, order: ByteOrder) -> Entry {
    let bytes = order.pack_u32(value.cast_unsigned()).to_vec();
    entry(tag, FieldType::SLong, 1, bytes)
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

/// The twenty-nine typed tags of `references/exif/pentax/README.md`, with values a Pentax body
/// could write, each integer code in the width the bodies use (`SHORT` or `LONG`) rather than
/// exiv2's table type. `SerialNumber` is longer than four bytes, so it lies out of line and its
/// offset is exercised. Under `header`'s `PENTAX \0` dialect `AFPoint` and `ExposureCompensation`
/// take the shapes a Pentax K-50 writes (issue #1333), `SHORT[2]` and `SSHORT`; under `AOC\0` the
/// single `SHORT`.
fn entries(header: Header, order: ByteOrder) -> Vec<Entry> {
    let (af_point, exposure_compensation) = match header {
        Header::Aoc => (short(0x000e, 65_534, order), short(0x0016, 47, order)),
        Header::PentaxDng => {
            let pair = [order.pack_u16(65_535), order.pack_u16(0)].concat();
            let signed = order.pack_u16(57i16.cast_unsigned()).to_vec();
            (
                entry(0x000e, FieldType::Short, 2, pair),
                entry(0x0016, FieldType::SShort, 1, signed),
            )
        }
    };
    vec![
        bytes(0x0000, &[3, 0, 0, 0]),
        short(0x0001, 1, order),
        long(0x0005, 0x12_cd2, order),
        undefined(0x0006, &[0x07, 0xe8, 5, 17]),
        undefined(0x0007, &[13, 45, 9]),
        short(0x0008, 2, order),
        short(0x0009, 3, order),
        short(0x000d, 16, order),
        af_point,
        long(0x0012, 400, order),
        short(0x0013, 56, order),
        short(0x0014, 17, order),
        exposure_compensation,
        short(0x0017, 4, order),
        short(0x0019, 5, order),
        short(0x001a, 6, order),
        long(0x001d, 3_500, order),
        short(0x001f, 7, order),
        short(0x0020, 8, order),
        short(0x0021, 9, order),
        long(0x0029, 1_234, order),
        short(0x0037, 10, order),
        bytes(0x003f, &[8, 18]),
        // −10 °C, stored as an unsigned `BYTE` as exiv2 relabels it.
        bytes(0x0047, &[0xf6]),
        slong(0x004d, -6, order),
        short(0x004f, 11, order),
        short(0x0050, 5_500, order),
        undefined(0x005d, &[0x5a, 0xa5, 0x0f, 0xf0]),
        ascii(0x0229, b"4567890\0\0\0\0\0"),
    ]
}

/// The two Pentax header dialects, as the note's leading bytes.
#[derive(Clone, Copy, Debug)]
enum Header {
    /// `AOC\0` + mark: IFD at byte 6, offsets from the TIFF header.
    Aoc,
    /// `PENTAX \0` + mark: IFD at byte 10, offsets from the note's start.
    PentaxDng,
}

impl Header {
    fn bytes(self, order: ByteOrder) -> Vec<u8> {
        let signature: &[u8] = match self {
            Header::Aoc => b"AOC\0",
            Header::PentaxDng => b"PENTAX \0",
        };
        let mark: &[u8] = match order {
            ByteOrder::LittleEndian => b"II",
            ByteOrder::BigEndian => b"MM",
        };
        [signature, mark].concat()
    }

    /// What a value's position within the note is offset by: `note_at` where offsets count from
    /// the TIFF header, nothing where they count from the note's own start.
    fn base(self, note_at: u32) -> u32 {
        match self {
            Header::Aoc => note_at,
            Header::PentaxDng => 0,
        }
    }

    fn dialect(self) -> MakerNoteDialect {
        match self {
            Header::Aoc => MakerNoteDialect::Pentax,
            Header::PentaxDng => MakerNoteDialect::PentaxDng,
        }
    }
}

/// A Pentax note as a body writes it: the header, an IFD with a zero next-IFD pointer, and every
/// out-of-line value after it, addressed from the dialect's base with the note at `note_at`.
fn pentax_note(header: Header, order: ByteOrder, note_at: u32) -> Vec<u8> {
    let entries = entries(header, order);
    let count = u16::try_from(entries.len()).expect("small");
    let mut note = header.bytes(order);
    let header_len = u32::try_from(note.len()).expect("small");
    let mut data_at = header_len + 2 + 12 * u32::from(count) + 4;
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
            note.extend_from_slice(&order.pack_u32(header.base(note_at) + data_at));
            data.extend_from_slice(&entry.bytes);
            data_at += u32::try_from(entry.bytes.len()).expect("small");
        }
    }
    note.extend_from_slice(&[0; 4]);
    note.extend_from_slice(&data);
    note
}

/// A bare TIFF stream whose Exif sub-IFD carries the Pentax note under `make`, plus the note's
/// position in it.
///
/// The position is not known until the writer lays the stream out, so a placeholder of the note's
/// length is written first, and the real note is then set into the parsed model, whose pin keeps it
/// at that same position (issue #263).
fn pentax_stream(header: Header, order: ByteOrder, make: &str) -> (Vec<u8>, u64) {
    let writer = ExifWriter::new().with_marker(false);
    let mut exif = Exif::new(order);
    exif.set_tag(ExifTag::Make, Value::Ascii(make.into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("K-3 Mark III".into()));
    let placeholder = vec![0; pentax_note(header, order, 0).len()];
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(placeholder));
    let mut parsed = Exif::parse(&writer.write(&exif).expect("write")).expect("parse");
    let note_at = parsed.maker_note_offset().expect("an out-of-line note");
    let note = pentax_note(header, order, u32::try_from(note_at).expect("small stream"));
    parsed.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    let stream = writer.write(&parsed).expect("write");
    let reparsed = Exif::parse(&stream).expect("parse");
    assert_eq!(reparsed.maker_note_offset(), Some(note_at), "the pin held");
    (stream, note_at)
}

/// Every stream the checks run on: both dialects, both outer byte orders, under a Pentax and a
/// Ricoh `Make` (exiv2 registers both with the same reader).
fn streams() -> Vec<(String, Header, Vec<u8>, u64)> {
    let mut streams = Vec::new();
    for header in [Header::Aoc, Header::PentaxDng] {
        for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            for make in ["PENTAX", "RICOH IMAGING COMPANY, LTD."] {
                let (stream, note_at) = pentax_stream(header, order, make);
                let label = format!("{header:?} {order:?} {make}");
                streams.push((label, header, stream, note_at));
            }
        }
    }
    streams
}

/// The view `MakerNote::pentax` builds from the parsed model.
fn view(stream: &[u8]) -> PentaxMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.pentax(exif.byte_order(), at)
        .expect("reads")
        .expect("a Pentax note")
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

/// Each typed accessor's value as exiv2 writes it, beside the staked name of its key.
fn typed(view: &PentaxMakerNote) -> [(&'static str, Option<String>); 29] {
    let number = |n: Option<u32>| n.map(|n| n.to_string());
    [
        ("Version", view.version().map(joined)),
        ("Mode", number(view.mode())),
        ("ModelID", number(view.model_id())),
        ("Date", view.date().map(joined)),
        ("Time", view.time().map(joined)),
        ("Quality", number(view.quality())),
        ("Size", number(view.size())),
        ("Focus", number(view.focus())),
        ("AFPoint", number(view.af_point())),
        ("ExposureTime", number(view.exposure_time())),
        ("FNumber", number(view.f_number())),
        ("ISO", number(view.iso())),
        ("ExposureCompensation", number(view.exposure_compensation())),
        ("MeteringMode", number(view.metering_mode())),
        ("WhiteBalance", number(view.white_balance())),
        ("WhiteBalanceMode", number(view.white_balance_mode())),
        ("FocalLength", number(view.focal_length())),
        ("Saturation", number(view.saturation())),
        ("Contrast", number(view.contrast())),
        ("Sharpness", number(view.sharpness())),
        ("FrameNumber", number(view.frame_number())),
        ("ColorSpace", number(view.color_space())),
        ("LensType", view.lens_type().map(joined)),
        // exiv2 keeps every 8-bit value as an unsigned byte, so its `exif_get` reports the
        // stored byte; the view's sign is held by the unit tests and checked here as the byte.
        (
            "Temperature",
            view.temperature().map(|n| n.cast_unsigned().to_string()),
        ),
        (
            "FlashExposureCompensation",
            view.flash_exposure_compensation().map(|n| n.to_string()),
        ),
        ("ImageTone", number(view.image_tone())),
        ("ColorTemperature", number(view.color_temperature())),
        ("ShutterCount", view.shutter_count().map(joined)),
        ("SerialNumber", view.serial_number().map(str::to_owned)),
    ]
}

/// The typed accessors that return the first of the entry's values, the one exiv2 prints, where
/// its `exif_get` reports them all (issue #1333).
const FIRST_VALUE: [&str; 2] = ["AFPoint", "ExposureCompensation"];

/// Asserts each typed accessor of `view` against exiv2's key of the staked name in `group`, so
/// the names in `references/exif/pentax/README.md` are checked too.
fn assert_typed_agree(view: &PentaxMakerNote, stream: &[u8], group: &str, label: &str) {
    for (name, ours) in typed(view) {
        let key = format!("Exif.{group}.{name}");
        let mut theirs = exiv2(stream, &key);
        if FIRST_VALUE.contains(&name) {
            theirs = theirs.split(' ').next().unwrap_or_default().to_owned();
        }
        assert_eq!(Some(theirs), ours, "{key} {label}");
    }
}

/// Asserts that every entry `view` holds is one exiv2 reads in `group` with the same value, and
/// that none was unreadable.
fn assert_entries_agree(view: &PentaxMakerNote, stream: &[u8], group: &str, label: &str) {
    assert!(view.unreadable_tags().is_empty(), "{label}");
    assert_eq!(view.ifd().fields().len(), 29, "{label}");
    for field in view.ifd().fields() {
        let ours = match &field.value {
            Value::Byte(values) | Value::Undefined(values) => joined(values),
            Value::Short(values) => joined(values),
            Value::SShort(values) => joined(values),
            Value::Long(values) => joined(values),
            Value::SLong(values) => joined(values),
            Value::Ascii(text) => text.split('\0').next().unwrap_or_default().to_owned(),
            other => panic!("unexpected value {other:?}"),
        };
        let key = format!("Exif.{group}.0x{:04x}", field.tag);
        assert_eq!(exiv2(stream, &key), ours, "{key} {label}");
    }
}

#[test]
fn every_typed_accessor_agrees_with_exiv2() {
    for (label, header, stream, _) in streams() {
        let view = view(&stream);
        assert_eq!(view.dialect(), header.dialect(), "{label}");
        assert_typed_agree(&view, &stream, "Pentax", &label);
    }
}

#[test]
fn every_entry_agrees_with_exiv2() {
    for (label, _, stream, _) in streams() {
        assert_entries_agree(&view(&stream), &stream, "Pentax", &label);
    }
}

/// A bare TIFF stream standing for an in-camera DNG (issue #1306): no `0x927C`, and the
/// `PENTAX \0` note as the 0th IFD's whole `DNGPrivateData` (`0xC634`), its offsets counted from
/// its own start, under `make`.
fn dng_stream(order: ByteOrder, make: &str) -> Vec<u8> {
    let mut exif = Exif::new(order);
    exif.set_tag(ExifTag::Make, Value::Ascii(make.into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("K-3 Mark III".into()));
    let note = pentax_note(Header::PentaxDng, order, 0);
    exif.set(IfdKind::Image, DNG_PRIVATE_DATA, Value::Byte(note));
    ExifWriter::new()
        .with_marker(false)
        .write(&exif)
        .expect("write")
}

/// Every in-camera DNG stream the checks run on: both outer byte orders, under a Pentax and a
/// Ricoh `Make`.
fn dng_streams() -> Vec<(String, Vec<u8>)> {
    let mut streams = Vec::new();
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        for make in ["PENTAX", "RICOH IMAGING COMPANY, LTD."] {
            streams.push((format!("DNG {order:?} {make}"), dng_stream(order, make)));
        }
    }
    streams
}

/// The view `Exif::dng_maker_note` hands the Pentax view, from the parsed model.
fn dng_view(stream: &[u8]) -> PentaxMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    assert_eq!(exif.maker_note(), None, "no 0x927C note");
    let note = exif.dng_maker_note().expect("an in-camera note");
    note.note
        .pentax(note.byte_order, note.original_offset)
        .expect("reads")
        .expect("a Pentax note")
}

/// exiv2 reads a `PENTAX \0` block in `0xC634` into its `PentaxDng` group, through the same tag
/// table, so the in-camera note reached through `Exif::dng_maker_note` is held to those keys.
#[test]
fn dng_private_data_typed_accessors_agree_with_exiv2() {
    for (label, stream) in dng_streams() {
        let view = dng_view(&stream);
        assert_eq!(view.dialect(), MakerNoteDialect::PentaxDng, "{label}");
        assert_typed_agree(&view, &stream, "PentaxDng", &label);
    }
}

#[test]
fn dng_private_data_entries_agree_with_exiv2() {
    for (label, stream) in dng_streams() {
        assert_entries_agree(&dng_view(&stream), &stream, "PentaxDng", &label);
    }
}

/// Reading through the whole stream, as exiv2 does, yields the view the note's bytes alone give.
#[test]
fn the_stream_and_the_note_alone_give_the_same_view() {
    for (label, header, stream, note_at) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, header.dialect(), "{label}");
        let read = PentaxMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)), "{label}");
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte.
#[test]
fn an_unmodified_pentax_stream_round_trips_byte_identically() {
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
