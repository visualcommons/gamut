# gamut-exif — EXIF implementation status

Part of the **image metadata primitives** campaign (GitHub issue #34). Implements EXIF
(`references/exif`, Exif 3.0 / CIPA DC-008) on top of the shared [`gamut-ifd`](../gamut-ifd)
TIFF/IFD core. Released as **v1** (issue #194).

**Keystone (done):** the **writer round-trip** — re-emitting a valid `Exif\0\0` + TIFF blob through
`gamut-ifd`'s offset-patching writer with the Exif/GPS/Interop sub-IFD pointers, JPEG or
uncompressed strip thumbnail, and source byte order intact. `parse → to_bytes → parse` is value-level identical in both byte orders.

**Oracle:** differential vs **exiv2** (`tooling/exiv2-oracle`, dev-only FFI over
`Exiv2::ExifParser::decode/encode`) for read/round-trip parity, plus committed **byte-level golden
fixtures** (`tests/fixtures/`, regenerate with `GAMUT_REGEN_GOLDEN=1`).

## Phases

| Phase | Spec § | Scope | Status |
| ----- | ------ | ----- | ------ |
| P1 | — | Scaffold: crate, workspace wiring, docs, region-free data-model skeleton | ✅ |
| P2 | §4.6 | Marker + IFD traversal over `gamut-ifd`: 0th IFD + Exif/GPS/Interop sub-IFD pointers | ✅ |
| P3 | §4.6 | Typed value access (`Rational`/`SRational`/`as_text`) + Exif 3.0 UTF-8 (type 129) | ✅ |
| P4 | §4.6 | Standard CIPA DC-008 tag dictionary (`ExifTag`, macro-table-driven) | ✅ |
| P5 | §4.6.6 | GPS typed model + thumbnail (1st IFD) extraction & JPEG re-embed | ✅ |
| P6 | §4.6 | **Keystone** — writer round-trip (endianness/pointers/thumbnail preserved) | ✅ |
| P7 | §4.6 | MakerNote: opaque passthrough + vendor detection (no per-vendor decode) | ✅ |
| P8 | — | exiv2 differential gate + golden fixtures | ✅ |
| P9 | §4.6 | `ReadAt` streaming entry point + lenient-drop report (`ReadReport`, scoped to the regions `DroppedRegion` names) | ✅ |
| P11 | §4.6 | Read-report depth (issue #521): opt-in per-entry recovery (`ExifReader::with_entry_recovery` → `ReadReport::dropped_entries`, over `gamut_ifd::IfdReader::decode_ifd_lenient`), opt-in byte-completeness verdict (`ExifReader::with_byte_audit` → `ReadReport::byte_audit`), real-camera-DNG laziness case (`tooling/gamut-dng-real-conformance/tests/exif_laziness.rs`, extended tier) | ✅ |
| P12 | §4.6 | Shadowed duplicate tags (issue #719): every directory the model keeps is decoded through `gamut_ifd::IfdReader::decode_ifd_reporting` (or `decode_ifd_lenient` under recovery), and each entry a repeated tag shadowed is a `ReadReport::dropped_entries` record with `EntryDropReason::Shadowed`, in every mode | ✅ |
| P13 | §4.6.5.2, §4.6.9.2 | Unreadable strip thumbnails (issue #868): an integer `StripOffsets` naming strips that cannot be read is a `DroppedRegion::ThumbnailStrips` drop (`DropReason::StripsUnsized` / `OutOfBounds` / `StripsOverlap`) and a strict-mode `ExifError::BadThumbnail`, and `StripOffsets` leaves the model whenever its strips do not, so the writer never re-emits offsets addressing nothing | ✅ |
| P10 | §4.6 | Full DC-008 tag breadth + per-tag value shape + value descriptions (issue #417) | ✅ |
| P14 | — | MakerNote dispatch layer (issue #968, phase 0 of #418): `MakerNoteLayout::detect` / `Exif::maker_note_layout` resolve the dialect, IFD byte order and offset, next-IFD pointer and `OffsetBase` for 19 dialects across 13 vendors, after exiv2's `TiffMnCreator` table plus Apple (`references/exif/README.md`); no vendor tag decoded | ✅ |
| P15 | — | Canon MakerNote view (issue #977, a vendor phase of #418): `MakerNote::canon` / `CanonMakerNote::read` decode the note's IFD through `gamut-ifd` at the `Canon` layout (file-absolute offsets), keep every entry, and type the eleven tags staked in `references/exif/canon/README.md`; `tests/maker_note_canon.rs` holds each to exiv2's `exif_get`, the binary arrays element by element; values are raw (no `exif_print`-style interpretation) and the other binary arrays stay unsplit | ✅ |
| P16 | — | Leica MakerNote dialects and view (issue #978, a vendor phase of #418): `MakerNoteVendor::Leica` and six `Leica3`–`Leica10` dialects after ExifTool's `MakerNoteLeica*` entries (plus Fujifilm for Leica's Fujifilm-built bodies; `references/exif/leica/README.md`); `MakerNote::leica` / `LeicaMakerNote::read` decode the five IFD dialects, read `Leica4`'s four subdirectories, and type the `Leica4` and `Leica9` tags; `tests/maker_note_leica.rs` holds each to ExifTool 13.59's reading of the two corpus notes (`L1000622.DNG`, `f5381888.dng`), extracted byte for byte into `tests/fixtures/`; values are raw | ✅ |
| P17 | — | Sony MakerNote view (issue #980, a vendor phase of #418): `MakerNote::sony` / `SonyMakerNote::read` decode a `Sony2` note's IFD (a bare IFD with a next-IFD pointer) or, since #1033, a `Sony1` note's (`SONY DSC \0\0\0`, the IFD at byte 12 ending at its last entry) through `gamut-ifd` (file-absolute offsets in both), keep every entry, and type the sixteen tags staked in `references/exif/sony/README.md`; `tests/oracle_sony.rs` holds each to exiv2's `exif_get` in both dialects, by staked name and by tag number, a `Sony1` note ending exactly at its last entry included; values are raw | ✅ |
| P18 | — | Fujifilm MakerNote view (issue #981, a vendor phase of #418): `MakerNote::fujifilm` / `FujifilmMakerNote::read` decode a `Fujifilm` note's IFD through `gamut-ifd` (`FUJIFILM` header, a little-endian IFD whatever the outer order, note-relative offsets), keep every entry, and type the thirty-seven tags staked in `references/exif/fujifilm/README.md`; Leica's Fujifilm-built bodies read through the same view; `tests/oracle_fujifilm.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, in outer streams of both byte orders; values are raw | ✅ |
| P19 | — | Apple MakerNote view (issue #976, a vendor phase of #418): `MakerNote::apple` / `AppleMakerNote::read` decode an `Apple` note's IFD through `gamut-ifd` (`Apple iOS\0` header, the IFD at byte 14 in the order of the mark at byte 12, note-relative offsets), keep every entry, and type the thirty-four tags staked in `references/exif/apple/README.md` after ExifTool 13.59's `Apple.pm` (exiv2 has no Apple module); `tests/maker_note_apple.rs` holds each tag the iPhone 12 Pro corpus note carries to ExifTool's reading of it, extracted byte for byte into `tests/fixtures/`; values are raw and the binary plists (`AEMatrix`, `RunTime`) undecoded | ✅ |
| P20 | — | Nikon MakerNote view (issue #979, a vendor phase of #418): `MakerNote::nikon` / `NikonMakerNote::read` decode a `Nikon1`, `Nikon2` or `Nikon3` note's IFD through `gamut-ifd` (a `Nikon3` note in its embedded TIFF header's order with offsets from that header, the others file-absolute), keep every entry, and type the thirty-eight `Nikon3Tags` (which a `Nikon1` note shares) and eight `Nikon2Tags` staked in `references/exif/nikon/README.md`; `tests/oracle_nikon.rs` holds each to exiv2's `exif_get`, by staked name and by tag number; values are raw; the version-gated `ShotInfo`/`ColorBalance`/`LensData` records come back as a `NikonRecord` (kind, version, verbatim bytes), deciphered and typed since P30 | ✅ |
| P21 | — | Olympus / OM System MakerNote view (issue #982, a vendor phase of #418): `MakerNote::olympus` / `OlympusMakerNote::read` decode an `Olympus1`, `Olympus2` or `OmSystem` note's IFD through `gamut-ifd` (the two newer dialects in their mark's byte order with offsets from the note's start, `Olympus1` file-absolute), keep every entry, read the sixteen subdirectories exiv2 follows in an `Olympus2`/`OmSystem` note (`Equipment`, `CameraSettings`, `RawDevelopment`, …), and type the thirty `OlympusTags`, nineteen `OlympusEquipmentTags` and twenty-eight `OlympusCameraSettingsTags` staked in `references/exif/olympus/README.md`; `tests/oracle_olympus.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, the subdirectories' entries included; values are raw | ✅ |
| P22 | — | Panasonic MakerNote view (issue #983, a vendor phase of #418): `MakerNote::panasonic` / `PanasonicMakerNote::read` decode a `Panasonic` note's IFD through `gamut-ifd` (`Panasonic\0\0\0` header, the IFD at byte 12 in the outer order with **no** next-IFD pointer, read with `read_ifd_unterminated`, file-absolute offsets), keep every entry, and type the twenty-four tags staked in `references/exif/panasonic/README.md`; Leica's Panasonic-format `Leica10` (D-Lux 7) note reads through the same view; `tests/oracle_panasonic.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, in outer streams of both byte orders; values are raw | ✅ |
| P23 | — | Pentax / Ricoh MakerNote view (issue #984, a vendor phase of #418): `MakerNote::pentax` / `PentaxMakerNote::read` decode a `Pentax` (`AOC\0`, IFD at byte 6, file-absolute offsets) or `PentaxDng` (`PENTAX \0`, IFD at byte 10, note-relative offsets) note's IFD through `gamut-ifd`, each in the order of its header's mark, keep every entry, and type the twenty-nine tags staked in `references/exif/pentax/README.md`; Ricoh's and Pentax-built Samsung bodies' notes read through the same view; integer codes accept any single unsigned integer type, because Pentax bodies store some in another width than exiv2's table names; `tests/oracle_pentax.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, for both dialects in outer streams of both byte orders; values are raw | ✅ |
| P24 | — | Samsung MakerNote view (issue #985, a vendor phase of #418): `MakerNote::samsung` / `SamsungMakerNote::read` decode a genuine Samsung body's `Samsung` note through `gamut-ifd` (a bare IFD at byte 0 in the outer order, note-relative offsets), keep every entry, follow the `Preview` (`0x0035`) pointer to its IFD, and type the thirty tags staked in `references/exif/samsung/README.md`, `PictureWizard` as a five-field `SamsungPictureWizard`; `tests/oracle_samsung.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, the preview IFD's entries included, in outer streams of both byte orders; values are raw. A Samsung note under a Pentax header is the Pentax view's | ✅ |
| P25 | — | Sigma MakerNote view (issue #986, a vendor phase of #418): `MakerNote::sigma` / `SigmaMakerNote::read` decode a `Sigma` note's IFD (`SIGMA\0\0\0` or `FOVEON\0\0` + two version bytes, the IFD at byte 10 in the outer order, file-absolute offsets) through `gamut-ifd`, keep every entry, and type the twenty-three text tags staked in `references/exif/sigma/README.md`; `tests/oracle_sigma.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, under both signatures in outer streams of both byte orders; values are raw text, labels included | ✅ |
| P26 | — | Casio MakerNote view (issue #987, a vendor phase of #418): `MakerNote::casio` / `CasioMakerNote::read` decode a `Casio1` (a bare IFD at byte 0 in the outer order) or `Casio2` (`QVC\0\0\0`, the IFD at byte 6, always big-endian) note's IFD through `gamut-ifd`, both with file-absolute offsets, keep every entry, and type the nineteen type 1 and forty-nine type 2 tags staked in `references/exif/casio/README.md` on per-dialect views (`casio1()` / `Casio1Tags`, `casio2()` / `Casio2Tags`), since the two tables reuse tag numbers; the octet tags read from an `UNDEFINED` or a `BYTE` entry; `tests/oracle_casio.rs` holds each to exiv2's `exif_get`, by staked name and by tag number, for both dialects in outer streams of both byte orders; values are raw | ✅ |
| P27 | — | Minolta MakerNote view (issue #988, a vendor phase of #418): `MakerNote::minolta` / `MinoltaMakerNote::read` decode a `Minolta` note's IFD (a bare IFD at byte 0 in the outer order, file-absolute offsets) through `gamut-ifd`, keep every entry, and type the twenty-seven tags staked in `references/exif/minolta/README.md`; the four camera-settings arrays exiv2 splits into elements (`0x0001`, `0x0003`, `0x0004`, `0x0114`) come back as raw octets; `tests/oracle_minolta.rs` holds each tag to exiv2's `exif_get`, by staked name and by tag number, and each camera-settings array to every element exiv2 splits it into, under both `Make` prefixes exiv2 routes in outer streams of both byte orders; values are raw | ✅ |
| P28 | — | The MakerNote inside DNG `DNGPrivateData` (issue #989, a phase of #418): `MakerNote::from_adobe_makn` / `Exif::dng_maker_note` read the `Adobe\0MakN` record Adobe DNG Converter writes into the 0th IFD's `0xC634` (big-endian sections after `Adobe\0`, odd lengths padded; a `MakN` section holding more than its 6-byte header) into an `AdobeMakerNote`: the verbatim note, the raw file's byte order (`II`/`MM`, anything else refused) and the note's original offset, which every vendor view takes unchanged as `outer` and `note_at`; the layout is staked after Adobe's DNG SDK 1.7.1 and ExifTool in `references/exif/dng-makn/README.md` (exiv2 has no reader for it); `tests/maker_note_dng_makn.rs` reads the Canon 5D Mark III record of the `adobe-dng-converter/canon-5d3` corpus files through the Canon view and holds it to the DNG's own `Model` and XMP `aux:Firmware` and to exiv2's `ModelID` name; the record round-trips byte for byte as an ordinary 0th-IFD tag; `Exif::maker_note` still reads only `0x927C` | ✅ |
| P29 | — | Decoder security audit (issue #1277, of #311; the row in `docs/security-audit.md`): every MakerNote view over a note's own bytes (`MakerNote::<vendor>`, and so `AdobeMakerNote`) caps its reader's copy budget at the note's length with gamut-ifd's `IfdReader::with_copy_limit` (#1319), `Leica4`'s subdirectory reader included, so a file-chosen `note_at` — `from_adobe_makn`'s original offset above all — no longer scales the bytes a note can copy (`canon_note_at_0xf000_0000_copies_at_most_note_len`, `adobe_makn_hostile_original_offset_bounded`); the whole-stream `<Vendor>MakerNote::read` stays budgeted by the stream's length; entries that re-copy one shared value past the cap are named unreadable, and a note whose in-note values overlap neither each other nor its directory is never refused, since a value outside the note costs nothing: the in-place source denies it through gamut-ifd's `ReadAt::readable`, so it is refused before it is charged or allocated (`a_value_before_the_note_does_not_spend_an_in_note_value_budget`; `canon_values_before_the_note_allocate_nothing`, where 1 000 entries naming a 60 000-byte value before the note are read as exactly the 12 006-byte directory, against 60 MB allocated and refunded under the refund it replaces); `exif_parse` drives every view over both notes | ✅ |
| P30 | — | Nikon's version-gated records (issue #1283, of #418): `NikonRecord::layout` / `cipher_start` select exiv2's `nikonArrayIdx` layout (sixteen `NikonRecordLayout`s); `Nikon3Tags::cipher_key` builds exiv2's `nikonCrypt` key (`SerialNumber` as an `istream` decimal, else the `D50`/other substitute from the IFD0 `Model` the caller passes, and `ShutterCount`); `NikonCipherKey::apply` is the self-inverse `ncrypt` keystream; `shot_info_fields` / `color_balance_fields` / `lens_data_fields` decipher read-only and type every element exiv2 decodes by name (`NikonShotInfo`, `NikonColorBalance`, `NikonLensData`); `tests/nikon_records.rs` holds every layout-selecting version, both note orders, to exiv2's `exif_get` on generated enciphered fixtures; refusals (no key, truncated field, `Nikon1` note, unknown version) are `None` and named tests, as `references/exif/nikon/README.md` lists | ✅ |
| P31 | — | The note a camera writes into DNG `DNGPrivateData` (issue #1306, of #418): `MakerNote::from_dng_private_data` reads the 0th IFD's `0xC634` in all four shapes Adobe's DNG SDK 1.7.1 reads there, and `Exif::dng_maker_note` now calls it: an `Adobe\0` block as P28's `from_adobe_makn`, and a block opening `PENTAX \0` or `SAMSUNG\0` (mark at 8, else the DNG's order; IFD at 10) or `RICOH\0` + a required `II`/`MM` mark (IFD at 8) as the whole note, its vendor named by that string, in the DNG's byte order at original offset 0, offsets counting from the note's start; the new `SamsungDng` and `RicohDng` dialects resolve under any Pentax, Ricoh or Samsung `Make` (a Ricoh GR III `RICOH\0II` note under `0x927C` included) and read through the `Pentax` view; staked in `references/exif/pentax/README.md`, `samsung/README.md` and `ricoh/README.md`, with where this reader differs from the SDK; `tests/oracle_pentax.rs` holds a synthetic in-camera DNG's `PENTAX \0` block to exiv2's `Exif.PentaxDng.*` keys, and the `SAMSUNG\0`/`RICOH\0` shapes, which exiv2 does not read, are held by unit tests. Since #1325 and #1334 the real-camera corpus (`third_party/gamut-dng-samples`) carries three in-camera DNGs, a Pentax K-50 (`PENTAX \0MM`), a Ricoh GR IIIx (`RICOH\0II`) and a Samsung GX10 (`SAMSUNG\0MM`), and `tooling/gamut-dng-real-conformance/tests/dng_maker_note.rs` (under `mise run test-dng-real`) reads each through `Exif::dng_maker_note` and the `Pentax` view: the bodies spell the names exactly as this reader matches them; every entry of the K-50's note and every typed accessor agree with exiv2's `Exif.PentaxDng.*` on the file, `af_point` (stored as `SHORT[2]`) and `exposure_compensation` (stored as `SSHORT`) by the first value exiv2 reports, as the *Types* note of `references/exif/pentax/README.md` takes them (#1333); and each note's `ModelID`, `Date` and `Time` name the DNG's own `Model` and `DateTime` | ✅ (real-sample check for all three in-camera shapes) |
| P32 | §4.6.7.1.6 | `GPSAltitudeRef` by edition (issue #1046): `Exif::edition` reads `ExifVersion`, and `GpsInfo::from_ifd` / `to_ifd` read and write the altitude's surface (`AltitudeRef`) by it, since Exif 3.0 moved sea level from codes 0/1 to 2/3 and gave 0/1 to the ellipsoid; a code the declared edition reserves leaves the altitude out | ✅ |
| P33 | §4.6.7 | `geocoordinates` 0.16 bridge (issue #1046, `geocoordinates` feature): `ExifGps: From<&Exif>` hands the whole GPS sub-IFD to that crate's EXIF adapter, and `CaptureGeo`, `Fix` and `Coordinate: TryFrom<&Exif>` convert through it, keeping datum, accuracy, time, direction, speed and track; the `GPSAltitudeRef` code is passed through as stored, with `exif_version` set from `Exif::edition` so that both crates read the code by the same edition | ✅ |

## P10 — what the catalogue now covers

`ExifTag` carries **160** tags: every one of the **151** in the five CIPA DC-008 tables that define
one — Table 6 (30, 0th IFD), Tables 8 and 9 (88, Exif sub-IFD), Table 14 (32, GPS), Table 16 (1,
Interoperability) — but not the three IFD-pointer tags DC-008 defines in their own sections outside
those tables (§4.6.3.1.1, §4.6.3.2.1, §4.6.3.3.1; see `tag.rs` for why), plus
nine carried from other specifications for compatibility (`ApplicationNotes`, `IPTC-NAA`,
`InterColorProfile`, `Rating`, `RatingPercent`, and the four DCF-era Interoperability tags beyond
`InteroperabilityIndex`).

Each row also carries that table's `Type` and `Count` columns, as `ExifTag::field_types` and
`ExifTag::component_count`. For the nine tags DC-008 does not define, `field_types` is **empty** —
no constraint is claimed rather than one invented. `set_tag_checked` enforces them on the **write
path only**; the reader and `Exif::set_tag` are unchanged and stay lenient.

### Where the nine non-DC-008 tags come from

The workspace rule is that a row comes from a specification under `references/`. Three of the nine
do; six do not, and are **residuals** — carried because real files and every other reader use them,
with no vendored text fixing their type or count, which is exactly why `field_types` is empty.

| Tag | Vendored source |
| --- | --- |
| `ApplicationNotes` `0x02BC` | `references/xmp/xmp-part3.pdf` — its TIFF table gives `700 / 0x2BC — XMP packet` |
| `IPTC-NAA` `0x83BB` | `references/xmp/xmp-part3.pdf` — same table, `33723 / 0x83BB — IPTC dataset`; the payload's own format is `references/iptc/iim-4.2.pdf` |
| `InterColorProfile` `0x8773` | `references/icc/icc.1-2001-04.pdf` — "The TIFFTag that identifies the field = 34675(8773.H)" |
| `InteroperabilityVersion` `0x0002`, `RelatedImageFileFormat` `0x1000`, `RelatedImageWidth` `0x1001`, `RelatedImageLength` `0x1002` | **Residual.** DC-008 3.0 *names* all four in its original-preservation-image annex but delegates them to "Table 13, 'Interoperability IFD Description Support Levels,' of DCF[2], section 4.7". DCF (CIPA DC-009) is not vendored, so no text here fixes their type or count. |
| `Rating` `0x4746`, `RatingPercent` `0x4749` | **Residual.** Microsoft's Windows photo-metadata extension; no vendored specification at all. |

Vendoring DCF would settle four of the six. All nine predate this phase — P10 only made their
unspecified status explicit and machine-readable.

The `describe` feature (default **off**) renders the enumerated tags in DC-008's own wording, and
`flash` decomposes the `Flash` bitfield of §4.6.6.7.21 Figure 17. The rule it implements is that a
tag gets a table exactly when DC-008 fixes the meaning of a **single scalar code** — one integer,
or one ASCII character — that the value carries on its own, or, for `ComponentsConfiguration`, that
each of its four elements carries on its own. That selects **39** tags — 26 in the 0th IFD and Exif
sub-IFD, 13 in the GPS sub-IFD, of which eleven are the **character-coded** ASCII tags
(`GPSStatus`, `GPSMeasureMode` and the nine reference tags of §4.6.7.1) whose code is the letter's
byte rather than an integer.

The spec printing a table is neither sufficient nor necessary for membership, so the count is not
simply "every tag with a table". Five tags whose sections print one are **excluded**, because what
those tables enumerate is not a scalar code: `Flash` §4.6.6.7.21 (a bitfield, decomposed by `flash`
instead), `GPSVersionID` §4.6.7.1.1 and `FlashpixVersion` §4.6.6.1.2 (fixed multi-byte versions,
not domains), `YCbCrSubSampling` §4.6.5.1.12 (a pair whose meaning belongs to its two elements
jointly) and `InteroperabilityIndex` §4.6.8.1.1 (multi-character ASCII codes). One tag with no
table of its own is **included**, the deliberate exception: `FocalPlaneResolutionUnit` §4.6.6.7.28,
whose section defines it as "the same as the ResolutionUnit" (§4.6.5.1.11) rather than restating
the values, so it shares that arm. A test names the resulting set exactly, so a table added for a
tag the spec leaves open, or an arm that loses its rows, fails. A consumer of
the `gamut-metadata` facade or the `gamut` umbrella turns the feature on through their
`exif-describe` feature, which forwards it.

### Where CIPA DC-008 disagrees with itself

`GainControl` (`0xA407`): Table 9's `Type` column says `RATIONAL`, but §4.6.6.7.41 says `SHORT`
and enumerates five integer codes (0–4). The tag's own section wins — a fraction cannot carry an
enumeration — and both exiv2 and ExifTool read it as `SHORT`. Every other row was transcribed from
the summary tables; a mechanical cross-check of all 149 specified rows against the per-tag
`Tag = … / Type = … / Count = …` blocks found this to be the only contradiction.

### Where exiv2 and CIPA DC-008 disagree on a name

`tests/oracle.rs` asks exiv2 for `Exif.<group>.<name>` for all 160 catalogued tags. Three do not
resolve under gamut's name. DC-008 is the specification this crate implements and exiv2 is the
oracle, not the source, so gamut keeps the DC-008 reading in each case; the test pins the set
exactly, and a second test proves each is a naming difference rather than a missing tag.

| Tag | gamut / this crate's source | exiv2 (vendored v0.28.8) |
| --- | --- | --- |
| `0x8827` | `PhotographicSensitivity` (DC-008, renamed in Exif 2.3) | `ISOSpeedRatings` (Exif 2.2) |
| `0x02BC` | `ApplicationNotes` (TIFF/EP lineage) | `XMLPacket` (the XMP specification's name) |
| `0x83BB` | `IPTC-NAA` (TIFF/EP lineage, hyphenated) | `IPTCNAA` |

### Where exiv2 and CIPA DC-008 disagree on a value

`tests/oracle_describe.rs` (issue #533) checks the `describe` tables against exiv2's interpreted
rendering, `Exifdatum::print` through `exiv2_oracle::exif_print`. For each of the 39 described tags
it writes every value the tag's field can hold — each 7-bit character, byte or `SHORT` — and
records which codes exiv2 interprets and how it words them. DC-008 wins wherever the two differ, as
for names above; the test pins both kinds of difference exactly, so a transcription that invents,
drops or swaps a code fails, and so does a divergence that goes away.

**Domain** — the codes only one side defines:

| Tag | exiv2 only | DC-008 only | Why |
| --- | --- | --- | --- |
| `Compression` | 32 codes | — | exiv2 reads it as TIFF's tag (CCITT, LZW, deflate, JBIG, DNG, vendor raw); §4.6.5.1.4 restricts Exif to 1 and 6 |
| `PhotometricInterpretation` | 14 codes | — | likewise TIFF's and DNG's; §4.6.5.1.5 restricts Exif to RGB and YCbCr |
| `ResolutionUnit`, `FocalPlaneResolutionUnit` | 1 (`none`) | — | TIFF 6.0's value; DC-008 §4.6.5.1.11 reserves it |
| `ColorSpace` | 2 (`Adobe RGB`) | — | assigned by neither vendored edition |
| `SensitivityType` | — | 0–7 | exiv2 has no interpreter for the tag and prints the number |
| `LightSource` | — | 16 (`Warm white fluorescent`) | in both vendored editions (2.32, 3.0); exiv2's table stops at 15 |
| `FileSource` | — | 0 (`others`) | in both vendored editions; exiv2's table starts at 1 |
| `GPSAltitudeRef` | — | 2, 3 (sea-level references) | new in Exif 3.0; exiv2 0.28 keeps 2.32's two codes |

**Wording** — 59 codes both define, worded differently even ignoring case. Most are exiv2
abbreviating (`inch`, `km/h`, `North`) or dropping DC-008's gloss (`Creative program`); the
substantive ones are `Orientation` (exiv2 names the corner, `top, left`, where §4.6.5.1.6 states the
row and column in full), `GPSAltitudeRef` 0 and 1 (exiv2 keeps 2.32's sea-level reading; 3.0 made
them ellipsoidal), and `LightSource` 13–15, whose colour-temperature ranges in exiv2 match neither
vendored edition. The full list, each with its reason, is `WORDING_DIVERGENCES` in the test.

What the differential cannot see is a swap between two codes exiv2 already words differently (say
`Orientation` 1 and 2): both stay divergent against the same exiv2 text. Those rows rest on the
transcription from DC-008 and the structural checks in `src/describe.rs`.

## Intentionally deferred (additive under the `#[non_exhaustive]` surface)

- **Per-vendor MakerNote tag decoding** beyond Canon, Leica, Sony, Fujifilm, Apple, Nikon, Olympus, Panasonic, Pentax, Samsung, Sigma, Casio and Minolta (the
  per-vendor sub-issues of #418; the note Adobe DNG Converter moves into `DNGPrivateData` as an
  `Adobe\0MakN` record is read since P28, and the note a Pentax, Samsung or Ricoh body writes
  there itself since P31).
  The crate preserves the block verbatim — and, since issue #263, pins its byte range at the
  source offset on rewrites so vendor-absolute internal offsets stay valid — detects the vendor
  from `Make`, and since P14 resolves the block's dispatch layout; since P15 it decodes Canon's
  tags, since P16 Leica's, since P17 Sony's, since P18 Fujifilm's, since P19 Apple's, since P20 Nikon's, since P21 Olympus's, since P22 Panasonic's, since P23 Pentax's (Ricoh's included), since P24 Samsung's, since P25 Sigma's, since P26 Casio's and since P27 Minolta's, and no other vendor's (documented on `MakerNote`).
  Within Sony, both dialects are read (`Sony1` since #1033); value
  interpretation, the binary arrays exiv2 splits (`0x0114`, `0x2010`, `0x3000`, the enciphered
  `0x94xx`) and the `0xb028` subdirectory are not promised (`references/exif/sony/README.md`).
  Within Fujifilm, value interpretation, the untyped tags (reachable through `ifd()`), the
  face-detection text tags and the RAF-only `FujiIFD` (`0xf000`) subdirectory are not promised
  (`references/exif/fujifilm/README.md`).
  Within Apple, value interpretation, the binary-plist contents (`AEMatrix`, `RunTime` and the
  plist tags with no typed accessor), and the tags `Apple.pm` leaves unnamed (reachable through
  `ifd()`) are not promised (`references/exif/apple/README.md`).
  Within Nikon, value interpretation (the version-gated records' fields included: raw codes
  since P30), the records' unnamed elements (in `deciphered()`), writing or re-enciphering a
  record, the other binary arrays exiv2 splits, the `Preview` subdirectory and the Nikon Capture
  tags (reachable through `ifd()`) are not promised (`references/exif/nikon/README.md`).
  Within Olympus, value interpretation, the Minolta binary arrays exiv2 splits from `0x0001` and
  `0x0003`, the typed contents of the subdirectories other than `Equipment` and `CameraSettings`
  (read, and reachable through `subdirectory()`), the subdirectories of an `Olympus1` note
  (plain entries there, as exiv2 reads them) and the untyped tags are not promised
  (`references/exif/olympus/README.md`).
  Within Pentax, value interpretation, deciphering `ShutterCount`, `PreviewLength`/`PreviewOffset`
  as a preview image, the binary records `0x0205`–`0x0222` (`ShotInfo`, `LensInfo`, `CameraInfo`,
  …; reachable through `ifd()`) and Ricoh's own pre-Pentax notes (`Ricoh\0\0\0`, or `RICOH\0`
  without an `II`/`MM` mark: no layout) are not promised
  (`references/exif/pentax/README.md`).
  Within Samsung, value interpretation, the preview image the preview IFD locates and the tags
  ExifTool adds beyond exiv2's table (reachable through `ifd()`) are not promised; Samsung's
  Pentax-format notes are the Pentax view's (P23), not this one's
  (`references/exif/samsung/README.md`).
  Within Sigma, value interpretation, the numeric (`SRATIONAL`) forms later
  bodies write for the adjustment tags (reachable through `ifd()`, their accessors `None`) and
  the tags beyond exiv2's table (`0x001a` on) are not promised (`references/exif/sigma/README.md`).
  Within Casio, value interpretation, the preview image `PreviewImageStart`/`PreviewImageLength`
  locate, the face records inside `FaceInfo` and the tags ExifTool adds beyond exiv2's tables
  (reachable through `ifd()`) are not promised (`references/exif/casio/README.md`).
  Within Minolta, value interpretation, the elements of the four camera-settings arrays exiv2
  splits, the thumbnail `ThumbnailOffset`/`ThumbnailLength` locate, the unnamed `0x0103` and the
  tags ExifTool adds beyond exiv2's table (reachable through `ifd()`) are not promised
  (`references/exif/minolta/README.md`).
  Within Canon, the
  interpretation of values and the binary arrays beyond `CameraSettings`/`ShotInfo` are not
  promised (`references/exif/canon/README.md`). Within Leica, the `LEICA\0\0\0` and
  `LEICA\0\x02\xff` notes (M8, Panasonic-built bodies, S2, M (Typ 240), M Monochrom (Typ 246))
  have no layout, because their offset base depends on `Make`/`Model` or on where the note sits;
  the `Leica10` and Fujifilm-signed notes get a layout but no Leica view (a `Leica10` one reads
  through the Panasonic view, a Fujifilm-signed one through the Fujifilm view); and only the `Leica4` and
  `Leica9` tables have typed accessors, with no value interpretation
  (`references/exif/leica/README.md`). Kodak and the other vendors outside exiv2's table have no
  dialect yet, so their notes have no layout and stay opaque.
- **Tag breadth beyond any vendored specification.** exiv2 knows 408 standard tags. The catalogue
  is complete for CIPA DC-008 (P10 above), and since issue #532 the 0th IFD's TIFF 6.0 (44 tags
  beyond DC-008 Table 6) and DNG 1.7.1.0 (118) tags are named through `IfdKind::registry_spec`
  from the shared `gamut_ifd::tags` registry, which gamut-tiff and gamut-dng read too;
  `tests/oracle.rs` holds those rows to exiv2's names (one spelling divergence, `Threshholding`,
  and four baseline TIFF 6.0 tags exiv2 has no entry for). The remaining difference is tags no
  vendored specification defines — TIFF/EP, the Adobe technical notes, and the vendor lineages —
  and stays deferred until a specification is staked for each; a table copied out of the oracle
  is not a source. Unknown and MakerNote tags still round-trip losslessly because the raw
  `gamut_ifd::Ifd` is retained.
- **A derivation of the `Type`/`Count` columns from the PDF itself.** Since issue #544 the
  catalogue's `Hex`/`Type`/`Count` columns are checked in both directions against
  `tests/fixtures/dc008_tag_columns.txt`, a second, independent transcription of DC-008 Tables 6,
  8, 9, 14 and 16 in the spec's own layout (`tests/tag_spec_columns.rs`), with the one table/prose
  contradiction (`GainControl`: Table 9 `RATIONAL`, §4.6.6.7.41 `SHORT`) held in a `DEPARTURES`
  list that fails once it stops being live. A *corrected-but-different* value in either copy is
  therefore a test failure. What remains is that the fixture is itself a hand transcription:
  nothing re-reads the vendored PDF, so an error made identically in both copies would still pass.
- **Checked narrowing of the writer's offsets and lengths.** Filed as #1320: the writer narrows
  thumbnail offsets and lengths with `as u32`, so a stream past the classic-TIFF 4 GiB limit is
  written corrupt rather than refused with a typed error.
- **An async entry point.** Declined rather than deferred: `parse_from` is synchronous over
  `gamut_ifd::ReadAt`, and an async caller drives that source itself. A `tokio` feature would put a
  runtime dependency in a crate that has none and constrain the public shape against the
  C-portability convention, for a capability the caller can supply.
