# gamut-tiff — TIFF 6.0 implementation status

Tracking GitHub issue #107: implement the **full TIFF 6.0 standard** (`references/tiff/tiff6.pdf`,
§1–23). Delivered as a stack of small, individually-reviewable PRs (P1–P20) onto the `feat/tiff`
integration branch; each PR is independently green (`mise run test`/`lint`/`fmt-check`/`coverage`
≥80%) and mergeable on its own.

**Keystone:** TIFF has no prediction/transform machinery — the hard part is the container
serialization spine (two-pass absolute-offset layout, ≤4-byte inline value packing, ascending-tag
sort, II/MM byte-order awareness). Once the uncompressed strip pipeline is **pixel-exact both
directions vs libtiff** (P3, gated by P4), each later phase just swaps a strip codec or photometric
mapping into the same spine.

**Oracle:** differential vs **libtiff** (dev-only FFI; `tooling/libtiff-oracle` +
`third_party/libtiff`). Lossless paths must agree **pixel-for-pixel** both directions (TIFF
permits many valid byte layouts, so the gate is pixel-exact, not byte-exact); JPEG-in-TIFF is
lossy, so there the two decoders must agree exactly on every file either writes, and the loss
against the source is held to a stated bound.

## Phases

| Phase | Spec § | Scope | Status |
| ----- | ------ | ----- | ------ |
| P1  | —       | Scaffold: crate, workspace wiring, docs, region-free skeleton | ✅ done |
| P2  | §2      | TIFF structure: header, IFD read/write, field types, value/offset packing | ✅ done |
| P3  | §3–4,6  | **Keystone** — uncompressed grayscale + RGB via strips; `Encoder`/`Decoder` | ✅ done |
| P4  | —       | libtiff oracle + pixel-exact both-direction differential gate | ✅ done |
| P5  | §9      | PackBits compression (8-bit gray/RGB) | ✅ done |
| P5b | §3, §4  | Bilevel (1-bit) + FillOrder; 4-bit grayscale both ways (#1362) | ✅ done |
| P6  | §5      | Palette-color (ColorMap, 8-bit indices) | ✅ done |
| P7  | §7–8    | CLI `convert → .tiff` (uncompressed/PackBits RGB) | ✅ done |
| P8  | §10     | Modified Huffman (Compression=2) | ✅ done |
| P9  | §13     | LZW (Compression=5) | ✅ done |
| P10 | §14     | Differencing predictor (Predictor=2) | ✅ done |
| P11 | §11     | CCITT Group 4 / T.6 fax (Compression=4); Group 3 / T.4 (Compression=3), 1-D and 2-D (#1362) | ✅ done |
| P12 | §15     | Tiled images (8-bit; None/PackBits/LZW) | ✅ done |
| P13 | §8, §18 | RGBA (ExtraSamples alpha); `PlanarConfiguration = 2` (#1362); float deferred (16-bit: P21) | ✅ done |
| P14 | —       | Typed presentation delegated to `gamut_core::convert` (issue #268): lossless by default, `TiffDecoder::with_convert_policy` opts into alpha dropping, luma reduction and 16→8 narrowing | ✅ done |
| P14 | §16     | CMYK (Separated, 8-bit) | ✅ done |
| P15 | §21     | YCbCr | ⏳ deferred |
| P16 | §20,23  | RGB colorimetry + CIE L\*a\*b\* | ⏳ deferred |
| P17 | §12     | Multi-page documents (halftone hints deferred) | ✅ done |
| P18 | TIFF Technical Note 2 (replaces §22) | JPEG-in-TIFF (Compression=7), both ways over `gamut-jpeg` (#1362) | ✅ done |
| P19 | —       | Finalization: decoder robustness corpus + docs | ✅ done |
| P20 | Adobe Photoshop TIFF Technical Note 3 | Deflate/zlib (`Compression=8`, legacy `32946` read alias), strips/tiles + Predictor 2 | ✅ done |
| P21 | §19     | 16-bit samples (decode + encode, strips/tiles, Predictor 2, both byte orders), `SampleFormat` policy, `TiffInfo` probe | ✅ done |

## Scope & dispositions (v1)

**Implemented (v1.0).** The full strip/tile serialization spine (two-pass absolute-offset layout,
II/MM, classic + BigTIFF), single- and multi-page documents, the 8-bit colour modes
(grayscale/RGB/RGBA/CMYK/palette) plus 1-bit bilevel, the compression schemes
None/PackBits/LZW/Deflate (+ horizontal-differencing predictor)/Modified Huffman/Group 4 fax, and the
strict byte-accounting `deconstruct`. Evidence: every lossless path is pinned **pixel-exact in
both directions against libtiff** (`tests/oracle.rs` and the per-scheme differential suites over
`tooling/libtiff-oracle`), the decoder is fuzz-hardened over a byte-flip robustness corpus
(`tests/robustness.rs`), and the container spine is additionally covered by `gamut-ifd`'s own v1
oracle suite.

**Added since v1.0 (semver-minor).** 16-bit samples (§19, P21) in both directions —
grayscale/RGB/RGBA encode, plus CMYK on decode — over strips and tiles, in both byte orders, with
Predictor 2 extended to difference sample *values* rather than bytes. Alongside them: a
`SampleFormat` (339) policy that refuses signed-integer, IEEE-float and 32-bit samples **by name**
instead of reinterpreting them (the format check precedes the depth check, so a 16-bit half-float
page is caught as a float rather than silently read as unsigned), and a `TiffInfo` probe
(`TiffDecoder::info`/`info_page`) reporting a page's declared layout from tags alone — including
for pages the decoder declines, so callers can dispatch instead of inferring from a failure.
Cross-depth requests resolve rather than fail: 8-bit widens to 16-bit by `×257` (exact), 16-bit
narrows to 8-bit by truncation (lossy, documented). Evidence: `tests/high_bit_depth.rs`, pixel-exact
against libtiff in both directions.

**Added since v1.0 (semver-minor) — the metadata seam and the C2PA manifest store (issue #446).**
Until now the crate had no metadata surface at all: `tags.rs` named XMP (700), IPTC/NAA (33723),
ICC (34675) and the Exif/GPS/Interop pointers only so `deconstruct` would not flag them unknown,
and a caller wanting any of them dropped to the re-exported `gamut-ifd` spine. `TiffMetadata`
(`#[non_exhaustive]`, built through `new` + `with_*`) is now written by
`TiffEncoder::with_tiff_metadata` on the strip, tile and multi-page paths alike and read back by
`TiffDecoder::metadata`. XMP, IPTC-IIM, ICC and C2PA are **opaque bytes carried verbatim** — the
raw blocks the workspace's metadata facade consumes, as `gamut-png` and `gamut-webp` hand them
over — so this crate parses, validates and reconciles none of them; the `ExifIFD` is handed over
as a `gamut_ifd::Ifd`, because it *is* a directory the decoder has already walked. IPTC/NAA is
written `BYTE` but read typed `BYTE`, `UNDEFINED` or `LONG`: Adobe software writes it `LONG`, and
libtiff (`tif_dirread.c`, `TIFFTAG_RICHTIFFIPTC`) and exiv2 both read such a block, so a `LONG`
value yields its on-disk bytes rather than being dropped.

Three consequences are contractual rather than incidental, and are documented where they are made.
**(a)** The Exif directory's *entries* are carried unchanged but its **ordering is normalised** —
ascending tag (TIFF 6.0 §2 requires it on disk), duplicate tags collapsed to the last, a child's
next-IFD pointer ignored — so "verbatim" is claimed for byte payloads, not for a directory model.
The one shape the model can express and a file cannot — a tag holding both a field and a sub-IFD
group, which is two entries under one tag — is refused by the encode rather than normalised,
because normalising it means silently choosing which of the two the caller meant.
**(b)** Which pointer tags the reader resolves depends on the **level**, and one rule decides it
at both: a pointer is followed exactly when its target belongs to a directory `TiffMetadata` hands
back. At **IFD 0** that is `ExifIFD` and — since `TiffMetadata::gps` (#876) — `GPSInfo`.
`SubIFDs` is out, because its target feeds no field of `TiffMetadata` and is never re-encoded, so
following it there could only add failure modes — and did: a single dangling `SubIFDs` offset made XMP, IPTC, ICC and C2PA
unreachable on a file whose pixels decode perfectly, and two pages sharing one thumbnail directory
tripped the reader's cross-chain loop guard. **Inside the Exif and GPS subtrees all four**
`gamut_ifd::tags::STANDARD_POINTER_TAGS` are resolved — `SubIFDs`, `ExifIFD`, `GPSInfo`,
`InteroperabilityIFD` — because those directories *are* returned to the caller and may be written
back, so a pointer left unresolved there is handed over as a raw absolute offset into the source
file; re-encoding it writes a dangling pointer into a file laid out differently, which the crate's
own `deconstruct` grades `Severity::Error`. `InteroperabilityIFD` is the one EXIF 2.3 §4.6.3 puts
there, but a `GPSInfo` or `SubIFDs` group under `ExifIFD` re-encodes just as badly and the reader
cannot tell a hand-built directory from a camera's. The cost is stated rather than hidden: inside
the Exif and GPS subtrees an unreadable target under any of the four fails the whole read, the
same trade `ExifIFD` and `GPSInfo` themselves already make. Only *standard* pointer tags are recognised anywhere; a **vendor
private tag holding an offset** is indistinguishable from an integer field, so it is carried
through and re-encoded verbatim, still holding the source file's offset — neither this crate nor
`deconstruct` can grade that, and a round trip through such a field is not proof the result is
pointer-safe. The same rule scopes *where* the walk runs: **IFD 0's subtree and no other page's**.
Every later page of a multi-page document feeds one field — the C2PA manifest store, whose entry
holds the store's bytes rather than an offset — so a *pointer* there is a discarded target too,
and a dangling `ExifIFD` on page 1, or two pages naming one Exif directory, used to fail the whole
read. `gamut_ifd::IfdReader::read_tree` can be scoped neither way: it resolves the one flat list it is given
at every node of every page. **(c)** The blocks live in **IFD 0 only**, so a reader decoding
page 3 of a multi-page document alone sees none of them; duplicating an ICC profile onto every
page is the worse outcome, and IFD 0 is where a reader conventionally looks. **(d)** The **writer
is bounded by what the reader accepts**, and it is bounded by inspecting *what the reader
inspects*, with a distinct message per case since they are distinct mistakes. *Depth*: the walk
stops two levels under IFD 0 — the deepest tree the followed tags legitimately reach (EXIF 2.3
§4.6.3) — and an Exif directory a caller nested deeper is refused. *Tag*: a group hung off
anything outside the standard pointer tags comes back as a raw offset, so it is refused too.
*Field*: the reader decides "pointer" from a directory's **fields**, while a caller builds one
from **groups**, so checking only the groups left the writer blind to the one shape the reader
misreads — a standard pointer tag carried as a plain `LONG`, which encoded cleanly and then failed
this crate's own reader with `read out of bounds` or `sub-IFD pointer loop`. A field under one of
the four tags whose **on-disk type code** is a pointer's own (`LONG` 4, `IFD` 13, `LONG8` 16,
`IFD8` 18) is therefore refused; any other type under those tags is not a pointer to either side
and round-trips unchanged. The discriminator is the *code*, not the in-memory `Value` variant,
because the reader classifies by the code. The two once disagreed for exactly one shape:
`Value::Unknown` carried an arbitrary code beside its value word, so an `Unknown` built at 4, 13,
16 or 18 was a plain field to a variant-shaped check and a pointer to the reader. `gamut-ifd`
now refuses a recognised code in `UnknownValue::new` (#608), so variant and code agree for every
value a caller can build. *Pair*: a tag given both a field and a group is two entries under one tag, which
TIFF 6.0 §2 does not allow and which readers resolve in opposite directions — this crate keeps the
last occurrence, libtiff ignores everything after the first — so it is refused too. All four are
`ErrorKind::InvalidInput` from `with_tiff_metadata`'s encode before any pixel work, on **every** public
encode surface, rather than a well-formed file this crate cannot read back unchanged. The bound is
the spec's; that a narrower one is also easier to assert is not on its own a reason to narrow a
contract.

The C2PA manifest store is the one carrier with a placement rule of its own, and that rule is not
restated here: gamut-ifd's C2PA items (`reserve_c2pa_entry`, `append_c2pa_store`,
`c2pa_exclusions`, `C2paExclusions`) own C2PA 2.4 §A.3.6 (tag 52545 / `0xCD41`, type `UNDEFINED`, one
store per asset, its entry in the **last IFD of the main chain**, its bytes at the **end of the
file**) and §18.5.5 (the two disjoint exclusion ranges — the store, and the `count` field of its
entry — that a `c2pa.hash.data` binding excludes; §18.7.3.3 leaves that the only binding a TIFF
asset has), and `gamut-dng` calls the same helper, so the two formats cannot drift.
`with_c2pa_reserved` writes a zero-filled reservation for an external signer to overwrite in place.
It is an infallible builder, so every bound on `len` is enforced by the **encode** that follows, as
`ErrorKind::InvalidInput`, on every entry point: below the store's minimum (8 bytes, 9 in BigTIFF — the
JUMBF box header, and one more than the variant's inline threshold, since a value that packs inline
is not the run at the end of the file §A.3.6 wants), above what a buffer can hold, since past
`isize::MAX` a `Vec<u8>` cannot exist and `vec![0; len]` said so by panicking with a capacity
overflow, and — in a classic TIFF — above the 4 GiB its entry's 32-bit `LONG` `count` could
describe, which the encode would otherwise discover only after compressing the image and
zero-filling the reservation (BigTIFF's count is 64-bit and has no such bound). The reservation is
taken fallibly instead, so a caller's number cannot panic a library path. A store whose *offset*
would pass classic TIFF's 4 GiB limit depends on the size of the file it lands after, so that one
stays `gamut_ifd::append_c2pa_store`'s, refused once the file exists. What stays outside this
crate's reach is the allocator's: a reservation the machine has no memory for aborts, as any
oversized allocation in Rust does. `encode_with_report` reports the ranges, and `c2pa_exclusions`
recovers them from any TIFF's bytes — including files written through `encode_indexed8` or
`encode_pages`, which the object-safe `EncodeImage` seam cannot report through. The store's
bytes are never byte-swapped: the header's `ByteOrder` does not govern them (§A.3.6). Tag 52545
joins `is_known_tag`, so the v1 zero-tolerance byte accounting claims the store as its entry's typed
value span rather than reporting an unknown private tag and an unaccounted trailer. Evidence:
`tests/c2pa.rs`, `tests/metadata.rs`, and libtiff decoding a store-carrying file pixel-exact
(`tests/oracle_metadata.rs`).

**New-style JPEG, planes, Group 3 and 4-bit grey (#1362, semver-minor).** Default output is
byte-identical to before; each is opted into by `with_compression`, a builder method or
`encode_gray4`.

- **New-style JPEG-in-TIFF** (`Compression = 7`, TIFF Technical Note 2). Decode reads 8-bit strips
  and tiles, chunky or planar, with tables in `JPEGTables` or in each stream. The page's
  photometric interpretation states the components' colour space and the streams' own markers are
  ignored, as in libtiff: chunky YCbCr becomes RGB by the full-range BT.601 transform, the
  subsampling is the frame header's, and everything else is taken as coded. `YCbCrCoefficients` and
  `ReferenceBlackWhite` are not applied, again as libtiff's JPEG codec does. A stream must match its
  strip or tile; only the last strip may be taller, and is cropped. Planar YCbCr, 12-bit JPEG,
  palette indices and a predictor are typed `Unsupported`. Encode writes `Gray8` as grey and `Rgb8`
  as YCbCr (`with_jpeg_quality`, `with_jpeg_subsampling`; 4:4:0 has no `YCbCrSubSampling`), and any
  8-bit layout as grey planes, with shared tables and strips of whole 16-row MCUs. Evidence
  (`tests/jpeg.rs`): over the libjpeg-turbo both sides are checked against, gamut and libtiff
  decode every file either one writes to identical samples, and gamut's quality-90 output is within
  6 levels of a smooth source.
- **`PlanarConfiguration = 2`.** Every multi-component layout, 8- and 16-bit, strips and tiles, any
  byte-oriented compression and the predictor, which runs within a plane
  (`with_separate_planes`). Pixel-exact both ways against libtiff (`tests/planar.rs`).
- **CCITT Group 3 (T.4).** Decode follows `T4Options`: one- or two-dimensional rows, with or without
  byte-aligned End-of-Line codes. A missing End-of-Line is an error where libtiff would resynchronise
  with a warning. Encode writes two-dimensional rows at K = 2. Pixel-exact both ways
  (`tests/group3.rs`).
- **4-bit grayscale.** Decoded to `Gray8` by ×17, `WhiteIsZero` inverted; written by
  `TiffEncoder::encode_gray4`, which refuses a sample that is no multiple of 17 rather than round
  it. Pixel-exact both ways (`tests/gray4.rs`).

**Deferred (planned, additive).** Each plugs into the existing strip/tile pipeline and libtiff
oracle the way every codec above did:

- **YCbCr (§21, P15)** as a stored colour space of its own (as JPEG's internal one it is read and
  written, P18) and **CIE L\*a\*b\* / RGB colorimetry (§20, §23, P16)** — need colour-space
  conversions in `gamut-color` matched bit-close to libtiff's integer math (cf. the WebP
  full-vs-limited-range trap), plus chroma subsampling for YCbCr.
- **Smaller deferrals:** `FillOrder = 2`; T.4 uncompressed mode (`T4Options` bit 1); chunky JPEG
  *encode* of alpha and CMYK samples (separate planes carry them); IEEE-float and 32-bit samples (§19) with the TN floating-point
  predictor 3 — `gamut-core`'s `Sample` is sealed to `u8`/`u16`, so float decode needs a core-level
  pixel type first, and until then these are refused with a typed error rather than approximated;
  4-bit palette, tiles and predictor; 16-bit palette (`ColorMap` indices stay 8-bit); `Cmyk16`
  presentation (no such `gamut-core` pixel type — a 16-bit CMYK page decodes through `Cmyk8` by
  narrowing, or `Rgb16` with the fourth sample dropped); halftone hints (§17); document-storage
  metadata tags (§12 beyond `PageNumber`); the facade EXIF model's thumbnail (the 1st IFD, which a
  TIFF would hold as a page of its own) and its 0th-IFD fields outside `IFD0_EXIF_TAGS` (the
  layout tags IFD 0 holds as the encoder's own — `XResolution`, `YCbCrPositioning`,
  `TransferFunction`, …) have no `TiffMetadata` carrier, so the `metadata` feature's
  `with_metadata` refuses a model holding them rather than drop them. A caller-chosen resolution
  would need a `TiffEncoder` builder of its own, not a metadata carrier.

**Additivity guarantee:** each deferred row lands semver-minor — a new variant on a
`#[non_exhaustive]` enum (`Compression`, `PhotometricInterpretation`, `Predictor`), a new builder
method, or a new crate item — never a reshape of the frozen v1 surface.

**Permanently out of scope.** Old-style JPEG (`Compression = 6`, the original §22 scheme):
deprecated and unimplementable-as-specified per TIFF Technical Note 2, which replaced it wholesale
with `Compression = 7`. The `Compression::OldJpeg` variant exists only so the on-disk code
round-trips through `deconstruct`; neither encode nor decode will be implemented (maintainer
decision, issue #187).

**Permanently out of scope.** Pluggable codestream backends (the codestream-generation IoC seam
of #241): TIFF's compression schemes (None/PackBits/LZW/CCITT/Deflate, and JPEG, whose shared
tables and container-stated colour space the JPEG backend seam does not carry) get no hardware
acceleration here, so — unlike the hardware-accelerated formats that gain a backend seam
(PNG/JPEG/WebP/AVIF/HEIC/JXL) — gamut's own software implementation is always used and no
pluggable codestream backend is exposed. See AGENTS.md's convention on exposing the codestream
(maintainer decision, #241).

## v1 surface (issue #187)

The API was frozen after a full-surface review; the additions and breaks:

- **Single canonical paths** — the implementation modules are private; the surface is the
  crate-root re-export list (plus [`tags`](src/tags.rs), the one *named* module, mirroring
  `gamut_ifd::tags`). The per-scheme strip codecs (LZW/PackBits/Deflate/CCITT/predictor) are
  crate-internal: every scheme is reachable through `Compression` on the encoder/decoder.
- **std conversions** — `Compression::{from_code, code}` and
  `PhotometricInterpretation::{from_code, code}` became `TryFrom<u32>` (`TryFrom<u16>` since
  #1133, below) / `From<_> for u16`
  (the gamut-icc/gamut-isobmff precedent); `Predictor`, which had no conversions (inline `1|2`
  literals), gains the same symmetric pair.
- **`#[non_exhaustive]`** on the open code sets (`Compression`, `PhotometricInterpretation`,
  `Predictor`) and the grow-prone deconstruct types (`Severity`, `Anomaly` + its variants,
  `UnknownTag`, `DeconstructReport`), so new codes/categories/fields land semver-minor.
- **Complete re-export closure** — every gamut-ifd type reachable from this crate's public
  items is re-exported (since #263: `SegmentReport`, `Segment`, `SpanKind`, `DataLabel`,
  `Conflict`, `SharedSpan`, `UnknownValue`, and `SubIfd`; since #1132 the ranges are
  `core::ops::Range<u64>`, so there is no `Range` to re-export), so none needs a direct
  gamut-ifd dependency to name.
- **Additions since the freeze (#299)** — `SampleFormat`, `TiffInfo`, `tags::SAMPLE_FORMAT`,
  `TiffDecoder::{info, info_page}`, and the `DecodeImage`/`EncodeImage` impls for `Gray16`/`Rgb16`/
  `Rgba16`. All new items; nothing existing was reshaped. The one behavioural change is that a
  16-bit page requested as an 8-bit pixel type now returns `Ok` (narrowed) where it previously
  returned `Err(Unsupported)`.
- **Additions since the freeze (#446)** — `TiffMetadata`, `TiffEncodeReport`, `c2pa_exclusions`,
  `tags::C2PA_MANIFEST_STORE`, `TiffEncoder::{with_metadata, with_c2pa_reserved,
  encode_with_report}` (the first renamed `with_tiff_metadata` by #510), `TiffDecoder::metadata`, the `Anomaly::DuplicateTag` variant (an
  addition to an enum that was already `#[non_exhaustive]`, so semver-minor), and the
  `C2paExclusions` re-export that keeps the closure complete. All new items; nothing existing was
  reshaped. `TiffMetadata` is `#[non_exhaustive]` from the start — a sixth carrier must not cost
  a major, which is exactly what an exhaustive struct cost `gamut-dng`. Two behavioural changes
  in `deconstruct`: tag 52545 is no longer reported as an unknown tag, since the crate now reads
  and writes it; and a directory carrying two entries under one tag is now reported as an
  `Anomaly::DuplicateTag` of `Severity::Error`, so a file that repeats a tag — previously graded
  clean — is no longer `is_fully_accounted`.
- **Additions since the freeze (#510) — typed metadata.** An optional `metadata` Cargo feature
  (off by default; a normal `gamut-metadata` edge) implements the facade's `TypedMetadata` on
  `TiffMetadata` — the XMP / IPTC-IIM / ICC / C2PA byte blocks, with the `ExifIFD` assigned as
  the EXIF model's Exif sub-IFD (its `InteroperabilityIFD` group lifted into the model's own
  Interoperability sub-IFD) — and adds `TiffEncoder::{with_metadata, with_encoded_metadata}`.
  **Breaking:** the facade builder takes the `with_metadata` name every wired format crate
  shares (issue #510; `gamut-metadata`'s README contract), so the whole-`TiffMetadata` builder
  #446 added under that name is renamed `TiffEncoder::with_tiff_metadata`, unchanged otherwise. `TiffMetadata` gains `exif_byte_order`, read-side provenance the
  encoder ignores (a field on a `#[non_exhaustive]` struct, so semver-minor). A C2PA store in
  the blocks is a typed `Unsupported`, as is an EXIF model holding a thumbnail or a 0th-IFD
  field outside `IFD0_EXIF_TAGS`. Typed round trip in both byte orders: `encoder::typed::tests`.
- **Additions since the freeze (#876) — the Exif 0th IFD and GPS sub-IFD.** `TiffMetadata` gains
  `ifd0` (the descriptive EXIF 2.32 §4.6.4 Table 4 tags listed in the new `IFD0_EXIF_TAGS`,
  written into the page's own IFD 0) and `gps` (the `GPSInfo` sub-IFD), with `with_ifd0` /
  `with_gps` builders and nine named `tags` constants (`IMAGE_DESCRIPTION` … `PRIMARY_CHROMATICITIES`)
  — fields on a `#[non_exhaustive]` struct and new items, so semver-minor. The encode refuses a
  0th-IFD field under any other tag, or a group, with `ErrorKind::InvalidInput`; the GPS sub-IFD is
  held to the Exif sub-IFD's four bounds. The typed path maps the facade model's 0th IFD and GPS
  sub-IFD onto them instead of refusing it. **Behaviour change:** `GPSInfo` is now followed at
  IFD 0, so a file whose IFD-0 `GPSInfo` names an unreadable directory — which used to read with
  the pointer ignored — now fails `TiffDecoder::metadata`, as a dangling `ExifIFD` always has;
  and an IFD-0 `GPSInfo` array of two or more directories is refused as an `ExifIFD` one is.
  `exif_byte_order` is now `Some` when any of the three Exif carriers was read.
- **Shared tag-value enums (#1133).** `Compression`, `PhotometricInterpretation`, `Predictor` and
  `SampleFormat` are no longer this crate's own types: they are gamut-ifd's
  `tags::{Compression, PhotometricInterpretation, Predictor, SampleFormat}`, re-exported from
  the crate root under the same paths. **Breaking:** the `TryFrom<u32>` conversions above become
  `TryFrom<u16>` (the field's on-disk width), still paired with `From<_> for u16`; and the enums
  gain the codes this crate never read — those DNG 1.7.1.0 adds (`Compression::{LossyJpeg,
  JpegXl}`, the `Cfa`/`LinearRaw`/`Depth`/`PhotometricMask` photometries,
  `Predictor::{HorizontalDifferencingX2, HorizontalDifferencingX4, FloatingPointX2,
  FloatingPointX4}`) and TIFF's own
  `Predictor::FloatingPoint`. All four stay `#[non_exhaustive]`. What this crate accepts is
  unchanged: its readers admit only the codes it admitted before, so `TiffInfo` and
  `Anomaly::UnknownCode` keep their verdicts and a TIFF page carrying `Compression = 52546` is
  still flagged. **Behaviour change:** `TiffEncoder` now refuses, with `ErrorKind::Unsupported`,
  a `with_predictor` value other than `None` or `HorizontalDifferencing`, which the shared type
  can now express and which would otherwise be silently encoded unpredicted.
- **libtiff's extension codes (#1229).** `Compression` gains `Jp2000` (`34712`), `Lerc`
  (`34887`), `Zstd` (`50000`) and `Webp` (`50001`), the codes libtiff's `tiff.h` writes beyond
  the specifications, and this crate's readers admit them. **Behaviour change:** `TiffInfo` now
  names such a page's scheme where it used to refuse the page as `Unsupported`, and
  `deconstruct` no longer reports their codes as `Anomaly::UnknownCode`. Decoding their data is
  still refused with `ErrorKind::Unsupported`, and encoding them is too; decoders for them are
  not yet planned (each needs an external codec — zstd, libwebp, a JPEG 2000 codec, LERC).
- **Stored alpha and reduced images.** `TiffDecoder::with_unpremultiply(false)` returns associated
  colour as stored, as `AvifDecoder`'s option of that name does, so a caller can notice colour
  above its alpha, which un-premultiplying clamps. `TiffInfo::reduced_resolution` reports bit 0 of
  `NewSubfileType`. Both are additive.
- **`ExtraSamples` and grey + alpha (#1234).** The decoder reads `ExtraSamples` (338), reported
  as `TiffInfo::extra_sample` (the new `ExtraSample` enum; a field on a `#[non_exhaustive]`
  struct), and presents alpha the way libtiff's RGBA reader does: associated alpha is
  un-premultiplied (by `gamut_core::convert::unpremultiply_alpha`) into the unassociated
  `Rgba8`/`Rgba16`, unassociated passes through. `BlackIsZero` grey + alpha (8/16-bit, codes 1
  and 2) decodes to `GrayAlpha8`/`GrayAlpha16`, which the encoder now writes too (unassociated,
  `ExtraSamples = 2`, as RGBA is). **Behaviour change:** a four-sample RGB page
  declaring `ExtraSamples = 0` or none — which libtiff reads as associated — is now
  un-premultiplied where it used to pass through as straight alpha, and a page whose first
  `ExtraSamples` code is past §18's three is refused as `Unsupported` (by `info` too) where the
  tag used to be ignored; no conformant file carries such a code. The one exception is Corel
  Draw's `999`, which libtiff (`tif_dir.c`, `setExtraSamples`) patches to unassociated alpha and
  gamut reads the same way, so those files still decode as the straight RGBA they always did.
  Checked against libtiff-written fixtures for codes 0, 1, 2 and an absent tag, and a code-2
  fixture rewritten to `999` (`tests/rgba.rs`). **Breaking:**
  `TiffEncoder::encode_pages_rgb8` is replaced by the pixel-generic
  `encode_pages<P: TiffPixel>`, where the new sealed `TiffPixel` names every layout the
  `EncodeImage` impls write (all but `Indexed8`, whose colour table has its own entry point); an
  `Rgb8` caller changes only the method name (`tests/multipage.rs`).
- **Additions since the freeze (#1105) — `Bilevel` and `Indexed8` decode.** `TiffDecoder`
  implements `DecodeImage<Bilevel>` and `DecodeImage<Indexed8>`, so every layout the encoder
  writes reads back through the trait. A 1-bit page is now natively `Bilevel` (0/255 samples)
  rather than `Gray8`; every existing presentation of it is unchanged, since gamut-core widens
  `Bilevel` losslessly to every grey/colour layout. `DecodeImage<Indexed8>` returns a palette
  page's bare indices and refuses any other page as `Unsupported`. The colour table comes from
  the new inherent `TiffDecoder::decode_page_indexed8(data, page)`, the decode twin of
  `encode_indexed8`, which returns the new `#[non_exhaustive]` `IndexedPage` (`image()`,
  `palette()`, `into_parts()`); its `Palette` always holds the 256 entries a `ColorMap` carries
  (TIFF 6.0 §5), black padding included (`tests/palette.rs`, `tests/bilevel.rs`).
- **The workspace shapes (#1082). Breaking.** `TiffMetadata::exif` is gamut-exif's `Exif` model
  (a new normal `gamut-exif` edge, re-exported with `ExifTag`), replacing the raw `exif`/`ifd0`/
  `gps` directories and `exif_byte_order`: the model carries all three and its byte order, as
  `gamut-dng`'s `DngMetadata` does. **Behaviour change:** what of the model a TIFF cannot hold — a
  thumbnail, a 0th-IFD field outside `IFD0_EXIF_TAGS`, a 0th-IFD sub-IFD group — is left behind
  with a `MetadataNotice` (`TiffEncoder::metadata_notices`) where the encode used to refuse it, as
  `gamut-png` reports what it cannot carry; the sub-IFD shapes the reader could not hand back are
  still refused. The C2PA store is set with `TiffEncoder::with_c2pa(&[u8])`; `TiffMetadata::c2pa`
  is read-side only, and handed back to an encoder it is left behind with
  `MetadataNotice::C2paManifestStore`. `TiffEncoder` gains the raw `with_exif`/`with_xmp`/
  `with_icc_profile`/`with_iptc_iim` setters, and under `metadata` is the facade's
  `MetadataSink` in place of its own `with_metadata`/`with_encoded_metadata` (whose refusals now
  carry the facade's messages); the facade wiring lives in `typed.rs`.
  `with_big_tiff(bool)` → `with_variant(Variant)`; `encode_palette8(&Palette8)` →
  `encode_indexed8(&gamut_core::Palette)` (1–256 entries padded with black; an index past the
  palette is `InvalidInput`, a transparent entry `Unsupported`); `TiffDecoder::convert_policy` →
  `with_convert_policy`; `TiffDecoder::with_limits(DecodeLimits)` makes the 64 MiB stored-byte cap
  configurable, with the same default, and adds the shared per-side caps (unbounded by default);
  issue #1226 then made the shared default 32768 per side and 16384² pixels with the byte budget
  opt-in, bounding each tile by the same caps.
  Removed: `TiffDecoder::{deconstruct, deconstruct_page}` (the free `deconstruct` stays), the
  `read`/`write`/`TiffFile` re-exports (gamut-ifd's to expose), the public `write_image`/
  `write_image_tiled`/`write_multipage` and `Palette8`; `c2pa_exclusions`/`c2pa_summary` are
  gamut-ifd's, re-exported under the names `gamut-dng` uses, so they take any `ReadAt` source.
- **Additions since the freeze (#1106) — the Deflate level.** `TiffEncoder::with_deflate_level`
  and the root re-export `DeflateLevel` (gamut-deflate's `Level`, so a caller needs no direct
  gamut-deflate edge to name it). All new items; nothing existing was reshaped. The default is
  `DeflateLevel::Default`, the level `gamut_deflate::DeflateEncoder::new()` already ran, so
  default output is byte-identical to before; the level touches only `Compression::Deflate`
  strips and tiles and is ignored for every other scheme (`encoder::tests`).
- **Documented freeze rationales** — `UnknownTag.field_type` stays a raw `u16` (unrecognised
  on-disk type codes must be representable); `Anomaly`'s `detail` strings are human-readable
  diagnostics whose wording is not contractual.
- **Dormant dependencies dropped** — `gamut-color` and `gamut-dsp` were declared but unused; they
  return additively with the colour-space work above. JPEG-in-TIFF needed neither: it reaches the
  DCT through `gamut-jpeg`.

## Decode speed beside the `tiff` crate (#1401)

`gamut-tiff` decodes these pages faster than the `tiff` crate 0.11.3. Ratios are gamut's time over that
crate's on the same file, lower is better, for the file gamut wrote and the one the `tiff` crate wrote:

| 1024×1024 RGB page | ratio | ratio before #1401 |
| --- | ---: | ---: |
| 16-bit uncompressed | 0.62, 0.66 | 2.68, 3.15 |
| 8-bit Deflate, to 8-bit samples | 0.95, 0.87 | 0.95, 0.88 |
| 8-bit Deflate, to 16-bit samples | 0.96, 0.88 | 1.50, 1.52 |

Measured by `experiments/1401/run.sh` over `benches/codec.rs`, on one machine, so the ratios are the
result. [`experiments/1401/RESULTS.md`](../../experiments/1401/RESULTS.md) has the times and the method.

- **Strips decode straight into the page, and the page is handed over: kept.** Uncompressed 16-bit pages
  take about a fifth of the time.
- **Samples widen one by one, without taking pixels apart: kept.** An 8-bit page now decodes to 16-bit
  samples in 1.02 times its time to 8-bit ones, down from 1.59 to 1.73.
- **Inflating is unchanged**, so Deflate to 8-bit samples is no faster than before.

Two earlier experiments sped up LZW, on a 1024×1024 16-bit RGB page written by each crate:

- **The LZW string table holds ranges of the output, not a `Vec` per string: kept.** From 6.5 and 6.3
  times the `tiff` crate's time to 1.45 and 1.38
  ([`experiments/1389/RESULTS.md`](../../experiments/1389/RESULTS.md)).
- **`gamut_bitstream::BitReader` reads a field from a loaded word: kept.** LZW then takes 0.57 and 0.55
  times the `tiff` crate's time ([`experiments/1391/RESULTS.md`](../../experiments/1391/RESULTS.md)).

## The v1 guarantee

`gamut-tiff` promises: every emitted file is a well-formed TIFF 6.0 (or BigTIFF) whose
structure the strict `deconstruct` fully classifies — since issue #263 with **zero tolerance**
(the byte-level verdict is `SegmentReport::is_fully_classified`: alignment padding comes back
as typed `Padding` segments, and the dual-ledger cross-check proves the parser's own
accounting); every lossless path round-trips pixel-exact and
is continuously validated in both directions against libtiff; the on-disk code↔enum mappings
(`Compression`, `PhotometricInterpretation`, `Predictor`) are frozen contracts; and every deferred
row above lands additively — the v1 public surface is never reshaped.
