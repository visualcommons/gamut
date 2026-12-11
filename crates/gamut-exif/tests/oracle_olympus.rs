//! The Olympus `MakerNote` view against exiv2 (issue #982): the same TIFF stream decoded by
//! `OlympusMakerNote` and by exiv2's `olympusmn_int.cpp`, compared tag by tag through `exif_get`,
//! the `Equipment`, `CameraSettings` and `FocusInfo` subdirectories included.
//!
//! The corpus holds no Olympus or OM System file, so each note is generated here as a body writes
//! it — an `Olympus2` or `OmSystem` note with its `II` mark, note-relative offsets and `IFD`-typed
//! subdirectory pointers, and the older `Olympus1` note with file-absolute ones — and placed by
//! gamut's own writer; exiv2 then has to find it through `Make` and the Exif sub-IFD exactly as it
//! does in a camera file. exiv2 recognises the two newer dialects only with an `II` mark and reads
//! them in the outer stream's order, so those notes stand in little-endian streams
//! (`references/exif/olympus/README.md`). Requires the `third_party/exiv2` +
//! `third_party/expat` submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, Ifd, MakerNoteDialect, OlympusMakerNote,
    Rational, SRational, Value,
};

const LE: ByteOrder = ByteOrder::LittleEndian;
const BE: ByteOrder = ByteOrder::BigEndian;

/// One IFD entry: tag, field type, count, and the value's bytes in the note's order.
#[derive(Clone)]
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

fn shorts(tag: u16, values: &[u16], o: ByteOrder) -> Entry {
    let bytes = values.iter().flat_map(|&v| o.pack_u16(v)).collect();
    entry(tag, FieldType::Short, values.len(), bytes)
}

fn sshorts(tag: u16, values: &[i16], o: ByteOrder) -> Entry {
    let bytes = values
        .iter()
        .flat_map(|&v| o.pack_u16(v.cast_unsigned()))
        .collect();
    entry(tag, FieldType::SShort, values.len(), bytes)
}

fn longs(tag: u16, values: &[u32], o: ByteOrder) -> Entry {
    let bytes = values.iter().flat_map(|&v| o.pack_u32(v)).collect();
    entry(tag, FieldType::Long, values.len(), bytes)
}

fn rational(tag: u16, (n, d): (u32, u32), o: ByteOrder) -> Entry {
    let bytes = [o.pack_u32(n), o.pack_u32(d)].concat();
    entry(tag, FieldType::Rational, 1, bytes)
}

fn srational(tag: u16, (n, d): (i32, i32), o: ByteOrder) -> Entry {
    let bytes = [o.pack_u32(n.cast_unsigned()), o.pack_u32(d.cast_unsigned())].concat();
    entry(tag, FieldType::SRational, 1, bytes)
}

fn raw(tag: u16, ty: FieldType, values: &[u8]) -> Entry {
    entry(tag, ty, values.len(), values.to_vec())
}

/// The thirty `OlympusTags` of `references/exif/olympus/README.md`, with values an Olympus body
/// could write (negative where the type is signed, so a sign error is visible).
fn main_entries(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0104, FieldType::Ascii, b"1.2\0"),
        longs(0x0200, &[0, 1, 2], o),
        shorts(0x0201, &[2], o),
        shorts(0x0202, &[3], o),
        shorts(0x0203, &[4], o),
        rational(0x0204, (10, 1), o),
        rational(0x0205, (21_633, 1_000), o),
        raw(0x0207, FieldType::Ascii, b"S0089\0"),
        raw(0x0209, FieldType::Ascii, b"OLYMPUS DIGITAL CAMERA\0"),
        raw(0x020d, FieldType::Ascii, b"Version 1.0\0"),
        raw(0x0404, FieldType::Ascii, b"FW 1.1\0"),
        srational(0x1000, (-5, 2), o),
        srational(0x1001, (-6, 2), o),
        srational(0x1002, (-7, 2), o),
        srational(0x1003, (-8, 2), o),
        shorts(0x1004, &[5], o),
        sshorts(0x1007, &[-9], o),
        sshorts(0x1008, &[-10], o),
        shorts(0x100b, &[6], o),
        rational(0x100c, (7, 3), o),
        shorts(0x1015, &[7, 8], o),
        shorts(0x1017, &[9, 10], o),
        shorts(0x1018, &[11, 12], o),
        raw(0x101a, FieldType::Ascii, b"BHP123456\0"),
        srational(0x1023, (-1, 3), o),
        shorts(0x1029, &[13], o),
        longs(0x102e, &[4_032], o),
        longs(0x102f, &[3_024], o),
        rational(0x1034, (5, 4), o),
        shorts(0x103a, &[14], o),
    ]
}

/// The nineteen `OlympusEquipmentTags`.
fn equipment_entries(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0000, FieldType::Undefined, b"0100"),
        raw(0x0100, FieldType::Ascii, b"S0089\0"),
        raw(0x0101, FieldType::Ascii, b"BHP234567\0"),
        raw(0x0102, FieldType::Ascii, b"4100M0001234\0"),
        rational(0x0103, (21_633, 1_000), o),
        longs(0x0104, &[0x1300], o),
        raw(0x0201, FieldType::Byte, &[0, 1, 0x10, 0, 0, 0]),
        raw(0x0202, FieldType::Ascii, b"ABC123456\0"),
        raw(0x0203, FieldType::Ascii, b"OLYMPUS M.12-40mm F2.8\0"),
        longs(0x0204, &[0x1400], o),
        shorts(0x0205, &[0x15], o),
        shorts(0x0206, &[0x16], o),
        shorts(0x0207, &[12], o),
        shorts(0x0208, &[40], o),
        shorts(0x020a, &[0x17], o),
        shorts(0x020b, &[0x18], o),
        raw(0x0301, FieldType::Byte, &[0, 4, 0, 0, 0, 0]),
        shorts(0x1000, &[0x19], o),
        shorts(0x1001, &[0x1a], o),
    ]
}

/// The twenty-eight `OlympusCameraSettingsTags`.
fn settings_entries(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0000, FieldType::Undefined, b"0101"),
        longs(0x0100, &[1], o),
        shorts(0x0200, &[2], o),
        shorts(0x0201, &[3], o),
        shorts(0x0202, &[4], o),
        srational(0x0203, (-1, 3), o),
        shorts(0x0300, &[5], o),
        shorts(0x0301, &[6, 7], o),
        shorts(0x0302, &[8, 9], o),
        shorts(0x0303, &[10], o),
        shorts(0x0400, &[11], o),
        srational(0x0401, (-2, 3), o),
        shorts(0x0500, &[12], o),
        shorts(0x0501, &[5_300], o),
        sshorts(0x0503, &[-1, -2, 2], o),
        sshorts(0x0505, &[-3, -4, 4], o),
        sshorts(0x0506, &[-5, -6, 6], o),
        shorts(0x0507, &[13], o),
        shorts(0x0509, &[14], o),
        shorts(0x050a, &[15], o),
        shorts(0x050b, &[16], o),
        shorts(0x050c, &[17], o),
        sshorts(0x050f, &[-7, -8, -9], o),
        shorts(0x0520, &[18, 19], o),
        shorts(0x0529, &[20, 21, 22, 23], o),
        shorts(0x0600, &[24, 25], o),
        shorts(0x0603, &[26], o),
        longs(0x0604, &[27], o),
    ]
}

/// A `FocusInfo` subdirectory, which the view reads but does not type.
fn focus_entries(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0000, FieldType::Undefined, b"0100"),
        shorts(0x0209, &[1, 2], o),
    ]
}

/// The subdirectories each newer note carries, by pointer tag and exiv2 group.
const SUBDIRECTORIES: [(u16, &str); 3] = [
    (0x2010, "OlympusEq"),
    (0x2020, "OlympusCs"),
    (0x2050, "OlympusFi"),
];

/// `entries` as an IFD with a zero next-IFD pointer and every out-of-line value after it,
/// addressed as if the IFD stood at `at` in the offset space its offsets count in.
fn ifd(entries: &[Entry], o: ByteOrder, at: u32) -> Vec<u8> {
    let count = u32::try_from(entries.len()).expect("small");
    let mut data_at = at + 2 + 12 * count + 4;
    let (mut ifd, mut data) = (o.pack_u16(count as u16).to_vec(), Vec::new());
    for entry in entries {
        ifd.extend_from_slice(&o.pack_u16(entry.tag));
        ifd.extend_from_slice(&o.pack_u16(entry.ty.code()));
        ifd.extend_from_slice(&o.pack_u32(entry.count));
        if entry.bytes.len() <= 4 {
            let mut word = entry.bytes.clone();
            word.resize(4, 0);
            ifd.extend_from_slice(&word);
        } else {
            ifd.extend_from_slice(&o.pack_u32(data_at));
            data.extend_from_slice(&entry.bytes);
            data_at += u32::try_from(entry.bytes.len()).expect("small");
        }
    }
    ifd.extend_from_slice(&[0; 4]);
    ifd.extend_from_slice(&data);
    ifd
}

/// A `dialect` note in `o`, standing at `note_at` in its stream.
///
/// An `Olympus1` note is the signature and the IFD at byte 8, its offsets file-absolute, with a
/// plain `LONG` at `0x2010` that exiv2 reads as a value. An `Olympus2` or `OmSystem` note is its
/// header and the IFD, offsets from the note's start, with one `IFD`-typed pointer per
/// [`SUBDIRECTORIES`] entry and those directories after the main IFD.
fn note(dialect: MakerNoteDialect, o: ByteOrder, note_at: u32) -> Vec<u8> {
    let header: &[u8] = match dialect {
        MakerNoteDialect::Olympus1 => {
            let mut entries = main_entries(o);
            entries.push(longs(0x2010, &[0x1234], o));
            let mut note = b"OLYMP\0\x01\0".to_vec();
            note.extend_from_slice(&ifd(&entries, o, note_at + 8));
            return note;
        }
        MakerNoteDialect::Olympus2 => b"OLYMPUS\0II\x03\0",
        _ => b"OM SYSTEM\0\0\0II\x04\0",
    };
    // Offsets count from the note's start, so the main IFD stands at the header's length.
    let at = u32::try_from(header.len()).expect("small");
    let subs = [equipment_entries(o), settings_entries(o), focus_entries(o)];
    let with_pointers = |sub_at: &[u32]| {
        let mut entries = main_entries(o);
        for ((tag, _), &sub_at) in SUBDIRECTORIES.iter().zip(sub_at) {
            entries.push(entry(*tag, FieldType::Ifd, 1, o.pack_u32(sub_at).to_vec()));
        }
        entries
    };
    let main_len = ifd(&with_pointers(&[0; 3]), o, at).len();
    let mut next = at + u32::try_from(main_len).expect("small");
    let mut sub_at = Vec::new();
    for sub in &subs {
        sub_at.push(next);
        next += u32::try_from(ifd(sub, o, next).len()).expect("small");
    }
    let mut note = header.to_vec();
    note.extend_from_slice(&ifd(&with_pointers(&sub_at), o, at));
    for (sub, &sub_at) in subs.iter().zip(&sub_at) {
        note.extend_from_slice(&ifd(sub, o, sub_at));
    }
    note
}

/// A bare TIFF stream of byte order `outer` whose Exif sub-IFD carries a `dialect` note, plus the
/// note's position in it.
///
/// An `Olympus1` note's offsets are file-absolute, so its position must be known before it is
/// built: a placeholder of its length is written first, and the real note is then set into the
/// parsed model, whose pin keeps it at that same position (issue #263).
fn olympus_stream(dialect: MakerNoteDialect, outer: ByteOrder) -> (Vec<u8>, u64) {
    let writer = ExifWriter::new().with_marker(false);
    let mut exif = Exif::new(outer);
    let make = match dialect {
        MakerNoteDialect::OmSystem => "OM Digital Solutions",
        _ => "OLYMPUS CORPORATION",
    };
    exif.set_tag(ExifTag::Make, Value::Ascii(make.into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("E-M1MarkIII".into()));
    let placeholder = vec![0; note(dialect, outer, 0).len()];
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(placeholder));
    let mut parsed = Exif::parse(&writer.write(&exif).expect("write")).expect("parse");
    let note_at = parsed.maker_note_offset().expect("an out-of-line note");
    let bytes = note(dialect, outer, u32::try_from(note_at).expect("small"));
    parsed.set_tag(ExifTag::MakerNote, Value::Undefined(bytes));
    let stream = writer.write(&parsed).expect("write");
    let reparsed = Exif::parse(&stream).expect("parse");
    assert_eq!(reparsed.maker_note_offset(), Some(note_at), "the pin held");
    (stream, note_at)
}

/// Every dialect exiv2 reads correctly: `Olympus1` in both orders, the two newer ones `II` in a
/// little-endian stream.
fn streams() -> Vec<(MakerNoteDialect, ByteOrder, Vec<u8>, u64)> {
    [
        (MakerNoteDialect::Olympus1, LE),
        (MakerNoteDialect::Olympus1, BE),
        (MakerNoteDialect::Olympus2, LE),
        (MakerNoteDialect::OmSystem, LE),
    ]
    .into_iter()
    .map(|(dialect, order)| {
        let (stream, at) = olympus_stream(dialect, order);
        (dialect, order, stream, at)
    })
    .collect()
}

/// The view `MakerNote::olympus` builds from the parsed model.
fn view(stream: &[u8]) -> OlympusMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.olympus(exif.byte_order(), at)
        .expect("reads")
        .expect("an Olympus note")
}

/// exiv2's group for a `dialect` note's own IFD.
fn group(dialect: MakerNoteDialect) -> &'static str {
    match dialect {
        MakerNoteDialect::Olympus1 => "Olympus",
        _ => "Olympus2",
    }
}

/// exiv2's value for `key` in `stream`.
fn exiv2(stream: &[u8], key: &str) -> String {
    exif_get(stream, key).unwrap_or_else(|error| panic!("exiv2 {key}: {error}"))
}

/// An array as exiv2 writes it: space-separated values.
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

fn r(value: Option<Rational>) -> Option<String> {
    value.map(|r| format!("{}/{}", r.num, r.den))
}

fn s(value: Option<SRational>) -> Option<String> {
    value.map(|r| format!("{}/{}", r.num, r.den))
}

fn owned(value: Option<&str>) -> Option<String> {
    value.map(str::to_owned)
}

/// Each `OlympusTags` accessor against exiv2's key of the staked name, in every dialect, so the
/// names in `references/exif/olympus/README.md` are checked too.
#[test]
fn every_main_accessor_agrees_with_exiv2() {
    for (dialect, order, stream, _) in streams() {
        let view = view(&stream);
        let t = view.tags();
        let ours = [
            ("BodyFirmwareVersion", owned(t.body_firmware_version())),
            ("SpecialMode", t.special_mode().map(joined)),
            ("Quality", n(t.quality())),
            ("Macro", n(t.macro_mode())),
            ("BWMode", n(t.bw_mode())),
            ("DigitalZoom", r(t.digital_zoom())),
            ("FocalPlaneDiagonal", r(t.focal_plane_diagonal())),
            ("CameraType", owned(t.camera_type())),
            ("CameraID", owned(t.camera_id())),
            ("Software", owned(t.software())),
            ("Firmware", owned(t.firmware())),
            ("ShutterSpeed", s(t.shutter_speed())),
            ("ISOSpeed", s(t.iso_speed())),
            ("ApertureValue", s(t.aperture_value())),
            ("Brightness", s(t.brightness())),
            ("FlashMode", n(t.flash_mode())),
            ("SensorTemperature", n(t.sensor_temperature())),
            ("LensTemperature", n(t.lens_temperature())),
            ("FocusMode", n(t.focus_mode())),
            ("FocusDistance", r(t.focus_distance())),
            ("WhiteBalance", t.white_balance().map(joined)),
            ("RedBalance", t.red_balance().map(joined)),
            ("BlueBalance", t.blue_balance().map(joined)),
            ("SerialNumber2", owned(t.serial_number2())),
            ("FlashBias", s(t.flash_bias())),
            ("Contrast", n(t.contrast())),
            ("ImageWidth", n(t.image_width())),
            ("ImageHeight", n(t.image_height())),
            ("CompressionRatio", r(t.compression_ratio())),
            ("NoiseReduction", n(t.noise_reduction())),
        ];
        for (name, ours) in ours {
            let key = format!("Exif.{}.{name}", group(dialect));
            assert_eq!(Some(exiv2(&stream, &key)), ours, "{key} {order:?}");
        }
    }
}

/// Each `OlympusEquipmentTags` and `OlympusCameraSettingsTags` accessor against exiv2's key of the
/// staked name, in the two dialects with subdirectories.
#[test]
fn every_subdirectory_accessor_agrees_with_exiv2() {
    for (dialect, order, stream, _) in streams() {
        let view = view(&stream);
        if dialect == MakerNoteDialect::Olympus1 {
            assert!(view.equipment().is_none() && view.camera_settings().is_none());
            continue;
        }
        let eq = view.equipment().expect("Equipment");
        let equipment = [
            ("EquipmentVersion", eq.equipment_version().map(joined)),
            ("CameraType", owned(eq.camera_type())),
            ("SerialNumber", owned(eq.serial_number())),
            ("InternalSerialNumber", owned(eq.internal_serial_number())),
            ("FocalPlaneDiagonal", r(eq.focal_plane_diagonal())),
            ("BodyFirmwareVersion", n(eq.body_firmware_version())),
            ("LensType", eq.lens_type().map(joined)),
            ("LensSerialNumber", owned(eq.lens_serial_number())),
            ("LensModel", owned(eq.lens_model())),
            ("LensFirmwareVersion", n(eq.lens_firmware_version())),
            ("MaxApertureAtMinFocal", n(eq.max_aperture_at_min_focal())),
            ("MaxApertureAtMaxFocal", n(eq.max_aperture_at_max_focal())),
            ("MinFocalLength", n(eq.min_focal_length())),
            ("MaxFocalLength", n(eq.max_focal_length())),
            (
                "MaxApertureAtCurrentFocal",
                n(eq.max_aperture_at_current_focal()),
            ),
            ("LensProperties", n(eq.lens_properties())),
            ("Extender", eq.extender().map(joined)),
            ("FlashType", n(eq.flash_type())),
            ("FlashModel", n(eq.flash_model())),
        ];
        for (name, ours) in equipment {
            let key = format!("Exif.OlympusEq.{name}");
            assert_eq!(
                Some(exiv2(&stream, &key)),
                ours,
                "{key} {dialect:?} {order:?}"
            );
        }
        let cs = view.camera_settings().expect("CameraSettings");
        let settings = [
            (
                "CameraSettingsVersion",
                cs.camera_settings_version().map(joined),
            ),
            ("PreviewImageValid", n(cs.preview_image_valid())),
            ("ExposureMode", n(cs.exposure_mode())),
            ("AELock", n(cs.ae_lock())),
            ("MeteringMode", n(cs.metering_mode())),
            ("ExposureShift", s(cs.exposure_shift())),
            ("MacroMode", n(cs.macro_mode())),
            ("FocusMode", cs.focus_mode().map(joined)),
            ("FocusProcess", cs.focus_process().map(joined)),
            ("AFSearch", n(cs.af_search())),
            ("FlashMode", n(cs.flash_mode())),
            ("FlashExposureComp", s(cs.flash_exposure_comp())),
            ("WhiteBalance", n(cs.white_balance())),
            ("WhiteBalanceTemperature", n(cs.white_balance_temperature())),
            ("CustomSaturation", cs.custom_saturation().map(joined)),
            ("ContrastSetting", cs.contrast_setting().map(joined)),
            ("SharpnessSetting", cs.sharpness_setting().map(joined)),
            ("ColorSpace", n(cs.color_space())),
            ("SceneMode", n(cs.scene_mode())),
            ("NoiseReduction", n(cs.noise_reduction())),
            ("DistortionCorrection", n(cs.distortion_correction())),
            ("ShadingCompensation", n(cs.shading_compensation())),
            ("Gradation", cs.gradation().map(joined)),
            ("PictureMode", cs.picture_mode().map(joined)),
            ("ArtFilter", cs.art_filter().map(joined)),
            ("DriveMode", cs.drive_mode().map(joined)),
            ("Quality", n(cs.quality())),
            ("ImageStabilization", n(cs.image_stabilization())),
        ];
        for (name, ours) in settings {
            let key = format!("Exif.OlympusCs.{name}");
            assert_eq!(
                Some(exiv2(&stream, &key)),
                ours,
                "{key} {dialect:?} {order:?}"
            );
        }
    }
}

/// `value` as exiv2's `toString` writes it.
fn exiv2_text(value: &Value) -> String {
    let pairs = |values: Vec<String>| values.join(" ");
    match value {
        Value::Byte(values) | Value::Undefined(values) => joined(values),
        Value::Short(values) => joined(values),
        Value::SShort(values) => joined(values),
        Value::Long(values) => joined(values),
        Value::Rational(values) => pairs(values.iter().map(|(n, d)| format!("{n}/{d}")).collect()),
        Value::SRational(values) => pairs(values.iter().map(|(n, d)| format!("{n}/{d}")).collect()),
        Value::Ascii(text) => text.split('\0').next().unwrap_or_default().to_owned(),
        other => panic!("unexpected value {other:?}"),
    }
}

/// Every entry of `ifd` against exiv2's key in `group` by tag number, skipping `skip`.
fn assert_entries(stream: &[u8], ifd: &Ifd, group: &str, skip: &[u16]) -> usize {
    let mut compared = 0;
    for field in ifd.fields().iter().filter(|f| !skip.contains(&f.tag)) {
        let key = format!("Exif.{group}.0x{:04x}", field.tag);
        assert_eq!(exiv2(stream, &key), exiv2_text(&field.value), "{key}");
        compared += 1;
    }
    compared
}

/// Every entry the view holds — the note's own and each subdirectory's — is one exiv2 reads with
/// the same value, and none was unreadable. The subdirectory pointers themselves are exiv2's
/// sub-IFDs, not values, so only the `Olympus1` note's plain `0x2010` is compared as one.
#[test]
fn every_entry_agrees_with_exiv2() {
    for (dialect, order, stream, _) in streams() {
        let view = view(&stream);
        assert_eq!(view.dialect(), dialect);
        assert!(view.unreadable_tags().is_empty(), "{dialect:?} {order:?}");
        let pointers = SUBDIRECTORIES.map(|(tag, _)| tag);
        let skip: &[u16] = match dialect {
            MakerNoteDialect::Olympus1 => &[],
            _ => &pointers,
        };
        let compared = assert_entries(&stream, view.ifd(), group(dialect), skip);
        assert_eq!(compared, 30 + usize::from(skip.is_empty()), "{dialect:?}");
        if dialect == MakerNoteDialect::Olympus1 {
            assert!(pointers.iter().all(|&tag| view.subdirectory(tag).is_none()));
            continue;
        }
        let want = [19, 28, 2];
        for ((tag, group), want) in SUBDIRECTORIES.into_iter().zip(want) {
            let sub = view.subdirectory(tag).expect("read");
            assert_eq!(assert_entries(&stream, sub, group, &[]), want, "{group}");
        }
    }
}

/// Reading through the whole stream, as exiv2 does, yields the view the note's bytes alone give.
#[test]
fn the_stream_and_the_note_alone_give_the_same_view() {
    for (dialect, order, stream, note_at) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, dialect);
        assert_eq!(layout.byte_order, order, "{dialect:?}");
        let read = OlympusMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)), "{dialect:?} {order:?}");
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte, the
/// subdirectories included.
#[test]
fn an_unmodified_olympus_stream_round_trips_byte_identically() {
    for (dialect, order, stream, _) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let _ = view(&stream);
        let rewritten = ExifWriter::new()
            .with_marker(false)
            .write(&exif)
            .expect("write");
        assert_eq!(rewritten, stream, "{dialect:?} {order:?}");
    }
}
