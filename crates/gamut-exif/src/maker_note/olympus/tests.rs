//! Unit tests of the Olympus view, beside it because they read its private tag tables.

use gamut_ifd::ByteOrder::{BigEndian as BE, LittleEndian as LE};
use gamut_ifd::FieldType;

use super::super::MakerNoteVendor;
use super::*;

/// One IFD entry to lay out: tag, field type, count, and the value's bytes in the note's order.
#[derive(Clone)]
struct Entry {
    tag: u16,
    ty: FieldType,
    count: u32,
    bytes: Vec<u8>,
}

fn entry(tag: u16, ty: FieldType, count: usize, bytes: Vec<u8>) -> Entry {
    let count = count as u32;
    Entry {
        tag,
        ty,
        count,
        bytes,
    }
}

fn words<T: Copy>(values: &[T], pack: impl Fn(T) -> Vec<u8>) -> Vec<u8> {
    values.iter().flat_map(|&v| pack(v)).collect()
}

fn shorts(tag: u16, values: &[u16], o: ByteOrder) -> Entry {
    let bytes = words(values, |v| o.pack_u16(v).to_vec());
    entry(tag, FieldType::Short, values.len(), bytes)
}

fn sshorts(tag: u16, values: &[i16], o: ByteOrder) -> Entry {
    let bytes = words(values, |v| o.pack_u16(v.cast_unsigned()).to_vec());
    entry(tag, FieldType::SShort, values.len(), bytes)
}

fn longs(tag: u16, values: &[u32], o: ByteOrder) -> Entry {
    let bytes = words(values, |v| o.pack_u32(v).to_vec());
    entry(tag, FieldType::Long, values.len(), bytes)
}

fn rationals(tag: u16, values: &[(u32, u32)], o: ByteOrder) -> Entry {
    let bytes = words(values, |(n, d)| [o.pack_u32(n), o.pack_u32(d)].concat());
    entry(tag, FieldType::Rational, values.len(), bytes)
}

fn srationals(tag: u16, values: &[(i32, i32)], o: ByteOrder) -> Entry {
    let pack = |(n, d): (i32, i32)| {
        [o.pack_u32(n.cast_unsigned()), o.pack_u32(d.cast_unsigned())].concat()
    };
    entry(tag, FieldType::SRational, values.len(), words(values, pack))
}

fn raw(tag: u16, ty: FieldType, values: &[u8]) -> Entry {
    entry(tag, ty, values.len(), values.to_vec())
}

/// The IFD, a zero next-IFD pointer, then each out-of-line value, addressed as if the IFD
/// stood at `at` in the offset space its offsets count in.
fn ifd(entries: &[Entry], o: ByteOrder, at: u32) -> Vec<u8> {
    let count = entries.len() as u32;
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
            data_at += entry.bytes.len() as u32;
        }
    }
    ifd.extend_from_slice(&[0; 4]);
    ifd.extend_from_slice(&data);
    ifd
}

/// `header`, then the note's IFD of `entries` plus one `pointer`-typed entry per subdirectory
/// in `subs`, then each subdirectory's IFD; `base` is where the note's byte 0 stands in the
/// offset space its offsets count in.
fn note(
    header: &[u8],
    o: ByteOrder,
    base: u32,
    entries: Vec<Entry>,
    subs: Vec<(u16, Vec<Entry>)>,
    pointer: FieldType,
) -> Vec<u8> {
    let at = base + header.len() as u32;
    let pointers = |sub_at: &[u32]| {
        let mut all = entries.clone();
        let pointer =
            |(tag, _): &(u16, _), &at: &u32| entry(*tag, pointer, 1, o.pack_u32(at).into());
        all.extend(subs.iter().zip(sub_at).map(|(sub, at)| pointer(sub, at)));
        all
    };
    let mut sub_at = Vec::new();
    let mut next = at + ifd(&pointers(&vec![0; subs.len()]), o, at).len() as u32;
    for (_, sub) in &subs {
        sub_at.push(next);
        next += ifd(sub, o, next).len() as u32;
    }
    let mut bytes = header.to_vec();
    bytes.extend_from_slice(&ifd(&pointers(&sub_at), o, at));
    for ((_, sub), &sub_at) in subs.iter().zip(&sub_at) {
        bytes.extend_from_slice(&ifd(sub, o, sub_at));
    }
    bytes
}

fn header(o: ByteOrder) -> &'static [u8] {
    match o {
        LE => b"OLYMPUS\0II\x03\0",
        BE => b"OLYMPUS\0MM\x03\0",
    }
}

/// An `Olympus2` note in `o` with note-relative offsets and `IFD`-typed pointers.
fn olympus2(o: ByteOrder, entries: Vec<Entry>, subs: Vec<(u16, Vec<Entry>)>) -> Vec<u8> {
    note(header(o), o, 0, entries, subs, FieldType::Ifd)
}

fn view(bytes: Vec<u8>, o: ByteOrder, note_at: u64) -> OlympusMakerNote {
    let maker = MakerNote {
        vendor: MakerNoteVendor::Olympus,
        bytes,
    };
    maker.olympus(o, note_at).expect("reads").expect("Olympus")
}

fn main_tags(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0104, FieldType::Ascii, b"1.2\0"),
        longs(0x0200, &[0, 1, 2], o),
        shorts(0x0201, &[2], o),
        shorts(0x0202, &[3], o),
        shorts(0x0203, &[4], o),
        rationals(0x0204, &[(10, 1)], o),
        rationals(0x0205, &[(21_633, 1_000)], o),
        raw(0x0207, FieldType::Ascii, b"S0089\0"),
        raw(0x0209, FieldType::Ascii, b"OLYMPUS DIGITAL\0"),
        raw(0x020d, FieldType::Ascii, b"Version 1.0\0"),
        raw(0x0404, FieldType::Ascii, b"FW\0"),
        srationals(0x1000, &[(-5, 2)], o),
        srationals(0x1001, &[(-6, 2)], o),
        srationals(0x1002, &[(-7, 2)], o),
        srationals(0x1003, &[(-8, 2)], o),
        shorts(0x1004, &[5], o),
        sshorts(0x1007, &[-9], o),
        sshorts(0x1008, &[-10], o),
        shorts(0x100b, &[6], o),
        rationals(0x100c, &[(7, 3)], o),
        shorts(0x1015, &[7, 8], o),
        shorts(0x1017, &[9, 10], o),
        shorts(0x1018, &[11, 12], o),
        raw(0x101a, FieldType::Ascii, b"BHP123\0"),
        srationals(0x1023, &[(-1, 3)], o),
        shorts(0x1029, &[13], o),
        longs(0x102e, &[4_032], o),
        longs(0x102f, &[3_024], o),
        rationals(0x1034, &[(5, 4)], o),
        shorts(0x103a, &[14], o),
    ]
}

fn equipment_tags(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0000, FieldType::Undefined, b"0100"),
        raw(0x0100, FieldType::Ascii, b"S0089\0"),
        raw(0x0101, FieldType::Ascii, b"BHP234\0"),
        raw(0x0102, FieldType::Ascii, b"4100\0"),
        rationals(0x0103, &[(21_633, 1_000)], o),
        longs(0x0104, &[0x1300], o),
        raw(0x0201, FieldType::Byte, &[0, 1, 2, 3, 4, 5]),
        raw(0x0202, FieldType::Ascii, b"ABC\0"),
        raw(0x0203, FieldType::Ascii, b"M.12-40mm F2.8\0"),
        longs(0x0204, &[0x1400], o),
        shorts(0x0205, &[0x15], o),
        shorts(0x0206, &[0x16], o),
        shorts(0x0207, &[12], o),
        shorts(0x0208, &[40], o),
        shorts(0x020a, &[0x17], o),
        shorts(0x020b, &[0x18], o),
        raw(0x0301, FieldType::Byte, &[9, 8, 7, 6, 5, 4]),
        shorts(0x1000, &[0x19], o),
        shorts(0x1001, &[0x1a], o),
    ]
}

fn settings_tags(o: ByteOrder) -> Vec<Entry> {
    vec![
        raw(0x0000, FieldType::Undefined, b"0101"),
        longs(0x0100, &[1], o),
        shorts(0x0200, &[2], o),
        shorts(0x0201, &[3], o),
        shorts(0x0202, &[4], o),
        srationals(0x0203, &[(-1, 3)], o),
        shorts(0x0300, &[5], o),
        shorts(0x0301, &[6, 7], o),
        shorts(0x0302, &[8, 9], o),
        shorts(0x0303, &[10], o),
        shorts(0x0400, &[11], o),
        srationals(0x0401, &[(-2, 3)], o),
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

fn full(o: ByteOrder) -> OlympusMakerNote {
    let subs = vec![(0x2010, equipment_tags(o)), (0x2020, settings_tags(o))];
    view(olympus2(o, main_tags(o), subs), o, 0)
}

#[test]
fn every_main_accessor_reads_its_own_tag() {
    for o in [LE, BE] {
        let note = full(o);
        let t = note.tags();
        assert_eq!(t.body_firmware_version(), Some("1.2"));
        assert_eq!(t.special_mode(), Some(&[0, 1, 2][..]));
        let codes = [t.quality(), t.macro_mode(), t.bw_mode(), t.flash_mode()];
        assert_eq!(codes, [Some(2), Some(3), Some(4), Some(5)]);
        assert_eq!(t.digital_zoom(), Some(Rational::from((10, 1))));
        let diagonal = Rational::from((21_633, 1_000));
        assert_eq!(t.focal_plane_diagonal(), Some(diagonal));
        assert_eq!(t.camera_type(), Some("S0089"));
        assert_eq!(t.camera_id(), Some("OLYMPUS DIGITAL"));
        assert_eq!(t.software(), Some("Version 1.0"));
        assert_eq!(t.firmware(), Some("FW"));
        let apex = [t.shutter_speed(), t.iso_speed(), t.aperture_value()];
        let want = [(-5, 2), (-6, 2), (-7, 2)].map(|r| Some(SRational::from(r)));
        assert_eq!(apex, want);
        assert_eq!(t.brightness(), Some(SRational::from((-8, 2))));
        assert_eq!(t.sensor_temperature(), Some(-9));
        assert_eq!(t.lens_temperature(), Some(-10));
        assert_eq!(t.focus_mode(), Some(6));
        assert_eq!(t.focus_distance(), Some(Rational::from((7, 3))));
        assert_eq!(t.white_balance(), Some(&[7, 8][..]));
        assert_eq!(t.red_balance(), Some(&[9, 10][..]));
        assert_eq!(t.blue_balance(), Some(&[11, 12][..]));
        assert_eq!(t.serial_number2(), Some("BHP123"));
        assert_eq!(t.flash_bias(), Some(SRational::from((-1, 3))));
        assert_eq!(t.contrast(), Some(13));
        assert_eq!(
            (t.image_width(), t.image_height()),
            (Some(4_032), Some(3_024))
        );
        assert_eq!(t.compression_ratio(), Some(Rational::from((5, 4))));
        assert_eq!(t.noise_reduction(), Some(14));
        assert!(note.unreadable_tags().is_empty());
    }
}

#[test]
fn every_equipment_accessor_reads_its_own_tag() {
    let note = full(LE);
    let eq = note.equipment().expect("Equipment");
    assert_eq!(eq.equipment_version(), Some(&b"0100"[..]));
    assert_eq!(eq.camera_type(), Some("S0089"));
    assert_eq!(eq.serial_number(), Some("BHP234"));
    assert_eq!(eq.internal_serial_number(), Some("4100"));
    assert_eq!(
        eq.focal_plane_diagonal(),
        Some(Rational::from((21_633, 1_000)))
    );
    assert_eq!(eq.body_firmware_version(), Some(0x1300));
    assert_eq!(eq.lens_type(), Some(&[0, 1, 2, 3, 4, 5][..]));
    assert_eq!(eq.lens_serial_number(), Some("ABC"));
    assert_eq!(eq.lens_model(), Some("M.12-40mm F2.8"));
    assert_eq!(eq.lens_firmware_version(), Some(0x1400));
    let apertures = [
        eq.max_aperture_at_min_focal(),
        eq.max_aperture_at_max_focal(),
        eq.max_aperture_at_current_focal(),
        eq.lens_properties(),
    ];
    assert_eq!(apertures, [0x15, 0x16, 0x17, 0x18].map(Some));
    assert_eq!(
        (eq.min_focal_length(), eq.max_focal_length()),
        (Some(12), Some(40))
    );
    assert_eq!(eq.extender(), Some(&[9, 8, 7, 6, 5, 4][..]));
    assert_eq!(
        (eq.flash_type(), eq.flash_model()),
        (Some(0x19), Some(0x1a))
    );
}

#[test]
fn every_camera_settings_accessor_reads_its_own_tag() {
    let note = full(BE);
    let cs = note.camera_settings().expect("CameraSettings");
    assert_eq!(cs.camera_settings_version(), Some(&b"0101"[..]));
    assert_eq!(cs.preview_image_valid(), Some(1));
    let codes = [
        cs.exposure_mode(),
        cs.ae_lock(),
        cs.metering_mode(),
        cs.macro_mode(),
        cs.af_search(),
        cs.flash_mode(),
        cs.white_balance(),
        cs.color_space(),
        cs.scene_mode(),
        cs.noise_reduction(),
        cs.distortion_correction(),
        cs.shading_compensation(),
        cs.quality(),
    ];
    let want = [2, 3, 4, 5, 10, 11, 12, 13, 14, 15, 16, 17, 26].map(Some);
    assert_eq!(codes, want);
    assert_eq!(cs.exposure_shift(), Some(SRational::from((-1, 3))));
    assert_eq!(cs.flash_exposure_comp(), Some(SRational::from((-2, 3))));
    assert_eq!(cs.focus_mode(), Some(&[6, 7][..]));
    assert_eq!(cs.focus_process(), Some(&[8, 9][..]));
    assert_eq!(cs.white_balance_temperature(), Some(5_300));
    assert_eq!(cs.custom_saturation(), Some(&[-1, -2, 2][..]));
    assert_eq!(cs.contrast_setting(), Some(&[-3, -4, 4][..]));
    assert_eq!(cs.sharpness_setting(), Some(&[-5, -6, 6][..]));
    assert_eq!(cs.gradation(), Some(&[-7, -8, -9][..]));
    assert_eq!(cs.picture_mode(), Some(&[18, 19][..]));
    assert_eq!(cs.art_filter(), Some(&[20, 21, 22, 23][..]));
    assert_eq!(cs.drive_mode(), Some(&[24, 25][..]));
    assert_eq!(cs.image_stabilization(), Some(27));
}

/// A retyped entry, or a scalar with two values, reads as `None` and stays in `ifd()`.
#[test]
fn a_retyped_or_multi_valued_tag_reads_as_none() {
    let o = LE;
    let entries = vec![
        longs(0x0104, &[1], o),
        shorts(0x0200, &[1], o),
        shorts(0x0201, &[1, 2], o),
        longs(0x1015, &[1], o),
        shorts(0x1007, &[1], o),
        sshorts(0x1008, &[1, 2], o),
        srationals(0x0204, &[(1, 1)], o),
        rationals(0x1000, &[(1, 1)], o),
        rationals(0x1001, &[(1, 1), (2, 1)], o),
        rationals(0x100c, &[(1, 1), (2, 1)], o),
    ];
    let eq = vec![
        raw(0x0000, FieldType::Byte, b"0100"),
        raw(0x0201, FieldType::Undefined, &[1; 6]),
    ];
    let cs = vec![shorts(0x0503, &[1], o)];
    let note = view(olympus2(o, entries, vec![(0x2010, eq), (0x2020, cs)]), o, 0);
    let t = note.tags();
    assert_eq!(t.body_firmware_version(), None);
    assert_eq!(t.special_mode(), None);
    assert_eq!(t.quality(), None);
    assert_eq!(t.white_balance(), None);
    assert_eq!(t.sensor_temperature(), None);
    assert_eq!(t.lens_temperature(), None);
    assert_eq!(t.digital_zoom(), None);
    assert_eq!(t.shutter_speed(), None);
    assert_eq!(t.iso_speed(), None);
    assert_eq!(t.focus_distance(), None);
    assert_eq!(note.ifd().get(0x0200), Some(&Value::Short(vec![1])));
    let eq = note.equipment().expect("Equipment");
    assert_eq!((eq.equipment_version(), eq.lens_type()), (None, None));
    let cs = note.camera_settings().expect("CameraSettings");
    assert_eq!(cs.custom_saturation(), None);
}

/// The pointer may be a `LONG`, an `SLONG` or an `IFD`, as exiv2 accepts each.
#[test]
fn a_subdirectory_pointer_of_each_accepted_type_is_followed() {
    let o = LE;
    for pointer in [FieldType::Long, FieldType::SLong, FieldType::Ifd] {
        let subs = vec![(0x2050, vec![shorts(0x0001, &[7], o)])];
        let bytes = note(header(o), o, 0, vec![], subs, pointer);
        let note = view(bytes, o, 0);
        let sub = note.subdirectory(0x2050).expect("FocusInfo");
        assert_eq!(sub.get(0x0001), Some(&Value::Short(vec![7])), "{pointer:?}");
        assert!(note.unreadable_tags().is_empty());
    }
}

#[test]
fn every_subdirectory_tag_is_read_and_no_other() {
    let o = BE;
    let subs = SUBDIRECTORIES.map(|tag| (tag, vec![shorts(0x0001, &[tag], o)]));
    let note = view(olympus2(o, vec![], subs.into()), o, 0);
    for tag in SUBDIRECTORIES {
        let sub = note.subdirectory(tag).expect("read");
        assert_eq!(
            sub.get(0x0001),
            Some(&Value::Short(vec![tag])),
            "{tag:#06x}"
        );
    }
    assert_eq!(note.subdirectory(0x2011), None);
    assert_eq!(note.subdirectory(0x0001), None);
}

/// A pointer of another type, an empty one, one past the note, or a directory whose own entry
/// is unreadable: each is named, and the rest still reads.
#[test]
fn an_unusable_subdirectory_is_named_unreadable() {
    let o = LE;
    let entries = vec![
        shorts(0x2010, &[12], o),
        raw(0x2020, FieldType::Long, &[]),
        longs(0x2030, &[0xffff], o),
        shorts(0x0201, &[2], o),
    ];
    let mut bytes = olympus2(o, entries, vec![(0x2040, vec![longs(0x0100, &[1, 2], o)])]);
    // The sub-IFD's one out-of-line value is its last 8 bytes: cut one off.
    bytes.pop();
    let note = view(bytes, o, 0);
    assert_eq!(note.unreadable_tags(), &[0x2010, 0x2020, 0x2030, 0x0100]);
    assert_eq!(note.subdirectory(0x2010), None);
    assert!(note.subdirectory(0x2040).expect("read").fields().is_empty());
    assert_eq!(note.tags().quality(), Some(2));
    assert!(note.equipment().is_none() && note.camera_settings().is_none());
}

/// An `Olympus1` note's entries at subdirectory numbers stay plain, and its offsets count from
/// the outer TIFF header, so where the note stands decides what reads.
#[test]
fn an_olympus1_note_has_no_subdirectories_and_absolute_offsets() {
    let o = BE;
    let subs = vec![(0x2010, equipment_tags(o))];
    let bytes = note(
        b"OLYMP\0\x01\0",
        o,
        300,
        main_tags(o),
        subs,
        FieldType::Long,
    );
    let note = view(bytes.clone(), o, 300);
    assert_eq!(note.dialect(), MakerNoteDialect::Olympus1);
    assert_eq!(note.subdirectory(0x2010), None);
    assert!(note.equipment().is_none());
    assert!(matches!(note.ifd().get(0x2010), Some(Value::Long(_))));
    assert_eq!(note.tags().camera_id(), Some("OLYMPUS DIGITAL"));
    assert!(note.unreadable_tags().is_empty());
    let mut stream = vec![0; 300];
    stream.extend_from_slice(&bytes);
    let layout = MakerNoteLayout::detect(MakerNoteVendor::Olympus, &bytes, o).expect("layout");
    let read = OlympusMakerNote::read(&stream[..], 300, layout).expect("reads");
    assert_eq!(read, Some(note));
    // Placed past where its values stand, an out-of-line value reads other bytes of the note.
    let misplaced = view(bytes, o, 400);
    assert_ne!(misplaced.tags().camera_id(), Some("OLYMPUS DIGITAL"));
}

/// An `OmSystem` note reads like an `Olympus2` one, its subdirectories counted from the note's
/// start wherever the note stands.
#[test]
fn an_om_system_note_reads_wherever_it_stands() {
    let o = LE;
    let subs = vec![(0x2010, equipment_tags(o))];
    let bytes = note(
        b"OM SYSTEM\0\0\0II\x04\0",
        o,
        0,
        main_tags(o),
        subs,
        FieldType::Ifd,
    );
    let note = view(bytes.clone(), o, 0);
    assert_eq!(note.dialect(), MakerNoteDialect::OmSystem);
    assert_eq!(
        note.equipment().and_then(|eq| eq.serial_number()),
        Some("BHP234")
    );
    assert_eq!(view(bytes, BE, 500), note);
}

/// A source that holds `bytes` but fails every read starting at or past `fail_at` as a
/// transport error.
struct Failing<'a> {
    bytes: &'a [u8],
    fail_at: u64,
}

impl ReadAt for Failing<'_> {
    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> gamut_core::Result<()> {
        if offset >= self.fail_at {
            return Err(gamut_core::Error::from(std::io::Error::other("transport")));
        }
        self.bytes.read_exact_at(offset, buf)
    }

    fn len(&mut self) -> gamut_core::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

#[test]
fn a_transport_failure_under_a_subdirectory_is_an_error() {
    let o = LE;
    let bytes = olympus2(o, vec![], vec![(0x2010, vec![shorts(0x0001, &[1], o)])]);
    let layout = MakerNoteLayout::detect(MakerNoteVendor::Olympus, &bytes, o).expect("layout");
    // The note's IFD is 12 + 2 + 12 + 4 bytes; the subdirectory follows it.
    let failing = Failing {
        bytes: &bytes,
        fail_at: 30,
    };
    let read = OlympusMakerNote::read(failing, 0, layout);
    assert!(matches!(read, Err(crate::ExifError::Core(_))));
    assert!(OlympusMakerNote::read(&bytes[..], 0, layout).is_ok_and(|n| n.is_some()));
}

/// A source over `bytes` that counts every byte read out of it.
struct Counting<'a> {
    bytes: &'a [u8],
    read: u64,
}

impl ReadAt for Counting<'_> {
    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> gamut_core::Result<()> {
        self.read += buf.len() as u64;
        self.bytes.read_exact_at(offset, buf)
    }

    fn len(&mut self) -> gamut_core::Result<u64> {
        Ok(self.bytes.len() as u64)
    }
}

/// #1274 review D4: all sixteen subdirectory pointers naming one subdirectory of four 64-byte
/// values re-read it once each (198 + 16 × 310 = 5 158 bytes of a 520-byte note) and held
/// sixteen copies, because the reader decodes an offset it has charged again for free. Each
/// distinct offset is read once: the note's 198-byte IFD (count, 16 entries, next pointer, every
/// value inline), then the subdirectory's 54-byte IFD and its 256 bytes of values, once.
#[test]
fn sixteen_pointers_naming_one_subdirectory_read_it_once() {
    let o = LE;
    let sub_at = 12 + 2 + 12 * 16 + 4;
    let pointers: Vec<Entry> = SUBDIRECTORIES
        .iter()
        .map(|&tag| entry(tag, FieldType::Ifd, 1, o.pack_u32(sub_at).into()))
        .collect();
    let values: Vec<Entry> = (0..4)
        .map(|i| raw(0x0001 + i, FieldType::Undefined, &[i as u8; 64]))
        .collect();
    let mut bytes = header(o).to_vec();
    bytes.extend_from_slice(&ifd(&pointers, o, 12));
    bytes.extend_from_slice(&ifd(&values, o, sub_at));
    assert_eq!(bytes.len(), 520);
    let layout = MakerNoteLayout::detect(MakerNoteVendor::Olympus, &bytes, o).expect("layout");
    let mut source = Counting {
        bytes: &bytes,
        read: 0,
    };
    let note = OlympusMakerNote::read(&mut source, 0, layout)
        .expect("reads")
        .expect("Olympus");
    assert_eq!(source.read, 198 + 54 + 256);
    for tag in SUBDIRECTORIES {
        let sub = note.subdirectory(tag).expect("read");
        assert_eq!(sub.fields().len(), 4, "{tag:#06x}");
    }
    assert!(note.unreadable_tags().is_empty());
}

/// A note whose `Equipment` and `CameraSettings` pointers share one offset, read from bytes.
fn shared_pointers() -> OlympusMakerNote {
    let o = LE;
    let sub_at = 12 + 2 + 12 * 2 + 4;
    let pointers: Vec<Entry> = [EQUIPMENT, CAMERA_SETTINGS]
        .iter()
        .map(|&tag| entry(tag, FieldType::Ifd, 1, o.pack_u32(sub_at).into()))
        .collect();
    let mut bytes = header(o).to_vec();
    bytes.extend_from_slice(&ifd(&pointers, o, 12));
    bytes.extend_from_slice(&ifd(&equipment_tags(o), o, sub_at));
    view(bytes, o, 0)
}

/// #1274 review D5: which slots share a stored directory is how the read deduplicated offsets,
/// so equality compares what each tag resolves to, not the slot indices.
#[test]
fn shared_pointers_equal_distinct_offsets_of_equal_contents() {
    let shared = shared_pointers();
    assert_eq!(shared.directories.len(), 1);
    let mut distinct = shared.clone();
    distinct.directories.push(distinct.directories[0].clone());
    distinct.subdirectories[1] = Some(1);
    assert_eq!(shared, distinct);
}

/// Each part the equality reads, changed alone, tells two notes apart.
#[test]
fn each_compared_part_alone_tells_notes_apart() {
    let shared = shared_pointers();
    let mut dialect = shared.clone();
    dialect.dialect = MakerNoteDialect::OmSystem;
    let mut ifd = shared.clone();
    ifd.ifd = Ifd::new();
    let mut unreadable = shared.clone();
    unreadable.unreadable.push(EQUIPMENT);
    let mut subdirectory = shared.clone();
    subdirectory.subdirectories[1] = None;
    for changed in [dialect, ifd, unreadable, subdirectory] {
        assert_ne!(shared, changed);
    }
}

#[test]
fn only_an_olympus_layout_is_read() {
    let bytes = olympus2(LE, main_tags(LE), vec![]);
    for vendor in [MakerNoteVendor::Canon, MakerNoteVendor::Unknown] {
        let maker = MakerNote {
            vendor,
            bytes: bytes.clone(),
        };
        assert_eq!(maker.olympus(LE, 0).expect("not an error"), None);
    }
}
