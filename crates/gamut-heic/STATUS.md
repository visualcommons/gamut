# gamut-heic — HEIC/HEIF decoder implementation status

The component surface a conformant HEIF/HEIC still-image **decoder** needs, drawn from every related
spec (ISO/IEC 23008-12 HEIF; ISO/IEC 23000-22 MIAF; ISO/IEC 14496-12 ISOBMFF; ISO/IEC 14496-15 NAL
file format; ITU-T H.265 | ISO/IEC 23008-2 HEVC; ITU-T H.273 CICP). Rows are **technical
components**, not user features. gamut is **decode-only** for HEIF — there is no encoder row.

**Status:** ✅ = implemented · ☐ = deferred (planned, additive, in a named later slice)
· **OOS** = permanently out of scope. The **Slice** column names the delivery: **S1** = the container
parsing + byte accounting + role-typed view slice (issue #238); **S2** = the `hvcC` record +
NAL demux/classification slice (delivered — `src/hvcc.rs`, `src/nal.rs`); **S3** = the pluggable
decoder trait + derivation/colour/transform pipeline slice (delivered — `src/decode.rs`); **S4** =
the libheif differential-oracle slice (delivered — `tests/conformance.rs` over the
`tooling/libheif-oracle` dev-dependency); **S5** = the backend-registry slice (delivered —
`src/backend.rs`, issue #273: `HevcDecoders` + the `gamut-codec-abi` adapter); **S6** = the
high-bit-depth presentation slice (delivered — issue #303: `decode_item_rgba16` and the wider
matrix set, retrofitted **additively** onto the S3 pipeline); **S7** = the C2PA manifest-store
locator slice (delivered — issue #429 under the #239 epic: `src/c2pa.rs`, plus the reporting shape
that `gamut inspect` prints from, issue #448).

**Since issue #1086** the crate is the HEVC binding over [`gamut-heif`](../gamut-heif/STATUS.md):
the role-typed view (`HeifImage`/`HeifItem`), the derivation walk, the decode limits, the RGBA
presentation and the C2PA summary that S1, S3, S6 and S7 below delivered here now live there,
shared with `gamut-avif`, and are re-exported. What stays here is the HEVC side — the `Hevc`
binding, `HeifDecoder` (`DecodeImage<Rgba8>`/`<Rgba16>`, `decode_planar`, `metadata`), the
`HevcCodestreamDecoder` backend trait in a `gamut-codec-abi` `Registry` (which replaced
`HevcDecoders` and its `BACKEND_DECLINED` sentinel: `supports` is the only fall-through),
`AbiHevcDecoder` (sizing its planes per call from the SPS), `hvcC`, the NAL layer and
`HeifContainer`. The rows below keep the slice that first delivered each component; where a
component now lives in `gamut-heif`, its row is that crate's to keep true.

This crate builds on [`gamut-isobmff` v1](../gamut-isobmff/STATUS.md): the box grammar, item model,
property/reference parsing, and motion-photo *tolerance* already ship there. This ledger mirrors
that finalized disposition rather than contradicting it — a ✅ here is the HEIF-specific layer
(byte accounting, role typing, primary validation) on top of that shared container.

## Scope & dispositions

**Implemented (S1).** `HeifContainer::parse` gives the *total* byte-accounting representation — a
contiguous, non-overlapping segment list covering every byte of the file (top-level boxes including
unrecognised ones like `mpvd`, an appended foreign stream from a second `ftyp`, or an explicit
trailer), with `meta`/`iprp` shadow-walked for unconsumed boxes — plus `HeifImage`, the role-typed
semantic view over the primary still-image stream (brands, validated primary, item kinds, typed
properties, and the thumbnail/auxiliary/metadata/derivation relationship lenses). The coded
bitstream stays opaque.

**Implemented (S2).** `HevcConfig::parse` decodes the `hvcC` HEVCDecoderConfigurationRecord (§1) into
typed fields plus the parameter-set arrays, reached from a coded item via `HeifItem::hevc_config`;
`iter_nal_units` splits a length-prefixed `hvc1`/`hev1` payload (§2); `NalUnitType`/`NalHeader`
classify each NAL unit (§3); `HevcConfig::validate_still_payload` enforces the still-image IRAP
constraint and `HevcConfig::annex_b` emits a start-coded stream for a downstream decoder — split
(issue #255) into `annex_b_parameter_sets` (the `hvcC` arrays alone: Android MediaCodec `csd-0`, the
VAAPI parameter-set feed, the `AbiHevcDecoder` extradata) and `annex_b_payload` (the item payload
alone: the matching sample buffers, and the `AbiHevcDecoder` codestream), whose concatenation is `annex_b`. The per-platform mapping —
including Apple VideoToolbox, which wants the raw `hvcC` and the length-prefixed payload with **no**
conversion — is tabulated in the crate docs. Still parsing/classification only — the RBSP payloads
stay opaque (decode is S3 / issue #18).

The S3–S7 paragraphs from here record each slice as it was delivered, under the names it shipped
with; the "Since issue #1086" paragraph and the ledger tables state the current surface.

**Implemented (S3).** `HevcDecoder` (`src/decode.rs`) is the pluggable HEVC-intra codestream hook —
object-safe and byte-slice-shaped for FFI adaptation — that a caller implements over a platform
decoder. Around it, `HeifImage::decode_item_planar` resolves item derivation (coded → hook;
`iden` → source; `grid` → plane-domain tile assembly + crop, checked arithmetic, depth-/cycle-limited)
to a raw `DecodedFrame`, and `HeifImage::decode_item_rgba8` / `decode_primary_rgba8` add colour
conversion, nearest-neighbour chroma upsampling, alpha-auxiliary merge, `iovl` source-over
compositing, and the `clap`/`irot`/`imir` transforms (applied in `ipma` order) to yield an
`ImageBuf<Rgba8>`. The pipeline validates the still-image IRAP constraint before the hook is called;
it never itself decodes the HEVC RBSP (that is the caller's hook, issue #18 for a native Rust impl).

**Implemented (S4).** `tests/conformance.rs` is the libheif differential suite: a `De265Decoder`
plugs the reference HEVC decoder (libde265, via the dev-only `tooling/libheif-oracle` crate) into the
crate's `HevcDecoder` seam, and gamut-authored fixtures generated at test time (libheif + kvazaar,
no committed binaries) are cross-checked against libheif — container structure vs `introspect`,
presentation pixels vs `decode_primary_rgba` (tight bound), planar samples bit-exact vs a direct
`decode_hevc_intra`, orientation (`irot`/`imir`) direction, `ignore_transformations` vs libheif's
same-named decoding option (`decode_primary_rgba_with_options`), motion-photo byte accounting, and
hvcC/YUV coherence. See the `references/heif` "Oracle" section.

**Implemented (S5, issue #273).** `HevcDecoders` (`src/backend.rs`) is the ordered backend registry
for the S3 seam, retrofitted **additively**: it *is* a `HevcDecoder`, so it drops into every existing
`&mut dyn HevcDecoder` call site with no signature change, and the new `HevcDecoder::supports` probe
is defaulted (`true`) so every pre-registry implementation keeps compiling. Backends are pushed in
preference order (`push_backend`, `Box<dyn HevcDecoder + Send>` — `Send` is bound at insertion, not
as a trait supertrait); `supports() == false`, or the `BACKEND_DECLINED` late-decline sentinel, is
the only fall-through, and a backend that accepts and then fails propagates its error with no later
backend consulted. There is **no implicit software tail** — gamut ships no in-tree HEVC codestream
decoder (issue #18) — so an empty registry or an all-declining one returns an
`ErrorKind::Unsupported` error with the `NO_BACKEND` message. `AbiHevcDecoder` adapts a `gamut_codec_abi::Decoder` (pure-Rust or
a bridged C vtable) onto the seam: it lowers `HevcConfig` to a `HEVC_CODEC_ID` `StreamConfig` with
Annex-B parameter sets as extradata, hands the backend the item payload in the same Annex-B framing
(`annex_b_payload`, so the `hvcC` prefix width `StreamConfig` does not carry never reaches it —
issue #1179), allocates the `u16` planes itself (`planar_pixel_format` tags
the layout), and maps the written planes back through the validating `DecodedFrame::new`.

**Implemented (S6).** The wider colour surface on the RGBA convenience path landed **additively**,
as the S1 guarantee requires: `decode_item_rgba16`/`decode_primary_rgba16` joined the shipped
`rgba8` pair rather than replacing it, and BT.709/BT.2020 turned `Unsupported` into `Ok` on both.
The 8-bit surface still refuses a >8-bit frame rather than narrowing it, since that would trade an
honest error for silent quality loss; 8-bit BT.601 keeps `gamut-color`'s libwebp-exact inverse so
its output is byte-identical to every previous release.

**Implemented (S7, issue #429).** `HeifContainer::c2pa` / `c2pa_manifest_stores` locate the C2PA
manifest store carried in a top-level `uuid` `ContentProvenanceBox` (C2PA 2.4 §A.5.1) and report it
as opaque bytes plus its exact byte range. The range covers the store *only*: the box header, the
16-byte extended type, the `FullBox` version/flags, the null-terminated `box_purpose` string, the
8-byte merkle offset that §A.5.3 places in front of the store for the `manifest` and `original`
purposes, and any trailing padding are all excluded, the store's own outer JUMBF `LBox` being what
bounds it rather than the box length (the `LBox` width and endianness are traceable within C2PA 2.4
only incidentally, via §8.4.2.3's definition of the `c2sh` salt box; the general JUMBF grammar is
ISO/IEC 19566-5, and no box type code is read — see below). For `update`, §A.5.3 states no framing
at all — its only sentence about that purpose constrains the store's contents — while the `c2pa-rs`
reference implementation writes and skips the 8-byte offset for `update` exactly as for the other
two, so real mid-update files carry it. Rather than pick a reading, the locator probes offset 8
first and falls back to offset 0, accepting the first that yields a valid `LBox` bound and reporting
nothing if neither does; `manifest` and `original`, whose framing the specification does state, are
not probed. Every location decision is decided by `LBox` validity alone, which is
**content-dependent**: a JUMBF superbox is `LBox`, `TBox`, then a length-prefixed interior, so
reading an `LBox` 8 bytes into a store that does not begin with a merkle offset lands past both
header fields on the first interior box's own length — small, plausible and in-bounds — which can be
accepted and trim the reported store to a fragment. That shape is shared by all three purposes, and
what differs is only how a file reaches it: a spec-conformant `manifest`/`original` store and a
`c2pa-rs`-written `update` store are located exactly, an out-of-spec `manifest`/`original` store
written without the stated offset is mis-bounded rather than rejected (a single stated offset is not
self-checking either), and the offset-less `update` layout is the one *in-spec* layout exposed,
which no known writer emits. The fallback is nonetheless strictly better than a fixed 8-byte skip,
since it runs only where the fixed offset found nothing. What would close it is a `TBox` check: a
store's own header is `LBox`+`jumb`, whereas a wrong offset lands on an interior box carrying its
own type. That constant is traceable — §A.3.9 requires a JPEG XL file to carry the store in a "JUMBF
(`jumb`) superbox" and §15.12.3.2 calls it "a top level JUMBF box (JUMB)" — but both sentences are
JPEG XL clauses attributing the box to ISO/IEC 18181-2 clause 9.3 rather than defining it, so
asserting it is a deliberate deferral (it narrows what is reported), not an absence of source. The
constant ISO/IEC 19566-5 genuinely withholds is a different one: the JUMBF Description Box layout
needed to read the store's JUMBF type UUID, which §11.1.4.2 does give as
`63327061-0011-0010-8000-00AA00389B71`. See the deferred row below. `merkle` boxes (the auxiliary
Merkle-tree boxes of §A.5.4.1.4) and every unrecognised `box_purpose` are not manifest stores and
are not reported as stores; the summary lists `merkle` boxes as auxiliary (`C2paSummary::merkle`)
and an unrecognised purpose as unread. A `uuid` box nested in
`meta` is not one either and keeps surfacing through `unknown_meta_boxes`. The scan covers the
top-level boxes of the *primary* stream, so a box inside an appended vendor stream or a trailer is
not seen — which excludes an `update` box placed, as §A.5.3 requires, last in a motion-photo file
that appends a second whole file; reaching into an appended stream is a container-level change.
Malformed framing yields `None`, never an error — this is a lens over bytes that happen to be
present. A mid-update file carrying both an `original` and an `update` store reports both, in file
order, with their purposes: choosing the *active* manifest is a validator's judgement and this crate
reaches no verdict. The reported range is for observability and byte accounting only — it is **not**
a BMFF exclusion range, since `c2pa.hash.bmff.v3` excludes by box path, not by byte offset (§18.6,
§A.5.6). Every C2PA range this crate reports (`C2paManifestStore`'s, `C2paStoreSummary`'s,
`C2paUnreadBox`'s and `C2paMerkleBox`'s `range`, and the `slot` fields) is a half-open `Range<u64>`
of absolute file offsets (#1069), as `gamut-avif`'s are; the field docs, not a dedicated type (the
former `C2paByteRange`, #780), say it is not an exclusion range.
Nothing inside the store is parsed, no hash is computed and no signature is checked.

**Shared framing (issue #505).** The framing above is no longer this crate's own parse: the user
type, `box_purpose`, merkle offset, `LBox` bound and `update` probe live in `gamut-isobmff`'s
`C2paUuidBox` lens, which `gamut-avif` reads through too, and `C2PA_UUID`, `C2paBoxPurpose` and
`C2paUnreadReason` are that crate's types, re-exported here. The lens locates the box-bounded
*slot* after the merkle offset; this crate reports the *store* at its front (`C2paSlot::store`),
so `C2paManifestStore` is unchanged in what it bounds and the two crates now agree byte for byte
on the store. Both regions are reported, in both crates, under the same names:
`C2paManifestStore::slot` and `C2paStoreSummary::slot` carry the padded slot beside the store's
`range`, exactly as `gamut-avif`'s `C2paStoreSummary` does. Two observable differences from the private parse it replaces: a `manifest` or
`original` box whose `data` is shorter than the 8-byte merkle offset is now `Truncated` (the
framing ends early) rather than `NoStoreBound`, and `C2paUnreadReason::Truncated`'s description
names §A.5.1.2/§A.5.3, the clauses whose framing it is cut short of.

**Implemented (S7, issue #448).** `HeifContainer::c2pa_summary` is the same scan shaped for
*reporting*: a `C2paSummary` of `C2paStoreSummary` entries — a half-open range, a size and a
`box_purpose` per store, in file order — and `report_lines`, which renders them. The bytes are
absent by construction rather than merely unused, so no report built from a summary can print a
store: it is opaque to this crate, routinely tens or hundreds of kilobytes once a manifest embeds a
thumbnail, and rendering it invites the reading that gamut has understood — and so checked — the
manifest, when a byte range is what a caller hands to `c2pa-rs`. Every word of the report lives here
too, `C2PA_NOT_VALIDATED` included: §15.12 puts validation on a validator, and the line that reports
a store states that gamut checks no signature, no hash binding and no trust list and names
`c2pa-rs`, inline rather than as a footnote, because "C2PA: present" printed beside EXIF and ICC
reads as *verified* to anyone who has seen a Content Credentials badge. Keeping the rendering in the
crate is what makes every host print the same words and none able to reword the disclaimer away.

The summary reports a **third** outcome beside a store and no C2PA box at all: a top-level box whose
extended type *is* `C2PA_UUID` and that still yields no store — its `FullBox` version or flags are
non-zero (§A.5.1.2), its `box_purpose` is a value C2PA 2.4 does not define (neither §A.5.3's three
nor §A.5.4.1.4's `merkle`), it is truncated, or no valid JUMBF `LBox` bounds a store where its
purpose puts one. A conformant auxiliary `merkle` box is none of these: it carries Merkle-tree
hashes rather than a store, and is listed in `C2paSummary::merkle` with its own line.
`C2paSummary::unread` lists those with a `C2paUnreadReason`, and `report_lines` gives each one a
line. Collapsing them into "no manifest store found" would be the mirror of the verdict
`C2PA_NOT_VALIDATED` prevents: it would let a reader infer *no provenance* from bytes this crate
merely could not read through. A `uuid` box whose extended type is not `C2PA_UUID` — even one byte
off — is **not** one of these: §A.5.1.1 makes the extended type the whole test, and an ordinary file
carries vendor `uuid` boxes that are no evidence of provenance.

It is still **counted**, in `C2paSummary::other_uuid_boxes`, and the count gets its own line. A near
miss and no box at all otherwise rendered byte-for-byte identically, and the first is what a signed
file corrupted in transit looks like — the file most in need of a second look was the one the report
said the least about. The line states a count and disclaims provenance in the same breath: no range
is kept and no reason is offered, because the specification has no notion of an approximate extended
type.

Every `uuid` box also carries a `C2paBoxPosition`: whether the walk had already passed an `mdat`
or a `moov` when it reached the box, and which of the two it crossed first. §A.5.3 places a
manifest-store box "before the first 'mdat' box in the file and before any 'moov' box in the file",
and an appended box is the adversarial shape — but the fact is positional, never a verdict, since
§A.5.3 equally requires the `update` box of a mid-update file to be the file's last box. The `moov`
half is reachable because `HeifContainer::parse` skips a sequence's movie box beside the `meta`
still (#646) and refuses only a sequence-only file.

Rendering is split so a host can cap without rewording: `summary_lines` is the headline plus the
`uuid`-box count (at most two lines, whatever the file holds), `detail_lines` is one lazy line per
store and per unread box, and `detail_line_count` is the true total to print beside a truncated
list. `report_lines` is still the whole report for a host that wants it — but §A.5.3 permits any
number of these boxes, so their count is chosen by the input, and `gamut inspect` truncates at the
same twenty entries as every other list it prints.

**Deferred (planned, additive).** The rows below. Each lands additively — new crate items or new
`#[non_exhaustive]` variants — never a reshape of the shipped surface.

**Permanently out of scope** (workspace charter: image-first, no inter-frame/motion/sequence
coding). Image sequences and tracks — the `msf1`/`hevc`/`hevx` brands, `moov`/`trak`/`mdia`/`stbl`
and `hvc1` sample entries (the `meta` primary still such a file carries beside its track parses
since #646; the track itself is skipped, never read) — and all HEVC inter-coding; L-HEVC multi-layer *decode* (layered brands
`heim`/`heis` are read as their single base layer); protected items; external data
references (`dinf`/`dref`, `iloc` `construction_method` 2); mirroring the finalized
[`gamut-isobmff` ledger](../gamut-isobmff/STATUS.md).

## A. Container / byte accounting (23008-12 · MIAF · 14496-12)

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| Total representation: contiguous `segments` covering `0..len` (the every-byte invariant) | #238 | ✅ | S1 |
| Top-level box walk (shared `gamut_isobmff::BoxReader`), unknown boxes surfaced verbatim | 14496-12 §4.2 | ✅ | S1 |
| Unknown top-level box (e.g. Google `mpvd` Motion Photo Video Data) retained as `SegmentKind::Box` | Android Motion Photo; `references/heif` §8a | ✅ | S1 |
| Appended foreign stream from a second top-level `ftyp` (Samsung motion-photo MP4) retained opaque | `references/heif` §8b | ✅ | S1 |
| Trailing non-box bytes (Samsung SEF trailer) retained as `SegmentKind::Trailer` (post ftyp+meta) | `references/heif` §8b | ✅ | S1 |
| Stop rules identical to `gamut_isobmff::IsoBmffImage::parse` (first ftyp wins; trailer only after ftyp+meta) | 14496-12 | ✅ | S1 |
| Meta-level accounting: `meta`/`iprp` children not consumed by the model surfaced as `UnknownBox` (e.g. `dinf`/`dref`, `uuid`) | 14496-12 | ✅ | S1 |
| C2PA manifest store located in a top-level `uuid` `ContentProvenanceBox`: opaque bytes + exact byte range, purposes `manifest`/`original`/`update` (`c2pa`, `c2pa_manifest_stores`) | C2PA 2.4 §A.5.1, §A.5.3, §8.4.2.3 ([`references/c2pa`](../../references/c2pa/README.md)) | ✅ | S7 |
| Reporting shape for a located store: presence, half-open range, size and `box_purpose` per store with the bytes absent by construction, rendered with the non-validation disclaimer inline (`c2pa_summary`, `C2paSummary::report_lines`, `C2PA_NOT_VALIDATED`) | C2PA 2.4 §15.12, §A.5.3 | ✅ | S7 (#448) |
| A C2PA box that yields no store is reported as such, with the reason, and never as absence (`C2paSummary::unread`, `C2paUnreadBox`, `C2paUnreadReason`); a `uuid` box whose extended type is not `C2PA_UUID` is never one of these | C2PA 2.4 §A.5.1.1, §A.5.1.2, §A.5.3 | ✅ | S7 (#448) |
| Presence as a matchable answer, not a boolean: store located, C2PA framing that yielded no store, auxiliary `merkle` boxes only, or no C2PA box — decided in that order, with another extended type never an input (`C2paSummary::presence`, `C2paPresence`; replaces the two-valued `is_present`) | C2PA 2.4 §A.5.1.1, §A.5.3, §A.5.4.1.4 | ✅ | #597 |
| A top-level `uuid` box of another extended type is counted as a byte fact (`C2paSummary::other_uuid_boxes`), so a one-byte near miss no longer renders identically to no box at all | C2PA 2.4 §A.5.1.1 | ✅ | S7 (#448) |
| Each box's position relative to the first `mdat` or `moov` reported as a positional fact, never a verdict (`C2paBoxPosition`) | C2PA 2.4 §A.5.3 | ✅ | S7 (#448) |
| Rendering split for a host that caps a terminal report (`summary_lines`, `detail_lines`, `detail_line_count`) while every word stays pinned in this crate | — | ✅ | S7 (#448) |
| Store bounding is `LBox`-only and content-dependent (`LBox` validity alone cannot separate a store bound from a plausible interior length). Two routes close it: assert the `jumb` `TBox` — traceable to §A.3.9/§15.12.3.2 but only as a JPEG XL aside, so it is a maintainer call because it narrows what is reported — or confirm the store by §11.1.4.2's JUMBF type UUID, which needs 19566-5's Description Box layout. A `c2pa-rs` oracle fixture would settle either empirically | C2PA 2.4 §A.3.9, §11.1.4.2, §A.5.3; ISO/IEC 19566-5 (not vendored) | ☐ | #239 oracle |
| C2PA store surfaced through the `gamut-metadata` facade as a `MetadataBlock` (the store lives in a top-level `uuid` box outside the item model `HeifDecoder::metadata` reads; a caller appends `MetadataBlock::C2pa(HeifContainer::c2pa().bytes)` itself) | C2PA 2.4 §A.5 | ☐ | later |
| C2PA validation: JUMBF interior parse, `c2pa.hash.bmff.v3` hard binding, signature/trust verification | C2PA 2.4 §18.6, §A.5.6 | ☐ | user / #239 |
| `ftyp` brands + `is_hevc_still` (`heic`/`heix`/`heim`/`heis`, or `mif1`+`hvcC` primary) | 23008-12; `references/heif` §7 | ✅ | S1 |
| Sequence brands `msf1`/`hevc`/`hevx` (image sequences) | `references/heif` §7 | OOS | OOS |

## B. Item model / roles (23008-12 · MIAF)

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| Primary-item validation: `pitm` names an existing, non-hidden item | 23008-12 | ✅ | S1 |
| Item kind from `item_type`: coded (`hvc1`/`hev1`/`av01`…), `grid`/`iovl`/`iden`, `Exif`/`mime` | 23008-12 §6 | ✅ | S1 |
| `hvc1` vs `hev1` inband-parameter-set distinction | 14496-15 §8.3.2; `references/heif` §2 | ✅ | S1 |
| Descriptive properties: `ispe`/`pixi`/`colr`/`clli` typed accessors | 23008-12 §6.5 | ✅ | S1 |
| Transformative properties `clap`/`irot`/`imir` in `ipma` order + MIAF order check | 23008-12 §7; MIAF; `references/heif` §5 | ✅ | S1 |
| `pasp` pixel aspect ratio accessor | 14496-12 §12.1.4 | ✅ | S1 |
| Unsupported-essential-property flag (MIAF: don't render an unknown essential property) | MIAF §7.3.6 | ✅ | S1 |
| Raw `hvcC`/`av1C` codec configuration exposed as opaque `(type, body)` | 14496-15 §8.3.3 | ✅ | S1 |
| Thumbnail lens (`thmb`) / auxiliary lens (`auxl`) | 23008-12 §6 | ✅ | S1 |
| Alpha/depth auxiliary by `auxC` URN (`hevc:2015:auxid:1/2`, `mpegB:…:alpha/depth`) | 23008-12 §6.5.8; MIAF §7.3.5; `references/heif` §6 | ✅ | S1 |
| Premultiplied-alpha (`prem`) relationship | 23008-12 §6; `references/heif` §6 | ✅ | S1 |
| Metadata lens: Exif/XMP items via `cdsc` (metadata → image) + `exif()`/`xmp()` | 23008-12 §A; `references/heif` §9 | ✅ | S1 |
| Derived-image sources (`dimg`), `grid` payload + tile-count validation, `iovl` payload | 23008-12 §6.6.2; `references/heif` §4 | ✅ | S1 |
| `iden` identity derived item recognised (kind); source via `dimg` | 23008-12 §6.6.2.1 | ✅ | S1 |
| Entity groups + `altr` alternatives lens | 14496-12; MIAF | ✅ | S1 |
| Exif `ExifDataBlock` lens: `HeifItem::exif_tiff_stream` applies the 4-byte `exif_tiff_header_offset` (delegating to `gamut_isobmff::Item::exif_tiff_stream` since #872, the lens `gamut-avif` shares) and yields the TIFF stream (`II`/`MM`); `HeifItem::icc_profile` yields the `rICC`/`prof` bytes regardless of `nclx` order | 23008-12 §A.2.1; `references/heif` §9 | ✅ | #420 |
| Decoded Exif/XMP/ICC bytes → the `gamut-metadata` facade: `HeifDecoder::metadata` returns them as a `RawMetadata` (a locate failure as this crate's `Error`), whose `TypedMetadata` impl — re-exported behind the opt-in `metadata` feature (a normal, optional dependency) — gives `blocks` and `metadata` (#1086; `HeifImage` implemented the trait itself before, #628). Pinned by typed extraction from an authored fixture at offsets 0 and 6. **Oracle cell not covered:** `tooling/exiv2-oracle` is block-level and in-memory (no HEIF reader), so "exiv2 reads the items out of the HEIC" is untested; the item bytes are pinned byte-exact against libheif (`tests/conformance.rs`) and the leaf crates pin the payloads against exiv2 (#510) | 23008-12 §A; issue #420 | ✅ | #420 |
| `uri ` metadata items: kept with their URI and an opaque payload, `ItemKind::Unknown`, never rendered. iPhone 17 Pro photos carry one | 14496-12 §8.11.6 | ✅ | #1527 |
| Protected items; external data references | 23008-12 | OOS | OOS |

## C. HEVC configuration & NAL layer (14496-15 · H.265)

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| Typed `hvcC` HEVCDecoderConfigurationRecord parse (profile/tier/level, arrays) — `HevcConfig::parse` (`src/hvcc.rs`), reached via `HeifContainer::hevc_config` | 14496-15 §8.3.3.1; `references/heif` §1 | ✅ | S2 |
| Item payload → length-prefixed NAL unit split (`lengthSizeMinusOne`) — `iter_nal_units`/`NalUnitIter` (`src/nal.rs`) | 14496-15 §8.3.2; `references/heif` §2 | ✅ | S2 |
| NAL unit header classify (VPS/SPS/PPS/SEI/IRAP) + still-image IRAP constraint — `NalUnitType`/`NalHeader` (`src/nal.rs`), `HevcConfig::validate_still_payload` | H.265 §7.3.1.2; `references/heif` §3 | ✅ | S2 |
| Annex-B conversion for a downstream decoder — `HevcConfig::annex_b` (`src/hvcc.rs`) | 14496-15 §8.3.2 | ✅ | S2 |
| Parameter-sets-only Annex-B export (MediaCodec `csd-0` / VAAPI) — `HevcConfig::annex_b_parameter_sets` | 14496-15 §8.4 | ✅ | S2 (#255) |
| Payload-only Annex-B export (sample buffers for a separately-configured decoder) — `HevcConfig::annex_b_payload` | 14496-15 §8.3.2 | ✅ | S2 (#255) |
| Per-platform decoder-feed expectations documented (VideoToolbox / VAAPI / MediaCodec) — crate docs | 14496-15 §8.4 | ✅ | S2 (#255) |
| L-HEVC multi-layer decode (`heim`/`heis` beyond base layer) | 14496-15 | OOS | OOS |

## D. Pixel decode & API (H.265 intra · gamut-core)

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| Pluggable codestream-decoder backend — `HevcCodestreamDecoder` trait (required `supports` + `decode_still`, `src/backend.rs`) over `gamut-heif`'s `DecodedFrame` contract, object-safe & FFI-adaptable; `decode_still` is handed the caller's `DecodeLimits`, and `AbiHevcDecoder` applies the stricter of them and its own before it reserves a plane | #238 / #1086 / #1312 | ✅ | S3 |
| `Hevc` binding (`gamut_heif::Codestream`: `hvc1`/`hev1`, `hvcC`, still-IRAP check, monochrome alpha, BT.601-limited when no `nclx` `colr`) and `HeifDecoder` (`DecodeImage<Rgba8>`/`<Rgba16>`, `decode_planar`, `metadata`, `with_limits`, `with_chroma_upsampling`; nearest upsampling by default, as libheif's default decode) — `src/decoder.rs` | #1086 | ✅ | #1086 |
| Planar decode surface `decode_item_planar` (coded → hook; still-IRAP validated first) | 14496-15; H.265 | ✅ | S3 |
| `grid`/`iden` derived-image assembly to planes (`iovl` on the RGBA surface); cycle-/depth-limited, checked | 23008-12 §6.6.2 | ✅ | S3 |
| RGBA presentation surface — `HeifDecoder`'s `DecodeImage<Rgba8>`, any item through `decode_item_rgba8::<Hevc>` (colour + alpha + transforms; `decode_primary_rgba8` before #1086) | 23008-12; H.273 | ✅ | S3 |
| High-bit-depth presentation surface — `HeifDecoder`'s `DecodeImage<Rgba16>`, any item through `decode_item_rgba16::<Hevc>` (8..=16-bit in, samples normalized to the full 16-bit range) | H.273 | ✅ | S6 |
| Colour conversion: BT.709 (1), BT.601 / BT.470 B,G (5/6), unspecified (2, presented as BT.601 since `gamut-heif`), BT.2020 NCL (9) via `gamut-color`, identity (0) GBR, monochrome; missing or ICC-only `colr` default BT.601 limited | H.273; MIAF | ✅ | S3/S6, #1374 |
| Sample-scale contract: every surface carries samples over its type's full range; the coded depth is read from the planar surface / `pixi`, not the buffer | H.273 | ✅ | S6 |
| Nearest-neighbour co-sited chroma upsampling (4:2:0 / 4:2:2 → 4:4:4), `HeifDecoder`'s default and libheif's: `heif_decode_image` with default options prefers bilinear without insisting, so its cheapest-path colour pipeline replicates chroma (`tests/conformance.rs` `t2c` pins default == forced nearest ≠ forced bilinear, and gamut's default within max 2 / mean 0.5 of it on 4:2:0); libavif's bilinear filter via `with_chroma_upsampling(Interpolated)`. libheif's *forced* bilinear (`heif-dec -C bilinear`, `Op_YCbCr420_bilinear_to_YCbCr444`) is not ported — deferred until a caller needs it. #1041's premise that libheif interpolates by default is refuted; see [the correction on #1041](https://github.com/visualcommons/gamut/issues/1041#issuecomment-7068534930) | 23008-12 | ✅ | S3 / #1086 / #1041 |
| Alpha-auxiliary merge (dims-checked, bit-depth-scaled); `prem` colour returned as coded by default, as libheif does (it only flags the alpha premultiplied); un-premultiplied under `HeifDecoder::with_unpremultiply(true)` (#1232) | 23008-12 §6 | ✅ | S3 |
| `HeifDecoder::with_ignore_transformations` (libheif's `ignore_transformations`) and `with_narrow_to_8bit` (a deeper frame onto `Rgba8` with libavif's `depth = 8` semantics — rounded to nearest after colour conversion — not libheif's `convert_hdr_to_8bit`, which truncates each plane with `in >> shift` before it, so outputs can differ) | libheif `heif_decoding_options`; libavif `reformat.c` | ✅ (goldens and laws; `ignore_transformations` also against libheif with the same flag on the `irot` and both `imir` fixtures, `tests/conformance.rs` `t4_ignore_transformations_matches_libheif`; `with_narrow_to_8bit` has no libheif differential, since the oracle encodes 8-bit only and libheif's truncation is a different contract) | #1232 |
| Transformative-property application (`clap`/`irot`/`imir`) in `ipma` order to output pixels | 23008-12 §7; 14496-12 §12.1.4; MIAF | ✅ | S3 |
| `iovl` source-over compositing onto a filled canvas (signed offsets, clipping) | 23008-12 §6.6.2.4 | ✅ | S3 |
| Ordered backend registry: `HeifDecoder::with_backend` into the shared `gamut_codec_abi::Registry` (`Send` bound at insertion), replacing `HevcDecoders` | #241 / #273 / #1086 | ✅ | S5 / #1086 |
| `HevcCodestreamDecoder::supports` capability probe (required since #1086) | #273 | ✅ | S5 |
| Fallback contract: push order; `supports()==false` is the only fall-through, accepted-then-failed propagates (a late codec-abi `UNSUPPORTED` included); no implicit software tail ⇒ `ErrorKind::Unsupported` with `gamut_heif::NO_BACKEND` | #241 / #1086 | ✅ | S5 |
| `AbiHevcDecoder`: `gamut_codec_abi::Decoder` ⇄ `HevcCodestreamDecoder` (StreamConfig/`ImageDesc` lowering; the picture size read per call from the SPS — `pic_width/height_in_luma_samples` less the conformance window, H.265 §7.3.2.2.1/§7.4.3.2.1 — so one adapter serves every item; any non-OK `decode` status terminal) | #241 / #272 / #1086 | ✅ | S5 / #1086 |
| HEVC-intra reconstruction (slice/CTU/transform/intra-pred/in-loop filters) — delegated to the caller's `HevcCodestreamDecoder` | H.265 (ITU-T) | ☐ | user / #18 |
| Backend-reported SPS VUI colour description presented when the item has no `nclx` `colr`: `AbiHevcDecoder` copies the `ImageDesc` CICP group the backend wrote into the frame's `DecodedFrame::colour`, which wins over the BT.601-limited default (an `nclx` `colr` still wins over it) | H.265 §E.2.1 | ✅ | #1248 |
| Host-side SPS VUI colour parse (`colour_primaries`/`matrix_coeffs`/`video_full_range_flag`), for a `HevcCodestreamDecoder` that reports no colour — today such a backend's items present with the BT.601-limited default whatever the VUI signals | H.265 §E.2.1 | ☐ | later |
| Matrix coefficients outside the modeled Kr/Kb set (YCgCo 8, chromaticity-derived 12/13/14) and unmodeled coded depths (9/11/13…) on the RGBA surfaces — explicitly refused, never approximated | H.273 | ☐ | later |
| 10/12-bit differential vs libheif (needs a Main10 encode path in the oracle's `encode_rgba_to_heic`; the wide surface is validated against an independent reference conversion instead) | — | ☐ | later |
| Depth-map auxiliary presentation | 23008-12 §6.5.8 | ☐ | later |
| HEVC inter coding (motion, reference frames, sequences) | H.265 | OOS | OOS |
| CLI / ffi decode wiring (the ffi handle holds a `HeifDecoder` and adopts backends; no C decode entry point yet) | gamut-{cli,ffi} | ☐ | later |

## E. Conformance oracle

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| libheif (libde265) differential parse + decode oracle (`tooling/libheif-oracle` over the `third_party/{libheif,libde265,kvazaar}` submodules) — `tests/conformance.rs` | `references/heif` "Oracle" | ✅ | S4 |
| `De265Decoder`: the reference HEVC decoder plugged in as an `HevcCodestreamDecoder` (container plumbing proven bit-exact against a direct `decode_hevc_intra`) | #238; `references/heif` §§1–3 | ✅ | S4 |
| Structure conformance: `HeifContainer::parse` vs libheif `introspect` (primary id, item ids+types, ispe dims, alpha, thumbnails, Exif/XMP bytes incl. the `exif_tiff_header_offset`) | 23008-12; `references/heif` §9 | ✅ | S4 |
| Presentation-pixel conformance vs libheif `decode_primary_rgba` (tight measured bound; alpha exact) + orientation `irot`/`imir` direction | 23008-12 §7; H.273 | ✅ | S4 |
| Motion-photo overlay: appended `mpvd` / second-`ftyp` / trailer decode identically to the pristine still (byte accounting) | `references/heif` §8 | ✅ | S4 |
| Reference backend driven **through** the registry: `De265Decoder` added to a `HeifDecoder` decodes the fixture identically (planar + RGBA) to the direct hook; an empty registry errors | #273 | ✅ | S5 |
| Nokia HEIF reference software as a secondary fixture source | `references/heif` "Oracle" | ☐ | later |
| Real multi-tile `grid` differential (libheif+kvazaar do not auto-emit grids; the oracle API exposes no grid knob — synthetic grid-assembly unit tests cover the path) | 23008-12 §6.6.2.2 | ☐ | later |

## The S1 guarantee

`gamut-heic`'s container slice promises: `HeifContainer::parse` accounts for **every byte** of the
input (the segments tile `0..len` exactly, by construction and pinned by tests), surfaces every
unknown top-level and `meta`/`iprp` box verbatim, retains appended vendor streams and trailers as
opaque byte ranges, and exposes a role-typed view whose accessors are computed lenses over the
single-source-of-truth `gamut_isobmff::IsoBmffImage` — no state duplicated, the primary item
validated at parse. Every deferred row lands additively; the S1 public surface is never reshaped.
