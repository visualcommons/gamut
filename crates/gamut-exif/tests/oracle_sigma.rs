//! The Sigma `MakerNote` view against exiv2 (issue #986): the same TIFF stream decoded by
//! `SigmaMakerNote` and by exiv2's `sigmamn_int.cpp`, compared tag by tag through `exif_get`.
//!
//! The note — `SIGMA\0\0\0` or `FOVEON\0\0` and two version bytes, its IFD at byte 10 in the outer
//! byte order and offsets from the TIFF header — is built here and placed by gamut's own writer;
//! exiv2 then has to find it through `Make` and the Exif sub-IFD exactly as it does in a camera
//! file. The corpus holds no Sigma file, so the note is synthetic. Requires the
//! `third_party/exiv2` + `third_party/expat` submodules and a C++ toolchain.

use exiv2_oracle::exif_get;
use gamut_exif::{
    ByteOrder, Exif, ExifTag, ExifWriter, FieldType, MakerNoteDialect, SigmaMakerNote, Value,
};

/// The twenty-three typed tags of `references/exif/sigma/README.md`, each with the text a Sigma
/// body could write: four short enough to lie inside the entry, the rest out of line, so both
/// placements and the file-absolute offsets are exercised.
const ENTRIES: [(u16, &[u8]); 23] = [
    (0x0002, b"1234567\0"),
    (0x0003, b"SINGLE\0"),
    (0x0004, b"HI\0"),
    (0x0005, b"AF-S\0"),
    (0x0006, b"AF\0"),
    (0x0007, b"Auto\0"),
    (0x0008, b"P\0"),
    (0x0009, b"8\0"),
    (0x000a, b"17-70mm\0"),
    (0x000b, b"sRGB\0"),
    (0x000c, b"Expo:+0.3\0"),
    (0x000d, b"Cont:-0.2\0"),
    (0x000e, b"Shad:+0.1\0"),
    (0x000f, b"High:-0.4\0"),
    (0x0010, b"Satu:+0.5\0"),
    (0x0011, b"Shar:-0.6\0"),
    (0x0012, b"Fill:+0.7\0"),
    (0x0014, b"CC:0,0,1\0"),
    (0x0015, b"Custom Settings\0"),
    (0x0016, b"Qual:12\0"),
    (0x0017, b"1.03\0\0\0\0"),
    (0x0018, b"Sigma Photo Pro\0"),
    (0x0019, b"1 of 3\0"),
];

/// A Sigma note as a body writes it under `signature`: the header, an IFD in `order` with a zero
/// next-IFD pointer, and every out-of-line value after it, addressed from the TIFF header with the
/// note at `note_at`.
fn sigma_note(signature: &[u8], order: ByteOrder, note_at: u32) -> Vec<u8> {
    let count = u16::try_from(ENTRIES.len()).expect("small");
    let mut note = signature.to_vec();
    let header_len = u32::try_from(note.len()).expect("small");
    let mut data_at = header_len + 2 + 12 * u32::from(count) + 4;
    note.extend_from_slice(&order.pack_u16(count));
    let mut data = Vec::new();
    for (tag, text) in ENTRIES {
        let len = u32::try_from(text.len()).expect("small");
        note.extend_from_slice(&order.pack_u16(tag));
        note.extend_from_slice(&order.pack_u16(FieldType::Ascii.code()));
        note.extend_from_slice(&order.pack_u32(len));
        if text.len() <= 4 {
            let mut word = text.to_vec();
            word.resize(4, 0);
            note.extend_from_slice(&word);
        } else {
            note.extend_from_slice(&order.pack_u32(note_at + data_at));
            data.extend_from_slice(text);
            data_at += len;
        }
    }
    note.extend_from_slice(&[0; 4]);
    note.extend_from_slice(&data);
    note
}

/// A bare TIFF stream whose Exif sub-IFD carries the Sigma note under `make`, plus the note's
/// position in it.
///
/// The position is not known until the writer lays the stream out, so a placeholder of the note's
/// length is written first, and the real note is then set into the parsed model, whose pin keeps it
/// at that same position (issue #263).
fn sigma_stream(signature: &[u8], order: ByteOrder, make: &str) -> (Vec<u8>, u64) {
    let writer = ExifWriter::new().with_marker(false);
    let mut exif = Exif::new(order);
    exif.set_tag(ExifTag::Make, Value::Ascii(make.into()));
    exif.set_tag(ExifTag::Model, Value::Ascii("SIGMA SD15".into()));
    let placeholder = vec![0; sigma_note(signature, order, 0).len()];
    exif.set_tag(ExifTag::MakerNote, Value::Undefined(placeholder));
    let mut parsed = Exif::parse(&writer.write(&exif).expect("write")).expect("parse");
    let note_at = parsed.maker_note_offset().expect("an out-of-line note");
    let note = sigma_note(
        signature,
        order,
        u32::try_from(note_at).expect("small stream"),
    );
    parsed.set_tag(ExifTag::MakerNote, Value::Undefined(note));
    let stream = writer.write(&parsed).expect("write");
    let reparsed = Exif::parse(&stream).expect("parse");
    assert_eq!(reparsed.maker_note_offset(), Some(note_at), "the pin held");
    (stream, note_at)
}

/// Every stream the checks run on: both signatures, each under the `Make` that writes it, in both
/// outer byte orders (exiv2 registers `SIGMA` and `FOVEON` with the same reader).
fn streams() -> Vec<(String, Vec<u8>, u64)> {
    let mut streams = Vec::new();
    for (signature, make) in [
        (b"SIGMA\0\0\0\x01\0", "SIGMA"),
        (b"FOVEON\0\0\x01\0", "FOVEON"),
    ] {
        for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            let (stream, note_at) = sigma_stream(signature, order, make);
            streams.push((format!("{make} {order:?}"), stream, note_at));
        }
    }
    streams
}

/// The view `MakerNote::sigma` builds from the parsed model.
fn view(stream: &[u8]) -> SigmaMakerNote {
    let exif = Exif::parse(stream).expect("parse");
    let note = exif.maker_note().expect("a note");
    let at = exif.maker_note_offset().expect("an offset");
    note.sigma(exif.byte_order(), at)
        .expect("reads")
        .expect("a Sigma note")
}

/// exiv2's value for `key` in `stream`.
fn exiv2(stream: &[u8], key: &str) -> String {
    exif_get(stream, key).unwrap_or_else(|error| panic!("exiv2 {key}: {error}"))
}

/// Each accessor against exiv2's key of the staked name, so the names in
/// `references/exif/sigma/README.md` are checked too.
#[test]
fn every_typed_accessor_agrees_with_exiv2() {
    for (label, stream, _) in streams() {
        let view = view(&stream);
        let ours = [
            ("SerialNumber", view.serial_number()),
            ("DriveMode", view.drive_mode()),
            ("ResolutionMode", view.resolution_mode()),
            ("AutofocusMode", view.autofocus_mode()),
            ("FocusSetting", view.focus_setting()),
            ("WhiteBalance", view.white_balance()),
            ("ExposureMode", view.exposure_mode()),
            ("MeteringMode", view.metering_mode()),
            ("LensRange", view.lens_range()),
            ("ColorSpace", view.color_space()),
            ("Exposure", view.exposure()),
            ("Contrast", view.contrast()),
            ("Shadow", view.shadow()),
            ("Highlight", view.highlight()),
            ("Saturation", view.saturation()),
            ("Sharpness", view.sharpness()),
            ("FillLight", view.fill_light()),
            ("ColorAdjustment", view.color_adjustment()),
            ("AdjustmentMode", view.adjustment_mode()),
            ("Quality", view.quality()),
            ("Firmware", view.firmware()),
            ("Software", view.software()),
            ("AutoBracket", view.auto_bracket()),
        ];
        for (name, ours) in ours {
            let key = format!("Exif.Sigma.{name}");
            assert_eq!(
                Some(exiv2(&stream, &key)),
                ours.map(str::to_owned),
                "{key} {label}"
            );
        }
    }
}

/// Every entry the view holds is one exiv2 reads with the same value, and none was unreadable.
#[test]
fn every_entry_agrees_with_exiv2() {
    for (label, stream, _) in streams() {
        let view = view(&stream);
        assert!(view.unreadable_tags().is_empty(), "{label}");
        assert_eq!(view.ifd().fields().len(), ENTRIES.len(), "{label}");
        for field in view.ifd().fields() {
            let Value::Ascii(text) = &field.value else {
                panic!("unexpected value {:?}", field.value);
            };
            let ours = text.split('\0').next().unwrap_or_default();
            let key = format!("Exif.Sigma.0x{:04x}", field.tag);
            assert_eq!(exiv2(&stream, &key), ours, "{key} {label}");
        }
    }
}

/// Reading through the whole stream, as exiv2 does, yields the view the note's bytes alone give.
#[test]
fn the_stream_and_the_note_alone_give_the_same_view() {
    for (label, stream, note_at) in streams() {
        let exif = Exif::parse(&stream).expect("parse");
        let layout = exif.maker_note_layout().expect("a layout");
        assert_eq!(layout.dialect, MakerNoteDialect::Sigma, "{label}");
        let read = SigmaMakerNote::read(&stream[..], note_at, layout).expect("reads");
        assert_eq!(read, Some(view(&stream)), "{label}");
    }
}

/// Building the view changes nothing: the unmodified model re-emits the stream byte for byte.
#[test]
fn an_unmodified_sigma_stream_round_trips_byte_identically() {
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
