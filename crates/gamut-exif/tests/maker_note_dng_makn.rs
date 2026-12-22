//! A Canon note that Adobe DNG Converter moved into `DNGPrivateData` (issue #989), read through
//! `MakerNote::from_adobe_makn` and then the unchanged Canon view.
//!
//! The fixture is the whole `DNGPrivateData` value of the three `adobe-dng-converter/canon-5d3`
//! files in `third_party/gamut-dng-samples` (CC0-1.0), which hold the same record byte for byte;
//! `references/exif/dng-makn/README.md` gives its provenance and how to re-extract it. Neither
//! exiv2 nor any other oracle this crate links reads a `MakN` record, so the expected values are
//! the converter's own: the DNG's `Model` and XMP `aux:Firmware`, which it copied from the same
//! raw file the note came from, plus the `ModelID` exiv2's `canonmn_int.cpp` names
//! `EOS 5D Mark III`, as that README records.

use gamut_exif::{ByteOrder, MakerNote, MakerNoteDialect, MakerNoteVendor, OffsetBase};

/// `DNGPrivateData` of `adobe-dng-converter/canon-5d3/lossless.DNG`, at file offset 7542.
const RECORD: &[u8] = include_bytes!("fixtures/canon_5d3_dng_private_data.bin");

/// Where the note stood in the original CR2, as the record states it.
const ORIGINAL_OFFSET: u64 = 996;

#[test]
fn the_5d3_record_holds_a_little_endian_canon_note_from_offset_996() {
    let moved = MakerNote::from_adobe_makn(RECORD, MakerNoteVendor::detect(Some("Canon")))
        .expect("an Adobe MakN record");
    assert_eq!(moved.byte_order, ByteOrder::LittleEndian);
    assert_eq!(moved.original_offset, ORIGINAL_OFFSET);
    // The record is `Adobe\0`, one 8-byte section header and the 6-byte MakN header.
    assert_eq!(moved.note.bytes, &RECORD[20..]);
    let layout = moved.layout().expect("a Canon layout");
    assert_eq!(layout.dialect, MakerNoteDialect::Canon);
    assert_eq!(layout.offset_base, OffsetBase::TiffHeader);
}

#[test]
fn the_5d3_note_reads_completely_at_its_original_offset() {
    let moved = MakerNote::from_adobe_makn(RECORD, MakerNoteVendor::Canon).expect("a record");
    let canon = moved
        .note
        .canon(moved.byte_order, moved.original_offset)
        .expect("reads")
        .expect("a Canon note");
    // Every value offset lands inside the note once it stands where the CR2 had it. The one
    // unreadable entry is `LensModel` (0x0095): its 74 bytes hold `EF70-200mm f/2.8L IS II USM`,
    // NUL padding, then the stale non-UTF-8 bytes `fd ff 48 cc`, the text divergence
    // `references/exif/canon/README.md` records. It is in range; only its decoding refuses it.
    assert_eq!(canon.unreadable_tags(), &[0x0095]);
    assert_eq!(canon.ifd().fields().len(), 41);
    assert_eq!(canon.image_type(), Some("Canon EOS 5D Mark III"));
    assert_eq!(canon.firmware_version(), Some("Firmware Version 1.2.3"));
    assert_eq!(canon.model_id(), Some(0x8000_0285));
}

#[test]
fn the_5d3_note_placed_at_its_dng_offset_loses_its_out_of_line_values() {
    // The record's original offset is the base: placing the note where the record sits in the
    // DNG instead (7542 + 20) moves every file-absolute offset out of the note.
    let moved = MakerNote::from_adobe_makn(RECORD, MakerNoteVendor::Canon).expect("a record");
    let canon = moved
        .note
        .canon(moved.byte_order, 7542 + 20)
        .expect("reads")
        .expect("a Canon note");
    assert!(canon.unreadable_tags().contains(&0x0006), "ImageType");
    assert_eq!(canon.image_type(), None);
}
