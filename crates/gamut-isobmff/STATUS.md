# gamut-isobmff — ISOBMFF still-image container implementation status

`gamut-isobmff` factors the ISO Base Media File Format box tree (ISO/IEC 14496-12) and its HEIF
still-image profile (ISO/IEC 23008-12) out as a shared primitive consumed by both
[`gamut-avif`](../gamut-avif) (AV1 still images) and [`gamut-heic`](../gamut-heic) (HEVC still
images). It models *structure only* — the box tree, item properties, item references, and the
offset-driven read/write spine — never the coded bitstream, which is carried opaquely.

**Keystone:** the **single-pass `iloc` back-patch** in the writer
([`IsoBmffImage::to_bytes`](src/writer.rs)). Each item's `extent_offset` is an absolute file offset
into `mdat` that is only known after `meta` is sized, so the writer reserves the slot while emitting
`meta` and patches it once `mdat` is placed; an `IsoBmffImage::parse(&img.to_bytes()?)? == img`
round-trip reproduces the model exactly.

## Scope

This crate is **image-first** (the workspace charter forbids inter-frame/sequence coding), so it
covers the HEIF *still-image* profile, not the full ISOBMFF movie structure. The authoritative
container ledger is [`gamut-avif/STATUS.md`](../gamut-avif/STATUS.md) §A; the v1 surface covers the
container rows of every planned milestone (M0–M5), so future codec work is additive here — new
`Item`/`Property` values, never a model reshape.

**Asymmetric by design:** the writer *normalises* (always the smallest box versions — `pitm` v0,
`iloc` v0 single-extent into `mdat`, `infe` v2, `iref` v0, 16-bit item ids — validated up front by
the fallible `to_bytes`); the reader additionally accepts the foreign-encoder repertoire (`iloc`
v1/v2, `idat` placement, multi-extent payloads, 32-bit item ids, 16-bit `ipma` indices). Round-trip
is therefore model-exact for files this crate writes, and *equivalent-but-normalised* for foreign
files.

## Phases

| Phase | Spec | Scope | Status |
| ----- | ---- | ----- | ------ |
| P1 | 14496-12 §4.2 | Typed box-tree model (`IsoBmffImage`/`Item`/`ItemReference`/`EntityGroup`/`Property`/`PropertyKind`) + low-level `BoxBuilder`/`BoxReader` | ✅ done |
| P2 | 14496-12; 23008-12 | Writer: `ftyp`, `meta` (`hdlr`/`pitm`/`iloc` v0/`iinf`+`infe` v2/`iref` v0/`iprp`/`grpl`), `mdat`; `ispe`/`pixi`/`colr` (`nclx`+ICC)/`irot`/`imir`/`clap`/`pasp`/`auxC`/`clli`/`mdcv` properties; opaque codec config; model validation (typed errors, no silent truncation) | ✅ done |
| P3 | 14496-12 | **Keystone** — `iloc` extent back-patch + shared `ipco` dedup → per-item `ipma` (8/16-bit forms) | ✅ done |
| P4 | 14496-12; 23008-12 | Reader: bounds-checked box walk including `largesize`, size-0, and UUID user types; foreign-file repertoire (`iloc` v0–v2, `mdat`/`idat`, base offsets, 0/4/8-byte fields, multi-extent, `pitm`/`ipma` v0–v1, `infe` v2–v3, `iref` v0–v1); motion-photo tolerance (stop at a second top-level `ftyp` / at a malformed trailing box once `ftyp`+`meta` are seen); `parse(&to_bytes)` round-trip; unrecognised property boxes preserved verbatim | ✅ done |
| P5 | — | Robustness: truncation/overrun/size/index guards ✅; counts never trusted for allocation ✅; total payload capped at input size (anti amplification), each distinct payload counted once: items whose `iloc` entries resolve to the same byte ranges of the same source (the file or `idat`) share one `Arc<[u8]>`, charged when it is first built (#1431), while extents that overlap without being identical, or repeat within one item, are charged in full ✅; the writer places an allocation several items share once, so writing such a file back does not multiply it ✅; properties shared, not copied, and their associations capped at the input size (#1271: each `ipco` child is parsed once and every association holds the same `Arc<PropertyKind>`; the association count is at most `data.len()`, which no conformant file exceeds since an `item_ID` occurs at most once in `ipma`, 14496-12 §8.11.14.1 — only `infe` entries repeating an id reach it) ✅; an `iloc` entry whose extents occupy no bytes (every field size 0) keeps one `(0, 0)` extent and its count, not up to 65535 extents, and the count is charged to the payload budget in one multiplication ✅; spec fixtures independent of the writer ✅; fuzz target `isobmff_boxes` with a committed seed corpus, driving `BoxReader`, `walk_segments`, `walk_meta_children` and `IsoBmffImage::parse` and checking that the segments tile the file ([`tooling/gamut-fuzz`](../../tooling/gamut-fuzz/README.md)) ✅ | ✅ done |
| P6 | — | Differential oracle: libavif/dav1d parses the container and reproduces pixels (via `gamut-avif/tests/decode_roundtrip.rs`); a libheif-written `mdcv` reads back as the typed property with the values libheif was given (`gamut-heic/tests/oracle_isobmff_mdcv.rs`) | ✅ via codec |
| P7 | 14496-12 §4.2; C2PA 2.4 §A.5.3 | Top-level boxes the model does not otherwise own (`IsoBmffImage::top_level_boxes`, #443): retained on read with the position they were found at, written after `ftyp` (`AfterFtyp`) or after `mdat` (`Trailing`); `parse`→`to_bytes` byte-identical for a file *this crate wrote* carrying them (foreign files stay equivalent-but-normalised); libavif decodes an AVIF carrying a C2PA `uuid` box unchanged (`gamut-avif/tests/remux_roundtrip.rs`) | ✅ done |

## Zero `iloc` extent lengths (#1313)

ISO/IEC 14496-12 §8.11.3.3: "If the value is 0, then length of the extent is the length of the
entire referenced container." The reader resolves an `extent_length` of 0, stored or implied by
`length_size` 0, to the referenced container from the extent's start to its end: the file for
`construction_method` 0, the `idat` body for 1. At offset 0 that is the whole container; at any
other offset a whole-container length could never lie inside it, so "to the end" is the one
reading under which such an extent resolves at all. Each such extent is charged to the payload
budget (the input size) like any other, once per repeat; items naming the same extents share one
payload, charged once.

**What this stops accepting.** The reader previously read a zero length as an empty extent. A file
that relied on that, and whose zero-length extents now copy more than the input size in total
(two different ones, or one beside other payloads), is refused as "extents exceed the
file size"; one that fits now reads a non-empty payload where it read an empty one. An item with
no data remains expressible: no `iloc` entry, an entry with `extent_count` 0, or a zero-length
extent whose offset is the end of its container all read as an empty payload.

**Where this departs from libheif.** libheif reads a zero `extent_length` as an empty extent: it
skips a `read_len` of 0 (`third_party/libheif/libheif/box.cc:1859-1867`). gamut follows ISO/IEC
14496-12 §8.11.3.3 instead, as #1313 asks, so a file libheif decodes with an empty item whose
zero-length extent sits before the end of its container reads here as a payload running to that
end, or is refused as "extents exceed the file size" when that copy and the other payloads exceed
the input. libavif does not decode such an item at all, whatever its extents: an item of total
size 0 is refused on read ("read has overflowing offset", `third_party/libavif/src/read.c:1462-1463`)
and one with no extent likewise ("has zero extents", `read.c:1436-1437`). So the AVIF files gamut-avif
releases before #1313 wrote for an empty XMP packet (`with_xmp(&[])`) never decoded in libavif;
their `mime` item, written last, carried one zero-length extent at the end of `mdat`, which now
reads as whatever follows `mdat`: empty for a file that ends there, the trailing top-level boxes
for one that carries any. Since no extent encoding of an empty item decodes in libavif,
gamut-avif writes no item for an empty packet.

The writer gives an empty payload one extent with `extent_length` 0 whose `extent_offset` is the
final file length (`construction_method` 0; the writer emits `iloc` v0, which has no
`construction_method` field, so it never stores into `idat`). Under §8.11.3.3 that extent runs from
the end of the file to the end of the file, so it reads back as empty here and in libheif, and
`parse(&to_bytes) == model` still holds. The entry is not omitted because libheif refuses an item
with no `iloc` entry ("Item with ID N has no compressed data",
`third_party/libheif/libheif/file.cc:892-899`).

## Demonstration surface

The read/write spine is exercised end-to-end — without a working codec, since the coded bitstream
is opaque — by the `gamut isobmff` CLI (`inspect`/`remux`/`build`) and two oracle tests:

- **`inspect`** parses real third-party `.avif`/`.heic` and prints the box structure; across the
  libavif conformance corpus it reads every still image, including alternate-size boxes and the
  `meta` primary still of an `avis` sequence (its `moov` skipped, #646), while rejecting a
  sequence-only file and malformed input with a typed error.
- **`remux`** re-serialises a container and re-parses it, verifying `parse(&to_bytes) == model` on
  foreign files; `gamut-avif/tests/remux_roundtrip.rs` additionally confirms libavif decodes the
  re-muxed container to **pixel-identical** output (the coded payload survives verbatim).
- **`build`** constructs a synthetic container covering every modelled box, property, reference,
  and entity group.

## Payload helpers

- **`ImageGrid`** (23008-12 §6.6.2.3.2) — `ImageGrid::parse`/`to_bytes` types the `grid`
  derived-image payload (tile rows/columns + assembled output size). A `grid` item's `dimg`
  references and payload bytes already round-trip through the box model; this helper types the
  payload geometry for consumers, while the tile payloads stay opaque. Additive (semver-minor).
- **`ImageOverlay`** (23008-12 §6.6.2.4.2) — `ImageOverlay::parse`/`to_bytes` types the `iovl`
  derived-image payload (canvas size + fill colour + each input's signed top-left offset). The
  `reference_count` is not stored in the payload — it is implied by the `dimg` reference count — so
  `parse` takes it as a parameter and rejects a truncated or trailing-byte payload; `to_bytes`
  picks the compact 16-bit form only when the dims fit `u16` *and* every signed offset fits `i16`.
  Additive (semver-minor).

## Top-level boxes

`IsoBmffImage::top_level_boxes` (#443) holds, in file order, every top-level box of the primary
stream that the model does not otherwise own — anything but `ftyp`, `meta`, `mdat` and the
appended motion-photo stream `parse` stops at. Each `TopLevelBox` carries the box type, the 16-byte
user type when it is a `uuid` box (the `RawBox` split: `payload` omits the user type), the payload
verbatim, and a `TopLevelPosition`:

- **`AfterFtyp`** — written between `ftyp` and `meta`, so before the first `mdat`: the C2PA 2.4
  §A.5.3 placement of a `ContentProvenanceBox` (`uuid`, user type
  `D8FEC3D6-1B0E-483C-9297-5828877EC481`, §A.5.1).
- **`Trailing`** — written after `mdat`.

`parse` assigns the position from where it met the box: after `mdat` → `Trailing`, otherwise
`AfterFtyp`. `to_bytes` always emits `ftyp`, the `AfterFtyp` boxes, `meta`, `mdat`, then the
`Trailing` boxes, so a foreign file's box moves on round-trip wherever its layout differs: a box
*between* `meta` and `mdat` is written back between `ftyp` and `meta` (for a C2PA box a move
between two lawful positions: §A.5.3 requires only after `ftyp` and before the first `mdat` and
any `moov`, and both satisfy it); a box before `ftyp` is written back after `ftyp`; and in a file
with `mdat` before `meta`, a box between `mdat` and `meta` is `Trailing` and is written back
after `meta` and `mdat`. `TopLevelPosition` is `#[non_exhaustive]` so a finer
position can be added later without a major bump. Files this crate writes round-trip
byte-identically. `to_bytes` rejects a top-level box typed `ftyp`/`meta`/`mdat` (the model emits
those itself), `moov`/`trak` (image sequences, `Unsupported`: a track's chunk offsets address the
source file's `mdat`, which `to_bytes` lays out afresh, so `parse` skips one and `to_bytes` refuses one),
one whose `user_type`
does not pair with the `uuid` type, one whose complete box (header included) does not fit the
32-bit size field, or a list that interleaves positions (an `AfterFtyp` box after a `Trailing`
one) — the file holds the groups in order, so `parse` could not give the interleaved order back;
`IsoBmffImage::push_top_level_box` appends at the end of a box's position group so a parsed
model that already carries trailing boxes never becomes interleaved.

Two costs of retaining rather than dropping, accepted knowingly:

- **A retained box is an owned copy.** A motion-photo `mpvd` box (Google) that carries a whole
  video is copied into the model on `parse`, where it was previously skipped; the copy is bounded
  by the input size, and `walk_segments` continues to surface the same bytes zero-copy for
  consumers that only account for them.
- **An `iloc` extent may address bytes inside a retained box** (the reader resolves extents
  against the whole file). Such bytes are then carried twice on `to_bytes` — once verbatim in the box,
  once as the item's payload in `mdat`. No known encoder does this; a file that does still
  decodes identically, it is merely larger.

Deliberately **not** here: modelling a manifest store as an item (C2PA Appendix A defines only the
top-level `uuid` carriage for BMFF); promoting a `uuid` box found inside `meta` (surfaced by
`walk_meta_children`) to the top level. The C2PA framing *inside* a top-level `uuid` box is here
since #505 — see the next section.

## C2PA `ContentProvenanceBox` framing (#505)

`gamut-heic` (#429) and `gamut-avif` (#444) each carried their own parse of the C2PA 2.4 §A.5.1.2 /
§A.5.3 framing and reported different bytes for the same store. The framing now lives here, once,
and both consumers call it: `C2PA_UUID`, `C2paBoxPurpose`, `C2paUnreadReason`, the lens
`C2paUuidBox::classify` over a top-level `Segment` (→ `Slot(C2paSlot)` / `Merkle` / `Unread(reason)`
/ `OtherExtendedType`), and the writer-side builders `content_provenance_payload` /
`content_provenance_reserved` (zero `FullBox` version/flags, NUL-terminated `box_purpose`, zero
8-byte merkle offset, then the slot). Additive (semver-minor); both consumers re-export the shared
types under their old paths, so their surfaces are minor too.

**Decision — how the store is bounded: both, under two names.** The lens's located unit is the
**slot** (`C2paSlot::slot_bytes` / `range`): every byte of `data` after the merkle offset to the end
of the box, store plus §A.5.3 padding. The **store** is `C2paSlot::store()`: the slot's front
trimmed to the store's own JUMBF `LBox` under `references/c2pa/README.md`'s *refuse rather than
guess* rule — an `LBox` below the 8-byte JUMBF header, overrunning the slot, or with fewer than four
bytes to read it from is no store (`None`), never an error and never a truncated store. Rejected:
reporting only the trimmed store, because a reservation (`content_provenance_reserved`, all zeros)
has no `LBox`, so `gamut-avif`'s reserve → report → patch flow would find nothing to patch; and
reporting only the slot, because that would silently widen `gamut-heic`'s documented
`C2paManifestStore` contract to include padding. `C2paSlot::store_range` is the store's file range,
so neither consumer does that arithmetic itself. Both consumers report both regions under the same
names: each `C2paStoreSummary` carries the store as `range` and the slot as `slot`, and a slot that
bounds no store is unread (`NoStoreBound`) in both, so the two crates report the same bytes for one
padded store. Only `gamut-avif`'s slot locator (`c2pa_slot`/`c2pa_slots`) and encoder report name the
slot alone, because patching a reservation is what they exist for.

**Decision — `update` is probed, by `LBox` validity.** §A.5.3 states the 8-byte merkle offset for
`manifest` and `original` and is silent for `update`; `c2pa-rs` writes it for all three. So
`manifest`/`original` use the stated offset (a `data` shorter than it is `Truncated`), and `update`
places its slot after the offset unless the `LBox` there bounds no store **and** the one at the
start of `data` does — then at the start, with `merkle_offset: None`. A `data` shorter than the
offset is the slot whole. Rejected: assuming the offset for `update` (it mis-reads a prefix-less
store, a layout the specification does not exclude); probing by length alone (`gamut-avif`'s
previous rule, which reported a longer prefix-less store 8 bytes short). The probe is
content-dependent — an `LBox` read 8 bytes into a prefix-less store can land on a plausible interior
length — so a prefix-less `update` store whose interior happens to bound at offset 8 is still
mis-placed; no known writer emits that layout. A `jumb` `TBox` check would make it exact; it stays
deferred (it narrows what is reported, on a clause the specification states only for JPEG XL) and
is tracked by `gamut-heic`'s `STATUS.md` deferred row.

Every range the lens reports (`C2paSlot::range`, `C2paSlot::store_range`) is a half-open
`Range<u64>` of absolute file offsets (#1069), the one shape every gamut container reports a C2PA
region in; `gamut-heic` and `gamut-avif` report theirs the same way. It is still not an exclusion
range — `c2pa.hash.bmff.v3` binds a BMFF asset by box path, not byte offset (C2PA 2.4 §18.6,
§A.5.6) — and the field docs, not a dedicated type, now say so. This replaced the bespoke
`C2paByteRange` (#780), a major bump.

Out of scope here: where a box sits relative to `mdat`/`moov` (each consumer's `C2paBoxPosition`)
and the non-validating report types (`C2paSummary` and kin, still one per consumer).

**Semver:** adding the field made `IsoBmffImage` `#[non_exhaustive]` (a major bump); construct it
with `IsoBmffImage::new(..)` plus `with_minor_version`/`with_groups`/`with_top_level_boxes`, so the
next field is a minor release.

## `Exif` item framing (#872)

`Item::exif_tiff_stream` applies the 4-byte big-endian `exif_tiff_header_offset` of an `Exif`
item's `ExifDataBlock` (ISO/IEC 23008-12 §A.2.1) and returns the TIFF stream behind it, refusing a
non-`Exif` item, a payload shorter than the field and an offset past the payload's end as
`InvalidInput`. `gamut-heic` (`HeifItem::exif_tiff_stream`, which delegates) and `gamut-avif` (its
`TypedMetadata` impl) both read their `Exif` items through it, for the same reason as the C2PA
framing above: the framing is HEIF's, not either codec's. Additive (semver-minor).

## Exported walk primitives

Byte accounting itself is `walk_segments`/`walk_meta_children` (issue #436): every input byte maps
to exactly one `Segment` — a top-level box, an appended foreign stream from a second `ftyp`, or a
trailer — and `walk_meta_children` does the same one level down for boxes `parse` does not consume.
It stops on exactly `parse`'s rules, so the accounting walk and the semantic parse cannot disagree
about where the primary stream ends. It is deliberately not folded into `parse`, which is strictly
stricter (it requires and parses `meta`, refusing a sequence-only file); the two are documented
together in `src/segments.rs`. A sequence track's `moov` beside the still is the one top-level box
`parse` neither parses nor retains (#646), so this walk is the only place its bytes are accounted
for, as a plain `Box` segment.

`append_box` writes one complete box, in the 64-bit size form from 4 GiB (#1405). It serves
`gamut-jxl`, whose container is a flat list of boxes; `BoxBuilder` stays private.

`BoxReader` and `RawBox` remain re-exported from the crate root so a consumer can account for
something the shared walk does not model: `RawBox::offset` is the absolute header offset within
the reader's slice, and `BoxReader::position`/`remaining` bracket the cursor.
`RawBox::user_type` identifies UUID boxes while `RawBox::payload()` omits their 16-byte user-type
prefix without changing the existing `body` view. The public surface is the walk only
(`new`, the `Iterator<Item = Result<RawBox>>` impl, `position`/`remaining` + `RawBox`
fields/`payload`); scalar field readers and the writer's `BoxBuilder` stay crate-private. The
iterator replaced `next_box() -> Result<Option<RawBox>>` (#1069, a major bump, matching
`gamut-riff`'s `RiffReader`); it ends after the first error, with the cursor at the slice end.
`walk_segments` returns a named `SegmentWalk { segments, meta_body }` rather than a tuple (#1069).

## Model surface (#1069)

`IsoBmffImage::parse`/`to_bytes` replace the free `read`/`write` functions. `Item`, `Property`,
`ItemReference`, `EntityGroup` and `MasteringDisplay` are `#[non_exhaustive]` with `new(..)`
constructors (and `with_*` builders on `Item`), `C2paUuidBox` is `#[non_exhaustive]`, an `nclx`
`colr` carries the workspace's `gamut_core::Cicp` in place of the crate-local `NclxColr`, and
`ImageOverlay::offsets` holds named `OverlayOffset { horizontal, vertical }` pairs. All major.

## Typed property values

The fixed-layout `clap`/`pasp`/`clli`/`mdcv` properties are plain `Copy` structs owned here —
`CleanAperture`, `PixelAspectRatio`, `ContentLightLevel`, `MasteringDisplay` — and the matching
`PropertyKind` variants carry them as tuple payloads (`PropertyKind::CleanAperture(CleanAperture)`,
…, `PropertyKind::MasteringDisplayColourVolume(MasteringDisplay)`). `gamut-avif` and `gamut-heic`
re-export these types rather than each defining its own copy (#743), so a value read from one
format's accessor is the value the other's writer or model takes. Field names and values are
unchanged from the former inline variant fields.

**Semver:** moving the fields from struct-like variants into tuple payloads is a major bump — a
`PropertyKind::CleanAperture { width_n, .. }` pattern becomes `PropertyKind::CleanAperture(clap)`
with `clap.width_n`.

## Deferred (planned, additive — no model reshape)

- **Typed `cclv`/`amve`/`reve`/`ndwt` HDR properties.** Carried verbatim as
  `PropertyKind::Other`. No vendored primary source pins their field layouts yet;
  `PropertyKind` is `#[non_exhaustive]` so typing one later is semver-minor. (`mdcv` is typed as
  `PropertyKind::MasteringDisplayColourVolume(MasteringDisplay)`: its 24-byte layout is the 14496-12 syntax that
  AV1-ISOBMFF §2.3.4 states is identical to `SmDm`'s. The reader rejects an `mdcv` whose body is
  not exactly 24 bytes, which it previously carried verbatim as `Other`.)
- **Writer emission options** (`idat` placement, multi-extent, `iloc` v1/v2, 32-bit-id boxes).
  The writer intentionally normalises; if a consumer ever needs layout control it arrives as a
  separate options-taking entry point (semver-minor), not a change to `to_bytes`.
- **Streaming/`ReadAt` input.** `BoxReader` intentionally remains a zero-copy cursor over one byte
  slice. Large-file consumers currently buffer or memory-map their input; a source abstraction can
  be added separately without coupling it to alternate-size parsing.

## Likely out of scope (rejected with a typed error; revisited only if the charter changes)

- **Image sequences/tracks** — `moov`/`trak`/`mdia`/`stbl`, the `av01`/`hvc1` sample entries, the
  `avis` brand (gamut-avif M6). The workspace charter forbids inter-frame/sequence coding, so the
  track is never parsed. Since #646 a top-level `moov`/`trak` beside a `meta` is skipped — the
  `meta` primary still reads, and `walk_segments` accounts the track as one opaque box — and
  only a sequence-only file (a track, no `meta`) is `Unsupported` ("sequence-only file … no still
  item"). The track is not kept in `top_level_boxes`: its `stco`/`co64` chunk offsets address the
  source `mdat`, so a verbatim copy cannot round-trip through `to_bytes`. (A `moov` inside an appended
  motion-photo stream — everything past a second top-level `ftyp` — is never reached, by design.)
- **Item protection** — `ipro`/`sinf`, `infe` `item_protection_index != 0` (DRM machinery).
- **External data references** — `dinf`/`dref`, `iloc` `data_reference_index != 0` (payloads in
  other files; a still image is self-contained).
- **`iloc` `construction_method` 2** (offsets into another item's payload) — unused by any known
  still-image encoder.
- **64-bit `to_bytes` emission and files at or beyond 4 GiB** — the parser accepts `largesize` and
  `append_box` writes it, but the normalising writer deliberately emits 32-bit sizes and rejects payload/file offsets that do not
  fit `u32`.
- **Non-`pict` handlers** — a `meta` that is not a HEIF image (e.g. ID3 metadata containers).

Round-trip is guaranteed for files this crate's `to_bytes` produces (`IsoBmffImage::parse(&img.to_bytes()?)? == img`,
checked by validation rather than assumed). Foreign files read into an equivalent normalised model;
what they lose is placement/version detail (`idat` vs `mdat`, extent splits, box versions), never
item data, properties, references, or groups.
