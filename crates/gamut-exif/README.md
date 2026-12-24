# gamut-exif

`gamut-exif` is a pure-Rust **EXIF** (Exif 3.0 / CIPA DC-008) image-metadata parser and serializer.

## Goals

Part of the [gamut](../../README.md) workspace, this crate models the EXIF blob embedded in images
(the JPEG `APP1` payload, the WebP `EXIF` chunk, the PNG `eXIf` chunk, the AVIF/HEIF `Exif` item) so
the format crates can read, preserve, and embed camera/capture metadata. It is:

- **Memory-safe on hostile input.** `#![forbid(unsafe_code)]` — EXIF is offset-driven TIFF from
  untrusted files.
- **Spec-faithful.** Implemented from **Exif 3.0** (CIPA DC-008;
  [`../../references/exif`](../../references/exif)), with 2.32 legacy tag compatibility, and
  differentially tested against **exiv2** plus byte-level golden fixtures.
- **Layered on the shared IFD core.** EXIF *is* a constrained TIFF stream, so the IFD structure,
  byte order, value model, and offset machinery come from [`gamut-ifd`](../gamut-ifd) (whose
  [`Value`] is re-exported here rather than duplicated); this crate adds the EXIF tag dictionary, the
  typed GPS/thumbnail projections, the Exif/GPS/Interop sub-IFD layout, and MakerNote handling.

## Usage

[`Exif::parse`] reads a blob (with or without the `Exif\0\0` marker) and [`Exif::to_bytes`]
re-serialises it, preserving the source byte order. Read tags through the typed accessors or the
[`ExifTag`] catalogue; reach the raw directories as [`gamut_ifd::Ifd`]s when you need them.

```rust
use gamut_exif::{Exif, ExifTag, Value};

# fn demo(bytes: &[u8]) -> Result<(), gamut_exif::ExifError> {
let exif = Exif::parse(bytes)?;
println!("{:?} {:?}", exif.make(), exif.model());
if let Some(gps) = exif.gps() {
    println!("{:?}, {:?}", gps.latitude_deg(), gps.longitude_deg());
}
let jpeg = exif.thumbnail_bytes();          // the embedded JPEG thumbnail, if any
# let _ = jpeg;

let mut edited = exif;
edited.set_tag(ExifTag::Software, Value::Ascii("gamut".into()));
let out = edited.to_bytes();                // Exif\0\0 + TIFF, ready to re-embed
# let _ = out;
# Ok(())
# }
```

For a bare TIFF stream (PNG `eXIf` / WebP `EXIF`) or a byte-order override, use [`ExifWriter`];
[`ExifReader`] carries the read-side options (`with_marker_required`, `with_strict`) and two
further entry points:

- **`parse_from`** reads through [`gamut_ifd::ReadAt`] instead of a slice, so the EXIF of a
  300 MB raw file costs a few hundred bytes of I/O rather than the whole file. `parse` is the
  `&[u8]` case of it — one parse engine, two entry points. It is deliberately synchronous: an
  async caller drives the source itself, which keeps a runtime dependency out of the crate.
- **`parse_with_report`** (and its `parse_from_with_report` twin) returns a `ReadOutcome` holding
  the `Exif` and a `ReadReport` naming each region the lenient reader discarded — a malformed Exif/GPS/Interop
  sub-IFD, an unusable thumbnail range or strip set, or a top-level directory past the 1st IFD —
  with the tag that addressed it, the offset it carried, and a typed reason. `parse` stays silent, as before.
  It also names, in `ReadReport::dropped_entries`, every entry a repeated tag shadowed in a
  directory the model keeps (the last occurrence wins). The report is complete over those regions
  and entries, but its drop lists are **not** a byte-completeness verdict: bytes no structure
  claims are `with_byte_audit`'s question, below. A strict report is not always empty either:
  strictness rejects *malformed* regions, while a trailing directory and a shadowed duplicate are
  both fully read and merely unrepresentable, so they are reported in both modes.
- **`with_entry_recovery(true)`** makes the lenient reader recover per *entry*: a directory with one
  unreadable entry (a value outside the stream, an `ASCII` value that is not UTF-8) survives minus
  that entry, which `ReadReport::dropped_entries` names (`EntryDropReason::Unreadable`), instead
  of failing whole. Off by default.
- **`with_byte_audit(true)`** adds `ReadReport::byte_audit`, `gamut-ifd`'s byte-completeness verdict
  over the TIFF stream: every byte classified, or the unclaimed ones named by offset. Off by
  default — it is a second, whole-structure walk of the source.

```rust
# use gamut_exif::ExifReader;
# fn demo(bytes: &[u8]) -> Result<(), gamut_exif::ExifError> {
let outcome = ExifReader::new().parse_with_report(bytes)?;
for dropped in outcome.report.dropped() {
    // e.g. "dropped GPS (tag 0x8825) at offset 65535: addresses bytes outside the EXIF blob"
    eprintln!("{dropped}");
}
# let _ = outcome.exif;
# Ok(())
# }
```

Every tag in the five CIPA DC-008 tables that define one (Table 6, Tables 8 and 9, Table 14 and
Table 16) carries the field type and component count that table mandates for it
([`ExifTag::field_types`], [`ExifTag::component_count`]) — the three IFD-pointer tags DC-008 defines
outside those tables are not catalogued (see [Scope](#scope)); the nine carried from
other specifications claim no constraint, and their `field_types` is empty. [`set_tag_checked`] is
the conformant setter — it refuses a value that contradicts them — and it is the crate's only
checked door. The boundary is doors that admit a **field**: there are nine, and all nine stay
lenient — [`Exif::set_tag`], [`Exif::set`], `image_mut`, `exif_ifd_mut`, `gps_ifd_mut`,
`interop_ifd_mut`, `set_exif_ifd`, `set_gps_ifd` and `set_interop_ifd` — as does the whole read
path, because a caller reproducing a non-conformant source file must still be able to.
`set_thumbnail` sits outside that boundary: it admits bytes rather than a field, and does not check
that they are a JPEG.

```rust
use gamut_exif::{ByteOrder, Exif, ExifTag, Value, set_tag_checked};

let mut exif = Exif::new(ByteOrder::LittleEndian);
let wrong = set_tag_checked(&mut exif, ExifTag::FNumber, Value::Short(vec![28]));
assert_eq!(
    wrong.unwrap_err().to_string(),
    "FNumber: CIPA DC-008 requires RATIONAL, not SHORT",
);
```

Enable the optional `describe` feature (also included by `full`) for the enumerated tags' meanings
in the specification's own wording — `describe(ExifTag::ResolutionUnit, 2)` is `Some("inches")`,
`described_values` gives a tag's whole defined domain, `default_value` the code in it the spec
names as the default (`Some(2)` for `ResolutionUnit`), and `flash` decomposes the `Flash` bitfield.
It is off by default: a display table is several kilobytes of static strings that a consumer which
only writes or round-trips metadata never reads. A consumer of the `gamut-metadata` facade or the
`gamut` umbrella turns it on through their `exif-describe` feature, which forwards it.
The wording is Exif 3.0's: for `GPSAltitudeRef` it holds only in a file of that edition or later
(see [GPS altitude](#gps-altitude)).

## GPS altitude

Exif 3.0 redefined `GPSAltitudeRef`: codes 0 and 1, which had meant above and below sea level, now
mean above and below the ellipsoid, and new codes 2 and 3 took over sea level. The two surfaces
are up to about 100 m apart, so [`Exif::gps`] reads the code by the edition the file declares in
`ExifVersion` ([`Exif::edition`]) and returns the surface as an [`AltitudeRef`]:

| `GPSAltitudeRef` | `ExifVersion` `0300` or later | older, absent or unreadable `ExifVersion` |
| --- | --- | --- |
| 0 (or absent) / 1 | above / below the ellipsoid | above / below sea level |
| 2 / 3 | above / below sea level | reserved: the altitude is left out |

[`GpsInfo::to_ifd`] takes the edition to write for, and returns `None` for an ellipsoidal altitude
in an edition before 3.0, which has no code for it.

## Converting to `geocoordinates`

Enable the optional `geocoordinates` feature (also included by `full`) to convert a file's GPS
sub-IFD with `TryFrom<&Exif>`, through [geocoordinates](https://crates.io/crates/geocoordinates)'
own EXIF adapter:

| Target | Carries |
| --- | --- |
| `geocoordinates::exif::CaptureGeo` | all of the below, plus image direction, speed, track and DOP |
| `geocoordinates::fix::Fix` | the coordinate, plus `GPSHPositioningError`, the UTC time, and how sure the datum is |
| `geocoordinates::Coordinate` | position, height and the datum `GPSMapDatum` names |

By default one invalid tag fails the conversion. To keep the position and drop the invalid tag,
convert the file into `geocoordinates::exif::ExifGps` and choose the options yourself:

```rust,ignore
use geocoordinates::exif::{AuxiliaryTagPolicy, CaptureGeo, ExifGps, ExifOptions};

let options = ExifOptions::default().with_invalid_auxiliary(AuxiliaryTagPolicy::Drop);
let capture = CaptureGeo::from_exif_with(&ExifGps::from(&exif), options)?;
```

A [`GpsInfo`] on its own also converts, into `Coordinate` or the 2D `geocoordinates::china::Wgs84`,
which drops altitude. It does not hold `GPSMapDatum`, so WGS-84 is assumed; convert the [`Exif`] to
honour the datum. Every conversion fails with `geocoordinates::Error`. A latitude carries a
`LatitudeRef` (N/S) and a longitude a `LongitudeRef` (E/W), so a reference from the wrong axis
cannot be expressed; reading one from a file leaves that coordinate out of the [`GpsInfo`].

## Unreadable thumbnails

A 1st IFD whose thumbnail cannot be read is a **loss**, named in the read report and **rejected by
`with_strict(true)`** with `ExifError::BadThumbnail`:

- `JPEGInterchangeFormat` with no `JPEGInterchangeFormatLength` —
  `DropReason::ThumbnailLengthMissing`.
- An integer `StripOffsets` naming strips that cannot be read — `StripByteCounts` absent, not an
  integer array or of a different length; a strip outside the blob; or strips overlapping past the
  blob's length — a `DroppedRegion::ThumbnailStrips` drop (`DropReason::StripsUnsized`,
  `OutOfBounds` or `StripsOverlap`), with its `StripOffsets` removed from the model so the writer
  never re-emits an offset addressing nothing.

The rule is about **readability**: an offset with nothing to size it addresses bytes that cannot be
read, which is what `strict` is for. It is not about a support level, and the reader does not
consult `Compression` at all. It refuses no conformant input. Exif 3.0 §4.6.9.2 Table 21 states
each 1st IFD tag's support level per thumbnail-format column — three uncompressed ones
distinguished by photometric interpretation and planar configuration (Chunky, Planar, YCC), plus
**Compressed**, an axis that is not the two-valued `Compression` tag — and gives
`JPEGInterchangeFormat` and `JPEGInterchangeFormatLength` the *same* level in each column ("not
allowed to record" under the three uncompressed columns, mandatory under Compressed), so an offset
with no length is non-conformant under every column. Likewise §4.6.5.2.1/§4.6.5.2.3 give
`StripOffsets` and `StripByteCounts` the same count and Table 21 the same support level in every
column, and a conformant thumbnail's strips are disjoint ranges of the blob. The table is vendored
under `references/exif/`. When each verdict moved is recorded in [CHANGELOG.md](CHANGELOG.md).

## Scope

v1 covers the **standard CIPA DC-008 tag dictionary** ([`ExifTag`]) — every tag in the five tables
that define one (Table 6 for the 0th IFD, Tables 8 and 9 for the Exif sub-IFD, Table 14 for GPS and
Table 16 for Interoperability), with the field type and component count that table mandates for
each, plus nine carried from other specifications for compatibility. The three IFD-pointer tags
(`Exif IFD Pointer`, `GPS Info IFD Pointer`, `Interoperability IFD Pointer`), which DC-008 gives
their own sections outside those tables, are deliberately **not** catalogued: the writer
synthesises them from the tree it is given and drops any hand-set in the directory the
specification puts it in — the Exif and GPS pointers from the 0th IFD, the Interoperability pointer
from the Exif sub-IFD — so a name for them would only invite a write that is silently discarded.
(One written into some other directory is not one the writer looks for: it survives as an ordinary
field that no accessor reads.) The crate also gives full read/write
round-trips over `gamut-ifd`, the typed [`GpsInfo`] projection, and both JPEG and uncompressed
strip thumbnails. Intentionally deferred (and designed to be added without breaking the current major's API —
the catalogue and vendor enums are `#[non_exhaustive]`):

- **Per-vendor MakerNote tag decoding.** The `MakerNote` block is preserved verbatim, its vendor
  detected ([`MakerNoteVendor`]), and its dispatch layout resolved (`MakerNoteLayout`: header
  dialect, IFD byte order and offset, and whether value offsets are file-absolute or
  note-relative, after exiv2's table plus Apple and Leica). Canon's tags are decoded into a
  read-only `CanonMakerNote` view (`MakerNote::canon`, issue #977; its tags are staked in
  `references/exif/canon/`), and Leica's into a `LeicaMakerNote` view (`MakerNote::leica`, issue
  #978; typed accessors for the M9/M Monochrom and M10/S tables, staked in
  `references/exif/leica/`), and Sony's into a `SonyMakerNote` view (`MakerNote::sony`, issue
  #980; the headerless `Sony2` dialect and, since issue #1033, the `SONY DSC` `Sony1` one,
  staked in `references/exif/sony/`), and Fujifilm's into a `FujifilmMakerNote` view
  (`MakerNote::fujifilm`, issue #981; Leica's Fujifilm-built bodies included, staked in
  `references/exif/fujifilm/`), and Apple's into an `AppleMakerNote` view (`MakerNote::apple`,
  issue #976; after ExifTool's `Apple.pm`, staked in `references/exif/apple/`), and Nikon's into a
  `NikonMakerNote` view (`MakerNote::nikon`, issue #979; all three Nikon dialects, the enciphered
  `ShotInfo`/`ColorBalance`/`LensData` records deciphered and typed since issue #1283, staked in
  `references/exif/nikon/`),
  and Olympus's and OM System's into an `OlympusMakerNote` view (`MakerNote::olympus`, issue
  #982; all three Olympus dialects and the `Equipment`/`CameraSettings`/… subdirectories, staked
  in `references/exif/olympus/`), and Panasonic's into a `PanasonicMakerNote` view
  (`MakerNote::panasonic`, issue #983; Leica's Panasonic-format D-Lux 7 note included, staked in
  `references/exif/panasonic/`), Pentax's into a `PentaxMakerNote` view (`MakerNote::pentax`,
  issue #984; all four Pentax-format dialects, Ricoh's and Pentax-built Samsung bodies' notes included,
  staked in `references/exif/pentax/`),
  Samsung's into a `SamsungMakerNote` view (`MakerNote::samsung`, issue #985; genuine Samsung
  bodies' notes and their preview IFD, staked in `references/exif/samsung/`),
  Sigma's into a `SigmaMakerNote` view (`MakerNote::sigma`, issue #986; Foveon's signature
  included, staked in `references/exif/sigma/`),
  Casio's into a `CasioMakerNote` view (`MakerNote::casio`, issue #987; both Casio dialects,
  staked in `references/exif/casio/`), and
  Minolta's into a `MinoltaMakerNote` view (`MakerNote::minolta`, issue #988; Konica Minolta's
  included, the camera-settings arrays as raw octets, staked in `references/exif/minolta/`).
  A note Adobe DNG Converter moved into a DNG's `DNGPrivateData` as an `Adobe\0MakN` record is
  read by `MakerNote::from_adobe_makn` / `Exif::dng_maker_note` (issue #989, staked in
  `references/exif/dng-makn/`), with the raw file's byte order and the note's original offset,
  which the views above take unchanged; the note a Pentax, Pentax-built Samsung or Ricoh body
  writes there directly (`PENTAX \0`, `SAMSUNG\0`, `RICOH\0` + mark) is read by
  `MakerNote::from_dng_private_data`, which `Exif::dng_maker_note` calls, and decoded by the
  Pentax view (issue #1306, staked in `references/exif/pentax/`, `samsung/` and `ricoh/`).
  Every other
  vendor's are not yet — that is the rest of the per-vendor
  work of issue #418. Since issue #263 a parsed model records the
  note's absolute source offset and the writer **pins** the byte range there on a rewrite, so
  vendor TIFF-absolute internal offsets stay valid; only an unsatisfiable pin (the directory
  region outgrew the old position) falls back to relocation, with the bytes still value-exact.
- **Tag breadth beyond any vendored specification.** exiv2 knows 408 standard tags. The 160 CIPA
  DC-008 ones are catalogued here; since issue #532 the 0th IFD's TIFF 6.0 and DNG 1.7.1.0 tags
  (162 more) are named through `IfdKind::registry_spec` from the shared `gamut_ifd::tags`
  registry, transcribed from those vendored specifications. What remains — TIFF/EP, the Adobe
  technical notes, and the vendor lineages exiv2 folds into its standard tables — has no vendored
  specification to transcribe from, and is not copied out of an oracle. Unknown tags still
  round-trip losslessly via the raw `Ifd`.
- **A derivation of the per-tag `Type`/`Count` columns from the PDF itself.** Since issue #544 they
  are checked against a second, independent transcription of the DC-008 tables
  (`tests/fixtures/dc008_tag_columns.txt`, compared by `tests/tag_spec_columns.rs`), so a
  *corrected-but-different* value in either copy fails a test; but nothing re-reads the vendored
  PDF, so an error made identically in both transcriptions would still pass.

## Status

Implemented and stable at the current major (first released as 1.0 under issue #194). See [STATUS.md](STATUS.md).

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
