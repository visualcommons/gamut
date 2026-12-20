//! fuzz · robustness — `gamut_exif::ExifReader`, the entry point an embedded EXIF blob hits.
//!
//! `docs/testing.md`'s per-crate table names `parse` as this crate's untrusted-input surface. An
//! EXIF blob arrives from whatever file carried it — a JPEG `APP1`, a PNG `eXIf`, a WebP `EXIF`, a
//! HEIF item — and is a TIFF stream whose every offset and count the writer chose. The crate is
//! `#![forbid(unsafe_code)]`, so a hostile blob must end in a typed error or a lenient drop, never
//! a panic, a hang, or an allocation past libFuzzer's malloc limit.
//!
//! The reader is configured for its **widest** reach rather than its default:
//!
//! - `with_entry_recovery(true)`, so an unreadable entry is skipped and the walk continues through
//!   the rest of its directory instead of stopping there;
//! - `with_byte_audit(true)` through `parse_with_report`, which adds a second, whole-structure walk of
//!   the stream — every directory and value — that the default parse never makes.
//!
//! The marker stays optional (the default), so both a bare TIFF stream and an `Exif\0\0`-prefixed
//! one parse. On success the lazily-decoded views are driven too, since each re-reads bytes the
//! parse only located: the typed GPS view, the thumbnail, and every vendor MakerNote view. Each
//! view walks a vendor IFD at an offset the file chose, and reads values at offsets that IFD
//! chose. Leica `Leica4`, Olympus and Samsung notes also follow subdirectory offsets. The note's
//! `Make` and signature resolve one dialect, and a view returns `Ok(None)` at once for a dialect
//! it does not read, so driving all of them costs one dispatch each (#1277).
//!
//! The same views run over a DNG's `Adobe\0MakN` record too (`Exif::dng_maker_note`): that record
//! states the note's *original* offset itself, so it is the one path where the `note_at` a view
//! reads at is file-chosen outright, and the in-place views' copy cap (#1277, over gamut-ifd's
//! `with_copy_limit`, #1319) is what keeps a small note at a huge offset bounded there.
//!
//! The seeds in `corpus/exif_parse/` start the search inside those views: `fujifilm_le.bin`,
//! `leica4_le.bin`, `sony2_le.bin` and `apple_be.bin` are bare streams whose Exif sub-IFD carries
//! a note of that dialect, in the byte order the name gives. The Leica note is the `Leica4` one in `gamut-exif`'s fixtures, and so is
//! the Apple note. The Fujifilm and Sony notes are those `gamut-exif`'s exiv2 oracle tests build.
//!
//! This target lists **no check beyond the crash oracle**, like `dng_decode`. A crash is minimised
//! and promoted into a named deterministic case in `gamut-exif`'s own suite.

#![no_main]

use gamut_exif::{ByteOrder, ExifReader, MakerNote};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let reader = ExifReader::new()
        .with_entry_recovery(true)
        .with_byte_audit(true);
    let Ok(outcome) = reader.parse_with_report(data) else {
        return;
    };
    let exif = outcome.exif;
    let _ = exif.gps();
    let _ = exif.thumbnail_bytes();
    if let (Some(note), Some(at)) = (exif.maker_note(), exif.maker_note_offset()) {
        views(&note, exif.byte_order(), at);
    }
    if let Some(adobe) = exif.dng_maker_note() {
        views(&adobe.note, adobe.byte_order, adobe.original_offset);
    }
});

/// Drives every vendor view of `note`, read in place at `at` in a stream of byte order `order`.
fn views(note: &MakerNote, order: ByteOrder, at: u64) {
    let _ = note.apple(order, at);
    let _ = note.canon(order, at);
    let _ = note.casio(order, at);
    let _ = note.fujifilm(order, at);
    let _ = note.leica(order, at);
    let _ = note.minolta(order, at);
    let _ = note.nikon(order, at);
    let _ = note.olympus(order, at);
    let _ = note.panasonic(order, at);
    let _ = note.pentax(order, at);
    let _ = note.samsung(order, at);
    let _ = note.sigma(order, at);
    let _ = note.sony(order, at);
}
