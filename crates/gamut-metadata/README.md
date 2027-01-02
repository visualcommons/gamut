# gamut-metadata

`gamut-metadata` is the **unified image-metadata facade** for the gamut workspace. It brings the
per-format crates — [`gamut-exif`](../gamut-exif), [`gamut-xmp`](../gamut-xmp),
[`gamut-icc`](../gamut-icc), and [`gamut-iptc`](../gamut-iptc) — under one `Metadata` model and one
extract/embed surface.

## Design

- **One carrier, one field.** `Metadata` has exactly one field per genuinely distinct serialization
  a container holds: `exif`, `xmp`, `icc`, `c2pa`. **IPTC has no field of its own** — IPTC Photo Metadata
  *is* XMP (properties in the `dc:`/`photoshop:`/`Iptc4xmp*` namespaces), so it lives inside `xmp`,
  read back through the `Metadata::iptc()` lens. Storing it separately would duplicate the same
  data. The one genuinely separate IPTC carrier, the legacy binary IIM block, is reconciled *into*
  the XMP graph on extract and projected back out only on request when embedding.
- **Container-agnostic.** It consumes already-located `MetadataBlock` byte payloads (from the WebP
  `EXIF`/`XMP `/`ICCP` chunks or the AVIF/HEIF `Exif`/`mime`/`colr` items) and produces owned
  `EncodedMetadata` blocks — it never parses boxes or chunks itself, keeping the
  `format → metadata` dependency thin.
- **Orchestration-only.** It holds the leaf crates' types by value and delegates all parsing and
  serialization to them; the leaf crates own correctness (and their own oracle test suites).
- **Cross-format reconciliation.** The two IPTC carriers — legacy IIM and IPTC-Core-in-XMP — are
  merged into the single XMP graph via `gamut-iptc`, resolving disagreements with a configurable
  `iptc::ConflictPolicy` (`conflicts()` reports them without resolving). Because each datum is stored once,
  the extract → embed → extract round-trip is a **true equality** — with one documented exception,
  `c2pa`, below.
- **Extensions are not a carrier.** `Metadata::extensions` is a namespaced table for data no
  carrier can express, so a downstream typed model round-trips through `Metadata` without being
  narrowed to the carrier fields. It is explicitly outside the carrier model: extraction never
  produces an extension and embedding never emits one.
- **The C2PA manifest store is a carrier, and never copied forward.** `Metadata::c2pa` holds the
  JUMBF superbox verbatim; extraction produces it, and embedding always drops it (or fails, under
  `C2paPolicy::Reject`). See below.

## Extensions: data with no carrier

A downstream typed model is usually wider than what a still-image file can carry — sensor geometry,
container-level facts, structs it derives itself. `Metadata::extensions` holds that residue as
`MetadataExtension { namespace, key, value }`, where `namespace` is a reverse-DNS string or URI the
caller owns (the `gamut.` prefix is reserved) and `value` is the same TIFF/IFD `Value` model gamut's
metadata crates already use.

Two guarantees, deliberately distinct:

| | What survives | |
| --- | --- | --- |
| **Model round-trip** | carriers **and** extensions | `their model → Metadata → their model` |
| **Carrier round-trip** (keystone) | `exif` / `xmp` / `icc` only — **not** `c2pa` | extract → embed → extract is a true equality over those three |

**Prefer a carrier whenever one exists** — only a carrier reaches the file. An unmodelled EXIF tag,
MakerNote included, already round-trips inside `exif` because `Exif` retains the raw `gamut_ifd::Ifd`;
any property round-trips inside `xmp` because the XMP graph is open; an unmodelled ICC element
round-trips inside `icc` as `TagData::Raw`. Reach for an extension only when no carrier can hold the
datum at all.

```rust
use gamut_metadata::{ExtensionPolicy, Metadata, MetadataEmbedder};
use gamut_metadata::exif::Value;

let mut meta = Metadata::default();
meta.set_extension("com.example.raw", "WhiteLevel", Value::Long(vec![16_383]));

// Embedding cannot carry it: dropped by default, or refused when losing it must be an error.
let blocks = meta.to_blocks()?;                       // no block corresponds to the extension
let strict = MetadataEmbedder::new()
    .with_extension_policy(ExtensionPolicy::Reject)
    .embed(&meta);                                  // Err(MetadataError::UnembeddableExtension { .. })
# assert!(blocks.exif.is_none() && strict.is_err());
# Ok::<(), gamut_metadata::MetadataError>(())
```

Not yet supported, and deferred deliberately: a `MetadataBlock` variant for container-located blocks
the facade does not model, which would let *extraction* produce extensions. Today extensions are set
by the caller only.

## C2PA: a carrier that must not be copied forward

`Metadata::c2pa` holds a C2PA manifest store exactly as a container found it — the JUMBF superbox of
the C2PA Technical Specification 2.4 §11.1.4.2 — as opaque bytes. The facade never looks inside it.

**Why a carrier and not an extension.** Extensions exist for data no file holds: extraction never
produces one, and nothing serializes them. A manifest store is the opposite on the first count — it
comes *out* of a file, and a valid one belongs *in* a file — so it is a genuinely distinct
serialization a container holds, which is precisely what the "one carrier, one field" rule admits.

**The keystone carve-out.** The extract → embed → extract equality explicitly excludes `c2pa`.
A standard manifest binds to its asset with exactly one **hard binding** (§9.1): a digest over the
finished file, computed with the manifest store's own byte range excluded (§15.12.1.1) and covering
the asset's other metadata (§9.2.6). Re-encoding the image — or any metadata-only rewrite that moves
a byte — invalidates that digest, so a store copied into the new file would be a signature over a
file that no longer exists. C2PA's model for a derivative asset is a *new* manifest carrying the
parent as an ingredient, not the parent's signature laundered onto different bytes; producing one is
signing work, outside this crate. Hence the asymmetry, which is deliberate and not a bug:
**extraction produces `c2pa`, and embedding never emits it.**

```rust
use gamut_metadata::{C2paPolicy, Metadata, MetadataBlock, MetadataEmbedder};

# fn demo(manifest_store: &[u8]) -> gamut_metadata::Result<()> {
// A container located a manifest store; extraction carries the bytes through untouched.
let meta = Metadata::parse_blocks(&[MetadataBlock::C2pa(manifest_store)])?;
assert_eq!(meta.c2pa.as_deref(), Some(manifest_store));

let blocks = meta.to_blocks()?;
assert_eq!(blocks.c2pa, None);                      // dropped by default...
let strict = MetadataEmbedder::new()
    .with_c2pa_policy(C2paPolicy::Reject)
    .embed(&meta);                                  // Err(MetadataError::UnembeddableC2pa { .. })
# let _ = strict;
# Ok(())
# }
```

There is deliberately **no `Preserve` policy** — copy-forward is the failure mode `C2paPolicy` exists
to make impossible — and deliberately **no byte range** beside `Metadata::c2pa`: an offset is a
property of one file and becomes a lie the moment the model is embedded into another, so ranges stay
with the format crate that knows the file.

Deferred deliberately, and tracked by the C2PA epic rather than here: parsing the JUMBF interior,
and any manifest validation, signing, or ingredient authoring — all of which need a trust model this
facade does not have.

## Provenance: embedded, remote, both, or none

An embedded store is not the only way a file carries provenance. C2PA 2.4 §11.5 recommends that a
claim generator whose manifest lives *externally* add a `dcterms:provenance` key (namespace
`http://purl.org/dc/terms/`, registered as `gamut_xmp::WellKnownNs::DcTerms`) to the asset's XMP,
its value a URI reference (possibly relative) to where the active manifest is, and is explicit that the mechanism is *only* for external
manifests; §15.5.3.1 lists that key among the places a validator looks when no store is embedded. So
`c2pa.is_some()` is the wrong question — a file with no embedded store and a `dcterms:provenance` URL
has Content Credentials — and a boolean is the wrong answer, because a file may carry both.

`Metadata::provenance()` is the lens, a `ProvenanceState` computed from the two independent sources
and stored nowhere:

| `c2pa` | `dcterms:provenance` | `provenance()` |
| --- | --- | --- |
| `None` | absent | `ProvenanceState::None` |
| `None` | URL | `ProvenanceState::Remote(url)` |
| `Some` | absent | `ProvenanceState::Embedded` |
| `Some` | URL | `ProvenanceState::EmbeddedAndRemote(url)` — both reported; a validator uses the embedded store and does not consult the URL (§15.5.2.1, §15.5.3.1) |

`is_embedded()` and `remote_url()` answer the two underlying questions without matching (the enum is
`#[non_exhaustive]`). The URL is the `dcterms:provenance` value with surrounding whitespace trimmed,
otherwise verbatim, and an empty or whitespace-only value counts as absent — the spec makes the value
a URI reference, which neither an empty string nor surrounding whitespace is part of. The lens reports what the file carries; it is not a
validity verdict and does not choose between the two sources.

```rust
use gamut_metadata::{Metadata, MetadataBlock, ProvenanceState};

# fn demo(xmp_payload: &[u8]) -> gamut_metadata::Result<()> {
let meta = Metadata::parse_blocks(&[MetadataBlock::Xmp(xmp_payload)])?;
match meta.provenance() {
    ProvenanceState::Remote(url) => println!("external manifest at {url}"), // not fetched
    ProvenanceState::Embedded => println!("manifest store embedded"),
    ProvenanceState::EmbeddedAndRemote(url) => println!("embedded; the XMP also names {url}"),
    _ => println!("no provenance in the file"),
}
# Ok(())
# }
```

Two things this deliberately does **not** do. **gamut never resolves the URL** — fetching it and
judging what it points at is a validator's job and a network operation, and the workspace ships
neither (see [`references/c2pa/README.md`](../../references/c2pa/README.md)). And the **HTTP `Link`
header route of §15.5.3.2** — the same pointer carried as a `Link` relation when the asset is served
over HTTP — is out of scope: a header is a property of a transfer, not of the file's bytes, so a
file-format library cannot observe it. A caller that fetched the asset holds the header and may
consult it before this lens.

## EXIF ↔ XMP

A file can say the same thing twice: `Make` in EXIF and `tiff:Make` in XMP, `DateTimeOriginal` and
`photoshop:DateCreated`. `exif_to_xmp` and `xmp_to_exif` derive one carrier from the other over one
table — exiv2's `copyExifToXmp`/`copyXmpToExif` table (its date and descriptive rows follow the
Metadata Working Group guidelines), with values in the forms CIPA DC-010 gives — and
`ExifConflictPolicy` (shaped like `iptc::ConflictPolicy`) decides which carrier wins where both
hold a tag. They act on `Metadata::exif`/`Metadata::xmp` on request; extraction never runs them.

```rust
use gamut_metadata::exif::{ByteOrder, Exif, ExifTag, Value};
use gamut_metadata::xmp::{WellKnownNs, XmpMeta};
use gamut_metadata::{ExifConflictPolicy, exif_to_xmp, xmp_to_exif};

let mut exif = Exif::new(ByteOrder::LittleEndian);
exif.set_tag(ExifTag::Make, Value::Ascii("gamut".into()));
exif.set_tag(ExifTag::BitsPerSample, Value::Short(vec![8, 8, 8]));
exif.set_tag(ExifTag::DateTimeOriginal, Value::Ascii("2024:05:06 07:08:09".into()));

// The XMP already names a camera: under the default policy XMP wins, so only absent
// properties are filled in.
let mut xmp = XmpMeta::new();
xmp.set_text(WellKnownNs::Tiff.uri(), "Make", "other");
exif_to_xmp(&exif, &mut xmp, ExifConflictPolicy::XmpWins);
assert_eq!(xmp.get_text(WellKnownNs::Tiff.uri(), "Make"), Some("other"));
assert_eq!(
    xmp.get_text(WellKnownNs::Photoshop.uri(), "DateCreated"),
    Some("2024-05-06T07:08:09")
);
// One array entry per value (DC-010 §4).
let bits = xmp.get_array(WellKnownNs::Tiff.uri(), "BitsPerSample").unwrap();
assert_eq!(bits.texts().collect::<Vec<_>>(), ["8", "8", "8"]);

// ...and back into an empty EXIF.
let mut back = Exif::new(ByteOrder::LittleEndian);
xmp_to_exif(&xmp, &mut back, ExifConflictPolicy::XmpWins);
assert_eq!(back.make(), Some("other"));
assert_eq!(back.datetime_original(), Some("2024:05:06 07:08:09"));
```

Where gamut and exiv2 part ways, and why, is listed in the `exif_xmp` module docs and pinned by the
exiv2 differential in `tests/oracle.rs`. Beyond exiv2's table the mapping carries CIPA DC-010's
own rows: the `exifEX:` (Exif 2.21+) properties of every tag gamut-exif catalogues, and DC-010's
targets for `Software` (`xmp:CreatorTool`) and the capture dates (`exif:DateTimeOriginal`,
`exif:DateTimeDigitized`), written beside the MWG ones and read where those are absent; their
forms are pinned in `tests/exif_xmp_dc010.rs`. A date's `OffsetTime*` tag travels as the XMP
date's zone designator, both ways (DC-010 Table 12 note c). Six of exiv2's rows take DC-010's form
instead of exiv2's: `OECF`, `SpatialFrequencyResponse`, `CFAPattern` and `DeviceSettingDescription`
map to DC-010's XMP structures where exiv2 lists the record's bytes, and `GPSProcessingMethod` /
`GPSAreaInformation` map to their decoded text where exiv2 spells the character code into it.
Reading XMP, exiv2's forms are accepted too. DC-010's `LearningOptOutIn` and `DevelopmentType`
have no row: gamut-exif does not catalogue those tags.

## Usage

```rust
use gamut_metadata::iptc::ConflictPolicy;
use gamut_metadata::{MetadataBlock, MetadataExtractor};

# fn demo(
#     exif_payload: &[u8],
#     xmp_payload: &[u8],
#     icc_payload: &[u8],
#     iptc_iim_payload: &[u8],
#     manifest_store: &[u8],
# ) -> gamut_metadata::Result<()> {
// A container crate has already located the metadata payloads in a file.
let meta = MetadataExtractor::new()
    .with_policy(ConflictPolicy::XmpWins)
    .extract(&[
        MetadataBlock::Exif(exif_payload),
        MetadataBlock::Xmp(xmp_payload),
        MetadataBlock::Icc(icc_payload),
        MetadataBlock::IptcIim(iptc_iim_payload), // legacy carrier, folded into `xmp`
        MetadataBlock::C2pa(manifest_store),       // carried verbatim; never embedded back
    ])?;

// Typed IPTC access is a lens over `meta.xmp` — it stores nothing.
if let Some(iptc) = meta.iptc() {
    println!("city: {:?}", iptc.city());
}

// Serialize back to per-carrier blocks for a container to embed.
let blocks = meta.to_blocks()?;
// blocks.exif / blocks.xmp / blocks.icc are Some(Vec<u8>) when their field was present.
# let _ = blocks;
# Ok(())
# }
```

The umbrella [`gamut`](../gamut) crate re-exports this crate as `gamut::metadata` behind its
`metadata` feature.

## Migrating from 2.x

- `Metadata::from_blocks` / `Metadata::encode` are `Metadata::parse_blocks` / `Metadata::to_blocks`.
- `MetadataError::Container` is `MetadataError::Core`, and every variant's `Display` is now the
  wrapped error's own (no `EXIF: ` / `XMP: ` / `ICC: ` / `IPTC: ` / `container: ` prefix in front).
- The modules are private; every item is at the crate root. `ConflictPolicy` / `FieldConflict` are
  reached as `iptc::ConflictPolicy` / `iptc::FieldConflict`.
- `capability` moved to the umbrella as `gamut::capability`; `Carrier` stays here, at the root.

## Migrating from 1.x

`Metadata`, `MetadataBlock`, and `EncodedMetadata` are `#[non_exhaustive]`, so a later carrier — the
C2PA manifest store was one — is an additive change rather than a breaking one. Struct literals
become a constructor call:

```rust
# use gamut_metadata::{Metadata, exif::Exif, icc::IccProfile, xmp::XmpMeta};
# fn demo(exif: Option<Exif>, xmp: Option<XmpMeta>, icc: Option<IccProfile>) -> Metadata {
// 1.x: let meta = Metadata { exif, xmp, icc };
// 2.x
let meta = Metadata::from_carriers(exif, xmp, icc);
# meta
# }
```

Use `Metadata::default()` plus field assignment when you also need `extensions`, and add a wildcard
arm to any exhaustive `match` on `MetadataBlock`. Nothing else changed: every existing method keeps
its signature and behaviour.

## Which formats carry what

This crate names no format crate, so the table of which gamut format crate locates or writes which
`Carrier` lives with the set of format crates: the `gamut` umbrella's `capability` module
(`gamut::capability`, behind its `metadata` feature). `Carrier` itself — one variant per
`MetadataBlock` kind, `#[repr(u8)]` with append-only discriminants and an `ALL` slice — is defined
here, because `MetadataSink` states its writable carriers in it.

Audio and video metadata (ID3, Vorbis comment, ISOBMFF `ilst`, Matroska `Tags`, …) and a MIME-keyed
support query are **deferred until a direct consumer is confirmed** (#216); [STATUS.md](STATUS.md)
records that disposition, its start condition and the proposed API shape.

## Consumer integration

The dependency direction is `format → gamut-metadata → per-format crates`, settled here. A format
crate wires the facade in behind an optional `metadata` Cargo feature (a normal, not dev,
dependency — release ordering follows it): its decoded metadata type implements the object-safe
`TypedMetadata` trait — `blocks()` (the located payloads as `MetadataBlock`s, e.g. a JPEG's EXIF
with the `Exif\0\0` signature already stripped, an ISOBMFF `Exif` item with its
`exif_tiff_header_offset` already applied) and `metadata()` (by default `Metadata::parse_blocks`
over them). Both are fallible and both return `MetadataError` in every crate, so one function
written over `&dyn TypedMetadata` serves every wired format; a payload the container cannot
locate (HEIC's lazily resolved items) is `MetadataError::Core`, carrying the format crate's
own `gamut_core::Error`.

Its encoder implements `MetadataSink`: the raw carrier setters (`write_exif`, `write_xmp`,
`write_icc`, and `write_iptc_iim` where the format has a carrier for it) plus `CARRIERS`, the
`Carrier`s it writes. The trait provides `with_metadata(&Metadata)` — embedding through
`MetadataEmbedder::new()` — and `with_encoded_metadata(&EncodedMetadata)` for a caller who chose
the embedder's policies, both returning `gamut_core::Result` (`MetadataError` converts into
`gamut_core::Error`). The precedence below is implemented once, in those provided methods: a
present carrier the encoder does not write is a typed `Unsupported` error before any setter runs,
never a silent drop, and a manifest store is never copied forward.

**Precedence.** A carrier absent from the model leaves whatever the caller set earlier untouched;
a carrier *present* in the model overwrites it, because the routing is the raw setter. That is
unremarkable for a container box, where only an earlier payload is replaced. It is not for a
format whose colour encoding and ICC carrier are the same thing — JPEG XL, where the profile is not
a box but the codestream's colour encoding — so there the rule is **refuse the conflict** (#626):
`JxlEncoder::with_metadata` returns `InvalidInput` when the model carries a profile and the caller
already chose a different `ColorSpec` explicitly through `with_color`, rather than silently
discarding that choice. Absent an explicit choice the profile is applied; calling `with_color`
*after* `with_metadata` is the deliberate override. A later format whose ICC carrier is its colour
encoding follows the same rule.

Wired today: every format crate — `gamut-dng` (its `DngMetadata` holds the facade's `Exif` by
value), and behind a `metadata` feature `gamut-jpeg`, `gamut-png`, `gamut-webp`, `gamut-avif`,
`gamut-heic` (decode-only), `gamut-jxl` and `gamut-tiff`. Each encoding crate still carries its own
`with_metadata` body until it adopts `MetadataSink` in its own change. Every encoding crate spells
the builder `with_metadata`; `gamut-png` and `gamut-tiff` name the builder carrying their own whole metadata
type apart from it (`with_png_metadata`, `with_tiff_metadata`).

## Versioning

This crate's API uses the types of `gamut-core`, `gamut-exif`, `gamut-icc`, `gamut-iptc` and `gamut-xmp`, so
a breaking release of any of them is a major version here.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
