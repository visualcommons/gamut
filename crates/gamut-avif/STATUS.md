# gamut-avif — implementation status

The complete component surface a conformant AVIF encoder — and the AVIF **decoder** (the
container, section L; the AV1 codestream, section N) — needs, drawn from every related spec (AV1 Bitstream & Decoding
Process Specification; AVIF v1.2.0; AV1-ISOBMFF v1.3.0; ISO/IEC 14496-12 ISOBMFF; 23008-12 HEIF;
23000-22 MIAF; ITU-T H.273 CICP). Rows are **technical components**, not user features. This is
the map for extension: each module's doc comment cites the same spec sections, and a row flips
☐→✅ (with the module cross-reference) when it ships.

**Public API: not frozen (#1355).** The crate is released to be used and measured; a later major may
change any of it.

**Status:** ✅ = implemented · ☐ = deferred (planned) · **OOS** = permanently out of
scope. A ✅ cell may carry a qualifier when the row is only partially covered. The **M** column names
the group a row belongs to, not a schedule: M0 the lossless base, M1 lossy intra tools, M2 pixel
formats, M3 alpha and auxiliary items, M4 colour and metadata, M5 container transforms and derivation,
`D` a row in none of them, `OOS` a final disposition.

## Scope & dispositions

**Implemented.** Lossless (decoded output bit-exact to the input, at the coded depth) and
lossy AV1 intra encoding at 8/10/12-bit, from `Rgb8`/`Rgba8`/`Gray8`/`Rgb16`/`Rgba16` — identity
matrix at 4:4:4 for lossless, **BT.709 YCbCr at 4:2:0 by default** for lossy, with
BT.601/BT.2020-NCL, studio range and 4:4:4 / 4:2:2 selectable for RGB and RGBA alike — wrapped as a conformant MIAF/AVIF `av01` item
(plus a monochrome alpha auxiliary when the input carries one) — brands `avif`/`mif1`/`miaf` plus
the profile brand every coded item earns together (`MA1B` when all are AV1 Main, `MA1A` when all
are High, neither for a mixed or 4:2:2 file), the AVIF §9.1.1 minimum box set, cross-box
consistency (`av1C`↔sequence header, `pixi`, `colr`, `ispe`) by construction — with `irot`/`imir`
display orientation. The **colour and metadata surface** (issue #395) rides on top: selectable CICP
primaries and transfer characteristics, an embedded ICC profile as a `colr` box of type `prof`
alongside the CICP one, and Exif / XMP items carrying a `cdsc` reference to the primary. Those four
are pure container-side additions — they leave the codestream byte-for-byte unchanged, which the
libavif acceptance suite pins directly. Output is validated end-to-end against `libavif` (dav1d backend); the wrapped
AV1 bitstream is cross-checked against `libaom` (the AV1 reference codec) and `dav1d` via
`gamut-av1`. Evidence per section: A and K rows are pinned by this crate's parse-back unit tests,
doctests, and the `libavif` round-trip/remux integration tests; B–H rows are owned by `gamut-av1`
and evidenced by its `libaom`/`dav1d` differential suite; J rows by `gamut-color`'s tests.

**Presentation (issue #1361).** `with_pixel_aspect_ratio`, `with_clean_aperture` and
`with_thumbnail` write `pasp`, `clap` and a `thmb`-linked item. All three are off by default, and an
encoder without them writes the bytes it wrote before. They live on `AvifEncoder` and not on
`AvifConfig`; no binding or CLI flag reaches them yet. libavif reads the `clap` and `pasp` back and
ignores the thumbnail, so gamut's own reader is what checks that item.

**Typed metadata (issue #510).** `AvifDecoder::metadata` returns the primary item's `Exif`
item (through `gamut_isobmff::Item::exif_tiff_stream`, the lens `gamut-heic` shares, which applies
the `exif_tiff_header_offset`), XMP `mime` item and `colr` ICC profile as a
`gamut_core::RawMetadata`, which the facade's `TypedMetadata` parses behind the optional
`metadata` feature (#1085: `AvifDecoder::metadata` returns the `RawMetadata`; no type of this crate implements `TypedMetadata` itself), and `AvifEncoder` implements `gamut_metadata::MetadataSink` over its EXIF,
XMP and ICC setters, so the trait's `with_metadata` / `with_encoded_metadata` embed a facade
`Metadata`, refusing IPTC-IIM (HEIF has no item type for it) and a C2PA store as `Unsupported`
under the trait's shared precedence (#1149). exiv2's BMFF reader is the
container-level oracle for what is embedded; exiv2 writes no BMFF, so the reverse direction has
no oracle.

**C2PA carriage (issue #444, epic #239).** The encoder reserves or writes a C2PA manifest store
as a top-level `uuid` `ContentProvenanceBox` (C2PA 2.4 §A.5.1) placed after `ftyp` and before
`meta` (§A.5.3, via `IsoBmffImage::push_top_level_box`): `AvifEncoder::with_c2pa_reserved(len)`
writes the §A.5.1.2 framing — zero `FullBox` version/flags, `box_purpose` `manifest`, a zero
8-byte merkle offset — around `len` zero bytes for an external signer to fill, `with_c2pa(bytes)`
writes a store the caller has already computed over this exact output, and
`AvifEncoder::encode_with_report(image, &mut out)` appends the (unchanged) bytes and reports the
slot's range from the first byte of this AVIF, so the offset is known before the signer runs. Nothing after placement moves a byte
(`tests/c2pa.rs`, exact-byte). The read side, `AvifContainer::c2pa_slot` / `c2pa_slots`,
locates every top-level C2PA `uuid` box and reports its purpose, slot bytes and file range as a
`C2paSlot` (named for the box-bounded slot it reports, not for a trimmed store). Since #505 the
framing on both sides — `C2PA_UUID`, `C2paBoxPurpose`, `C2paSlot`, `C2paUnreadReason`, the lens
and the payload builders — is `gamut-isobmff`'s, re-exported here and shared with `gamut-heic`,
so a reservation refusal now names `gamut-isobmff` as its origin. The object-safe `EncodeImage` entry point is untouched. libavif and dav1d decode a file carrying the
box to the same pixels as one without.

`with_c2pa_reserved` returns `Result<Self>` (#1085): an unusable `len` is refused when the
reservation is **set**, and the framed slot is built then, so no encode can accept one it cannot
write. This crate refuses two lengths as `ErrorKind::InvalidInput`: below 8 bytes (the JUMBF `LBox`/`TBox` header a manifest store
opens with, so a shorter slot could never hold one) and above what a buffer can hold. Unchecked,
the second was worse than a panic — the release profile a downstream consumer builds with wrapped
the framing addition and emitted a well-formed AVIF whose C2PA box no locator, this crate's
included, could find. On 64-bit targets a **third** refusal sits between them: a top-level box carries a
32-bit size field, so a `ContentProvenanceBox` at or beyond 4 GiB cannot be written. This crate
applies the container writer's top-level-box bound itself, before the slot is allocated, and
refuses as `ErrorKind::Unsupported` — the kind `gamut-isobmff` would give. There that is the effective
ceiling — the largest `len` that clears it is `4_294_967_250` and `4_294_967_251` is refused. The
kind is `Unsupported` rather than `InvalidInput` by decision (#576): such a box is well-formed
ISOBMFF through a 64-bit `largesize`, which the writer does not emit, so the limit is the writer's
capability, not malformed input. On 32-bit targets (`wasm32`,
compile-checked by `mise run check-cross wasm32-unknown-unknown`) a buffer holds under 2 GiB, so this crate's own `InvalidInput` is the
effective ceiling and the 4 GiB refusal never fires.

The **read** side demands nothing of a slot's length: it reports a degenerate slot it genuinely
finds, with its true range. That is not a "strict writer, permissive reader" asymmetry — the
minimum bounds the *reservation* path alone. `with_c2pa(bytes)` carries a caller-supplied slice
verbatim, as every other metadata payload in this workspace is carried, so this crate does write
and then locate a slot shorter than a JUMBF box header. That builder applies no minimum by
decision (**#577**): a length floor would be the only content judgement the C2PA surface makes. See the C2PA note under section L for the five recorded limits.

**Deferred (planned).** Every ☐ row below, in these groups:

- **Pixel formats:** depth auxiliary items.
- **HDR:** the surface beyond CICP tagging and `mdcv`/`clli` (`cclv`/`amve`/`reve`/`ndwt`, film
  grain); `tmap` tone-map (gain-map) derived items; `sato` sample transforms (bit depths beyond
  12).
- **Container:** derivations (`grid`, `idat`, `iloc` v1/v2 emission);
  layered/progressive still images (`a1op`/`a1lx`/`lsel`, multi-operating-point sequence header);
  `cmin`/`cmex` camera matrices; `altr`/`ster` entity groups.
- **Encoder:** rate control.
- **Bindings:** AVIF decode in the CLI and the C API, and the encode knobs the bindings do not reach
  yet — section K's rows name them.
- **Decode:** the coding tools `gamut-av1`'s decoder still refuses (section N) and the container
  decode items under section L's **Deferred**.

**What may change.** The API is not frozen, so a deferred row lands additively where it can and in a
new major where it cannot. The **encoded bytes** may change in any release. Issue #335 moved the lossy
default from identity to BT.709 YCbCr (31–38% smaller on correlated photographic content), and
issue #390 moved it from 4:4:4 to 4:2:0 — a further 42% on the golden fixture, and the
change that makes the output readable by a Main-profile-only hardware decoder at all. The lossless
default stays bit-exact to the input.

**Permanently out of scope (workspace charter: image-first, no inter-frame/motion/sequence
coding).** Image sequences and tracks — the `avis` and `avio` brands (AVIF §3, §6.3),
`moov`/`trak`/`mdia`/`stbl` and `av01` sample entries (the `meta` primary still such a file
carries beside its track parses since #646; the track itself is skipped, never read) — and the
AV1 inter-coding machinery
(section I below; INTRA_ONLY/INTER/SWITCH frame types, global motion, inter/MV entropy contexts,
and the timing_info/decoder_model sequence-header fields that only sequences use). Also
`dinf`/`dref` external data references (a still image is self-contained), mirroring the finalized
[`gamut-isobmff` ledger](../gamut-isobmff/STATUS.md).

## A. Container / file format (ISOBMFF · HEIF · MIAF · AVIF · AV1-ISOBMFF)

The box machinery for every non-OOS row below already ships in
[`gamut-isobmff` v1](../gamut-isobmff/STATUS.md) (`iref`/`auxC`/`prem`, ICC `colr`, Exif/`mime`
items, `clap`/`pasp`/`clli`, `grid`+`dimg`, `idat`, `iloc` v1/v2 on read); a ☐ here means the
*codec-side wiring* (encoding the aux plane, stamping the property, exposing the API) is pending —
adding it needs no container change.

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `ftyp`: major `avif`, compat `avif`/`mif1`/`miaf` and the earned `MA1A` or `MA1B` | AVIF §6,§8 | ✅ | M0 |
| `MA1B` baseline brand (Main profile, ≤L5.1, 4:2:0) | AVIF §8.2 | ✅ | M2 |
| §6.10.4 partition constraint (no taller-than-wide block at 4:2:2) | §6.10.4,§5.11.38 | ✅ | M2 |
| `avis` brand (image sequences) | AVIF §3,§6.3 | OOS | OOS |
| `avio` brand (intra-only image sequences) | AVIF §6.3 | OOS | OOS |
| `meta` (FullBox v0) container | 14496-12 | ✅ | M0 |
| `hdlr` handler_type=`pict` | 23008-12 | ✅ | M0 |
| `pitm` primary item id | 14496-12 | ✅ | M0 |
| `iloc` v0, construction_method=0 → `mdat`, 4-byte `extent_offset` back-patch | 14496-12 | ✅ | M0 |
| `iloc` v1/v2, construction_method=1 (`idat`)/2 (item) | 14496-12 | ☐ | M5 |
| `iinf`+`infe` v2, item_type=`av01` | 14496-12 | ✅ | M0 |
| `iprp`/`ipco`/`ipma` property association (`av1C` essential) | 14496-12; AVIF §2.2.1 | ✅ | M0 |
| `av1C` AV1ItemConfigurationProperty, empty `configOBUs` | AV1-ISOBMFF §2.3 | ✅ | M0 |
| `ispe` image spatial extents | 23008-12 | ✅ | M0 |
| `pixi` pixel information (one entry per coded plane, at the stream's own depth: 3×8/10/12, or 1× monochrome) | 23008-12 | ✅ | M0/M3 |
| `colr` type `nclx` (CICP code points) | AVIF §2.2; AV1-ISOBMFF §2.3.4 | ✅ | M0 |
| `colr` type `rICC`/`prof` (ICC profile) | 23008-12 | ✅ (`prof` written by `AvifEncoder::with_icc_profile`; both read) | M4 |
| `pasp` pixel aspect ratio | 14496-12 | ✅ (#1361; `AvifEncoder::with_pixel_aspect_ratio`, non-essential, on the primary and its thumbnail; a zero spacing is refused; read by `HeifItem::pixel_aspect_ratio`) | M5 |
| `clap` clean aperture | 23008-12 | ✅ (#1361; `AvifEncoder::with_clean_aperture`, essential, ahead of `irot`/`imir` as MIAF §7.3.6.7 orders them; only a whole-pixel crop inside the image is accepted; colour item only, as `irot`/`imir` are; applied on decode) | M5 |
| `irot` rotation / `imir` mirror | 23008-12 | ✅ (essential transform properties; `AvifEncoder::with_orientation(gamut_core::Orientation)`, written in libavif's EXIF-orientation forms, #1085) | M5 |
| `auxC` aux-type property + `auxl` item ref (alpha plane) | 23008-12; AVIF §4.1 | ✅ (written for `Rgba8`, essential, hidden item, no `colr`; all read) | M3 |
| depth auxiliary image item (`urn:…:auxiliary:depth`) | AVIF §4.1 | ☐ | M3 |
| `prem` premultiplied-alpha association | AVIF §4 | ✅ (`AvifEncoder::with_alpha_mode`: `AlphaMode::Premultiplied` declares caller-premultiplied colour, `PremultiplyOnEncode` premultiplies unassociated colour first; `CleanOnEncode` cleans the colour hidden under transparency on the lossy path) | M3 |
| `iref` (`auxl`/`dimg`/`thmb`/`cdsc`) | 23008-12 | ✅ (`cdsc`/`auxl`/`prem`/`thmb` emitted; all read) | M3/M5 |
| `grid` derived item + `dimg` refs (tiled mosaic) | 23008-12; MIAF | ☐ | M5 |
| `tmap` tone-map derived item (gain maps) + `altr` grouping with the base item | AVIF §4.2.2 | ☐ | D |
| `sato` sample-transform derived item (bit-depth extension beyond 12) | AVIF §4.2.3, App. A | ☐ | D |
| `altr` alternatives entity group | AVIF §5.1; §9.1.2 | ☐ | D |
| `ster` stereo-pair entity group | AVIF §5.2; §9.1.2 | ☐ | D |
| `cclv`/`amve`/`reve`/`ndwt` HDR item properties (carried opaque by `gamut-isobmff` until typed) | AVIF §9.1.2 | ☐ | M4 |
| `cmin`/`cmex` camera intrinsic/extrinsic matrices | AVIF §9.1.2 (HEIF) | ☐ | D |
| `idat` inline item data | 14496-12 | ☐ | M5 |
| `thmb` thumbnail item | 23008-12 | ✅ (#1361; `AvifEncoder::with_thumbnail` codes a caller-supplied `Rgb8` picture as the `Rgb8` path would, through the same backends; the last item id; carries the primary's ICC profile, `pasp` and orientation; scaling is the caller's, one thumbnail per file) | M5 |
| Exif / XMP metadata items + `cdsc` ref | AVIF §9.1.2; 23008-12 | ✅ (`AvifEncoder::with_exif`/`with_xmp`) | M4 |
| C2PA `ContentProvenanceBox`: top-level `uuid` (user type `D8FEC3D6-…-C481`) after `ftyp`, `box_purpose` `manifest`, zero merkle offset, a reserved zero slot or a caller-computed store; slot range via `encode_with_report` | C2PA 2.4 §A.5.1, §A.5.3 | ✅ (#444; `AvifEncoder::with_c2pa_reserved`/`with_c2pa`) | D |
| `a1op` operating-point sel / `a1lx` layered index / `lsel` layer sel (layered/progressive stills) | AVIF §2.3 | ☐ | D |
| `dinf`/`dref` external data references | AVIF §9.1.2 | OOS | OOS |
| sequence tracks: `moov`/`trak`/`mdia`/`stbl`, `av01` sample entry, `av1C` in `stsd` | 14496-12; AV1-ISOBMFF §3 | OOS | OOS |
| `mdat` payload = AV1 temporal unit OBUs | AV1-ISOBMFF §2.4 | ✅ | M0 |
| cross-box consistency (av1C↔seq-hdr, `pixi`, `colr` range, `ispe` dims) | AVIF §2.2/§2.3.4 | ✅ | M0 |

## B. AV1 — OBUs, sequence & frame headers

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| OBU header + `obu_has_size_field`=1 + LEB128 size | §5.3,§4.10.5 | ✅ | M0 |
| `OBU_SEQUENCE_HEADER` | §5.5 | ✅ | M0 |
| `OBU_FRAME` (frame header ∥ tile group) | §5.10 | ✅ | M0 |
| `OBU_FRAME_HEADER` + separate `OBU_TILE_GROUP` | §5.9/§5.11 | ☐ | M1 |
| `OBU_TEMPORAL_DELIMITER` (omitted in AVIF item) | §5.6; AV1-ISOBMFF §2.4 | ✅ (omit) | M0 |
| `OBU_METADATA` (ITU-T T.35, HDR CLL, HDR MDCV, scalability, timecode) | §5.8 | ☐ | M4 |
| `OBU_PADDING` / `OBU_REDUNDANT_FRAME_HEADER` | §5.7/§5.9 | ☐ | — |
| `OBU_TILE_LIST` (large-scale tiles; forbidden in AVIF item) | §5.12 | ☐ | — |
| seq_profile=1 (High) | Annex A §10.2; §6.4.1 | ✅ | M0 |
| seq_profile=0 (Main) / =2 (Professional, 12-bit/4:2:2) | Annex A §10.2 | ✅ (joint over layout × depth — 0 = 4:2:0 **and monochrome**, 1 = 4:4:4, 2 = 4:2:2 **or any layout at 12-bit**; `seq_profile_for`) | M2 |
| `still_picture`=1, `reduced_still_picture_header`=1 | §5.5 | ✅ | M0 |
| full seq header: multiple operating points (layered stills) | §5.5.1-.5.5.5 | ☐ | D |
| full seq header: timing_info, decoder_model_info (sequences only) | §5.5.1-.5.5.5 | OOS | OOS |
| `frame_id_numbers_present` | §5.5 | ☐ | — |
| `use_128x128_superblock` | §5.5 | ☐ | M1 |
| `enable_filter_intra` (1 on lossy, 0 on lossless) / `enable_intra_edge_filter`=0 | §5.5 | ✅ | M0/M1 |
| `enable_superres`/`cdef`/`restoration`=0 | §5.5 | ✅ (off) | M0 |
| color_config: mc=0 identity, 4:4:4, high_bitdepth=0, full range | §5.5.2 | ✅ | M0 |
| high-bit-depth **input**: `Rgb16`/`Rgba16` narrowed to the coded depth (`AvifEncoder::with_bit_depth`, default 12-bit, truncating — see the note below the table) | AVIF §2.2 | ✅ (#399) | M2 |
| color_config: high_bitdepth/twelve_bit, mono_chrome, subsampling, chroma_sample_position | §5.5.2 | ✅ (the whole §5.5.2 walk in `gamut_av1::headers`, and read back symmetrically in `gamut_avif::backend`: `high_bitdepth`/`twelve_bit`, `mono_chrome` with its inferred-subsampling branch, profile-inferred subsampling plus profile 2's coded pair at 12-bit, and `chroma_sample_position` (`CSP_UNKNOWN`) at 4:2:0) | M2 |
| frame_type=KEY_FRAME, show_frame=1 | §5.9.2 | ✅ | M0 |
| INTRA_ONLY / INTER / SWITCH frame types | §5.9.2 | OOS | OOS |
| `disable_cdf_update`=1 (static CDFs) | §5.9.2 | ✅ | M0 |
| `disable_cdf_update`=0 + frame-end CDF update | §5.9.2,§7.7 | ✅ (`headers::frame_header_payload`; §7.7 n/a — see below) | M1 |
| frame_size / render_size (no override, no superres) | §5.9.5/.6 | ✅ | M0 |
| superres_params (enable_superres + use_superres + coded_denom) | §5.9.8,§7.16 | ✅ (frame_size_override deferred) | M1 |
| tile_info: single tile | §5.9.15 | ✅ (`gamut-av1`'s default layout, libaom's, #1227) | M0 |
| multi-tile (uniform spacing, tile_size_bytes, context_update_tile_id, tile group) | §5.9.15/.16 | ✅ in `gamut-av1` (`Tiling`: columns and rows); `AvifEncoder::with_tiling` requests a layout and `with_auto_tiling` picks libavif's (#1233), the one-tile default otherwise | M1 |
| quantization: base_q_idx=0 ⇒ CodedLossless | §5.9.12 | ✅ | M0 |
| quantization: base_q_idx>0, delta-Q, using_qmatrix | §5.9.12/.13,§9.5 | ✅ (base_q_idx>0; per-SB delta-Q by luma variance on every lossy frame, #1402; `using_qmatrix = 1` on every lossy frame, #1217) | M1 |
| segmentation_params (disabled) | §5.9.14 | ✅ (off; the lossy default since #1011) | M0 |
| segmentation (8 segments, features, temporal pred) | §5.9.14 | ✅ (SEG_LVL_ALT_Q + spatial segment_id map, as a test-only syntax exercise with a position-only map — default lossy encodes leave it off, #1011; content-driven segments ☐; temporal pred ☐) | M1 |
| delta_q_params / delta_lf_params | §5.9.17/.18 | ✅ (every lossy frame codes `delta_q_present = 1`, `delta_q_res = 2` and `delta_lf_present = 0`, #1402; delta_lf as a test-only syntax exercise, #1011) | M1 |
| read_tx_mode → ONLY_4X4 (lossless) | §5.9.21 | ✅ | M0 |
| TX_MODE_SELECT / TX_MODE_LARGEST | §5.9.21 | ✅ (TX_MODE_SELECT, lossy intra) | M1 |
| `reduced_tx_set`=1 | §5.9.2 | ✅ | M0 |
| frame_reference_mode / skip_mode_params (intra → off) | §5.9.22/.23 | ✅ (off) | M0 |
| global_motion_params | §5.9.24 | OOS | OOS |
| film_grain_params | §5.9.30 | ☐ | M4 |

## C. AV1 — tiling, partition, block / mode info

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| single-tile `decode_tile`, above/left context clear | §5.11.2/.3 | ✅ | M0 |
| `decode_partition`: PARTITION_NONE + edge-forced SPLIT/HORZ/VERT | §5.11.4 | ✅ | M0 |
| full partition set: HORZ/VERT/SPLIT/HORZ_A/B/VERT_A/B/HORZ_4/VERT_4 | §5.11.4 | ✅ (HORZ/VERT + NONE/SPLIT; A/B/4 at 16×16 and 32×32, at `Effort::Thorough` only, #1036) | M1 |
| rectangular transforms TX_16X8/8X16/32X16/16X32, and TX_16X4/4X16/32X8/8X32 (+scan, aspect coeff ctx) | §7.13.3/§8.3.2 | ✅ (4:1 luma at `Effort::Thorough` only, #1036) | M1 |
| `intra_frame_mode_info` (KEY-frame block) | §5.11.7 | ✅ | M0 |
| `skip` flag = 0 (residual always coded) | §5.11.11 | ✅ | M0 |
| `skip` = 1 (no-residual / all-zero blocks) | §5.11.11 | ✅ (lossy; all-skip 8×8 unfiltered by CDEF) | M1 |
| intra_segment_id / read_segment_id (spatial pred, neg_interleave) | §5.11.8/.9 | ✅ (multi-segment, under the test-only syntax exercise, #1011) | M0/M1 |
| per-block read_cdef / read_delta_qindex / read_delta_lf | §5.11.56/.12/.13 | ✅ (delta_q on every lossy frame, #1402; delta_lf under the test-only syntax exercise, #1011; read_cdef 0-bit) | M1 |
| read_tx_size / read_var_tx_size (per-block tx_depth) | §5.11.15-.17 | ✅ (TX_MODE_SELECT, tx_depth 0..2) | M0/M1 |

## D. AV1 — intra prediction (§7.11.2)

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `DC_PRED`, availability-aware (luma + chroma) | §7.11.2.5 | ✅ | M0 |
| directional V/H/D45/.../D67 + `angle_delta` + edge filter/upsample | §7.11.2.4/.9-.12 | ✅ (lossy luma 4×4; 8×8/16×16/32×32 + `angle_delta`; edge filter/upsample `enable_intra_edge_filter=0`) | M1 |
| SMOOTH / SMOOTH_V / SMOOTH_H | §7.11.2.6 | ✅ (lossy luma, square 4×4–32×32 + rectangular; chosen by rate–distortion cost) | M1 |
| PAETH | §7.11.2 | ✅ (lossy luma, square 4×4–32×32 + rectangular; chosen by rate–distortion cost) | M1 |
| recursive filter-intra | §7.11.2.3,§5.11.24 | ✅ (lossy luma 4×4 + 8×8 + 16×16 + 32×32) | M1 |
| chroma-from-luma (CfL) + `cfl_alpha` | §7.11.5,§5.11.45 | ✅ (lossy; the §7.11.5 subsampled box average at every layout) | M1 |
| palette mode (palette_tokens, color cache) | §7.11.4,§5.11.46-.50 | ✅ (lossy luma 8×8/16×16/32×32; sizes 2..8; color cache + wavefront index map) | M1 |
| intra block copy (`allow_intrabc`) | §7.11.x,§5.11.x | ☐ | M1 |

## E. AV1 — transforms (§7.13)

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| inverse 4×4 Walsh-Hadamard (lossless) + matched forward | §7.13.2.10 | ✅ | M0 |
| inverse DCT 4/8/16/32/64 + forward DCT | §7.13.2.2/.3 | ✅ (4/8/16/32/64, used through TX_64X64) | M1 |
| inverse ADST4/8/16 (+FLIPADST) + forward | §7.13.2.4-.9 | ✅ (ADST 4/8/16 fwd+inv, emitted via TX_SET_INTRA_2; FLIPADST reconstruct path present, unused under `reduced_tx_set=1`) | M1 |
| identity transform 4/8/16/32 (IDTX / V_ / H_) | §7.13.2.11-.15 | ✅ (IDTX coded via TX_SET_INTRA_2 only under the internal no-matrix policy, which the oracle tests use: a frame with quantizer matrices, so every public lossy encode, does not try it; V_/H_ axis variants present in dispatch, unused under `reduced_tx_set=1`) | M1 |
| 2D inverse transform + tx_type sets, `get_tx_set` | §7.13.3,§5.11.47/.48 | ✅ (normative `inverse_transform_2d`; intra `TX_SET_INTRA_2`/`TX_SET_DCTONLY`; inter sets OOS) | M1 |
| variable tx size / `txfm_split` | §5.11.15-.17 | ✅ (TX_MODE_SELECT, `tx_depth` 0..2; a rectangular block splits its transform at `Effort::Thorough` only, #1036) | M1 |
| encoder forward transform + tx-type/size RD search | (encoder) | ✅ (`forward_transform_2d` + tx-type, and tx-size `tx_depth` jointly with the luma mode, chosen by rate–distortion cost) | M1 |

## F. AV1 — quantization (§7.12)

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| lossless dequant (q_idx 0) feeding WHT reconstruct | §7.12.2/.3 | ✅ | M0 |
| dc_q/ac_q lookup tables (8/10/12-bit) | §7.12.2 | ✅ (all three rows exercised: 8-bit, and 10/12-bit via `encode_still16`) | M1/M2 |
| quantizer matrices (qm_y/u/v) | §9.5 | ✅ (encoder: levels by `base_q_idx` and chroma format, #1217, see [below](#quantisation-tuning-on-photographs-issue-1217); `IDTX`, which takes no matrix, is not tried under them; decoded, §N) | M1 |
| encoder quantization (dead-zone, RDOQ) | (encoder) | ✅ (luma levels by rate–distortion cost at `Effort::Balanced` and up, the nearest level otherwise, #1217, see [below](#quantisation-tuning-on-photographs-issue-1217); no trellis over several blocks) | M1 |

## G. AV1 — entropy coding & tables (§8, §9)

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| symbol/range encoder (inverse of §8.2 decoder) | §8.2 | ✅ | M0 |
| `encode_literal` (equiprobable `read_bool` inverse) | §8.2.3/.5 | ✅ | M0 |
| static default CDFs: Partition, Skip, IntraFrameYMode, UvMode(±CfL) | §9.4 | ✅ | M0 |
| coeff CDFs (qctx0, TX_4X4): TxbSkip/EobPt16/EobExtra/CoeffBaseEob/CoeffBase/CoeffBr/DcSign | §9.4 | ✅ | M0 |
| full default CDF tables: all qctx, tx classes, inter/MV/palette | §9.4 | ✅ (intra: coeff CDFs all used tx sizes × qctx 0–3, mode/partition/palette; inter/MV OOS) | M1/OOS |
| CDF adaptation + frame-end update + context_update_tile | §8.2.6,§7.7 | ✅ (`cdf::CdfContext`, per-tile; §7.7 n/a — see below) | M1 |
| `coeffs()` TX_4X4: txb_skip/eob/base/br/sign/dc_sign/golomb | §5.11.39 | ✅ | M0 |
| `coeffs()` all tx sizes + transform_type signaling | §5.11.39/.47 | ✅ (lossy 4×4 + 8×8 + 16×16 + 32×32 + 64×64, 32×32/64×64 DCT-only) | M1 |
| scan table `Default_Scan_4x4` + context-offset tables | §9.2/§9.3/§8.3.2 | ✅ | M0 |
| all scan tables (default/col/row per tx size) | §9.2 | ✅ (4×4 + 8×8 + 16×16 + 32×32 + 64×64 default) | M1 |

**§7.7 `frame_end_update_cdf` is not applicable to a still image.** `uncompressed_header()`
(§5.9.2) infers `disable_frame_end_update_cdf = 1` whenever `reduced_still_picture_header ||
disable_cdf_update`, and this encoder always sets `reduced_still_picture_header = 1`. So turning
`disable_cdf_update` off codes no additional header bit, `frame_end_update_cdf()` is never invoked
from the tile group (§5.11.1), and the §8.2.4 save at `context_update_tile_id` never fires — there
is no later frame that could `load_cdfs` the saved context. `context_update_tile_id` itself is
still coded in `tile_info()` for the multi-tile case (row B), as the syntax requires. Adaptation is
therefore per tile: each tile re-runs `init_non_coeff_cdfs`/`init_coeff_cdfs` and adapts its own
copy, which is what a decoder does for an independently decodable tile.

## H. AV1 — in-loop filters & post (§7.14-§7.18; all bypassed under CodedLossless)

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| deblocking loop filter | §5.9.11,§7.14 | ✅ (lossy 4×4/8×8/16×16, narrow + wide + widest; one frame level, chosen against the source, 0 = off; `loop_filter_sharpness = 6`, #1036, see [below](#in-loop-filters-screen-detection-and-block-shapes-issue-1036)) | M1 |
| CDEF (constrained directional enhancement filter) | §5.9.19,§7.15 | ✅ (lossy; `Cdef_Uv_Dir` incl. the non-identity 4:2:2 row; one strength set per frame, `cdef_bits = 0`, luma and chroma pairs chosen against the source; per-superblock `cdef_idx` tried and [rejected](#in-loop-filters-screen-detection-and-block-shapes-issue-1036), #1036) | M1 |
| loop restoration: Wiener (luma) + stripe boundaries + per-SB unit signaling | §5.9.20,§7.17 | ✅ (Wiener luma with the default taps, on or off per 256×256 unit by distortion, `RESTORE_NONE` when no unit gains; fitted taps, self-guided and chroma restoration tried and [rejected](#in-loop-filters-screen-detection-and-block-shapes-issue-1036), #1036) | M1 |
| superres horizontal upscaling (8-tap polyphase, LR after upscale) | §5.9.8,§7.16 | ✅ (opt-in via `Av1EncodeConfig::with_superres`) | M1 |
| film grain synthesis | §5.9.30,§7.18.3 | ☐ | M4 |

## I. AV1 — inter coding (permanently out of scope: sequences-only machinery, per the charter)

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| reference frame buffers, ref_frame_idx, order hint | §5.9,§7.20/.21 | OOS | OOS |
| MV prediction (find_mv_stack), MV/MVD coding | §7.10,§5.11.25-.34 | OOS | OOS |
| inter prediction: single/compound, OBMC, warped, wedge, masked | §7.11.3 | OOS | OOS |
| skip_mode, ref_frame_mvs, global motion, motion-field estimation | §5.9.22/.24,§7.9 | OOS | OOS |

## J. Color / CICP / HDR / metadata

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| identity matrix (mc=0), full range, 4:4:4, planar G/B/R mapping | CICP H.273; §5.5.2 | ✅ | M0 |
| BT.601/709/2020-NCL matrices (mc=1/6/9), studio range, `color_config()` non-shortcut branch | CICP H.273 §8.3; AV1 §5.5.2 | ✅ (encode + RGBA decode; #335) | M2 |
| RGB↔YCbCr at 4:4:4 (`gamut_color::RgbToYcbcr` / `YcbcrMatrix`) | (gamut-color) | ✅ | M2 |
| chroma down/up-sample (4:2:0 / 4:2:2 plane geometry + box downsample) | (gamut-av1) | ✅ | M2 |
| transfer sRGB/BT.709 (tagged only in M0) | CICP H.273 | ✅ (tag) | M0 |
| transfer PQ (SMPTE ST 2084) / HLG (BT.2100) | CICP H.273 | ✅ (tag only, `AvifEncoder::with_transfer`; no HDR sample pipeline — the `mdcv`/`clli` metadata is below) | M4 |
| primaries variants; embedded ICC profile | CICP; 23008-12 | ✅ (`AvifEncoder::with_primaries`; ICC via `with_icc_profile`) | M4 |
| HDR mastering display (`mdcv`) + content light level (`clli`) | §5.8.3/.4; AVIF §9.1.2 | ✅ (#650: `AvifEncoder::with_content_light_level` / `with_mastering_display` write non-essential properties of the primary colour item; read via `gamut_heif::HeifItem::content_light_level` / `mastering_display`. `clli` verified against libavif; the pinned libavif skips `mdcv`, so its layout is verified against libheif in `gamut-heic`. No `OBU_METADATA` is written, so AVIF §2.1's OBU/property agreement holds trivially) | M4 |

## K. Cross-crate API, I/O & tooling

| Component | Spec | Status | M |
| --- | --- | --- | --- |
| `gamut_core::EncodeImage<Rgb8>` impl (typed input) | gamut-core | ✅ | M0 |
| `AvifEncoder::{new, lossless, lossy, config}` builder API | gamut-avif | ✅ | M0/M1 |
| `AvifEncoder::{with_matrix, with_range}` colour selection (`with_range` was `with_color_range` before #1233, renamed to match the `range` field and `gamut-av1`'s `Av1Color::with_range`) | gamut-avif | ✅ (#335, #1233) | M2 |
| `Rgba8` input + alpha-plane extraction; `Gray8` input | gamut-color/avif | ✅ (#397; `Planar8::from_rgba8_*_view`/`from_gray8_view`) | M3 |
| `Rgb16`/`Rgba16` input → 10/12-bit AVIF (`with_bit_depth`) | gamut-color/avif | ✅ (#399; `Planar16::from_rgb16_*_view`/`from_rgba16_*_view`) | M2 |
| `Rgb8`/`Rgba8`/`Gray8` input → 10/12-bit AVIF (`with_bit_depth`; widened by bit replication through `gamut_core::convert` before colour conversion, so lossless narrows back exactly; unset keeps 8) | gamut-avif | ✅ (#659, #687; `Gray8` builds its one plane with `Planar16::from_gray8_view`, defined as the same bit-replicating widening composed with `Planar16::from_gray16_view` but without the transient `Gray16` copy) | M3 |
| Raw-plane input (`AvifEncoder::encode_raw_planes` / `encode_raw_planes_to_vec` over a `RawPlanes` view: borrowed `Planar8` or 10/12-bit `Planar16` colour planes at any 4:4:4/4:2:2/4:2:0 sampling, an optional same-size, same-depth `Cs400` alpha plane, and the declared CICP matrix + range; coded **as given** — no conversion — with `colr nclx`/`av1C`/`pixi` from the declaration, `with_matrix`/`with_range`/`with_chroma`/`with_bit_depth` ignored; plane lengths are `Planar8`/`Planar16`'s check, alpha size/shape/depth and a single colour plane are `RawPlanes`' `InvalidInput`; lossless needs 4:4:4, `PremultiplyOnEncode` with alpha is `Unsupported`, an alpha plane is kept even when opaque) | gamut-avif | ✅ (#660; libavif decodes lossless 8/10/12-bit planes bit-exact and lossy 4:2:0/4:2:2 planes to `gamut-av1`'s reconstruction, dav1d the alpha auxiliary bit-exact; a monochrome raw path and CLI/ffi/uniffi exposure ☐) | M3 |
| Subsampled chroma on the `Rgba8`/`Rgba16` paths (`with_chroma` applies as it does to `Rgb8`/`Rgb16`, the 4:2:0 lossy default included, and the colour item is the RGB encode's stream; the alpha auxiliary keeps full resolution) | gamut-color/avif | ✅ (#1361; `Planar8::from_rgba8_matrix_subsampled`/`Planar16::from_rgba16_matrix_subsampled`; libavif decodes every layout) | M3 |
| Subsampled chroma at 10/12-bit (`with_chroma` reaches the `Rgb16` path; `Planar16::from_rgb16_matrix_subsampled` shares `Planar8`'s box filter, so the two cannot drift) | — | ✅ (#399) | M3 |
| 10/12/16-bit & float HDR input buffers | gamut-color | ✅ (`Planar16`; 16-bit input narrows to a 10/12-bit coded depth — float HDR ☐) | M2/M4 |
| quality config (`lossy(quality)` or `with_quality(quality)`, 0..=100 → `base_q_idx`; `with_mode(AvifMode)` flips the mode alone, leaving matrix and chroma where they are); speed / rate control | gamut-avif/av1 | ✅ (quality, #1233 setters; rate control deferred) | M1 |
| encode effort (`AvifEncoder::with_effort(Effort)`: `gamut-av1`'s preset, applied to the colour **and** alpha stills; default is `Effort::default()` (`Balanced`, #799), `Thorough` the full search; lossless is effort-invariant; a pushed backend sees `Av1EncodeRequest::effort`, and `AbiAv1Encoder` appends the preset's persisted wire speed value (`Balanced` = 1, `Fast` = 2, `Fastest` = 3 — not the `Effort` discriminant) as `extra[1]` for any non-`Thorough` job, the default `Balanced` included — absence still means `Thorough`) | gamut-avif/av1 | ✅ (#654; dav1d decodes every preset to `gamut-av1`'s reconstruction; CLI `--avif-speed`, ffi/uniffi exposure ☐) | M3 |
| encode threads (`AvifEncoder::with_threads(NonZeroUsize)` / `config().threads` — `gamut-av1`'s thread type since #1233, so `available_parallelism()` passes straight in; the default of one spawns nothing; an RGBA input codes its alpha still on a scoped thread beside the colour, the budget split colour `ceil(n/2)` / alpha `floor(n/2)`, each still coded through `gamut-av1`'s `Av1EncodeConfig::threads` over its tile layout, at most one thread per tile — the one-tile default leaves only the colour/alpha split concurrent, `with_tiling`/`with_auto_tiling` below make a still tile-parallel; output is thread-count-invariant; a spawn failure, e.g. on `wasm32`, codes the alpha on the calling thread; a pushed backend sees the colour share as the hint `Av1EncodeRequest::threads()`, which does not cross the C seam: `AbiAv1Encoder`'s `extra` blob is unchanged) | gamut-avif/av1 | ✅ (#655, #1233; caps 2/3/4/16/`available_parallelism` give the 1-thread bytes at one tile and at two tile columns, libavif decodes a 4-thread two-column RGBA file to `gamut-av1`'s reconstructions; CLI `--avif-threads`, ffi/uniffi exposure ☐) | M3 |
| encode tiling (`AvifEncoder::with_tiling(Tiling)` / `config().tiling`: `gamut-av1`'s request, applied to the colour **and** alpha stills and clamped per frame by `gamut-av1`, default `Tiling::SINGLE` as libavif's `tileColsLog2`/`tileRowsLog2`; `with_auto_tiling(bool)` / `config().auto_tiling`, off by default, replaces it with libavif's `autoTiling` rule — `avifSetTileConfiguration` at the fixed 8 threads its `autoTiling` passes: one tile per started 512² luma samples, at most 8, floored to a power of two and split towards the longer side by `splitTilesLog2`; it reads no thread count, so the output stays thread-count-invariant; a pushed backend is not told the layout) | gamut-avif/av1 | ✅ (#1233; the rule is pinned against libavif's worked by hand, an auto-tiled 520×512 file is byte-identical to the explicit two-column one and libavif decodes it bit-exact; CLI `--avif-auto-tiling`, ffi/uniffi exposure ☐) | M3 |
| separate alpha quality (`AvifEncoder::with_alpha_quality(Option<u8>)` / `AvifConfig::alpha_quality`; same 0..=100 → `base_q_idx` mapping, `None` follows `quality` — and since #1233 resets it to that — ignored when lossless) | gamut-avif/av1 | ✅ (#656, #1233; CLI `--avif-alpha-quality`, ffi `gamut_avif_encoder_set_alpha_quality`, and uniffi) | M3 |
| AVIF container decode + codestream handoff (`AvifContainer`/`AvifDecoder`/`Av1` over `gamut-heif`, `Av1CodestreamDecoder`) | gamut-avif §L | ✅ | D |
| AV1 **encode** backend seam (`Av1CodestreamEncoder`/`Av1EncodeRequest`/`with_backend`/`AbiAv1Encoder`) | gamut-avif §M | ✅ | D |
| AV1 **decode** backend registry (`AvifDecoder::with_backend` over `Av1CodestreamDecoder`) | gamut-avif §M | ✅ (#1085; the `gamut-codec-abi` adapter is `AbiAv1Decoder`, #1361) | D |
| `gamut_core::DecodeImage` (AVIF → pixels with **no** external decoder: `gamut-av1`'s pure-Rust `Av1Decoder` is the tail of `AvifDecoder`'s registry; a tool section N leaves ☐ is refused by name) | gamut-avif | ✅ (#1298) | D |
| AVIF encode in the CLI (`gamut convert`), the C API and the UniFFI bindings; container parse in the latter two | gamut-cli, gamut-ffi, gamut-uniffi | ✅ (#666, #1301) | D |
| AVIF decode to pixels in the CLI (`gamut convert` input) and the C API | gamut-cli, gamut-ffi | ☐ (#242) | D |

## L. AVIF decode surface (issue #250)

The container read + AV1 codestream handoff: the container and everything around the coded
picture are decoded in pure Rust — since #1085 by `gamut-heif`, the HEIF/MIAF layer shared with
`gamut-heic`, with this crate's `Av1` binding supplying what only AV1 knows — while the AV1
codestream itself is decoded by the `Av1CodestreamDecoder` backends the caller adds to
`AvifDecoder` (a platform hardware decoder, dav1d, …), then by `gamut-av1` (#1298) — the split downstream `rawshift`
consumes. The slices below name the files they shipped in; the item model, the pipeline and the
C2PA summary now live in `gamut-heif`. Delivered in four slices:
**S1** byte-accounting container + role-typed view (`container.rs`/`image.rs`), **S2** typed
`av1C` + OBU layer (`av1c.rs`; its own `obu.rs` split gave way to `gamut-av1`'s in #1176), **S3** the decoder seam + derivation/colour/transform
pipeline (`decode.rs`), **S4** the libavif/dav1d differential oracle (`tests/conformance.rs`).

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| Byte-exact segment accounting (every byte a box / appended stream / trailer) | 14496-12 | ✅ | S1 |
| `avis` file: `meta` primary still parses, `moov` skipped and accounted as one opaque box; sequence-only file is `Unsupported` | AVIF §6.3, §7 | ✅ | #646 |
| `meta`/`iprp` unknown-box surfacing (shadow walk) | 14496-12 | ✅ | S1 |
| Role-typed view: primary validation, brands (`avif`/`avio` still; `avis` OOS), item kinds | AVIF §8.3; 23008-12 | ✅ | S1 |
| Relationship lenses: thumbnails, aux (alpha/depth URNs), `prem`, `cdsc` Exif/XMP, `dimg` | AVIF §4; 23008-12 §6 | ✅ | S1 |
| Typed property accessors + `ipma`-ordered transforms + MIAF order check | 23008-12 §7; MIAF | ✅ | S1 |
| `av1C` typed parse (`Av1Config`), reserved-bit tolerant, `configOBUs` size-field rule | AV1-ISOBMFF §2.3.3/.4 | ✅ | S2 |
| OBU split via `gamut-av1`'s `ObuIter` (the crate's own copy deleted in #1176): low-overhead syntax, LEB128 bounds, size-field framing | AV1 §5.3, §4.10.5; AV1-ISOBMFF §2.4 | ✅ | S2 |
| Still-payload validation (one seq header, sync-RAP key frame, no tile list) | AVIF §2.1; AV1-ISOBMFF §2.4 | ✅ | S2 |
| `full_stream` bridge (TD + `configOBUs` + payload, size fields normalized) | AV1-ISOBMFF §2.4 | ✅ | S2 |
| `Av1CodestreamDecoder` seam + validating `DecodedFrame` contract (`gamut-heif`'s) | (crate API) | ✅ | S3 |
| Planar pipeline: coded / `iden` / `grid` assembly (uniform tiles, checked canvas, crop) | 23008-12 §6.6.2.3.2 | ✅ | S3 |
| Derivation cycle + depth guards | (hardening) | ✅ | S3 |
| `gamut_core::DecodeLimits` (each side 32768, pixels 16384², libavif's defaults; each side against its own bound; the byte budget held per output buffer — a planar frame at two bytes per luma and chroma sample, an RGBA buffer or `iovl` canvas at 4 samples per pixel of the surface's sample size, as `gamut_heif::DecodeOptions` documents — and the scan bound not consulted; `AvifDecoder::with_limits`, or `DecodeOptions::limits` on `gamut-heif`'s surfaces; #1292 replaced gamut-heif's own type): coded `ispe` before the decoder, every decoded frame, `grid` output before its tiles and tiled canvas after the first, the RGBA buffer before conversion, `iovl` canvas before allocation → `Unsupported` (`DIMENSION_LIMIT` / `PIXEL_LIMIT` / `BYTE_LIMIT`); every full-image buffer reserved with `try_reserve_exact` → `Unsupported`, never an abort. Law `invariants::decoding_stays_within_limits`, driven by a pinned-seed proptest and the `avif_parse_decode` fuzz target | (hardening) | ✅ (#653; the law sees returned images, not the tiled-canvas cap, which unit tests pin) | — |
| `DecodeOptions` work caps (on `DecodeLimits` before #1292): `max_decoded_items` (default 131072 = 2 × 256², a full `grid` plus a full alpha `grid`) counts `decode_still` calls and `max_derived_items` (default 1024) counts `grid`/`iden`/`iovl` evaluations, per top-level call and per evaluation (a reused reference is counted each time), refused before the call → `Unsupported`; `AvifDecoder::with_item_limits` / `DecodeOptions::with_item_limits` set them. The fuzz stub serves every call, so `avif_parse_decode` searches this bound | (hardening) | ✅ (#762; no memoisation — a repeated reference is decoded again; defaults refuse no file libavif decodes, which takes only coded `grid` tiles and no `iovl`; the derived cap refuses e.g. a `grid` of > 1023 `iden` tiles) | — |
| RGBA path: identity / BT.601 (mc 2/5/6) / BT.709 (1) / BT.2020 NCL (9) / monochrome; missing or ICC-only `colr` → AV1 sequence header `color_config` (grid: first tile) | H.273; AVIF §2.2.1 | ✅ | S3/S6, #651, #1374 |
| RGBA path chroma upsampling (4:2:0/4:2:2): default `ChromaUpsampling::Interpolated` is libavif's built-in bilinear filter (`gamut_dsp::upsample::libavif`, kept in sixteenths through `YcbcrMatrix::to_rgb_sixteenths`); `Nearest` replication through `AvifDecoder::with_chroma_upsampling` and `DecodeOptions`. Oracle: max abs diff ≤ 1 against libavif's default conversion (libyuv off), nearest held to the existing bound. libyuv's fixed-point conversion and `chroma_sample_position` are not modelled (libavif's built-in path ignores the latter too) | libavif `reformat.c`; issue #1016 | ✅ | #1016 |
| RGBA presentation switches (`AvifDecoder::with_unpremultiply` / `with_ignore_transformations` / `with_narrow_to_8bit`, or `DecodeOptions`): a `prem` item is un-premultiplied by default, as libavif's `alphaPremultiplied = false`; transforms can be skipped; a 10/12-bit frame reaches `Rgba8` only when narrowing is opted into. Oracle (`tests/decode.rs`): a lossless `prem` file and a 10-bit file each within 1 code value of libavif's default RGBA8 decode | libavif `alpha.c`, `reformat.c`; issue #1232 | ✅ (`ignore_transformations` pinned by golden, not yet against libheif's flag: #1293) | #1232 |
| Typed AV1 sequence header per item (`AvifContainer::av1_sequence_header`, payload then `configOBUs`, via `gamut-av1`'s parser) | AV1 §5.5; AVIF §2.1 | ✅ | #651 |
| Alpha-less surface `DecodeImage<Rgb8>` / `DecodeImage<Rgb16>` (the RGBA decode, its alpha removed as `with_convert_policy` allows) | — | ✅ | S6 |
| High-bit-depth surface `DecodeImage<Rgba16>` / `decode_item_rgba16` (8..=16-bit in, samples normalized to the full 16-bit range) | H.273 | ✅ | S6 |
| Alpha merge (luma-plane, non-mono accepted, bit-depth rescale; the alpha auxiliary is found by the MIAF/CICP URN or the HEVC `auxid` one, `gamut-heif`'s lens, #1085) | AVIF §4.1 | ✅ | S3 |
| `clap`/`irot`/`imir` application in `ipma` order (2022 `imir` axis semantics) | 23008-12:2022 §6.5.12; 14496-12 §12.1.4 | ✅ | S3 |
| `iovl` overlay compositing (source-over, canvas fill, clipping) | 23008-12 §6.6.2.3.3 | ✅ | S3 |
| libavif structure/metadata/pixels + dav1d planar bit-exact differential suite | (oracle) | ✅ | S4 |
| C2PA manifest-store locator (`AvifContainer::c2pa_slot` / `c2pa_slots`): every top-level `uuid` box with the C2PA user type → `box_purpose`, slot bytes, file range, in file order | C2PA 2.4 §A.5.1–§A.5.3; §18.6 | ✅ (#444) | — |

**C2PA — five recorded limits (#444, #505).** (1) *A slot, not a trimmed store.*
`C2paSlot::slot_bytes` / `range` run from just after the merkle offset to the end of the `uuid`
box, so they include any unused padding §A.5.3 permits after the store, and a reserved-but-unfilled
slot reads back as zeros. The bound is deliberate — an `LBox` trim cannot locate a reservation,
which has no `LBox` — and since #505 it is decided once, in `gamut-isobmff`'s lens, for both
crates: the slot is the located unit, and `C2paSlot::store` is the same slot trimmed to the store's
own JUMBF `LBox` (`C2paSlot::store_range` gives its file range), which is exactly what
`gamut-heic`'s `C2paManifestStore` reports. The **report** names both regions as `gamut-heic`'s does
and under the same names: `C2paSummary`'s `C2paStoreSummary::range` is the trimmed store and its
`slot` field the padded slot, and a slot that bounds no store (an unfilled reservation) is listed
as unread with `C2paUnreadReason::NoStoreBound` — so the two crates report the same bytes for one
padded store (#505). The slot locator `c2pa_slot`/`c2pa_slots` and the encoder report stay
slot-bounded, because patching a reservation is what they are for. (2) *`update` framing is probed, not stated.* §A.5.3 gives the merkle offset only for
`manifest`/`original`; for `update` the shared lens probes the store's `LBox` — after the offset
unless only the start of `data` bounds a store — so a prefix-less `update` store is located at its
true start (`C2paSlot::merkle_offset` is then `None`) rather than reported 8 bytes short. A `data`
shorter than the offset is the slot whole, as before. The probe is content-dependent; see
`gamut-isobmff`'s `C2paBoxPurpose`. (3) *The
range is not an exclusion range.* BMFF assets bind with `c2pa.hash.bmff.v3`, which excludes by box
path (§18.6, §A.5.6); the range is for patching and byte accounting, and no type is named
"exclusion". (4) *The encoder writes `manifest` only.* The read side reports all three purposes;
producing an `original`/`update` pair is a manifest-update operation on an existing file, outside
#444. `tooling/c2pa-oracle` runs reserve → sign → validate against `c2pa-rs`. (5) *The range is a
`Range<u64>` (#1069).* Every C2PA range this crate reports — `C2paSlot::range`,
`C2paSlot::store_range`, `C2paStoreSummary::range`/`slot`, `C2paUnreadBox::range`,
`C2paMerkleBox::range` and `AvifEncodeReport::c2pa` — is a half-open `Range<u64>` of absolute file
offsets, the shape every gamut container reports a C2PA region in and the one `gamut-heic` uses.
Limit (3) is stated by the field docs; the bespoke `C2paByteRange` that enforced it by type (#780)
is gone, so a caller indexing a file with one converts the bounds to `usize` itself.

**Deferred for the decode surface:** ICC application on the RGBA path (an ICC-tagged item
presents in its profile's own colour space; `AvifDecoder::metadata` returns only the profile the
primary item itself carries, so one that sits only on a source of a derived primary item, such as a
`grid` tile, is read with `HeifItem::icc_profile` on that source); the
matrix coefficients outside the modeled Kr/Kb set — YCgCo (8) and the
chromaticity-derived points (12/13/14), which the 10-bit corpus file uses — and coded depths CICP
does not model (9/11/13…), all explicitly refused rather than approximated (planar delivers them
today); `tmap`/`sato` derived-item decode; and a shared byte-accounting
segment walker (an isobmff 2.0 candidate — today's walker deliberately mirrors `gamut-heic`'s).

**The S1 guarantee.** Parsing maps every input byte to exactly one segment — contiguous,
non-overlapping, covering `0..len` — so it is structurally impossible for the container layer to
silently ignore bits.

## M. Codestream backend seams (issues #241 / #272 / #274)

The workspace-wide inversion of control over the coded picture: `gamut-avif` owns the container,
while the AV1 codestream may be produced or consumed by an alternate backend (a platform/hardware
codec, libaom, SVT-AV1, dav1d, …). The shape and the fallback contract come from `gamut-codec-abi`
(#272) and are identical in both directions — a **typed trait per format**, a registry tried in
**push order**, `gamut-avif`'s own software path as the **implicit tail**, `supports()` / C
`Status::UNSUPPORTED` as the **only** fall-through signal, and an accepted-then-failed job
propagating its error rather than being silently re-encoded.

| Component | Spec | Status | Issue |
| --- | --- | --- | --- |
| Typed encode trait `Av1CodestreamEncoder` (`supports` + `encode_still` → AV1 OBUs; no `Send` supertrait, `Send` bound where a backend is added, #1085) | (crate API) | ✅ | #274 |
| `Av1EncodeRequest`: `#[non_exhaustive]`, private fields + getters, carries the derived `base_q_idx` | (crate API) | ✅ | #274 |
| `AvifEncoder::with_backend` registry (`gamut_codec_abi::Registry`; `Clone` **shares** backends) | (crate API) | ✅ | #274, #1085 |
| Fallback contract: push order, decline-only fall-through, `gamut-av1` tail, error propagation | #241 | ✅ | #274 |
| `AbiAv1Encoder` adapter over `gamut_codec_abi::Encoder` (codec id `av01`, `base_q_idx` in `extra[0]`; a non-`Thorough` preset's wire speed value in `extra[1]`, #654) | #272 | ✅ (8, 10 and 12-bit — `encode_still16` lowers `Planar16` as native-endian `u16` planes with the coded depth in `ImageDesc::bit_depth` and **byte** strides) | #274 |
| `av1C`/`colr` re-derived from a backend stream's sequence header (§2.3.4 consistency) | AV1-ISOBMFF §2.3.4 | ✅ | #274 |
| Byte-identical output with no pushed backend (the seam changes no byte) | (crate API) | ✅ | #274 |
| Typed decode trait `Av1CodestreamDecoder` (`supports` + `decode_still` → `DecodedFrame`; `decode_still` is handed the caller's `DecodeLimits`) | (crate API) | ✅ | #250, #1085, #1312 |
| Decode registry `AvifDecoder::with_backend` | #241 | ✅ | #1085 |
| `AbiAv1Decoder` adapter over `gamut_codec_abi::Decoder` (codec id `av01`; the `av1C` record as `extradata`, `Av1Config::full_stream`'s self-contained temporal unit as the codestream; adapter-allocated native-endian `u16` planes laid out by the item's sequence header, held to the caller's `DecodeLimits` and the adapter's own before they are allocated; a late `UNSUPPORTED` or any other non-OK status is terminal) | #241 | ✅ (`tests/abi_decoder.rs`, over dav1d) | #1361 |
| Backend selection beyond first-supporter (cost/priority hints, per-request negotiation) | — | ☐ | D |
| Colour on `Av1EncodeRequest` (`colour()`), validated against the returned stream's `color_config()` | AV1 §5.5.2 | ✅ (#335) | M2 |
| Chroma on `Av1EncodeRequest` (`chroma()`), validated against the returned stream's `seq_profile` | AV1-ISOBMFF §2.3.4 | ✅ | M2 |
| Bit depth on `Av1EncodeRequest` (`bit_depth()`), validated the same way, + the defaulted `Av1CodestreamEncoder::encode_still16`, whose default refuses an accepted job as a terminal error (#1085: `supports` is the only fall-through, so an 8-bit backend declines 10/12-bit requests there) | — | ✅ (#399) | M2 |
| Monochrome on `Av1EncodeRequest` (so a backend can encode, or decline, an alpha auxiliary or a `Gray8` primary — today those go straight to the `gamut-av1` tail, since a backend written against the three-plane contract cannot decline what the request cannot express) | — | ☐ | M3 |

**The decode side.** `AvifDecoder::with_backend` keeps `Av1CodestreamDecoder` backends in a
`gamut_codec_abi::Registry` (#1085), tried in the order they were added, `supports` the only
fall-through. `AbiAv1Decoder` (#1361) is its C door, mirroring the encode side. `gamut-ffi` does
not expose it yet: the C API decodes no AVIF pixels (#242).

Behind every pushed backend, `gamut-av1`'s pure-Rust `Av1Decoder`
(section N) is the implicit tail (#1298), exactly as `gamut-av1` is on the encode side.

## N. Pure-Rust AV1 codestream decoder (issue #259)

Section L decodes the container and hands the AV1 codestream to a caller-supplied
`Av1CodestreamDecoder`; this section is the **software decoder behind that seam** — what makes a
backend optional, so `AvifDecoder`'s `gamut_core::DecodeImage` impls (#1085) decode
with no pushed backend on targets with no hardware AV1 decode.

It lives in `gamut-av1` behind a default-on `decode` feature, not in a new crate: the decoder
needs `cdf.rs` (the §9.4 tables), `filter.rs`, `transform.rs` and `quant.rs`, which are private to
that crate, and roughly half the normative decode-side maths is already written there to serve the
encoder's reconstruction buffer. `default-features = false` yields the encoder-only crate exactly
as it was.

Delivered in slices, one PR each, the way section L delivered #250:
**D1** the bit reader + symbol decoder (`gamut-bitstream`), **D2** the shared intra predictors,
**D3** OBU / sequence header / frame header / tile-group framing (`decode/{obu,header,tilegroup}.rs`),
**D4** tile parsing (partition, mode info, coefficients), **D5** reconstruction and the in-loop
filters, **D6** the pixel-format matrix, **D7** the `gamut-avif` wiring.

A decoder cannot pick a subset the way the encoder does — it must accept whatever a conformant
encoder produced — so a ☐ row here is **refused with a typed `ErrorKind::Unsupported` error naming the
tool**, never approximated and never silently mis-decoded.

Oracle: libaom's reference **encoder** (`aom_oracle::encode_still_intra`, and `encode_still_with` for 4:2:0 and tool-controlled stills), staged for this purpose
in [`references/av1`](../../references/av1/README.md), with `aom_oracle::decode_av1` and
`dav1d_oracle::decode_obu` as the authorities on what each stream means. Streams from libaom
exercise tools `gamut-av1` never emits, which its own round-trip suite cannot reach.

| Component | Spec | Status | Slice |
| --- | --- | --- | --- |
| `BitReader`: `f(n)`, `su(n)`, `ns(n)`, `uvlc()`, `le(n)`, `leb128()`, `trailing_bits()` | §4.10, §5.3.4/.5 | ✅ | D1 |
| `SymbolDecoder`: `init_symbol`/`read_symbol`/§8.2.6 adaptation/`read_literal`/`exit_symbol` | §8.2 | ✅ | D1 |
| OBU walk: header, extension header, LEB128 size, operating-point drop rule | §5.3 | ✅ | D3 |
| Sequence header: reduced **and** general form, operating points, `color_config()` | §5.5.1/.2 | ✅ | D3 |
| Frame header: frame/render/superres size, `CodedLossless`, `AllLossless` | §5.9.2/.5/.6/.8/.9 | ✅ | D3 |
| `tile_info()`: uniform **and** explicit spacing, tile rows and columns, `TileSizeBytes` | §5.9.15/.16 | ✅ | D3 |
| `quantization_params()` incl. `using_qmatrix`; `segmentation_params()`; delta-q / delta-lf | §5.9.12/.13/.14/.17/.18 | ✅ | D3 |
| `loop_filter_params()` / `cdef_params()` / `lr_params()` / `read_tx_mode()` | §5.9.11/.19/.20/.21 | ✅ | D3 |
| `film_grain_params()` parse (synthesis itself deferred) | §5.9.30 | ✅ (parse) | D3 |
| Frame OBU + tile group framing, tile-size prefixes | §5.10, §5.11.1 | ✅ | D3 |
| `DecodeLimits`: dimension / sample-count / tile-count caps applied before allocation | (hardening) | ✅ | D3 |
| `Av1Decoder::inspect` → `StreamInfo` (headers without decoding samples) | (crate API) | ✅ | D3 |
| Intra predictors, edge filter + upsample, CfL (`intra_pred.rs`, the general rectangular forms; the encoder and the decoder both predict with them) | §7.11.2, §7.11.5 | ✅ (#1013; the encoder folded onto them in #1299) | D2 |
| `decode_tile` / `decode_partition` / `decode_block`, full partition set (64×64 SB) | §5.11.2-.4 | ✅ (#1013) | D4 |
| 128×128 superblocks: the W128 partition CDF, `split_or_horz`/`split_or_vert` without the 4-way terms, the 32-MI `BlockDecoded` grid, per-64×64 residual chunks and `cdef_idx` | §5.11.2-.4, §5.11.34, §5.11.56 | ✅ (#1296; planes equal libaom's and dav1d's on libaom 4:2:0 and 4:4:4 stills with deblocking, CDEF, palette and `delta_q`/`delta_lf`) | D4 |
| Mode info: intra Y/UV modes, `angle_delta`, CfL, `skip`, `cdef_idx`, `delta_qindex` | §5.11.5-.24, §5.11.42-.50 | ✅ (#1013) | D4 |
| Mode info: filter-intra (`use_filter_intra` per block size, `filter_intra_mode`) and the recursive predictor, rectangles included | §5.11.24, §7.11.2.3 | ✅ (#1295; planes equal libaom's and dav1d's on libaom stills using all five filter modes) | D4 |
| Mode info: palette — luma and chroma palettes of 2..8 colours, the neighbour colour cache, `palette_tokens` colour maps (off-screen extension included) and palette prediction | §5.11.46-.50, §7.11.4 | ✅ (#1295; planes equal libaom's and dav1d's on 4:2:0 and 4:4:4 screen-content stills) | D4 |
| Mode info: segment IDs (`intra_segment_id` before or after `skip`, spatial prediction, `neg_deinterleave`), the `SEG_LVL_ALT_Q` / `SEG_LVL_ALT_LF_*` / `SEG_LVL_SKIP` features, and `delta_lf` (single and multi) feeding each edge's deblocking level | §5.11.7-.14, §7.12.2, §7.14.4/.5 | ✅ (#1296; planes equal libaom's and dav1d's on a libaom `deltalf_mode` still and on `gamut-av1`'s segmented, `delta_q` and `delta_lf` syntax-exercise streams — libaom's one-pass all-intra encoder codes no segmentation; `delta_lf_multi` and the pre-skip SKIP feature only under unit tests, no encoder at hand codes them) | D4 |
| `coeffs()`: all tx sizes and classes, `transform_type` (DCT-only and `TX_SET_INTRA_2`), `read_tx_size` | §5.11.15-.17, §5.11.39/.47/.48 | ✅ (#1013) | D4 |
| `transform_type` under `TX_SET_INTRA_1` (`reduced_tx_set = 0`, blocks whose shorter side is under 16), with the one-dimensional classes' scans, `eob_pt` context and `coeff_base`/`coeff_br` neighbourhoods | §5.11.41/.47, §8.3.2 | ✅ (#1295; planes equal libaom's and dav1d's on natural and screen-content stills) | D4 |
| Reconstruction: dequant at the block's segment quantizer → inverse transform → predict → add (`Av1Decoder::decode` → `Planar8`, `Av1Decoder::decode16` → `Planar16`), lossless blocks through the 4×4 WHT (whole-frame or per segment), and quantizer matrices per plane at every level (`qm_y`/`qm_u`/`qm_v`, `SegQMLevel`) | §7.11-§7.13, §9.5 | ✅ (#1013, #1296, #1328; planes equal dav1d's on libaom 4:2:0 and 4:4:4 stills, lossless ones included; a frame mixing lossless and lossy segments is checked by no oracle yet — libaom never codes a lossless segment beside lossy ones, nor does `gamut-av1`; planes with quantizer matrices equal both decoders' on libaom stills at levels 0, 2, 3, 5, 8, 11, 14 and 15 over 8/10/12 bits and every layout, luma and chroma levels apart included — `tests/decode_profile0/quantizer_matrix.rs` — and every matrix equals libaom's table; `qm_v` apart from `qm_u` only under unit tests) | D5 |
| In-loop filters driven by the parsed header: deblocking (any level, sharpness and reference deltas) and CDEF (any damping, up to eight strength sets, per-superblock `cdef_idx`), on the encoder's `filter.rs` sample kernels | §7.14, §7.15 | ✅ (#1294; planes equal libaom's and dav1d's on libaom 4:2:0 and 4:4:4 stills) | D5 |
| In-loop filters: loop restoration (`read_lr`, Wiener + self-guided, all planes) and superres upscaling | §5.11.57, §7.16, §7.17 | ✅ (#1324; planes equal libaom's and dav1d's on libaom self-guided stills — luma at 8/10/12 bits and 4:2:0/4:4:4, all three planes over two units and stripes — and on `gamut-av1`'s luma-Wiener and 8-bit 4:4:4 single-tile-column superres encodes, superres with luma Wiener together over three units included; the filter's use of Wiener taps other than the default and the per-pass tap order are pinned by unit tests only, and the subexp read of non-default taps in `read_wiener` has no test (#1330); Wiener chroma, `RESTORE_SWITCHABLE` units, subsampled or deeper superres, superres over more than one tile column and superres with restoration at any of those follow the spec but no encoder at hand codes them, #1330) | D5 |
| 8-bit 4:2:0 (profile 0) | §5.5.2, Annex A | ✅ (#1013) | D6 |
| 10/12-bit (`Av1Decoder::decode16` → `Planar16` at the stream's depth; `decode` refuses a deeper stream by name), 4:2:2, monochrome, profiles 1 and 2 | §5.5.2, Annex A | ✅ (#1297; planes equal libaom's and dav1d's on libaom 10-bit 4:2:0 and 4:4:4, 12-bit 4:2:0 and 4:4:4, 4:2:2 at 8/10/12 bits and monochrome at 8/10 bits, through palette, filter intra, `TX_SET_INTRA_1`, lossless, deblocking and CDEF — `tests/decode_profile0/formats.rs`) | D6 |
| Intra block copy (`allow_intrabc`) | §7.11.x | ☐ | D6 |
| Film grain synthesis | §7.18.3 | ☐ | D6 |
| `gamut-av1`'s `Av1Decoder` as the implicit tail of `AvifDecoder`'s registry (`Codestream::decode_tail`), run under the caller's `DecodeLimits`, its refusals returned unchanged | gamut-avif | ✅ (#1298; planes equal libavif's on nine libavif-encoded corpus files at 8/10/12 bits and 4:2:0/4:2:2/4:4:4, a `grid` included, and RGBA8 within 1 code value of its default conversion on seven, one a `grid` whose alphas are linked to its tiles — `tests/software_tail.rs`) | D7 |
| `DecodeImage` for `Rgb8`/`Rgb16`/`Rgba8`/`Rgba16` on `AvifDecoder` | gamut-avif | ✅ | D7 |
| libaom differential suite over the size / quantizer / content / tools matrix | (oracle) | ✅ (headers; planes vs dav1d for the reconstructed tool set, `gamut-av1/tests/decode_profile0.rs`) | D3 |

**Refused, by design.** Inter frames, `show_existing_frame`, `OBU_TILE_LIST`, a partial tile
group, and decoder-model info are refused where they are read: each would need reference-frame or
sequence machinery the charter puts permanently out of scope, and parsing past them would desync
the bitstream rather than fail cleanly.

## Perceptual rate–distortion baseline (issue #1216)

The curve of the encoder as #1216 left it, before the defaults of the next section, on 21 held-out
photographs at 4:2:0 and the default effort, for 8-bit SDR only. `mise run experiment 1216` measures the
current encoder the same way. Sizes and scores are deterministic. The time is CPU seconds
per megapixel with seven encodes at once, up to a fifth above a serial encode at this effort.

| quality | bpp | SSIMULACRA 2 | PSNR dB | s/MP |
| ---: | ---: | ---: | ---: | ---: |
| 25 | 0.208 | 26.7 | 31.2 | 54 |
| 35 | 0.349 | 48.0 | 33.4 | 56 |
| 45 | 0.535 | 62.5 | 35.3 | 57 |
| 55 | 0.770 | 72.7 | 37.2 | 58 |
| 70 | 1.146 | 81.0 | 39.3 | 59 |
| 88 | 2.008 | 88.0 | 42.0 | 61 |

At equal SSIMULACRA 2, `Fastest` needs 10.0% more bits than `Balanced`, `Fast` 2.1% more and `Thorough`
2.8% fewer. Coded serially, they take 0.27, 0.70 and 1.64 times as long. The method, the 4:4:4 and
tuning-set curves, and how an experiment is compared with this are in
[`experiments/1216/RESULTS.md`](../../experiments/1216/RESULTS.md).

## Quantisation tuning on photographs (issue #1217)

Four techniques, each measured on 21 held-out photographs against the defaults the one before it left:
two became defaults, one became a default later (#1402) and one was rejected.
Negative means fewer bits at equal score; the figures are means at the default effort. 8-bit SDR
photographs only, at most 576 pixels a side. A chosen setting was scored on this set once.
The encode times are medians on a noisy shared host, good to within several percent.

| technique | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR | encode time | default |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Quantizer matrices | −6.9% | +1.5% | −7.6% | +1.9% | −4% | yes |
| Coefficient selection | −1.2% | −1.3% | −1.0% | −0.8% | +8% | yes, `Balanced` and `Thorough` |
| Variance delta-q | −4.1% | +0.4% | −2.9% | +1.6% | +3% | since #1402, changed: next section |
| `λ` doubled | −2.2% | −2.1% | −0.7% | −0.7% | −1% | no: rejected, again in #1403 |
| **The two defaults together** | −8.0% | +0.2% | −8.5% | +1.1% | +3% |  |

- **Quantizer matrices:** luma level 8, 6 below about 0.4 bpp (`base_q_idx` above 150) and 2 below about
  0.3 bpp (above 180); chroma level 5 at 4:4:4 and 8 otherwise. `IDTX` takes no matrix and undoes them, so
  it is not tried. Drawings lose: 0.9% by SSIMULACRA 2 and 11% by PSNR on two of them.
- **Coefficient selection:** luma only, at `Effort::Balanced` and up, with `λ` scaled down in sparse blocks.
  At one `λ` for every block it lost 0.4% by SSIMULACRA 2.
- **Variance delta-q:** each superblock finer the flatter its luma, along SVT-AV1's still-picture curve at
  strength 1.5 and octile 5. It passed the bar of a default at `Effort::Balanced`, the only preset scored
  here; the next section scores the others.
- **`λ`, rejected:** `q² / 512` instead of `q² / 1024` gains at `Effort::Balanced` and loses at the faster
  presets, by up to 1.9% in SSIMULACRA 2. The default is unchanged. #1403 looked for one per preset: see below.

`mise run experiment 1217` regenerates it. The method, the settings tried and the other efforts are in
[`experiments/1217/RESULTS.md`](../../experiments/1217/RESULTS.md).

## Variance delta-q at every preset (issue #1402)

Each superblock's quantizer follows the variance of its luma on every lossy frame, by the curve of the section
above with one change: 8×8 blocks of constant luma do not count, because on text and drawings they made the
curve lose. Held-out means against the encoder without it, measured after the changes of the next section.
Negative means fewer bits at equal score. 8-bit SDR only, at most 576 pixels a side.

| effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR | encode time |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Fastest` | −3.1% | +1.7% | −3.1% | +2.4% | +1.2% |
| `Fast` | −4.0% | +1.4% | −3.8% | +1.8% | 0% |
| `Balanced` | −4.0% | +0.4% | −3.1% | +1.4% | +2.8% |
| `Thorough` | −3.9% | +0.4% | −3.1% | +1.6% | −1.1% |

That is on 21 photographs. By SSIMULACRA 2, 24 screen images gain 0.8% to 1.7% and 13 drawings 0.3% to 1.0%,
depending on the preset and chroma format. Single images can lose: the worst photograph needs 7.4% more bits.
The method and the limits are in [`experiments/1402/RESULTS.md`](../../experiments/1402/RESULTS.md);
`mise run experiment 1402` regenerates it.

## The rate–distortion multiplier for each preset (issue #1403)

**Rejected: `λ` stays `q² / 1024` at every preset.** Each preset was swept over larger and smaller multipliers on
tuning photographs, 23 of them and 12 at `Thorough`, after the changes of the sections above and below. No multiplier
gained 0.5% by SSIMULACRA 2 at both chroma formats, which was the least that would have gone on to the held-out set.
The closest is `q² / 1365` at `Fastest`, with 0.2% and 0.6%.

`q² / 512` no longer gains at `Effort::Balanced`: it needs 0.7% more bits at 4:2:0 and 2.6% more at 4:4:4. With variance
delta-q switched off it still saves 2.4% and 0.7%, so the two do not add up. The sweep and its limits are in
[`experiments/1403/RESULTS.md`](../../experiments/1403/RESULTS.md); `mise run experiment 1403` regenerates it.

## In-loop filters, screen detection and block shapes (issue #1036)

Each technique was measured on 21 held-out photographs against the defaults the one before it left, once.
Negative means fewer bits at equal score. 8-bit SDR only, at most 576 pixels a side.

| technique | effort | 4:2:0, SSIMULACRA 2 | 4:2:0, PSNR | 4:4:4, SSIMULACRA 2 | 4:4:4, PSNR | encode time | default |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| Deblocking sharpness 6 | `Balanced` | −1.05% | −0.03% | −1.02% | +0.52% | 0% | yes, every preset |
| Per-superblock `cdef_idx` | `Balanced` | −0.06% | −0.06% | −0.03% | −0.15% | | no: rejected |
| Fitted luma Wiener taps | `Balanced` | −0.46% | −1.24% | −0.55% | −1.32% | | no: rejected |
| Self-guided luma restoration | `Balanced` | +0.22% | −0.48% | +0.25% | −0.60% | | no: rejected |
| Chroma restoration, fitted Wiener taps | `Balanced` | +0.30% | +0.91% | +0.06% | −0.89% | | no: rejected |
| Screen-content detection | `Balanced` | −0.12% | −0.09% | +0.06% | −0.04% | | no: rejected |
| A, B and 4-way partitions, rectangular `txfm_split` | `Thorough` | −1.33% | −0.96% | −1.09% | −0.92% | 1.4× | yes, `Thorough` only |

- **Sharpness:** one fixed level. The level that minimises squared error is still chosen per image. The
  other presets gain 0.95% to 1.92% by SSIMULACRA 2; PSNR loses 0.64% at worst.
- **`cdef_idx`, rejected:** two strength sets chosen per superblock miss the bar of −1%. No number of
  sets gained more than 0.08% on the tuning photographs. Every frame codes `cdef_bits = 0`.
- **Fitted Wiener taps, rejected:** the best of the filters, but short of −1%. The default taps stay.
- **Self-guided restoration, rejected:** it lowers squared error and loses by SSIMULACRA 2.
- **Chroma restoration, rejected:** the bits it spends on chroma buy nothing by SSIMULACRA 2.
- **Screen-content detection, rejected:** it turns palette off where few 8×8 luma blocks hold 2 to 8 values that
  span a quarter of the range. Photographs gain nothing: +0.02% on average over the three faster presets, and
  `Fastest` loses. It also misses 3 of the 25 held-out screen images, so 54 of 450 files changed where none may. Every
  lossy frame still codes `allow_screen_content_tools = 1`.
- **Block shapes:** at 16×16 and 32×32. A rectangular block also tries `DC_PRED` and the directional
  modes at `AngleDeltaY = 0`, a split transform and the four transform types. Offering the shapes at 64×64 too
  gained little more and passed the limit on time.

The method, the settings tried and the limits are in
[`experiments/1036/RESULTS.md`](../../experiments/1036/RESULTS.md); `mise run experiment 1036` regenerates it.

## Encode time against libaom (issue #1257)

**Every preset compares with libaom `cpu-used` 0, which is libavif `speed` 0.** Preset time over libaom time, one
thread and one tile each, at the same `base_q_idx`, in two runs. The BD-rate is against `cpu-used` 0; negative means
the preset needs fewer bits. Means over three 576×576 photographs, 8-bit 4:2:0, so good for the order of
magnitude and not for single percents.

| effort | encode time, run 1 / run 2 | SSIMULACRA 2 | PSNR |
| --- | ---: | ---: | ---: |
| `Fastest` | 1.00× / 0.91× | +2.5% | +20.8% |
| `Fast` | 2.28× / 2.11× | −1.2% | +13.3% |
| `Balanced` | 3.38× / 3.02× | −6.0% | +7.6% |
| `Thorough` | 9.37× / 9.03× | −7.9% | +4.8% |

libaom ran at its default tune; libavif's default, `tune=iq`, was not measured. The method, the other `cpu-used` values and
the limits are in [`experiments/1257/RESULTS.md`](../../experiments/1257/RESULTS.md); `mise run experiment 1257`
regenerates it.

## What the current major guarantees

Every emitted file is a conformant MIAF/AVIF still image (brands `avif`/`mif1`/`miaf`, plus
the profile brand every coded item earns together, per AVIF §8; the AVIF §9.1.1 minimum box set;
cross-box consistency between `av1C`, the AV1 sequence header, `pixi`, `colr`, and `ispe` by
construction); lossless mode
round-trips bit-exact through a conformant decoder; the `quality → base_q_idx` mapping does not change
(defined in [`references/avif`](../../references/avif/README.md), including the silent clamp of
`quality > 100`); and the output is continuously validated against `libavif`+`dav1d` at the
container level and `libaom`+`dav1d` at the bitstream level. The bytes themselves are not
guaranteed: the goldens in `tests/backend.rs` pin that the backend seam changes no output, and they are
updated when the encoder improves.
