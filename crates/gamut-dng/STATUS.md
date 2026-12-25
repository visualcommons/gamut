# gamut-dng — DNG 1.7.1 implementation status

Tracking GitHub issue #109: a feature-complete **DNG (Digital Negative) 1.7.1** encoder **and**
decoder (`references/dng/DNG_Spec_1_7_1_0.pdf`). DNG is a TIFF/EP-based raw-image format, so the
container spine is the shared `gamut-ifd` primitive; this crate adds the DNG-specific tags, raw
photometry, compression, colour calibration, and metadata on top. Delivered as a stack of small,
individually-green phases; each is green (`mise run test`/`lint`/`fmt-check`/`coverage` ≥80%).

**Keystone:** DNG's defining structure is an IFD *tree* — IFD0 (a preview/thumbnail) points, via
the `SubIFDs` tag (330), at the full-resolution raw image in a **sub-IFD**, with EXIF in another
(`ExifIFD` 34665). `gamut-ifd`'s writer only linked a flat IFD *chain*, so the first job (P2) was
sub-IFD **tree layout** — recursive two-pass absolute-offset assignment with pointer-tag patching.

**Oracle:** the authoritative **Adobe DNG SDK 1.7.1** (`references/dng/`), built headless via the
`cc` crate into the dev-only `tooling/gamut-dng-oracle` (XMP stubbed; stock zlib from `third_party/zlib`, statically linked via `zlib-oracle`
(#618); **real libjxl
0.13.0** statically linked via `gamut-jxl-sys`, so the SDK genuinely decodes JPEG XL DNGs),
exposing `extern "C"` validate / read-stage-1 / read-stage-2 / digest entry points around
`dng_validate`'s call sequence, plus the SDK ZIP's 14 official `sample_files/*.dng` as
decode-conformance inputs. gamut-encode → `dng_validate` must accept the file (raw digest
included); Adobe sample DNGs → gamut-decode must agree with the SDK. A DNG is also a valid TIFF,
so the existing `libtiff-oracle` cross-checks the container/strips **pixel-exactly**, and
internal encode→decode round-trips guard every lossless path.

## Phases

| Phase | DNG § | Scope | Status |
| ----- | ----- | ----- | ------ |
| P1  | —       | Scaffold: crate, workspace + umbrella wiring, README, region-free skeleton | ✅ done |
| P2  | —       | **Keystone** `gamut-ifd`: sub-IFD tree writer + pointer patching + `read_ifd_at` | ✅ done |
| P3  | Ch3     | DNG tag + value tables (`tags`, `values`) from the SDK headers | ✅ done |
| P4  | Ch2–5   | **Keystone** uncompressed CFA DNG: IFD0 preview + raw sub-IFD, mandatory tags, strips, II/MM | ✅ done |
| P5  | —       | `tooling/gamut-dng-oracle`: auto-extract + `cc`-build SDK + `extern "C"` shim | ✅ done |
| P6  | —       | Adobe oracle gate on: gamut-encode → `dng_validate`; libtiff IFD-0 cross-check | ✅ done |
| P7  | Ch4     | `LinearRaw` photometric (demosaiced RGB), samples-per-pixel / photometric handling | ✅ done |
| P8  | Ch6     | Colour & calibration: ColorMatrix1/2, CameraCalibration, ForwardMatrix, illuminants, AnalogBalance, BaselineExposure, profile name/policy + `CameraProfile` API | ✅ done |
| P9  | Ch5     | Levels (Black/White) + ActiveArea + DefaultCrop + **bit-depth packing 8/10/12/14/16** (MSB-first, Adobe-verified pixel-exact). Completed by #253: the full spec level model (`RawLevels`) and the chapter-5 mapping itself (`RawImage::to_linear`, gated ±1 LSB against the Adobe SDK's stage-2 image) | ✅ done |
| P10 | Ch2     | Embedded uncompressed RGB preview in IFD 0. Since #1245 `DngEncoder::with_preview(DngPreview)` caps its longer side (a whole-factor box shrink of the half-resolution preview) or leaves it out, the raw image then being IFD 0 itself (`NewSubFileType = 0`, no `SubIFDs`; Adobe-validated stripped and tiled). Since #1362 `DngPreview::Jpeg` stores it as baseline JPEG (YCbCr 4:2:0), Adobe-validated and read alike by both; the default stays uncompressed | ✅ done |
| P11 | Ch2–5   | **Decoder**: walk the tree (SubIFDs → raw), unpack samples, reconstruct RawImage + CameraProfile; round-trips & agrees with Adobe. Finalization hardened it: full IFD-forest raw search, per-strip sub-byte alignment, `SampleFormat` validation, 64-bit offset reads | ✅ done |
| P12 | Ch4     | Deflate/ZIP (8) encode+decode (zlib format; encode `gamut-deflate`, decode `miniz_oxide`) — CFA + LinearRaw, Adobe-validated; encode limited to 8/16-bit (the SDK reader's constraint) | ✅ done |
| P13 | Ch4     | Lossless JPEG (7) encode+decode (SOF3) — CFA + LinearRaw, Adobe decodes pixel-exact. #253 hardened decode to the full T.81 process-14 reader envelope and published the `lossless_jpeg` module (since #1083 `gamut_jpeg::lossless`); per-chunk geometry follows the spec's total-sample-count rule, and #584 made the encoder use it: a CFA chunk is declared as `repeat-cols` interleaved components at `width / repeat-cols` so predictor 1 differences like colours (DNG 1.7.1.0 p. 20), falling back to the chunk's own geometry past four components or on a width the repeat does not divide. The T.81 65535 line limit now binds the *frame* width, so an untiled Bayer strip encodes up to 131 070 photosites wide (previously refused past 65 535) and decodes back exactly; since #1245 a raw past that width, or past 65 535 rows, is tiled automatically rather than refused. #1083 moved the SOF3 coder into `gamut-jpeg` (its `lossless` module, on that crate's shared entropy layer), output byte-identical across the move; since #1231 the writer reaches it through `gamut_jpeg::lossless::LosslessEncoder` (no point transform, no restarts), and since #1245 at the caller's T.81 predictor (`DngCompression::LosslessJpeg(LosslessPredictor)`; all seven Adobe-validated and decoded exactly, predictor 1 the SDK's own choice) | ✅ done |
| P14 | Ch2     | Tiled raw layout (`TileWidth`/`TileLength`/`TileOffsets`/`TileByteCounts`): decode with edge-crop reassembly + `with_tiling` encode (zero-padded edge tiles), all schemes, Adobe pixel-exact | ✅ done |
| P15 | Ch2     | BigTIFF DNG (1.7, 64-bit offsets) — encode + decode, Adobe-validated | ✅ done |
| P16 | Ch8–9   | Metadata: EXIF sub-IFD + XMP (700) / IPTC (33723) / ICC (34675) — embed + decode, Adobe-validated. #353 replaced the crate-local models with the workspace facade's; since #1087 `DngMetadata::exif` is `gamut-exif`'s `Exif` through a normal, feature-independent edge (the `TiffMetadata::exif` shape), and the facade wiring (`TypedMetadata`, `MetadataSink`) is the optional `metadata` feature | ✅ done |
| P17 | Ch2     | Digests: the encoder writes `NewRawImageDigest` (51111), bit-matching the SDK's `FindNewRawImageDigest` (256×256 digest tiles, planar LE serialisation, the ≤256-entry-table byte mode); `RawImage::new_raw_image_digest` is public and the decoder surfaces the stored digest | ✅ done |
| P18 | Ch7     | `OpcodeList1/2/3` container + standard opcode library. Container done via #253: typed `OpcodeList`/`Opcode` parse + pass-through write + `DNGBackwardVersion` raising; the standard opcode *processing* library remains deferred | ◑ partial |
| P19 | —       | Finalization: JPEG XL, sub-images, gain maps, extra-tag explicitness, version auto-computation, docs + API freeze | ✅ done |
| P20 | Ch3–4   | **JPEG XL** (Compression 52546, DNG 1.7): decode always available (pure-Rust jxl-rs; bare codestream + container, full-range 16-bit per the SDK's semantics, fp16 rejected typed); encode behind the `jxl-encode` feature (libjxl; lossless or lossy, `JXLDistance`/`JXLEffort` written); `RowInterleaveFactor`/`ColumnInterleaveFactor` de-interleave on decode | ✅ done |
| P21 | Ch2,4   | **Sub-images**: every non-raw image IFD as a typed `SubImage` (previews, transparency masks, **semantic masks** with `SemanticName`/`SemanticInstanceID`/`MaskSubArea`, depth maps + `DepthInfo`), best-effort decoded with verbatim-chunk fallback | ✅ done |
| P22 | Ch4     | **Gain maps**: typed `ProfileGainTableMap` (52525) + `ProfileGainTableMap2` (52544) — parse, byte-exact re-serialise, embed on encode; gated against Adobe's PGTM sample files | ✅ done |
| P23 | —       | **Explicitness**: every unmodelled IFD field surfaces verbatim as a typed `RawTag` (`ifd0_extra`/`raw_extra`/per-sub-image), via a consumption-tracking reader — issue #109's "all metadata explicitly represented" clause. The EXIF sub-IFD needs no extras list of its own since #353: it arrives whole, as `DngMetadata::exif` | ✅ done |
| P24 | Ch2-4   | **Real camera conformance** (#174): the `gamut-dng-samples` corpus + `tooling/gamut-dng-real-conformance`; `Predictor`/`PlanarConfiguration` honoured, byte accounting and the preserving rewrite fixed for real files, optional camera profile | ✅ done |
| P25 | Ch6     | **Colour projection** (#353): the camera-profile colour tags `CameraProfile` does not model — hue/sat and look tables (dims/data/encoding), `ProfileToneCurve`, `BaselineExposureOffset`, the DNG 1.6 third calibration set, `ReductionMatrix1/2/3` — as a typed read-direction `ColorProfileInfo`, plus the raw IFD's `NoiseProfile` as a typed `NoiseProfile`; a value outside the spec's domain stays in the extras | ✅ done |
| P26 | C2PA §A.3.6, §18.5.5 | **C2PA manifest store** (#442): typed on both sides (`DngEncoder::with_c2pa` / `DecodedDng::c2pa` since #1087), entry in IFD 0 with the value last in the file, a zero-filled reservation (`with_c2pa_reserved`), both exclusion ranges reported (`encode`'s `DngEncodeReport` / `DecodedDng::c2pa_exclusions`), bytes verbatim in either byte order, Adobe-validated | ✅ done |
| P27 | —       | **Decode limits** (#1107): `DngDecoder::with_limits(DecodeLimits)`, defaulting to the workspace's shared `DecodeLimits::new()` (each side ≤ 32768, ≤ 16384² pixels, no byte budget). The raw image, every sub-image and each tile (decoded whole) are held to the side and pixel caps and to the byte budget — counted as decoded `u16` samples, two bytes each — before any strip or tile is decoded, so a Deflate bomb its geometry admits is refused by a budget before it inflates. A raw past a limit fails `decode` (and the lossless `verify_new_raw_image_digest`) as `Unsupported`; a sub-image past one is carried as verbatim chunks, as an out-of-scope scheme is. Since #1273 the sub-images share one set of limits between them (P28). The default narrows what decodes: a raw declaring a side past 32768 or more than 16384² pixels (a stitched panorama DNG, not a single capture) now needs widened limits, passed through `DngDecoder::with_limits` — or, for a preserving rewrite, to `DngRewrite::decode_with`, since `DngRewrite::decode` uses the defaults. A JPEG XL chunk stays bounded by its own geometry, which the limits already hold; a lossless-JPEG chunk's transient frame is still bounded by its scan's bytes (#758), not by the limits | ✅ done |
| P28 | —       | **Decoder security audit** (#1273, the #311 checklist; verdicts in `docs/security-audit.md`). What it narrows, each bound cited at its site: an image IFD of `BitsPerSample` outside `1..=16` or `SamplesPerPixel` outside `1..=5` (the SDK's `kMaxSamplesPerPixel`) is refused before any chunk decodes — the raw image refused both before, only after decoding the raster, and a sub-image of either is now carried as its chunks rather than decoded (a zero width decoded to zeros from no bytes); a `LONG` `SamplesPerPixel`, `BitsPerSample`, `CFARepeatPatternDim` or `Compression` past 65535 (each a `SHORT` in TIFF 6.0 / TIFF-EP) is refused on the raw image, and leaves a sub-image to the verbatim channels, where `as` used to read its low 16 bits (`CFARepeatPatternDim = 65538 × 2` decoded as `2 × 2`). Sub-images share one set of the decoder's limits, in walk order, where each was held to them alone: one past what earlier ones left is carried as its chunks. That is a trade, not only a bound: a conformant raw of about 150 MP with two decodable full-size sub-images (an uncompressed preview and a transparency mask) sums to about 300 MP, past the default 2²⁸-pixel cap, so the second is now carried as its chunks where it decoded before; raising the pixel cap decodes both. Undecoded chunks are ranges of one buffer shared by every undecoded sub-image of the decode (`SubImageChunks`, which replaced `Vec<Vec<u8>>`), holding each byte some chunk names once, so chunks sharing bytes never copy them twice and no sub-image is demoted to make room. A sub-image IFD the reader leaves (a `BitsPerSample`, `SamplesPerPixel` or `Compression` past `u16`, malformed geometry or extents) returns every tag it consumed, so its channel carries them verbatim. The `SubIFDs` walk follows a directory only while the directories walked could each occupy bytes of their own (6 + 12 per field, at most the input's length): only overlapping directories reach that, and one past it is skipped as an unreadable sub-IFD is. No file is refused by the pooled limits, the shared chunks or the walk's bound. | ✅ done |

## Apple ProRAW (DNG 1.7 + JPEG XL): fully covered for decode

A ProRAW-with-JXL DNG (iPhone 15/16 Pro era) is a DNG 1.7.0.0 linear DNG. Every ingredient maps
to a shipped, oracle-gated feature:

| ProRAW ingredient | Coverage |
| ----------------- | -------- |
| DNG 1.7.0.0 / backward 1.3+ | version parsing + typed `backward_version` (P11/P23) |
| `LinearRaw`, 3 samples/pixel | P7 |
| Tiled layout (e.g. 2016×2016) | P14 |
| Compression 52546 (JPEG XL), bare codestreams | P20 — full-range 16-bit decode, matching the reference SDK (Apple pairs `BitsPerSample = 10` with `WhiteLevel = 65535`) |
| `LinearizationTable`, per-plane Black/WhiteLevel | P9 |
| Semantic-mask sub-IFDs (PhotometricMask 52527, JXL) | P21 (+P20) |
| `ProfileGainTableMap` | P22 |
| JPEG preview in IFD 0 | P21 (decoded since #1362) |
| Apple maker tags | P23 (verbatim typed `RawTag`s) |
| `NewRawImageDigest` | P17 |

Conformance uses Adobe's official JPEG XL sample DNGs (tiled, interleaved, lossy) — gamut's
decode agrees with the SDK's own real-libjxl decode within one code (JXL conformance tolerance
for lossy streams; lossless is bit-exact) — plus ProRAW-shaped synthetic goldens through the
full encode → SDK-validate → decode → digest loop. Since #174 a **real iPhone 12 Pro ProRAW
file** is gated too (below), which is what turned the table above from a mapping argument into a
measurement.

## Real camera conformance (issue #174)

Every input above is either synthetic or Adobe-authored. **Real camera files are a different
population**, and running six of them through the decoder found four defects nothing else could
have: two produced silently wrong output, one dropped 651 KB, one refused a valid file outright.

**Corpus:** the `gamut-dng-samples` submodule at `third_party/gamut-dng-samples` — nine CC0 files
from raw.pixls.us, each verified CC0 by SHA-256 against the upstream index, kept byte-identical
to upstream (cropping would destroy the byte-completeness and digest properties they exist to
test). `MANIFEST.toml` carries provenance plus *measured* expectations, so drift fails rather
than passes quietly.

**Harness:** `tooling/gamut-dng-real-conformance`, excluded from the workspace so
`cargo test --workspace` never pulls in ~228 MiB of camera files. Run it with `mise run
fetch-dng-samples && mise run test-dng-real`; CI runs it in `extended.yml`'s `real-dng` job, not
on the per-PR path. Five layers per file: byte accounting (including the exact inventory of
unaccounted runs), decode against the manifest, the stored digest under the storage-correct rule,
the Adobe SDK stage-2 differential at ±1 code, and the preserving rewrite.

| File | What it alone proves |
| ---- | -------------------- |
| Apple iPhone 12 Pro (ProRAW) | Big-endian, tiled 504×378 12-bit `LinearRaw`, `LinearizationTable`, PGTM, semantic mask, a real MakerNote pinned across a rewrite — and a 10-byte `APPLEDNG` vendor preamble |
| Canon 5D3 uncompressed | `Compression = 1`, one 5920×3950 16-bit CFA strip |
| Canon 5D3 lossless | `Compression = 7` CFA, 384 tiles |
| Canon 5D3 lossy | `Compression = 34892`, a deferral that must be a *typed* refusal; the only file whose digest uses the compressed-chunk rule, so its integrity verifies even though its image does not decode |
| Leica M Monochrom | DNG 1.0.0.0 monochrome carrying **no colour calibration at all** — must decode with no profile rather than fail |
| Leica M10 | Raw in IFD 0 itself, previews with no `RowsPerStrip`, and a **651 KB appended trailer** the rewrite must carry |
| Pentax K-50 | Written in camera: the body's own MakerNote is the whole of `DNGPrivateData`, opening `PENTAX \0MM` — `gamut-exif`'s in-camera note reader held to exiv2 on it (#1325, `tests/dng_maker_note.rs`) |
| Ricoh GR IIIx | Written in camera: the Pentax-format note as the whole of `DNGPrivateData`, opening `RICOH\0II` (IFD at byte 8, little-endian) (#1325) |
| Samsung GX10 | Written in camera by a Pentax-built body: the Pentax-format note as the whole of `DNGPrivateData`, opening `SAMSUNG\0MM` (IFD at byte 10) — and the only uncompressed raw packed at 12 bits, in one big-endian strip (#1334) |

What the corpus fixed:

- **`Predictor` (317)** was parsed and then ignored — a `Predictor = 2` file decoded to garbage
  with no error. Now undone per chunk following the SDK's `DecodeDelta8/16/32` exactly (rows
  independent, back-reference `samples_per_pixel × x_factor`, wrapping at the *container* width),
  with the float predictors and sub-byte depths refused typed. Self-predicting schemes (lossless
  JPEG, JPEG XL) ignore the tag, as the SDK reader does.
- **`PlanarConfiguration` (284)** was never read, so planar storage would have been misread as
  chunky. Now validated: chunky accepted, planar refused typed.
- **Byte accounting** did not hold for real files. `gamut-ifd` gained `SpanKind::{Preamble,
  Interstitial, Trailer}` and an explicit `classify_unclaimed` pass, so every byte of every real
  file classifies *and* the report still says what each run was. The pass is skipped when the walk
  admits a `SkippedSubIfd`, so it can never mask a parser defect, and the dual-ledger invariants
  are untouched.
- **`DngRewrite` dropped those bytes.** It now carries every unaccounted run through verbatim and
  reports each in `RewrittenDng::preserved`. Bytes survive; original absolute offsets generally do
  not, because the directory layout is rebuilt — the runs are appended after the payload region in
  file order, which leaves a trailer last.

## C2PA manifest store (issue #442, epic #239)

The store is C2PA 2.4 §A.3.6's: tag 52545 / `0xCD41`, type `UNDEFINED`.

- **It is not a `DngMetadata` carrier.** `DngEncoder::with_c2pa(&[u8])` sets it and
  `DecodedDng::c2pa` returns it, as opaque bytes, verbatim in both directions;
  `TypedMetadata::blocks` yields no C2PA block. A store is bound to one exact file — it is a
  signed hash over the bytes around it — so the only valid input is one an external signer
  computed over *this* encoder's output.
- **Placement** is gamut-ifd's (`reserve_c2pa_entry` / `append_c2pa_store`, the shared
  statement of §A.3.6, reused by #446): the
  entry goes in IFD 0 — the last and only IFD of this crate's main chain, the form the Adobe
  SDK reads without surprise — as an inline placeholder while the tree is laid out, and the
  store's bytes are appended **after the image data, last in the file**, with only the entry's
  count/offset words patched. The alternative §A.3.6 form, a trailing IFD holding only the
  entry, is *read* (the decoder consults the last main-chain IFD) but not written.
- **A reservation.** `DngEncoder::with_c2pa_reserved(len)` writes `len` zero bytes where the
  store goes; `DngEncoder::encode` returns `DngEncodeReport { len, c2pa: Option<C2paExclusions> }`
  with the **two disjoint ranges** §18.5.5 needs — the store, and the entry's `count` field (4
  bytes classic, 8 BigTIFF) — so a signer hashes around them and overwrites the reservation in
  place. A reservation and a same-sized store produce byte-identical files outside the store
  range, and a store of a different size changes the count field and nothing else: the epic's
  "nothing after placement moves a byte" criterion, tested exactly. A store and a reservation together, or a store
  shorter than a JUMBF box header (8 bytes), are typed errors before any pixel work.
- **Decode.** `DecodedDng::c2pa_exclusions` carries the ranges `gamut_ifd::c2pa_exclusions` finds,
  alongside the bytes in `DecodedDng::c2pa`. A tag-52545 entry of another type is not a store and
  stays in `ifd0_extra`; so does one in IFD 0 when the main chain continues past it.
- **Byte accounting.** `deconstruct` claims the store as IFD 0's `Value { tag: 52545 }` span and
  the alignment filler before it as `Padding` — a store at the end of the file is never a
  `Trailer` — so a store-carrying file is fully classified. 52545 is in `tags::KNOWN_TAGS`
  (aliasing `gamut_ifd::C2PA_MANIFEST_STORE`, where the clause is stated), so
  `is_fully_accounted()` stays **true** for a file this encoder writes: a manifest store gamut
  itself embedded is not a private tag.
- **Lengths.** A store shorter than a JUMBF box header (8 bytes) is refused by the encoder and
  read as *absent* by the decoder — the split `references/c2pa/README.md` prescribes, and what
  makes decode → encode of a foreign file carrying a stub value work. In **BigTIFF** the inline
  threshold is those same 8 bytes, so a store must exceed them or it would pack into the entry
  instead of landing at the end of the file; the encoder refuses that case with its own message
  rather than writing a file whose exclusion ranges cover bytes no reader reads back.
- **Duplicates.** Two tag-52545 entries in the last main IFD name no single store (§A.3.6: one
  per asset), so both `DecodedDng::c2pa` and `c2pa_exclusions` report absence rather than
  describing different byte runs. The two surfaces cannot drift apart: the ranges are located
  first and the bytes are taken *only* if that succeeded, so one rule decides both. (Reading the
  bytes independently is what made them disagree — the eager `Ifd` keeps the last duplicate, so
  the bytes surface reported that entry while the ranges reported none, and re-encoding produced
  a one-entry file carrying only the last duplicate.) On the write side, `gamut_ifd::append_c2pa_store` names a
  duplicated entry as the problem instead of claiming the entry is missing.
- **A declined field still reaches the caller.** A tag-52545 field the decoder declines to read
  as a store — wrong type, or too short — arrives verbatim. Where it lands depends on the
  directory: IFD 0's go to `ifd0_extra`, and the last main-chain directory's to
  `DecodedDng::trailing_extra`. **A duplicated entry is the one partial case**: the typed
  channels carry `gamut-ifd`'s eager `Ifd`, which keeps the *last* of several entries under one
  tag, so the last duplicate's bytes arrive and the earlier ones do not. Carrying both would
  mean changing that last-wins model, which every consumer of the IFD core shares; a file with
  two stores is malformed under §A.3.6 in any case, and `deconstruct` still accounts for every
  byte of both. That field exists because §A.3.6's other lawful placement (the
  store as "the only entity within a new IFD following the existing one") produces a directory
  with no image, which is therefore neither IFD 0, nor the raw IFD, nor a `SubImage` — so before
  it, such a directory's fields reached no surface at all. It is empty for every file this crate
  writes, which puts the entry in IFD 0.
- **Version.** Carrying the tag raises neither `DNGVersion` nor `DNGBackwardVersion`: like XMP
  and ICC it is metadata a reader may ignore, and the tag is C2PA's, not a DNG feature a
  reader must implement (the SDK's tag table names it as `tcC2PAManifest` and validates a file
  carrying it).
- **A store and a reservation together is an error, deliberately.** The signer flow is reserve →
  sign → re-encode with the store, which sets one at a time; setting both is a caller mistake,
  and letting either silently win would hide it.
- **Writing §A.3.6's trailing-IFD form is out of scope, deliberately.** For a single-main-IFD
  asset the clause permits the entry either in that IFD or as the only entity of a new IFD
  following it. This crate writes one main IFD and uses the in-IFD form, which is lawful and is
  what the Adobe SDK reads without surprise. The **decoder** reads both, since it consults the
  last IFD of the chain whatever its shape.
- **Interior main-chain pages.** A main-chain page that is neither the first nor the last and
  carries no image data is no `SubImage` either. Such pages arrive in
  `DecodedDng::interior_extra`, one `PageExtra` per page keyed by its chain position (#525), so
  every main-chain directory now reaches a verbatim channel. It is a separate field rather than
  a generalised `trailing_extra` on purpose: `trailing_extra` stays the §A.3.6 store-placement
  channel, and renaming it would be semver-major for no reader's benefit.
- **Image-less `SubIFDs` children.** A directory reached only through a `SubIFDs` pointer —
  not a main-chain page — that is not the raw IFD and carries no image data arrives in
  `DecodedDng::sub_ifd_extra`, one `SubIfdExtra` per directory keyed by its tree position: the
  main-chain `page` it descends from and the `path` of `SubIFDs` array positions down to it
  (#667). Every walked directory now reaches exactly one verbatim channel. It is a sibling of
  `interior_extra` rather than a generalisation of it: `PageExtra` is shipped, and giving it a
  path would be semver-major. A directory the walk does not follow (past the nesting cap,
  already visited, unreadable) is in no channel; `deconstruct` diagnoses it.
- **Not done here.** The store is never parsed; a `DngRewrite` of a file carrying one relocates
  it into the value pool like any other value (a rewrite invalidates the binding regardless);
  the behavioural `c2pa-rs` oracle is #447's.

## Bridge surface for external RAW pipelines (issue #253)

Downstream raw *processors* (e.g. rawshift) consume gamut-dng's decode as their DNG front end and
run their own develop pipeline on top. #253 completed the standard-compliant surface they bridge
to: the typed `RawLevels` model (P9), the chapter-5 `RawImage::to_linear` mapping (stage-2
oracle-gated, so downstreams call it instead of reimplementing the spec), typed opcode-list
containers (P18, processing still ours to do later), and the hardened, public lossless-JPEG
coder — since issue #1083 `gamut-jpeg`'s `lossless` module, which owns all of T.81. The typed encode/decode path deliberately exposes no opaque tag blobs —
it parses spec structures into typed values and writes them back; **preservation** is a
separate path (below).

## Byte completeness and the preserving rewrite (issue #263)

#263 verified — and, where verification failed, fixed — the byte-completeness story end to end:

- **`deconstruct`** is rebuilt on `gamut_ifd::audit`'s dual-ledger engine: every byte of the
  file classifies into typed segments (u64-native, so >4 GiB BigTIFF strips no longer
  false-flag), embedded camera-profile streams (`ExtraCameraProfiles` → `.dcp`-form,
  magic `0x4352`, stream-relative offsets) are walked and claimed at physical positions, and
  the strict verdict is the zero-tolerance `SegmentReport::is_fully_classified`. Gated over the
  Adobe SDK's full `sample_files` corpus (`tests/corpus.rs`): all fourteen Adobe-authored DNGs
  — JXL tiles, PGTM2, ImageStats, ImageSequenceInfo, HDR/SDR profiles — classify to the last
  byte with the parser cross-check holding.
- **`DngRewrite`** is the preservation path the typed codec deliberately is not: open the whole
  tree losslessly (unknown/vendor tags and unknown field types survive as data), edit it
  surgically, and write it back with every tag value byte-exact, every strip/tile/embedded-JPEG
  payload copied verbatim (never re-encoded), and the `MakerNote` **pinned at its original
  absolute offset** whenever the new layout permits (`MakerNotePreservation` reports the
  outcome). Intentional drops, in full: declared dead space (`FreeOffsets`/`FreeByteCounts` —
  the tags name explicitly-dead bytes) is dropped; a file carrying `ExtraCameraProfiles` is
  refused (`Unsupported`, deferred) rather than rewritten lossily. Corpus-gated: every
  rewritable Adobe sample survives open → write fully classified, with its unknown-tag
  inventory unchanged and `dng_validate` accepting the result wherever it accepts the original.

## Deflate codec choice (#196)

Encode uses `gamut-deflate` at `Level::Default` unless `DngEncoder::with_deflate_level` picks
another level (#1106); decode uses `gamut_deflate::inflate_zlib` (its
`inflate` feature), bounded to the packed length the chunk geometry implies. That inflate is a thin
bounded wrapper over `miniz_oxide`: `gamut-deflate` deliberately writes no inflater of its own
(inflating is solved and security-sensitive), so the split between an in-house encoder and a
`miniz_oxide` decoder is permanent, not a staging post — the same one `gamut-tiff` and
`gamut-png` make, through the same function (#1064).

Measured by `cargo bench -p gamut-dng --bench compression`, against the `miniz_oxide` level 6 this
crate encoded with before:

- **Ratio is a wash.** On packed raw payloads `Level::Default` lands within ±0.6% of miniz-6 —
  slightly better tiled, slightly worse as one strip. Raw sensor noise leaves DEFLATE modelling
  almost nothing to work with (a 16-bit frame compresses ~3%), so the entropy-coding differences
  that separate these encoders on text do not show up here.
- **Encode is ~17% slower** (≈46 MB/s vs ≈56 MB/s); `Level::Best` is ~12× slower again.
- **`Level::Best` only pays off tiled** (−0.3% to −0.5% on real raw, −5.5% on 8-bit), because
  `gamut-deflate` applies its optimal parse at 1 MiB or below and the untiled encoder writes
  `RowsPerStrip = ImageLength` — one strip for the whole image, above the threshold. Raising that
  limit is tracked upstream rather than worked around here, which is why the shipped level stays
  `Default`.

The Adobe DNG SDK validates the output on every fixture the oracle covers (CFA and LinearRaw,
8- and 16-bit, strips and tiles), so the migration is correctness-neutral.

## Codec benchmarks (#163)

`cargo bench -p gamut-dng --bench codec` measures encode and decode throughput over the shipped
codec matrix, and gamut's decode next to the **Adobe DNG SDK's**. `benches/codec.rs` documents what
is timed and what each comparison is worth; [`experiments/163/RESULTS.md`](../../experiments/163/RESULTS.md)
keeps the method, every run, the superseded figures and the negative results.

Decode time, gamut ÷ SDK (lower is better; 512×384, 16-bit, 100 samples; one shared machine, so
the ratios are the result). The oracle's zlib is the pinned stock 1.3.1 (#618):

| Case | `cfa` | `linear-raw` | Measured as |
| ---- | ----- | ------------ | ----------- |
| `decode_lossless_jpeg` | 1.58–1.73 | 1.68–1.80 | bare codestream, fastest sample, since #583 |
| `decode_dng`, uncompressed | 2.17–2.27 (1.24–1.44 preview-corrected) | 1.72–1.79 (1.36–1.47) | whole file, median |
| `decode_dng`, Deflate | 0.94 (one noisy run 2.71) | 0.84–1.00 | whole file, median, uncorrected; `miniz_oxide` against stock zlib |

The whole-file lossless-JPEG rows were not re-measured after #583, so none is quoted.

Lossless-JPEG size, lower is better, against the 16-bit raw sample volume, re-encoding real camera
frames:

| Corpus file | Raw samples | Codestream | Whole DNG |
| ----------- | ----------- | ---------- | --------- |
| Canon 5D3 (5920×3950, RGGB) | 46 768 000 | 21 467 155 (45.9 %) | 39 006 431 |
| Leica M10 (5984×3992, RGGB) | 47 776 256 | 30 578 971 (64.0 %) | 48 496 115 |

Verdicts:

- **Lossless-JPEG decode (#583):** table-driven Huffman decoding, as the SDK's; accepted.
- **CFA chunk geometry (#584):** the like-colour reshape of DNG 1.7.1.0 p. 20; accepted.
- **Huffman tables (#824):** fitted per chunk (T.81 Annex K.2) rather than one fixed table; accepted.
- **Oracle zlib (#618):** the pinned `third_party/zlib`, for tests and benches alike, not the system's.
- **Fixture sizes are not a gate:** the synthetic frame flatters the reshape, so no size is pinned;
  gate on the real-camera corpus if anything is.

## DCT-coded JPEG (#1362)

All of it runs through `gamut-jpeg`, and additively: default encoder output is byte-identical.

- **Lossy JPEG** (`Compression = 34892`) decodes, raw images and sub-images alike: 8-bit strips or
  tiles, tables in `JPEGTables` or in each stream. `NewRawImageDigest` covers the shared tables as
  the SDK does.
- **JPEG-compressed previews** (`Compression = 7`) decode as pixels under the SDK's rule for which
  such IFDs are baseline DCT rather than lossless (`dng_ifd::IsBaselineJPEG`: 8-bit `BlackIsZero`,
  YCbCr, or RGB). A YCbCr preview comes out as RGB, and its `SubImage::photometric` says so.
- **Writing a JPEG preview** is `DngPreview::Jpeg { quality, max_dimension }`.
- A stream whose size or component count is not its strip's or tile's, and lossy JPEG of a depth
  other than 8 bits, are typed errors for a raw image; a sub-image falls back to its chunks. The
  caller's `DecodeLimits` bound both paths before any stream is decoded.

Evidence: gamut's samples equal the SDK's exactly, for lossy raws in every storage layout and for
written previews (`tests/jpeg.rs`), and in the real-camera corpus for the lossy raw's stored samples
and the main preview of all nine files (`mise run test-dng-real`).

## Deferred / out of scope

Each deferred item plugs into the same IFD-tree/chunk pipeline and oracles the shipped features
use; additions are semver-additive.

- **Writing lossy JPEG raws** (`Compression = 34892`) — decoding them ships (#1362, above); the
  encoder has no arm for it. `DngCompression::Jxl` is its lossy raw compression.
- **A third colour calibration** (`CalibrationIlluminant3` / `ColorMatrix3`, DNG 1.6.0.0) — the
  §6 white-balance interpolation weights over the first two calibrations, which is what the
  pre-1.6 rule prescribes; a profile carrying a third set decodes typed onto `ColorProfileInfo`
  (P25) but is not blended with it.
- **Writing the P25 colour tags** — the projection is read-direction only: `DngEncoder` builds
  IFD 0 from a `CameraProfile`, so emitting the rendering tables, tone curve, noise profile and
  third calibration set means widening that encoder input, which is its own feature.
- **Restoring *interior* unaccounted bytes to their original offsets** — #350 landed the leading
  case: a vendor preamble now keeps its offset, because `gamut-ifd`'s writer reserves the
  header/first-directory gap for it (`WriteOptions::with_preamble`), which is the position that
  matters — Apple ProRAW's `APPLEDNG` sits there and a vendor tool looks for it there. Interstitial
  filler and an appended trailer still keep only their bytes: an interstitial run's original
  position is interior to a payload layout the rewrite does not reproduce (the strips it sat
  between are re-packed), so there is no offset to restore it to. `PreservedSpan` reports both
  offsets, so a caller can see which happened.
- **Writing sub-8-bit raws** (out of scope; #1259) — DNG 1.7.1.0's `BitsPerSample` entry (p. 20)
  reads "Supported values are from 8 to 32 bits/sample", so `DngEncoder::encode` refuses a raw
  whose `bits_per_sample` is 1–7 with a typed `Unsupported` error, under every compression, before
  writing anything. **What this stops writing:** until #1259 the encoder wrote such a raw —
  uncompressed (MSB-packed), or as lossless JPEG (a 1-bit raw in a 2-bit SOF3 frame, T.81 B.2.2's
  floor) — and gamut read it back exactly, but the file was outside the spec and no Adobe-SDK
  check covered it (Deflate already refused those depths). No sample widening is done on the
  caller's behalf: a caller holding sub-8-bit data scales the samples and levels to 8 bits first.
  Reading is unchanged: `RawImage::new_cfa`/`new_linear_raw` and the decoder still accept
  `1..=16`, so the non-conformant sub-8-bit files that exist keep decoding.
- **Floating-point samples** (`SampleFormat = 3`, fp16 JPEG XL, the float predictors
  34894/34895) — rejected with typed errors on decode; the u16 sample model would need a float
  sibling.
- **The standard opcode processing library** (P18) — *executing* `WarpRectilinear`, `GainMap`,
  `FixVignetteRadial`, … The typed containers round-trip; processing is a raw-developer concern.
- **Applying gain maps / rendering** — `ProfileGainTableMap` parses typed (and `gain_at`
  decodes entries); applying it in RIMM space is rendering-pipeline work.
- **Writing mask/depth/enhanced sub-IFDs** — decode-only today; the encoder writes the raw +
  preview tree.
- **4-colour CFA encoding** (RGBW/CYGM) — `CameraProfile` is a 3×3 model; widening it (4×3
  matrices, `ReductionMatrix`) is its own feature. Decode of 4-colour patterns works.
- **PGTM2 inside Camera Profile IFDs** (`ExtraCameraProfiles`) — surfaced via extras; typed
  parse covers the IFD0/raw-IFD placements.
- **Advanced 1.7 metadata without a typed surface** (`RGBTables`, `ImageStats`,
  `ImageSequenceInfo`, `ProfileDynamicRange`) — explicitly surfaced as typed `RawTag`s. (The
  C2PA manifest store is typed: see its section above.)
- **The GPS sub-IFD (`GPSInfo`, 34853) and an EXIF 0th IFD / thumbnail** — of the
  `DngMetadata::exif` model only its Exif sub-IFD (with its Interoperability sub-IFD) is written,
  whether it was set directly or through the `MetadataSink` path, and the model's other
  directories are dropped: IFD 0 and the preview sub-IFDs are the DNG container's
  own, built from the raw image and the camera profile, and merging a caller's TIFF tags into
  them could contradict the file's geometry. A GPS pointer in a decoded file therefore still
  surfaces in `ifd0_extra`. Wiring `GPSInfo` through symmetrically is additive.
- **Pluggable codestream backends** (#241) — no hardware acceleration exists for the DNG
  compression schemes (Uncompressed/Deflate/lossless-JPEG/JPEG XL); gamut's software
  implementation is always used, so no backend seam is exposed.
