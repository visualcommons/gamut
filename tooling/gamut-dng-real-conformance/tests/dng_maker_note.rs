//! `gamut-exif`'s in-camera `DNGPrivateData` MakerNote reader against real camera DNGs
//! (gamut issues #1325 and #1334).
//!
//! A Pentax, Ricoh or Pentax-built Samsung body writing a DNG puts its Pentax-format MakerNote
//! straight into the 0th IFD's `DNGPrivateData` (`0xC634`), as the whole block: `PENTAX \0` or
//! `SAMSUNG\0` + mark with the IFD at byte 10, or `RICOH\0` + mark with the IFD at byte 8
//! (`references/exif/pentax/README.md`, "The note in a DNG's `DNGPrivateData`"). `crates/gamut-exif` holds
//! those shapes to synthetic fixtures; these are the bodies' own bytes, read through
//! `Exif::dng_maker_note` and the `Pentax` view.
//!
//! The `PENTAX \0` note is held to exiv2, which reads it into its `Exif.PentaxDng.*` keys
//! (`tooling/exiv2-oracle`, the oracle `crates/gamut-exif/tests/oracle_pentax.rs` uses). exiv2 has
//! no reader for the `RICOH\0` and `SAMSUNG\0` shapes, so those notes' model and capture time are
//! held to the DNG's own `Model` and `DateTime` instead.

use exiv2_oracle::{exif_get, exif_print};
use gamut_dng_real_conformance::{Sample, corpus_dir, manifest};
use gamut_exif::{AdobeMakerNote, Exif, ExifTag, IfdKind, MakerNoteVendor, PentaxMakerNote, Value};

/// `DNGPrivateData` (DNG 1.7.1 Chapter 4): the 0th-IFD tag an in-camera note fills.
const DNG_PRIVATE_DATA: u16 = 0xc634;

/// The model codes of the corpus's Pentax-format bodies, as exiv2's `pentaxModel` table names
/// them (`third_party/exiv2/src/pentaxmn_int.cpp`, lines 73, 146 and 168), less the `Samsung ` it
/// puts before `GX10`: the DNG's own `Model` spells the make `SAMSUNG`.
const MODEL_IDS: [(u32, &str); 3] = [(0x12c20, "GX10"), (0x12fb6, "K-50"), (0x1329a, "GR IIIx")];

/// One corpus file whose manifest names an in-camera note: its bytes, parsed EXIF, and the note
/// `Exif::dng_maker_note` returned for it.
struct InCamera {
    path: String,
    data: Vec<u8>,
    exif: Exif,
    note: AdobeMakerNote,
    dialect: String,
}

/// Reads a sample and parses its EXIF: a DNG is a TIFF stream from byte 0.
fn parse(sample: &Sample) -> (Vec<u8>, Exif) {
    let path = corpus_dir().join(&sample.path);
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let exif = Exif::parse(&data).unwrap_or_else(|e| panic!("{}: parse: {e}", sample.path));
    (data, exif)
}

/// The 0th IFD's `DNGPrivateData` bytes, if the file has the tag.
fn private_data(exif: &Exif) -> Option<&[u8]> {
    match exif.get(IfdKind::Image, DNG_PRIVATE_DATA)? {
        Value::Byte(bytes) | Value::Undefined(bytes) => Some(bytes),
        other => panic!("DNGPrivateData of an unexpected type: {other:?}"),
    }
}

/// The note the body itself wrote into `DNGPrivateData`: what `Exif::dng_maker_note` returns,
/// unless the block is an `Adobe\0MakN` record a converter wrote around a moved note.
fn in_camera_note(exif: &Exif) -> Option<AdobeMakerNote> {
    let adobe = private_data(exif).is_some_and(|block| block.starts_with(b"Adobe\0"));
    exif.dng_maker_note().filter(|_| !adobe)
}

/// Every corpus file whose manifest names an in-camera note.
fn in_camera_samples() -> Vec<InCamera> {
    manifest()
        .samples
        .iter()
        .filter_map(|sample| {
            let dialect = sample.in_camera_maker_note.clone()?;
            let (data, exif) = parse(sample);
            let note = in_camera_note(&exif)
                .unwrap_or_else(|| panic!("{}: no in-camera note", sample.path));
            Some(InCamera {
                path: sample.path.clone(),
                data,
                exif,
                note,
                dialect,
            })
        })
        .collect()
}

/// The `Pentax` view of an in-camera note, read from the note's own bytes.
fn view(file: &InCamera) -> PentaxMakerNote {
    let note = &file.note;
    note.note
        .pentax(note.byte_order, note.original_offset)
        .unwrap_or_else(|e| panic!("{}: read: {e}", file.path))
        .unwrap_or_else(|| panic!("{}: not a Pentax-format note", file.path))
}

/// The DNG's own `DateTime`, `YYYY:MM:DD HH:MM:SS`, as `Date`'s and `Time`'s bytes: a big-endian
/// year, month and day; hour, minute and second.
fn date_time_bytes(exif: &Exif) -> (Vec<u8>, Vec<u8>) {
    let Some(Value::Ascii(text)) = exif.get_tag(ExifTag::DateTime) else {
        panic!("no DateTime");
    };
    let field = |range: std::ops::Range<usize>| -> u16 {
        text[range].parse().expect("a DateTime digit field")
    };
    let year = field(0..4).to_be_bytes();
    let date = vec![year[0], year[1], field(5..7) as u8, field(8..10) as u8];
    let time = vec![
        field(11..13) as u8,
        field(14..16) as u8,
        field(17..19) as u8,
    ];
    (date, time)
}

/// Exactly the in-camera notes the manifest names are found, and nothing else is taken for one:
/// a converter's `Adobe\0MakN` record, or no `DNGPrivateData` at all, reads as none.
#[test]
fn every_sample_has_the_in_camera_note_its_manifest_names() {
    let manifest = manifest();
    for sample in &manifest.samples {
        let (_, exif) = parse(sample);
        let found = in_camera_note(&exif)
            .map(|note| {
                note.layout()
                    .expect("an in-camera note has a layout")
                    .dialect
            })
            .map(|dialect| format!("{dialect:?}"));
        assert_eq!(
            found, sample.in_camera_maker_note,
            "{}: in-camera DNGPrivateData note",
            sample.path
        );
    }
    let named = |dialect: &str| {
        manifest
            .samples
            .iter()
            .any(|s| s.in_camera_maker_note.as_deref() == Some(dialect))
    };
    assert!(named("PentaxDng"), "no PENTAX \\0 sample in the corpus");
    assert!(named("RicohDng"), "no RICOH\\0 sample in the corpus");
    assert!(named("SamsungDng"), "no SAMSUNG\\0 sample in the corpus");
}

/// The bodies spell the name exactly as the reader matches it, case and NUL included — the
/// reader is narrower than the DNG SDK's case-insensitive prefix match
/// (`references/exif/pentax/README.md`), so a body spelling it otherwise would reopen that — and
/// the whole block is the note, its vendor the one the name gives, in the DNG's byte order at
/// offset 0.
#[test]
fn every_in_camera_note_is_the_whole_block_under_its_exact_name() {
    for file in in_camera_samples() {
        let name = &file.path;
        let block = private_data(&file.exif).expect("DNGPrivateData");
        let (header, vendor): (&[u8], _) = match file.dialect.as_str() {
            "PentaxDng" => (b"PENTAX \0", MakerNoteVendor::Pentax),
            "RicohDng" => (b"RICOH\0", MakerNoteVendor::Ricoh),
            "SamsungDng" => (b"SAMSUNG\0", MakerNoteVendor::Samsung),
            other => panic!("{name}: no real sample of {other} is expected"),
        };
        assert!(block.starts_with(header), "{name}: name spelling");
        let mark = &block[header.len()..header.len() + 2];
        let order_mark: &[u8] = match file.exif.byte_order() {
            gamut_exif::ByteOrder::LittleEndian => b"II",
            gamut_exif::ByteOrder::BigEndian => b"MM",
        };
        assert_eq!(mark, order_mark, "{name}: the note's mark");
        assert_eq!(file.note.note.bytes, block, "{name}: the whole block");
        assert_eq!(file.note.note.vendor, vendor, "{name}: vendor");
        assert_eq!(file.note.byte_order, file.exif.byte_order(), "{name}");
        assert_eq!(file.note.original_offset, 0, "{name}");
    }
}

/// Each note reads completely through the `Pentax` view, in its dialect, and names the body and
/// the moment the DNG's own `Model` and `DateTime` name.
#[test]
fn every_in_camera_note_names_the_dngs_model_and_capture_time() {
    for file in in_camera_samples() {
        let name = &file.path;
        let view = view(&file);
        assert_eq!(format!("{:?}", view.dialect()), file.dialect, "{name}");
        assert!(
            view.unreadable_tags().is_empty(),
            "{name}: unreadable entries {:?}",
            view.unreadable_tags()
        );

        let model_id = view.model_id().expect("ModelID");
        let (_, body) = MODEL_IDS
            .iter()
            .find(|(id, _)| *id == model_id)
            .unwrap_or_else(|| panic!("{name}: ModelID {model_id:#x} is not a corpus body"));
        let model = file.exif.model().expect("Model").trim_end();
        assert!(
            model.ends_with(&format!(" {body}")),
            "{name}: ModelID {model_id:#x} ({body}) under Model {model:?}"
        );

        let (date, time) = date_time_bytes(&file.exif);
        assert_eq!(view.date(), Some(&date[..]), "{name}: Date");
        assert_eq!(view.time(), Some(&time[..]), "{name}: Time");
    }
}

/// exiv2's value for `key` in `stream`, `None` when it has no such tag.
fn exiv2(stream: &[u8], key: &str) -> Option<String> {
    exif_get(stream, key).ok()
}

/// An array as exiv2 writes it: space-separated decimals.
fn joined<T: ToString>(values: &[T]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Each typed accessor's value as exiv2 writes it, beside the staked name of its key
/// (`references/exif/pentax/README.md`).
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
        // exiv2 keeps every 8-bit value as an unsigned byte (the README's `Temperature` note).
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
/// its `exif_get` reports them all (`references/exif/pentax/README.md`, "Types"; issue #1333): the
/// K-50 stores `AFPoint` as `SHORT[2]`.
const FIRST_VALUE: [&str; 2] = ["AFPoint", "ExposureCompensation"];

/// An entry's value as exiv2's `exif_get` writes it: space-separated decimals, or the text before
/// the first NUL.
fn as_exiv2(value: &Value) -> String {
    match value {
        Value::Byte(values) | Value::Undefined(values) => joined(values),
        Value::SByte(values) => joined(values),
        Value::Short(values) => joined(values),
        Value::SShort(values) => joined(values),
        Value::Long(values) => joined(values),
        Value::SLong(values) => joined(values),
        Value::Ascii(text) => text.split('\0').next().unwrap_or_default().to_owned(),
        other => panic!("a value type the K-50's note does not store: {other:?}"),
    }
}

/// Every typed accessor of the `PENTAX \0` note agrees with exiv2's `Exif.PentaxDng.*` key of the
/// staked name on the same file — present or absent alike, the two above by their first value;
/// every entry of the note agrees with exiv2's key of its number; and exiv2 names the body the
/// DNG's `Model` names.
#[test]
fn the_pentax_note_agrees_with_exiv2() {
    let mut checked = 0usize;
    for file in in_camera_samples() {
        if file.dialect != "PentaxDng" {
            continue;
        }
        let name = &file.path;
        let view = view(&file);
        for (tag, ours) in typed(&view) {
            let key = format!("Exif.PentaxDng.{tag}");
            let mut theirs = exiv2(&file.data, &key);
            if FIRST_VALUE.contains(&tag) {
                theirs = theirs.map(|all| all.split(' ').next().unwrap_or_default().to_owned());
            }
            assert_eq!(theirs, ours, "{name}: {key}");
        }
        assert!(!view.ifd().fields().is_empty(), "{name}: an empty note");
        for field in view.ifd().fields() {
            let key = format!("Exif.PentaxDng.0x{:04x}", field.tag);
            assert_eq!(
                exiv2(&file.data, &key),
                Some(as_exiv2(&field.value)),
                "{name}: {key}"
            );
        }
        let printed = exif_print(&file.data, "Exif.PentaxDng.ModelID")
            .unwrap_or_else(|e| panic!("{name}: exiv2 ModelID: {e}"));
        let model = file.exif.model().expect("Model").trim_end();
        assert!(
            model.ends_with(&format!(" {printed}")),
            "{name}: exiv2 names {printed:?} under Model {model:?}"
        );
        checked += 1;
    }
    assert!(checked >= 1, "no PENTAX \\0 note was held to exiv2");
}
