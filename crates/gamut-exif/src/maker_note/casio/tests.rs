//! Unit tests of the Casio view, beside it because they read its private tag numbers.

use gamut_ifd::ByteOrder::{BigEndian as BE, LittleEndian as LE};
use gamut_ifd::{ByteOrder, FieldType};

use super::super::{MakerNote, MakerNoteVendor};
use super::*;

/// One IFD entry to lay out: tag, field type, count, and the value's bytes in the note's order.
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
        count: count as u32,
        bytes,
    }
}

fn shorts_entry(tag: u16, values: &[u16], order: ByteOrder) -> Entry {
    let bytes = values.iter().flat_map(|&v| order.pack_u16(v)).collect();
    entry(tag, FieldType::Short, values.len(), bytes)
}

fn long_entry(tag: u16, value: u32, order: ByteOrder) -> Entry {
    entry(tag, FieldType::Long, 1, order.pack_u32(value).to_vec())
}

fn rational_entry(tag: u16, value: (u32, u32), order: ByteOrder) -> Entry {
    let bytes = [order.pack_u32(value.0), order.pack_u32(value.1)].concat();
    entry(tag, FieldType::Rational, 1, bytes)
}

fn octets_entry(tag: u16, ty: FieldType, values: &[u8]) -> Entry {
    entry(tag, ty, values.len(), values.to_vec())
}

fn ascii(tag: u16, text: &[u8]) -> Entry {
    octets_entry(tag, FieldType::Ascii, text)
}

/// A note: `header`, then an IFD in `order` with a zero next-IFD pointer, then each
/// out-of-line value, addressed from `base` (the TIFF header's position relative to the note,
/// so `note_at`).
fn note(header: &[u8], entries: &[Entry], order: ByteOrder, base: u32) -> Vec<u8> {
    let count = entries.len() as u32;
    let mut data_at = header.len() as u32 + 2 + 12 * count + 4;
    let mut ifd = header.to_vec();
    ifd.extend_from_slice(&order.pack_u16(count as u16));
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
            ifd.extend_from_slice(&order.pack_u32(base + data_at));
            data.extend_from_slice(&entry.bytes);
            data_at += entry.bytes.len() as u32;
        }
    }
    ifd.extend_from_slice(&[0; 4]);
    ifd.extend_from_slice(&data);
    ifd
}

const QVC: &[u8] = b"QVC\0\0\0";

fn casio(bytes: Vec<u8>) -> MakerNote {
    MakerNote {
        vendor: MakerNoteVendor::Casio,
        bytes,
    }
}

/// One entry per type 1 accessor, each holding a value no other accessor's tag holds, so
/// reading the wrong tag is always visible.
fn every_tag1(order: ByteOrder) -> Vec<Entry> {
    use tag1::*;
    let s = |tag, value| shorts_entry(tag, &[value], order);
    vec![
        s(RECORDING_MODE, 101),
        s(QUALITY, 102),
        s(FOCUS_MODE, 103),
        s(FLASH_MODE, 104),
        s(FLASH_INTENSITY, 105),
        long_entry(OBJECT_DISTANCE, 1_234_567, order),
        s(WHITE_BALANCE, 107),
        long_entry(DIGITAL_ZOOM, 0x1_3333, order),
        s(SHARPNESS, 109),
        s(CONTRAST, 110),
        s(SATURATION, 111),
        s(ISO, 112),
        ascii(FIRMWARE_DATE, b"0012260911\0"),
        s(ENHANCEMENT, 114),
        s(COLOR_FILTER, 115),
        s(AF_POINT, 116),
        s(FLASH_INTENSITY2, 117),
        s(CCD_SENSITIVITY, 118),
        octets_entry(PRINT_IM, FieldType::Undefined, b"PrintIM\x000300"),
    ]
}

fn assert_every_tag1(view: &CasioMakerNote) {
    let tags = view.casio1().expect("type 1 tags");
    assert_eq!(tags.recording_mode(), Some(101));
    assert_eq!(tags.quality(), Some(102));
    assert_eq!(tags.focus_mode(), Some(103));
    assert_eq!(tags.flash_mode(), Some(104));
    assert_eq!(tags.flash_intensity(), Some(105));
    assert_eq!(tags.object_distance(), Some(1_234_567));
    assert_eq!(tags.white_balance(), Some(107));
    assert_eq!(tags.digital_zoom(), Some(0x1_3333));
    assert_eq!(tags.sharpness(), Some(109));
    assert_eq!(tags.contrast(), Some(110));
    assert_eq!(tags.saturation(), Some(111));
    assert_eq!(tags.iso(), Some(112));
    assert_eq!(tags.firmware_date(), Some("0012260911"));
    assert_eq!(tags.enhancement(), Some(114));
    assert_eq!(tags.color_filter(), Some(115));
    assert_eq!(tags.af_point(), Some(116));
    assert_eq!(tags.flash_intensity2(), Some(117));
    assert_eq!(tags.ccd_sensitivity(), Some(118));
    assert_eq!(tags.print_im(), Some(&b"PrintIM\x000300"[..]));
    assert_eq!(view.ifd().fields().len(), 19);
    assert!(view.unreadable_tags().is_empty());
    assert!(view.casio2().is_none());
}

/// One entry per type 2 accessor, as [`every_tag1`]: `ArtModeParameters` as the `BYTE` array
/// ExifTool records, the other octet tags as `UNDEFINED`.
fn every_tag2() -> Vec<Entry> {
    use tag2::*;
    let order = BE;
    let s = |tag, value| shorts_entry(tag, &[value], order);
    vec![
        shorts_entry(PREVIEW_IMAGE_SIZE, &[640, 480], order),
        long_entry(PREVIEW_IMAGE_LENGTH, 20_001, order),
        long_entry(PREVIEW_IMAGE_START, 20_002, order),
        s(QUALITY_MODE, 201),
        s(IMAGE_SIZE, 202),
        s(FOCUS_MODE, 203),
        s(ISO_SPEED, 204),
        s(WHITE_BALANCE, 205),
        rational_entry(FOCAL_LENGTH, (63, 10), order),
        s(SATURATION, 206),
        s(CONTRAST, 207),
        s(SHARPNESS, 208),
        octets_entry(PRINT_IM, FieldType::Undefined, b"PrintIM\x000250"),
        octets_entry(
            PREVIEW_IMAGE,
            FieldType::Undefined,
            &[0xFF, 0xD8, 0xFF, 0xD9],
        ),
        ascii(FIRMWARE_DATE, b"0703150800\0"),
        shorts_entry(WHITE_BALANCE_BIAS, &[209, 210], order),
        s(WHITE_BALANCE2, 211),
        shorts_entry(AF_POINT_POSITION, &[1, 2, 3, 4], order),
        long_entry(OBJECT_DISTANCE, 2_345_678, order),
        s(FLASH_DISTANCE, 212),
        octets_entry(SPECIAL_EFFECT_MODE, FieldType::Byte, &[5, 6, 7]),
        octets_entry(FACE_INFO, FieldType::Undefined, &[8, 9, 10, 11, 12]),
        octets_entry(FACES_DETECTED, FieldType::Byte, &[13]),
        s(RECORD_MODE, 213),
        s(RELEASE_MODE, 214),
        s(QUALITY, 215),
        s(FOCUS_MODE2, 216),
        ascii(HOMETOWN_CITY, b"Tokyo\0"),
        s(BEST_SHOT_MODE, 217),
        s(AUTO_ISO, 218),
        s(AF_MODE, 219),
        octets_entry(SHARPNESS2, FieldType::Undefined, &[14, 15]),
        octets_entry(CONTRAST2, FieldType::Undefined, &[16, 17]),
        octets_entry(SATURATION2, FieldType::Undefined, &[18, 19]),
        s(ISO, 220),
        s(COLOR_MODE, 221),
        s(ENHANCEMENT, 222),
        s(COLOR_FILTER, 223),
        s(ART_MODE, 224),
        s(SEQUENCE_NUMBER, 225),
        s(IMAGE_STABILIZATION, 226),
        s(LIGHTING_MODE, 227),
        s(PORTRAIT_REFINER, 228),
        s(SPECIAL_EFFECT_LEVEL, 229),
        s(SPECIAL_EFFECT_SETTING, 230),
        s(DRIVE_MODE, 231),
        octets_entry(ART_MODE_PARAMETERS, FieldType::Byte, &[20, 21, 22]),
        shorts_entry(CAPTURE_FRAME_RATE, &[232, 233], order),
        s(VIDEO_QUALITY, 234),
    ]
}

fn assert_every_tag2(view: &CasioMakerNote) {
    let tags = view.casio2().expect("type 2 tags");
    assert_eq!(tags.preview_image_size(), Some(&[640, 480][..]));
    assert_eq!(tags.preview_image_length(), Some(20_001));
    assert_eq!(tags.preview_image_start(), Some(20_002));
    assert_eq!(tags.quality_mode(), Some(201));
    assert_eq!(tags.image_size(), Some(202));
    assert_eq!(tags.focus_mode(), Some(203));
    assert_eq!(tags.iso_speed(), Some(204));
    assert_eq!(tags.white_balance(), Some(205));
    assert_eq!(tags.focal_length(), Some(Rational { num: 63, den: 10 }));
    assert_eq!(tags.saturation(), Some(206));
    assert_eq!(tags.contrast(), Some(207));
    assert_eq!(tags.sharpness(), Some(208));
    assert_eq!(tags.print_im(), Some(&b"PrintIM\x000250"[..]));
    assert_eq!(tags.preview_image(), Some(&[0xFF, 0xD8, 0xFF, 0xD9][..]));
    assert_eq!(tags.firmware_date(), Some("0703150800"));
    assert_eq!(tags.white_balance_bias(), Some(&[209, 210][..]));
    assert_eq!(tags.white_balance2(), Some(211));
    assert_eq!(tags.af_point_position(), Some(&[1, 2, 3, 4][..]));
    assert_eq!(tags.object_distance(), Some(2_345_678));
    assert_eq!(tags.flash_distance(), Some(212));
    assert_eq!(tags.special_effect_mode(), Some(&[5, 6, 7][..]));
    assert_eq!(tags.face_info(), Some(&[8, 9, 10, 11, 12][..]));
    assert_eq!(tags.faces_detected(), Some(13));
    assert_eq!(tags.record_mode(), Some(213));
    assert_eq!(tags.release_mode(), Some(214));
    assert_eq!(tags.quality(), Some(215));
    assert_eq!(tags.focus_mode2(), Some(216));
    assert_eq!(tags.hometown_city(), Some("Tokyo"));
    assert_eq!(tags.best_shot_mode(), Some(217));
    assert_eq!(tags.auto_iso(), Some(218));
    assert_eq!(tags.af_mode(), Some(219));
    assert_eq!(tags.sharpness2(), Some(&[14, 15][..]));
    assert_eq!(tags.contrast2(), Some(&[16, 17][..]));
    assert_eq!(tags.saturation2(), Some(&[18, 19][..]));
    assert_eq!(tags.iso(), Some(220));
    assert_eq!(tags.color_mode(), Some(221));
    assert_eq!(tags.enhancement(), Some(222));
    assert_eq!(tags.color_filter(), Some(223));
    assert_eq!(tags.art_mode(), Some(224));
    assert_eq!(tags.sequence_number(), Some(225));
    assert_eq!(tags.image_stabilization(), Some(226));
    assert_eq!(tags.lighting_mode(), Some(227));
    assert_eq!(tags.portrait_refiner(), Some(228));
    assert_eq!(tags.special_effect_level(), Some(229));
    assert_eq!(tags.special_effect_setting(), Some(230));
    assert_eq!(tags.drive_mode(), Some(231));
    assert_eq!(tags.art_mode_parameters(), Some(&[20, 21, 22][..]));
    assert_eq!(tags.capture_frame_rate(), Some(&[232, 233][..]));
    assert_eq!(tags.video_quality(), Some(234));
    assert_eq!(view.ifd().fields().len(), 49);
    assert!(view.unreadable_tags().is_empty());
    assert!(view.casio1().is_none());
}

#[test]
fn every_type_1_accessor_reads_its_own_tag_in_either_order() {
    for order in [LE, BE] {
        let note = casio(note(&[], &every_tag1(order), order, 300));
        let view = note.casio(order, 300).expect("reads").expect("a view");
        assert_eq!(view.dialect(), MakerNoteDialect::Casio1);
        assert_every_tag1(&view);
    }
}

/// A type 2 note is big-endian whatever the outer stream says.
#[test]
fn every_type_2_accessor_reads_its_own_tag_in_either_outer_order() {
    for outer in [LE, BE] {
        let note = casio(note(QVC, &every_tag2(), BE, 300));
        let view = note.casio(outer, 300).expect("reads").expect("a view");
        assert_eq!(view.dialect(), MakerNoteDialect::Casio2);
        assert_every_tag2(&view);
    }
}

/// A type 1 note has no byte-order mark: its IFD is read in the outer stream's order.
#[test]
fn the_outer_order_decides_a_type_1_byte_order() {
    let entries = [shorts_entry(tag1::QUALITY, &[0x0102], BE)];
    let bytes = note(&[], &entries, BE, 0);
    let as_be = casio(bytes.clone())
        .casio(BE, 0)
        .expect("reads")
        .expect("a view");
    assert_eq!(as_be.casio1().expect("type 1").quality(), Some(0x0102));
    // Read little-endian, the one-entry count is 256 entries that do not fit: an error.
    assert!(casio(bytes).casio(LE, 0).is_err());
}

/// The type 1 and type 2 tables reuse numbers: `0x000d` is type 1's `Saturation` and type 2's
/// `FocusMode`, and each dialect's view reads it under its own name only.
#[test]
fn a_shared_tag_number_reads_under_its_dialects_name() {
    let entries = [shorts_entry(0x000d, &[7], BE)];
    let type1 = casio(note(&[], &entries, BE, 0))
        .casio(BE, 0)
        .expect("reads")
        .expect("a view");
    assert_eq!(type1.casio1().expect("type 1").saturation(), Some(7));
    let type2 = casio(note(QVC, &entries, BE, 0))
        .casio(BE, 0)
        .expect("reads")
        .expect("a view");
    assert_eq!(type2.casio2().expect("type 2").focus_mode(), Some(7));
}

/// Offsets count from the TIFF header: read as if the note stood at the stream's start, every
/// out-of-line value points past it, while the whole stream reads the same as the note alone.
#[test]
fn offsets_count_from_the_tiff_header() {
    let bytes = note(QVC, &every_tag2(), BE, 300);
    let view = casio(bytes.clone())
        .casio(BE, 0)
        .expect("reads")
        .expect("a view");
    let tags = view.casio2().expect("type 2");
    assert_eq!(tags.hometown_city(), None);
    assert!(view.unreadable_tags().contains(&tag2::HOMETOWN_CITY));
    // An inline value has no offset and reads wherever the note stands.
    assert_eq!(tags.quality(), Some(215));
    let mut stream = vec![0; 300];
    stream.extend_from_slice(&bytes);
    let layout = casio(bytes.clone()).layout(LE).expect("a layout");
    let read = CasioMakerNote::read(&stream[..], 300, layout).expect("reads");
    assert_eq!(read, casio(bytes).casio(LE, 300).expect("reads"));
}

/// The IFD ends in a next-IFD pointer: a note cut inside it is an error, not an empty view.
#[test]
fn a_note_without_its_next_ifd_pointer_is_an_error() {
    let bytes = note(&[], &[shorts_entry(tag1::ISO, &[50], LE)], LE, 0);
    assert_eq!(bytes.len(), 2 + 12 + 4);
    let layout = casio(bytes.clone()).layout(LE).expect("a layout");
    assert!(CasioMakerNote::read(&bytes[..], 0, layout).is_ok());
    assert!(CasioMakerNote::read(&bytes[..bytes.len() - 1], 0, layout).is_err());
}

/// A scalar reads only as exiv2's type with one value; an array tag comes back whole whatever
/// its count.
#[test]
fn a_scalar_needs_exiv2s_type_and_one_value() {
    let order = LE;
    let entries = [
        shorts_entry(tag1::QUALITY, &[1, 2], order),
        long_entry(tag1::ISO, 100, order),
        shorts_entry(tag1::OBJECT_DISTANCE, &[3], order),
    ];
    let view = casio(note(&[], &entries, order, 0))
        .casio(order, 0)
        .expect("reads")
        .expect("a view");
    let tags = view.casio1().expect("type 1");
    assert_eq!(tags.quality(), None);
    assert_eq!(tags.iso(), None);
    assert_eq!(tags.object_distance(), None);
    let entries = [shorts_entry(tag2::PREVIEW_IMAGE_SIZE, &[1], BE)];
    let view = casio(note(QVC, &entries, BE, 0))
        .casio(order, 0)
        .expect("reads")
        .expect("a view");
    assert_eq!(
        view.casio2().expect("type 2").preview_image_size(),
        Some(&[1][..])
    );
}

/// An octet tag reads from an `UNDEFINED` and from a `BYTE` entry, and from nothing else.
#[test]
fn an_octet_tag_reads_from_undefined_or_byte_only() {
    for (ty, expected) in [
        (FieldType::Undefined, Some(&[1, 2, 3][..])),
        (FieldType::Byte, Some(&[1, 2, 3][..])),
        (FieldType::Ascii, None),
    ] {
        let entries = [octets_entry(tag1::PRINT_IM, ty, &[1, 2, 3])];
        let view = casio(note(&[], &entries, LE, 0))
            .casio(LE, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(
            view.casio1().expect("type 1").print_im(),
            expected,
            "{ty:?}"
        );
    }
}

#[test]
fn an_absent_tag_reads_as_none() {
    let entries = [shorts_entry(tag1::ISO, &[50], LE)];
    let view = casio(note(&[], &entries, LE, 0))
        .casio(LE, 0)
        .expect("reads")
        .expect("a view");
    let tags = view.casio1().expect("type 1");
    assert_eq!(tags.iso(), Some(50));
    assert_eq!(tags.recording_mode(), None);
    assert_eq!(tags.print_im(), None);
}

#[test]
fn only_a_casio_layout_is_read() {
    let bytes = note(&[], &[shorts_entry(tag1::ISO, &[50], LE)], LE, 0);
    // A Canon note is laid out exactly as a type 1 note, so it has a layout, which the view
    // refuses by dialect; an unknown vendor's note has no layout at all.
    for vendor in [MakerNoteVendor::Canon, MakerNoteVendor::Unknown] {
        let other = MakerNote {
            vendor,
            bytes: bytes.clone(),
        };
        assert_eq!(other.casio(LE, 0).expect("not an error"), None);
    }
    assert!(
        MakerNote {
            vendor: MakerNoteVendor::Canon,
            bytes: bytes.clone(),
        }
        .layout(LE)
        .is_some()
    );
    // A Casio `Make` over a note too short for one entry has no layout.
    assert_eq!(
        casio(bytes[..13].to_vec())
            .casio(LE, 0)
            .expect("not an error"),
        None
    );
}
