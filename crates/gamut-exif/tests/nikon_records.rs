//! The deciphered Nikon records against exiv2 (issue #1283): a `Nikon3` note carrying one
//! `ShotInfo`, `ColorBalance` or `LensData` record per version row of exiv2's `nikonArrayIdx`,
//! decoded by `Nikon3Tags`' `*_fields` accessors and by exiv2's `nikonCrypt` + binary-array
//! readers, compared field by field through `exif_get`.
//!
//! The corpus holds no Nikon file, so each record is generated: a known plaintext, enciphered from
//! the byte this file names for its version (not the byte the view reports) with
//! `NikonCipherKey::apply`. exiv2 deciphers it with its own `ncrypt`, so a wrong keystream, a wrong
//! key derivation or a wrong cipher start shows up as a field exiv2 reads differently. Requires the
//! `third_party/exiv2` + `third_party/expat` submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, MakerNoteDialect, NikonCipherKey,
    NikonMakerNote, NikonRecordLayout, Value,
};

const SHOT_INFO: u16 = 0x0091;
const COLOR_BALANCE: u16 = 0x0097;
const LENS_DATA: u16 = 0x0098;
const SERIAL_NUMBER: u16 = 0x001d;
const SHUTTER_COUNT: u16 = 0x00a7;

/// A record's tag, version and length, and the layout and cipher start it selects.
type Row = (
    u16,
    &'static [u8; 4],
    usize,
    NikonRecordLayout,
    Option<usize>,
);

/// One row per `nikonArrayIdx` entry of the three records (`makernote_int.cpp` lines 874–900),
/// one version per entry that matches several: the tag, the version, a record length the entry
/// accepts, the layout it selects, and the byte its cipher starts at.
const ROWS: [Row; 23] = {
    use NikonRecordLayout as L;
    [
        (SHOT_INFO, b"0208", 1156, L::ShotInfoD80, Some(4)),
        (SHOT_INFO, b"0209", 1113, L::ShotInfoD40, Some(4)),
        (SHOT_INFO, b"0210", 5291, L::ShotInfoD300a, Some(4)),
        (SHOT_INFO, b"0210", 5303, L::ShotInfoD300b, Some(4)),
        (SHOT_INFO, b"0221", 640, L::ShotInfo02xx, Some(4)),
        (SHOT_INFO, b"0103", 640, L::ShotInfo01xx, None),
        (COLOR_BALANCE, b"0100", 400, L::ColorBalance1, None),
        (COLOR_BALANCE, b"0102", 400, L::ColorBalance2, None),
        (COLOR_BALANCE, b"0103", 400, L::ColorBalance3, None),
        (COLOR_BALANCE, b"0205", 400, L::ColorBalance2a, Some(4)),
        (COLOR_BALANCE, b"0209", 400, L::ColorBalance4, Some(284)),
        (COLOR_BALANCE, b"0212", 400, L::ColorBalance4, Some(284)),
        (COLOR_BALANCE, b"0214", 400, L::ColorBalance4, Some(284)),
        (COLOR_BALANCE, b"0207", 400, L::ColorBalance2b, Some(284)),
        (LENS_DATA, b"0100", 20, L::LensData1, None),
        (LENS_DATA, b"0101", 20, L::LensData2, None),
        (LENS_DATA, b"0201", 20, L::LensData2, Some(4)),
        (LENS_DATA, b"0202", 20, L::LensData2, Some(4)),
        (LENS_DATA, b"0203", 20, L::LensData2, Some(4)),
        (LENS_DATA, b"0204", 20, L::LensData3, Some(4)),
        (LENS_DATA, b"0800", 80, L::LensData4, Some(4)),
        (LENS_DATA, b"0801", 80, L::LensData4, Some(4)),
        (LENS_DATA, b"0802", 80, L::LensData4, Some(4)),
    ]
};

/// One IFD entry: tag, field type, count, and the value's bytes in the note's order.
struct Entry {
    tag: u16,
    ty: FieldType,
    count: u32,
    bytes: Vec<u8>,
}

fn entry(tag: u16, ty: FieldType, bytes: Vec<u8>) -> Entry {
    let width = match ty {
        FieldType::Long => 4,
        _ => 1,
    };
    Entry {
        tag,
        ty,
        count: u32::try_from(bytes.len() / width).expect("small"),
        bytes,
    }
}

fn ascii(tag: u16, text: &str) -> Entry {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    entry(tag, FieldType::Ascii, bytes)
}

/// `entries` as a `Nikon3` note: the signature, an embedded TIFF header in `order`, then the IFD
/// with its out-of-line values, offsets counted from that header.
fn nikon3_note(entries: &[Entry], order: ByteOrder) -> Vec<u8> {
    let mut note = b"Nikon\0\x02\x10\0\0".to_vec();
    note.extend_from_slice(match order {
        ByteOrder::LittleEndian => b"II*\0\x08\0\0\0",
        ByteOrder::BigEndian => b"MM\0*\0\0\0\x08",
    });
    let count = u32::try_from(entries.len()).expect("small");
    let mut data_at = 8 + 2 + 12 * count + 4;
    let (mut ifd, mut data) = (order.pack_u16(count as u16).to_vec(), Vec::new());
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
    note.extend_from_slice(&ifd);
    note.extend_from_slice(&data);
    note
}

/// A bare TIFF stream (in the opposite order to the note's, so the note's own order is the one
/// that has to win) whose Exif sub-IFD carries `note`, with `Model` set when given.
fn stream(note: Vec<u8>, order: ByteOrder, model: Option<&str>) -> Vec<u8> {
    let outer = match order {
        ByteOrder::LittleEndian => ByteOrder::BigEndian,
        ByteOrder::BigEndian => ByteOrder::LittleEndian,
    };
    let mut exif = Exif::new(outer);
    exif.set_tag(ExifTag::Make, Value::Ascii("NIKON CORPORATION".into()));
    if let Some(model) = model {
        exif.set_tag(ExifTag::Model, Value::Ascii(model.into()));
    }
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    ExifWriter::new()
        .with_marker(false)
        .write(&exif)
        .expect("write")
}

/// A known plaintext of `len` bytes opening with `version`, each later byte distinct from its
/// neighbours so a field read at the wrong offset reads another value.
fn plaintext(version: &[u8; 4], len: usize) -> Vec<u8> {
    let mut bytes = version.to_vec();
    bytes.extend((4..len).map(|i| u8::try_from((i * 37 + 11) % 256).expect("a byte")));
    bytes
}

/// `plaintext` enciphered under `key` from `start` on, as a body writes it.
fn enciphered(mut plain: Vec<u8>, start: Option<usize>, key: NikonCipherKey) -> Vec<u8> {
    if let Some(start) = start {
        key.apply(&mut plain[start..]);
    }
    plain
}

/// The note's keys in `order`, so each order runs under a different key: a decimal serial and its
/// shutter count, and the same as the note's `SerialNumber` text.
fn keyed(order: ByteOrder) -> (NikonCipherKey, &'static str) {
    match order {
        ByteOrder::LittleEndian => (NikonCipherKey::new(3_001_234, 56_789), "3001234"),
        ByteOrder::BigEndian => (NikonCipherKey::new(7_654_321, 0xdead_beef), "7654321"),
    }
}

/// A `Nikon3` note in `order` holding `serial`, `shutter_count` (when given) and `record` under
/// `tag`, in a stream whose `Model` is `model`.
fn record_stream(
    order: ByteOrder,
    serial: &str,
    shutter_count: Option<u32>,
    tag: u16,
    record: Vec<u8>,
    model: Option<&str>,
) -> Vec<u8> {
    let mut entries = vec![ascii(SERIAL_NUMBER, serial)];
    entries.push(entry(tag, FieldType::Undefined, record));
    if let Some(count) = shutter_count {
        entries.push(entry(
            SHUTTER_COUNT,
            FieldType::Long,
            order.pack_u32(count).to_vec(),
        ));
    }
    entries.sort_by_key(|entry| entry.tag);
    stream(nikon3_note(&entries, order), order, model)
}

fn view(stream: &[u8]) -> NikonMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.nikon(exif.byte_order(), at)
        .expect("reads")
        .expect("a Nikon note")
}

fn model(stream: &[u8]) -> Option<String> {
    Exif::parse(stream)
        .expect("parse")
        .model()
        .map(str::to_owned)
}

fn joined<T: ToString>(values: &[T]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

fn n<T: ToString>(value: Option<T>) -> Option<String> {
    value.map(|value| value.to_string())
}

/// Every named field of `tag`'s record as the view types it, by exiv2 element name — `None`
/// where the layout has no such field. Each record kind lists all its names, so a field the view
/// types where exiv2 decodes none (or the reverse) is visible too.
fn fields(stream: &[u8], tag: u16) -> (NikonRecordLayout, Vec<(String, Option<String>)>) {
    let view = view(stream);
    let tags = view.nikon3().expect("Nikon3 tags");
    let model = model(stream);
    let model = model.as_deref();
    let named = |pairs: Vec<(&str, Option<String>)>| {
        pairs
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect::<Vec<_>>()
    };
    match tag {
        SHOT_INFO => {
            let f = tags.shot_info_fields(model).expect("ShotInfo fields");
            let fields = named(vec![
                ("ShutterCount", n(f.shutter_count())),
                ("FlashLevel", n(f.flash_level())),
                ("ISO", n(f.iso())),
                ("AFFineTuneAdj", n(f.af_fine_tune_adj())),
                ("ShutterCount1", n(f.shutter_count1())),
                ("DeletedImageCount", n(f.deleted_image_count())),
                ("VibrationReduction", n(f.vibration_reduction())),
                ("VibrationReduction1", n(f.vibration_reduction1())),
                (
                    "ShutterCount2",
                    f.shutter_count2().map(|pair| joined(&pair)),
                ),
                ("VibrationReduction2", n(f.vibration_reduction2())),
            ]);
            (f.layout(), fields)
        }
        COLOR_BALANCE => {
            let f = tags
                .color_balance_fields(model)
                .expect("ColorBalance fields");
            let name = format!("WB_{}Levels", f.levels_order());
            let fields = vec![(name, f.levels().map(|levels| joined(&levels)))];
            (f.layout(), fields)
        }
        _ => {
            let f = tags.lens_data_fields(model).expect("LensData fields");
            let fields = named(vec![
                ("ExitPupilPosition", n(f.exit_pupil_position())),
                ("AFAperture", n(f.af_aperture())),
                ("FocusPosition", n(f.focus_position())),
                ("FocusDistance", n(f.focus_distance())),
                ("FocalLength", n(f.focal_length())),
                ("LensIDNumber", n(f.lens_id_number())),
                ("LensFStops", n(f.lens_f_stops())),
                ("MinFocalLength", n(f.min_focal_length())),
                ("MaxFocalLength", n(f.max_focal_length())),
                ("MaxApertureAtMinFocal", n(f.max_aperture_at_min_focal())),
                ("MaxApertureAtMaxFocal", n(f.max_aperture_at_max_focal())),
                ("MCUVersion", n(f.mcu_version())),
                ("EffectiveMaxAperture", n(f.effective_max_aperture())),
                ("LensID", n(f.lens_id())),
                ("MaxAperture", n(f.max_aperture())),
                ("FNumber", n(f.f_number())),
                ("FocalLength2", n(f.focal_length2())),
                ("FocusDistance2", n(f.focus_distance2())),
            ]);
            (f.layout(), fields)
        }
    }
}

/// Every field of `tag`'s record in `stream` against exiv2's key for it, absent where exiv2 has
/// none; at least one field must be present, so an all-`None` view cannot pass.
fn assert_fields_agree(stream: &[u8], tag: u16, context: &str) {
    let (layout, fields) = fields(stream, tag);
    let group = layout.group();
    let mut present = 0;
    for (name, ours) in fields {
        let key = format!("Exif.{group}.{name}");
        let theirs = exif_get(stream, &key).ok();
        assert_eq!(ours, theirs, "{key} {context}");
        present += usize::from(ours.is_some());
    }
    assert!(present > 0, "{group} typed no field {context}");
}

/// Each version row, in both note orders and under two keys: the record's layout and cipher
/// start, its version as exiv2 reads it from the group it selected, and every typed field.
#[test]
fn every_record_layout_agrees_with_exiv2() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let (key, serial) = keyed(order);
        for (tag, version, len, layout, start) in ROWS {
            let context = format!("{tag:#06x} {version:?} {len} {order:?}");
            let plain = plaintext(version, len);
            let record = enciphered(plain.clone(), start, key);
            let stream = record_stream(
                order,
                serial,
                Some(key.shutter_count()),
                tag,
                record,
                Some("NIKON D300"),
            );
            let view = view(&stream);
            let tags = view.nikon3().expect("Nikon3 tags");
            assert_eq!(tags.cipher_key(None), Some(key), "{context}");
            let stored = match tag {
                SHOT_INFO => tags.shot_info(),
                COLOR_BALANCE => tags.color_balance(),
                _ => tags.lens_data(),
            }
            .expect("a record");
            assert_eq!(stored.layout(), Some(layout), "{context}");
            assert_eq!(stored.cipher_start(), start, "{context}");
            let version_key = format!("Exif.{}.Version", layout.group());
            let theirs = exif_get(&stream, &version_key).expect("exiv2 selected the layout");
            assert_eq!(theirs, joined(version), "{context}");
            assert_fields_agree(&stream, tag, &context);
        }
    }
}

/// The deciphered bytes are the plaintext a body enciphered, whole.
#[test]
fn a_deciphered_record_is_its_plaintext() {
    let order = ByteOrder::LittleEndian;
    let (key, serial) = keyed(order);
    let plain = plaintext(b"0221", 640);
    let record = enciphered(plain.clone(), Some(4), key);
    let stream = record_stream(
        order,
        serial,
        Some(key.shutter_count()),
        SHOT_INFO,
        record,
        None,
    );
    let view = view(&stream);
    let tags = view.nikon3().expect("Nikon3 tags");
    let fields = tags.shot_info_fields(None).expect("ShotInfo fields");
    assert_eq!(fields.deciphered(), &plain[..]);
    assert_ne!(tags.shot_info().expect("a record").bytes(), &plain[..]);
}

/// A `LensData` `0204` record under `serial`, with the stream's `Model` `model`, deciphered by
/// the substitute serial exiv2 picks for it.
fn substitute_stream(serial: &str, model: Option<&str>, substitute: u32) -> Vec<u8> {
    let order = ByteOrder::BigEndian;
    let key = NikonCipherKey::new(substitute, 4_242);
    let record = enciphered(plaintext(b"0204", 20), Some(4), key);
    record_stream(order, serial, Some(4_242), LENS_DATA, record, model)
}

/// A serial that is not a number falls back on the model, exactly as exiv2 does: `0x22` for a
/// model containing `D50` (a D5000 included), `0x60` for any other.
#[test]
fn a_non_numeric_serial_takes_exiv2s_substitute() {
    for (model, substitute) in [
        ("NIKON D50", 0x22),
        ("NIKON D5000", 0x22),
        ("NIKON D300", 0x60),
    ] {
        let stream = substitute_stream("No. 12", Some(model), substitute);
        let view = view(&stream);
        let tags = view.nikon3().expect("Nikon3 tags");
        let key = tags.cipher_key(Some(model)).expect("a key");
        assert_eq!(key.serial(), substitute, "{model}");
        assert_fields_agree(&stream, LENS_DATA, model);
    }
}

/// exiv2 reads the serial through an `istream`: surrounding whitespace and a sign are a number,
/// and a minus sign negates modulo 2³².
#[test]
fn a_signed_or_padded_serial_reads_as_exiv2_reads_it() {
    for (serial, value) in [(" +42 ", 42), ("-5", 5_u32.wrapping_neg())] {
        let stream = substitute_stream(serial, Some("NIKON D50"), value);
        let view = view(&stream);
        let key = view.nikon3().expect("Nikon3 tags").cipher_key(None);
        assert_eq!(key.map(|key| key.serial()), Some(value), "{serial:?}");
        assert_fields_agree(&stream, LENS_DATA, serial);
    }
}

/// Refusal: a non-numeric serial and no model leaves no key, so the enciphered record is not
/// typed. exiv2 then decodes the enciphered bytes as they stand; the view returns `None`.
#[test]
fn a_non_numeric_serial_without_a_model_types_nothing() {
    let stream = substitute_stream("No. 12", None, 0x60);
    let view = view(&stream);
    let tags = view.nikon3().expect("Nikon3 tags");
    assert_eq!(tags.cipher_key(None), None);
    assert_eq!(tags.lens_data_fields(None), None);
    assert!(
        tags.lens_data().is_some(),
        "the stored record stays readable"
    );
    let stored = tags.lens_data().expect("a record").bytes()[4];
    let theirs = exif_get(&stream, "Exif.NikonLd3.ExitPupilPosition").expect("exiv2 reads");
    assert_eq!(
        theirs,
        stored.to_string(),
        "exiv2 reads the enciphered byte"
    );
}

/// Refusal: with no `ShutterCount` there is no key, and only a record holding enciphered bytes
/// is refused — a plain version, and an enciphering one that ends at its cipher start, still
/// type.
#[test]
fn a_note_without_a_shutter_count_types_only_plain_records() {
    let order = ByteOrder::LittleEndian;
    let enciphering = record_stream(order, "1", None, LENS_DATA, plaintext(b"0204", 20), None);
    let tags_of = |stream: &[u8]| view(stream);
    let view = tags_of(&enciphering);
    let tags = view.nikon3().expect("Nikon3 tags");
    assert_eq!(tags.cipher_key(Some("NIKON D300")), None);
    assert_eq!(tags.lens_data_fields(None), None);
    let plain = record_stream(order, "1", None, LENS_DATA, plaintext(b"0101", 20), None);
    let view = tags_of(&plain);
    let fields = view.nikon3().expect("Nikon3 tags").lens_data_fields(None);
    assert_eq!(
        fields.map(|f| f.layout()),
        Some(NikonRecordLayout::LensData2)
    );
    let bare = record_stream(order, "1", None, LENS_DATA, b"0204".to_vec(), None);
    let view = tags_of(&bare);
    let fields = view.nikon3().expect("Nikon3 tags").lens_data_fields(None);
    let fields = fields.expect("nothing to decipher");
    assert_eq!(fields.layout(), NikonRecordLayout::LensData3);
    assert_eq!(fields.exit_pupil_position(), None);
}

/// Refusal: a version exiv2 selects no layout for is not typed, though it stays a record.
#[test]
fn an_unknown_version_types_nothing() {
    let order = ByteOrder::LittleEndian;
    let (key, serial) = keyed(order);
    let stream = record_stream(
        order,
        serial,
        Some(key.shutter_count()),
        COLOR_BALANCE,
        plaintext(b"0300", 400),
        None,
    );
    let view = view(&stream);
    let tags = view.nikon3().expect("Nikon3 tags");
    assert_eq!(tags.color_balance().map(|r| r.layout()), Some(None));
    assert_eq!(tags.color_balance_fields(None), None);
    assert_eq!(tags.shot_info_fields(None), None, "an absent record");
}

/// Refusal: a `Nikon1` note shares the tag numbers but exiv2 splits no records out of it, so its
/// record (here `LensData` `0100`, inline) stays a stored record and types nothing.
#[test]
fn a_nikon1_note_types_no_record() {
    let order = ByteOrder::LittleEndian;
    let mut note = order.pack_u16(1).to_vec();
    note.extend_from_slice(&order.pack_u16(LENS_DATA));
    note.extend_from_slice(&order.pack_u16(FieldType::Undefined.code()));
    note.extend_from_slice(&order.pack_u32(4));
    note.extend_from_slice(b"0100");
    note.extend_from_slice(&[0; 4]);
    let mut exif = Exif::new(order);
    exif.set_tag(ExifTag::Make, Value::Ascii("NIKON".into()));
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    let stream = ExifWriter::new()
        .with_marker(false)
        .write(&exif)
        .expect("write");
    let view = view(&stream);
    assert_eq!(view.dialect(), MakerNoteDialect::Nikon1);
    let tags = view.nikon3().expect("Nikon3 tags");
    let record = tags.lens_data().expect("a stored record");
    assert_eq!(record.layout(), Some(NikonRecordLayout::LensData1));
    assert_eq!(tags.lens_data_fields(None), None);
}

/// Every entry of both substitution tables against exiv2's: one `LensData` `0204` record per
/// serial low byte `s`, under a shutter count whose bytes XOR to `k = 167·s + 89` (a bijection, so
/// `k` too takes all 256 values, paired differently from `s`). The record's first two enciphered
/// bytes (`ExitPupilPosition`, `AFAperture`) are XORed with `XLAT_COUNT[k] + 0x60·XLAT_SERIAL[s]`
/// and that plus `0x61·XLAT_SERIAL[s]`; `0x61` is odd, so exiv2 reading both as the plaintext pins
/// `XLAT_SERIAL[s]` and then `XLAT_COUNT[k]` exactly.
#[test]
fn every_substitution_table_entry_agrees_with_exiv2() {
    let order = ByteOrder::BigEndian;
    let plain = plaintext(b"0204", 20);
    for s in 0..=u8::MAX {
        let k = s.wrapping_mul(167).wrapping_add(89);
        let serial = 0x1234_5600 | u32::from(s);
        let count = 0x3c3c_0000 | u32::from(k);
        let key = NikonCipherKey::new(serial, count);
        let record = enciphered(plain.clone(), Some(4), key);
        let stream = record_stream(
            order,
            &serial.to_string(),
            Some(count),
            LENS_DATA,
            record,
            None,
        );
        for (name, at) in [("ExitPupilPosition", 4), ("AFAperture", 5)] {
            let theirs = exif_get(&stream, &format!("Exif.NikonLd3.{name}"));
            assert_eq!(
                theirs,
                Ok(plain[at].to_string()),
                "{name} s={s:#04x} k={k:#04x}"
            );
        }
    }
}
