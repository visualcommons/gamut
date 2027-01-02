# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [4.0.0](https://github.com/visualcommons/gamut/compare/gamut-avif-v3.0.0...gamut-avif-v4.0.0) - 2027-01-02

### Added

- *(gamut-av1)* make variance delta-q the lossy default ([#1430](https://github.com/visualcommons/gamut/pull/1430))
- *(gamut-avif)* add AvifDecoder::info ([#1424](https://github.com/visualcommons/gamut/pull/1424))
- *(gamut-av1)* sharper deblocking by default and every partition at Thorough ([#1411](https://github.com/visualcommons/gamut/pull/1411))
- *(gamut-av1)* tune the lossy quantisation on photographs ([#1400](https://github.com/visualcommons/gamut/pull/1400))
- *(gamut-heif)* decode ICC-only colr items to RGBA
- *(gamut-avif)* add AbiAv1Decoder, write pasp, clap and thumbnails, and honour chroma for RGBA

### Fixed

- *(gamut-isobmff)* [**breaking**] share one payload among items with identical extents ([#1544](https://github.com/visualcommons/gamut/pull/1544))
- *(gamut-avif)* label an identity-matrix image full range ([#1511](https://github.com/visualcommons/gamut/pull/1511))
- *(gamut-heif)* expand limited-range identity-matrix samples ([#1418](https://github.com/visualcommons/gamut/pull/1418))

### Other

- trim repeated encodes in the webp, png and avif slow suites ([#1528](https://github.com/visualcommons/gamut/pull/1528))
- cut every crate manifest's comments to one or two lines
- *(gamut-av1)* name the libaom cpu-used each effort preset compares with ([#1485](https://github.com/visualcommons/gamut/pull/1485))
- stop calling the mutation gate blocking in source comments ([#1482](https://github.com/visualcommons/gamut/pull/1482))
- *(gamut-av1)* sweep the rate-distortion multiplier per effort preset ([#1467](https://github.com/visualcommons/gamut/pull/1467))
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))
- *(gamut-avif)* record the perceptual rate-distortion baseline on a photo corpus ([#1398](https://github.com/visualcommons/gamut/pull/1398))

## [3.0.0](https://github.com/visualcommons/gamut/compare/gamut-avif-v2.0.0...gamut-avif-v3.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-av1)* decode quantizer matrices
- *(gamut-avif)* decode with gamut-av1 when no backend is pushed
- *(gamut-heif)* [**breaking**] hand codestream backends the caller's decode limits
- *(gamut-av1)* decode loop restoration and superres
- *(gamut-av1)* decode 10/12-bit, 4:2:2 and monochrome stills with Av1Decoder::decode16
- *(gamut-av1)* decode 128x128 superblocks, segmentation, delta_lf and lossless stills
- *(gamut-av1)* decode the full intra tool set (TX_SET_INTRA_1, filter intra, palette)
- *(gamut-av1)* decode stills with deblocking and CDEF on
- *(gamut-heif/gamut-avif/gamut-heic)* [**breaking**] adopt gamut_core::DecodeLimits and move the item caps to DecodeOptions
- *(gamut-av1)* reconstruct 8-bit 4:2:0 and 4:4:4 intra stills with the in-loop filters off
- *(gamut-heif)* [**breaking**] add un-premultiply, ignore-transformations and narrow-to-8-bit decode options and expose them on AvifDecoder and HeifDecoder
- *(gamut-avif)* [**breaking**] add a tiling knob, auto tiling and setters consistent with gamut-av1
- *(gamut-av1)* [**breaking**] default to one tile like libaom and add Av1Color primaries/transfer setters
- *(gamut-codec-abi)* [**breaking**] accept a struct_size prefix and carry CICP on ImageDesc
- *(gamut-color, gamut-jpeg, gamut-webp, gamut-avif)* [**breaking**] upsample chroma like each reference decoder by default ([#1044](https://github.com/visualcommons/gamut/pull/1044))
- *(gamut-metadata)* [**breaking**] wire the facade into png, webp, avif and tiff ([#866](https://github.com/visualcommons/gamut/pull/866))

### Fixed

- *(gamut-isobmff)* read a zero iloc extent_length as the rest of the referenced container
- *(gamut-isobmff)* [**breaking**] bound the reader's allocations by the input and record the decoder security audit
- iterate slices in needless_range_loop loops flagged by Clippy 1.100 ([#1170](https://github.com/visualcommons/gamut/pull/1170))
- *(gamut-av1)* code every lossy block at the frame quantizer and loop-filter level ([#1045](https://github.com/visualcommons/gamut/pull/1045))

### Other

- correct and consolidate the root README and the png, avif, webp and deflate documents
- *(gamut-av1)* share one set of intra predictors between encoder and decoder
- *(gamut-avif)* say the subexp read of non-default Wiener taps is untested
- *(gamut-avif)* audit the AVIF decoder against the #311 checklist
- [**breaking**] unify color spelling, with_* setters and explicit enum repr
- correct AVIF Rgba8 depth, deflate and jxl STATUS, and ffi DESIGN claims
- *(gamut-avif)* [**breaking**] rename AbiAv1CodestreamEncoder to AbiAv1Encoder ([#1222](https://github.com/visualcommons/gamut/pull/1222))
- *(gamut-avif)* [**breaking**] read OBUs through gamut-av1's ObuIter, delete obu.rs ([#1193](https://github.com/visualcommons/gamut/pull/1193))
- reconcile AGENTS, README, crate READMEs and STATUS with the pre-freeze API ([#1190](https://github.com/visualcommons/gamut/pull/1190))
- *(gamut-heic)* [**breaking**] HEVC binding over gamut-heif with a HeifDecoder ([#1178](https://github.com/visualcommons/gamut/pull/1178))
- *(gamut-avif)* [**breaking**] AV1 binding over gamut-heif with an AvifDecoder ([#1174](https://github.com/visualcommons/gamut/pull/1174))
- *(gamut-avif)* [**breaking**] adopt MetadataSink for encoder metadata ([#1154](https://github.com/visualcommons/gamut/pull/1154))
- *(gamut-metadata)* [**breaking**] one MetadataSink for encoders, transparent errors, capability to the umbrella ([#1150](https://github.com/visualcommons/gamut/pull/1150))
- *(gamut-av1)* [**breaking**] one config-driven still encode per depth and a typed header surface ([#1147](https://github.com/visualcommons/gamut/pull/1147))
- *(gamut-icc)* [**breaking**] named tag table, repr'd header enums, core Cicp/Error, split builtin ([#1146](https://github.com/visualcommons/gamut/pull/1146))
- *(gamut-color)* [**breaking**] type ChromaSubsampling::factors as Dimensions ([#1145](https://github.com/visualcommons/gamut/pull/1145))
- *(gamut-isobmff)* [**breaking**] parse/to_bytes models, non_exhaustive structs, shared Cicp and Range<u64> ([#1142](https://github.com/visualcommons/gamut/pull/1142))
- *(gamut-color)* [**breaking**] one chroma/CICP vocabulary, kernels to gamut-dsp, Color spelling ([#1135](https://github.com/visualcommons/gamut/pull/1135))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- *(gamut-codec-abi)* [**breaking**] own the backend registry, codec ids and pixel-format tags ([#1125](https://github.com/visualcommons/gamut/pull/1125))
- pin encoder metadata-carrier precedence in jpeg, webp, avif and jxl ([#1122](https://github.com/visualcommons/gamut/pull/1122))
- *(avif)* correct C2paBoxPosition's claim that a moov never reaches a parsed AVIF ([#1121](https://github.com/visualcommons/gamut/pull/1121))
- *(gamut-avif,gamut-heic)* pin colr selection and RGBA conversion differences ([#1119](https://github.com/visualcommons/gamut/pull/1119))
- *(c2pa)* pin the moov-then-store position and the disclaimer text ([#1118](https://github.com/visualcommons/gamut/pull/1118))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- [**breaking**] strip placeholder crates gamut-av2, gamut-vvc and gamut-wasm to declarations only ([#1112](https://github.com/visualcommons/gamut/pull/1112))
- *(gamut-avif)* mutation survey and its three survivors ([#894](https://github.com/visualcommons/gamut/pull/894))

### Added

- *(gamut-avif)* `AvifEncoder::with_tiling(Tiling)` and `with_auto_tiling(bool)` (fields
  `AvifConfig::tiling` / `auto_tiling`, `Tiling` re-exported): a tile layout for every AV1 still,
  so `with_threads` can code one still in parallel. Auto tiling is libavif's `autoTiling` rule and
  is off by default; the default stays one tile, so default output is unchanged (issue #1233).
- *(gamut-avif)* `AvifEncoder::with_quality(u8)` and `with_mode(AvifMode)`, the two
  `AvifConfig` fields that had no setter (issue #1233).

### Changed

- *(gamut-avif)* [**breaking**] `AvifEncoder::with_color_range` is renamed `with_range`, after the
  `AvifConfig::range` field it sets and `gamut-av1`'s `Av1Color::with_range` (issue #1233).
- *(gamut-avif)* [**breaking**] `AvifEncoder::with_alpha_quality` takes `Option<u8>`, so `None`
  resets alpha to follow the colour quality; write `with_alpha_quality(Some(q))` for the previous
  call (issue #1233).
- *(gamut-avif)* [**breaking**] `AvifEncoder::with_threads` and `AvifConfig::threads` take
  `gamut-av1`'s `NonZeroUsize` rather than `Option<NonZeroUsize>`; pass
  `std::thread::available_parallelism()` where `None` meant every core (issue #1233).

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-avif-v1.1.0...gamut-avif-v2.0.0) - 2026-10-12

### Added

- *(gamut-isobmff, gamut-heic, gamut-avif)* [**breaking**] C2PA ranges are a C2paByteRange ([#812](https://github.com/visualcommons/gamut/pull/812))
- *(gamut-avif, gamut-cli)* [**breaking**] follow gamut-av1's Balanced default speed ([#810](https://github.com/visualcommons/gamut/pull/810))
- *(gamut-av1)* [**breaking**] default Speed to Balanced and record the loop-filter search cost ([#807](https://github.com/visualcommons/gamut/pull/807))
- *(avif)* cap coded decodes and derived evaluations per decode call ([#777](https://github.com/visualcommons/gamut/pull/777))
- *(avif)* decode resource limits, fallible allocation and an AVIF parse+decode fuzz target ([#752](https://github.com/visualcommons/gamut/pull/752))
- *(avif)* encode caller-supplied YCbCr planes (raw-plane input) ([#748](https://github.com/visualcommons/gamut/pull/748))
- *(cli)* [**breaking**] report the C2PA manifest store in gamut inspect for AVIF, WebP, TIFF and DNG ([#718](https://github.com/visualcommons/gamut/pull/718))
- *(avif)* write clli/mdcv HDR metadata; typed mastering_display reader ([#741](https://github.com/visualcommons/gamut/pull/741))
- *(avif)* AvifEncoder::with_threads parallel colour/alpha and tile encode ([#735](https://github.com/visualcommons/gamut/pull/735))
- *(avif)* report an avis file's image sequence beside its primary still ([#734](https://github.com/visualcommons/gamut/pull/734))
- *(avif)* AvifEncoder::with_speed encode-speed presets ([#731](https://github.com/visualcommons/gamut/pull/731))
- *(isobmff)* skip a sequence moov beside meta instead of refusing the file ([#712](https://github.com/visualcommons/gamut/pull/712))
- *(avif)* drop an all-opaque alpha plane on RGBA encode ([#720](https://github.com/visualcommons/gamut/pull/720))
- *(avif)* AlphaMode with premultiply-on-encode for unassociated RGBA ([#710](https://github.com/visualcommons/gamut/pull/710))
- *(avif)* opt-in clean colour under transparent pixels for lossy encodes ([#702](https://github.com/visualcommons/gamut/pull/702))
- *(core)* shared Segment<K> and covers byte-tiling primitive ([#691](https://github.com/visualcommons/gamut/pull/691))
- *(avif)* report colour and alpha codestream sizes from encode_with_report ([#694](https://github.com/visualcommons/gamut/pull/694))
- *(avif)* typed AV1 sequence header per item, colour from it when colr is absent ([#679](https://github.com/visualcommons/gamut/pull/679))
- *(avif)* [**breaking**] code 8-bit input at 10 or 12 bits on request ([#684](https://github.com/visualcommons/gamut/pull/684))
- *(avif)* add AvifEncoder::with_alpha_quality for a separate alpha quantizer ([#672](https://github.com/visualcommons/gamut/pull/672))
- *(avif)* reserve, write and locate a C2PA manifest store
- *(avif)* lower high-bit-depth jobs across the codec-abi seam
- *(avif)* [**breaking**] honour with_chroma on the 16-bit input path
- *(avif)* encode Rgb16 and Rgba16 as 10- or 12-bit AVIF
- *(avif)* carry the coded bit depth across the AV1 encode seam
- *(avif)* encode Rgba8 with an alpha auxiliary item and Gray8 as monochrome
- *(avif)* complete the 4:2:2 coding path
- *(avif)* [**breaking**] default lossy output to 4:2:0 and expose the chroma format
- *(av1)* parse OBUs and the AV1 sequence and frame headers
- *(avif)* select CICP colour and write ICC, Exif and XMP
- *(av1)* adapt CDFs while coding tiles
- *(gamut-avif)* add the high-bit-depth RGBA16 presentation surface
- *(avif)* code the lossy path in YCbCr
- *(core)* add structured error diagnostics
- *(gamut-isobmff)* parse large and uuid boxes

### Fixed

- *(avif)* refuse a 4 GiB C2PA reservation before zero-filling it
- *(avif)* refuse a C2PA reservation that cannot be framed
- *(avif)* probe both update-store prefixes, as gamut-heic does
- *(avif)* send the backend the chroma the planes actually carry
- *(avif)* refuse a subsampled backend stream instead of stamping it 4:4:4

### Other

- *(gamut-avif)* rustfmt the C2PA slot-range assertion in tests/c2pa.rs ([#819](https://github.com/visualcommons/gamut/pull/819))
- *(gamut-avif)* resolve the invariants module's intra-doc links ([#813](https://github.com/visualcommons/gamut/pull/813))
- *(isobmff)* share the C2PA uuid lens between gamut-heic and gamut-avif ([#781](https://github.com/visualcommons/gamut/pull/781))
- *(gamut-avif)* widen Gray8 through Planar16::from_gray8_view ([#808](https://github.com/visualcommons/gamut/pull/808))
- *(av1)* choose the in-loop filters against the source ([#793](https://github.com/visualcommons/gamut/pull/793))
- *(av1)* decide partitions and transform depth by rate-distortion trial ([#783](https://github.com/visualcommons/gamut/pull/783))
- *(av1)* rank intra mode decisions by rate-distortion cost ([#763](https://github.com/visualcommons/gamut/pull/763))
- *(isobmff)* [**breaking**] own the clap, pasp, clli and mdcv value structs ([#771](https://github.com/visualcommons/gamut/pull/771))
- *(avif)* record that with_c2pa applies no slot minimum and pin it ([#769](https://github.com/visualcommons/gamut/pull/769))
- *(avif)* widen Gray8 through Gray16 and Planar16::from_gray16_view ([#766](https://github.com/visualcommons/gamut/pull/766))
- *(gamut-avif)* record why the 4 GiB C2PA reservation refusal is Unsupported ([#756](https://github.com/visualcommons/gamut/pull/756))
- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(av1,avif)* state the AV1 decoder and the shipped AVIF encode surface ([#717](https://github.com/visualcommons/gamut/pull/717))
- fix STATUS.md drift in gamut-dsp and gamut-avif ([#703](https://github.com/visualcommons/gamut/pull/703))
- *(avif)* read backend sequence headers through gamut-av1's parser ([#693](https://github.com/visualcommons/gamut/pull/693))
- *(avif)* refuse loosened 4 GiB bounds before the one allocating call
- *(avif)* reflow the 64-bit ceiling qualification
- *(avif)* qualify the 4 GiB C2PA ceiling claims as 64-bit only
- *(avif)* pin the reserved-slot minimum with literal lengths
- *(avif)* say with_c2pa applies no minimum to a supplied store
- *(avif)* state the container writer's 4 GiB C2PA refusal
- *(avif)* ask for the store's room instead of adding it in
- *(avif)* say the encoder writes only box_purpose manifest
- *(avif)* share the dav1d bridge through tests/common
- *(avif)* write the reserved C2PA slot's zeros once
- *(avif)* name the C2PA read type for the slot it reports
- *(avif)* key the C2PA locator fixture on the box type, not the body
- *(avif)* record the C2PA carriage in STATUS and README
- *(avif)* append the C2PA uuid box with push_top_level_box
- *(avif)* keep the C2PA remux oracle test to one failure reason
- *(avif)* libavif decodes an AVIF carrying a C2PA uuid box unchanged
- *(avif)* build IsoBmffImage through its constructor
- *(avif)* close the crate's first mutation survey
- *(isobmff)* drop imports the moved tests no longer use
- *(isobmff)* share the segment walk with avif and heic
- *(avif)* separate grid cropping from tile placement
- *(avif)* pin the sequence-header chroma derivation directly
- merge feat/398-av1-high-bitdepth into feat/399-avif-16bit-inputs
- merge feat/397-avif-alpha-aux into feat/398-av1-high-bitdepth
- merge origin/master into feat/397-avif-alpha-aux
- Merge pull request #403 from visualcommons/feat/391-avif-422-profile2
- Merge pull request #402 from visualcommons/feat/390-avif-420-profile0
- *(avif)* pin each branch of the backend subsampling derivation
- Merge branch 'feat/390-avif-420-profile0' into feat/391-avif-422-profile2
- *(avif)* say precisely when with_chroma is ignored
- Merge branch 'feat/390-avif-420-profile0' into feat/391-avif-422-profile2
- Merge remote-tracking branch 'origin/master' into feat/390-avif-420-profile0
- *(color)* take the coded depth from the matrix, not beside it
- Merge remote-tracking branch 'origin/master' into feat/259-avif-decoder
- *(avif)* record the 10/12-bit input surface
- *(avif)* check the 10/12-bit inputs against libavif and dav1d
- *(av1)* record the high-bit-depth sample path
- *(avif)* kill the mutants the alpha slice pulled into the diff
- *(avif)* record the alpha and grayscale inputs in the status ledger
- *(avif)* check the alpha and grayscale surface against libavif
- merge feat/390-avif-420-profile0 into feat/391-avif-422-profile2
- close the remaining chroma mutation gaps
- *(av1)* record monochrome encoding in the README and status ledger
- merge feat/390-avif-420-profile0 into feat/391-avif-422-profile2
- merge origin/master into feat/390-avif-420-profile0
- cover the chroma derivations directly, not through an encode
- *(avif)* use as_chunks in the metadata round-trip test
- *(avif)* record the colour and metadata rows as implemented
- Merge pull request #394 from visualcommons/feat/389-av1-per-plane-geometry
- derive chroma plane sizes from one shared rule
- mark the aom/dav1d submodules `update = none`
- adopt as_chunks for constant-size slice chunking
- Merge branch 'master' into feat/335-avif-ycbcr-matrix
- Merge pull request #360 from visualcommons/feat/303-high-bit-depth-presentation
- pin the blend rounding and the high-bit-depth paths mutation testing missed
- *(avif)* close the mutation gaps in the colour seam
- record the high-bit-depth presentation surface in STATUS and READMEs
- *(av1)* record CDF adaptation in STATUS and README
- *(avif)* record the YCbCr matrix surface

## [1.1.0](https://github.com/justin13888/gamut/compare/gamut-avif-v1.0.0...gamut-avif-v1.1.0) - 2026-07-20

### Added

- *(avif)* add pluggable Av1StillEncoder backends + push_backend (additive)

### Other

- *(avif)* ledger the encode backend seam and reserve the decode registry
- *(avif)* assert byte-identical default output and the backend fallback contract

## [1.0.0](https://github.com/justin13888/gamut/compare/gamut-avif-v0.3.0...gamut-avif-v1.0.0) - 2026-07-18

### Added

- *(avif)* treat unspecified matrix coefficients as bt601 on rgba
- *(avif)* add rgba presentation path with colour alpha and transforms
- *(avif)* add Av1StillDecoder seam and planar decode pipeline
- *(avif)* add byte-accounting container and role-typed image view
- *(avif)* add typed av1C parse and OBU enumeration layer
- *(isobmff)* [**breaking**] finalise the v1 still-image container surface

### Fixed

- *(avif)* follow the 2022 imir axis semantics on both surfaces

### Other

- *(avif)* record the decode surface in STATUS and references
- *(avif)* add libavif and dav1d differential conformance suite
- *(avif)* release v1.0.0
- *(avif)* finalize the v1 scope ledger and crate docs
- *(avif)* [**breaking**] future-proof the v1 public API
- *(avif)* hermetic remux round-trip via the libavif oracle
- *(avif)* note the container rows are ready in gamut-isobmff v1
- *(av1)* vendor libaom as the definitive AV1 reference oracle
- *(avif)* assert the quality precondition in the roundtrip helper
- *(avif)* define AvifEncoder constructors before its default
- *(avif)* finalize v1 documentation
- *(avif)* assert container field contents and trim redundant tests
- *(avif)* [**breaking**] type the orientation API
- *(avif)* [**breaking**] replace raw qindex with a 0..=100 quality knob
- *(avif)* build the container via gamut_isobmff::write
- add Divan benchmark harnesses for codec and primitive crates

## [0.3.0](https://github.com/justin13888/gamut/compare/gamut-avif-v0.2.0...gamut-avif-v0.3.0) - 2026-06-12

### Added

- [**breaking**] migrate AVIF and WebP to typed EncodeImage/DecodeImage, drop weakly-typed methods
- *(avif)* irot/imir display-orientation transforms
- *(av1)* superres — horizontal upscaling (§7.16) with loop restoration after upscale
- *(av1)* loop restoration — luma Wiener filter (§7.17)
- *(av1)* multi-tile (two uniform tile columns) + tile-group framing
- *(av1)* rectangular partitions (PARTITION_HORZ/VERT) + rect transforms
- *(av1)* TX_64X64 transforms + 64×64 PARTITION_NONE blocks
- *(av1)* segmentation with per-segment alternate quantizers (SEG_LVL_ALT_Q)
- *(av1)* luma palette mode (selection + colors + wavefront index map)
- *(av1)* enable allow_screen_content_tools + palette_mode_info signaling
- *(av1)* per-superblock delta-LF (loop-filter-level delta) [lossy-intra delta-lf]
- *(av1)* block-level skip (skip = 1) for lossy intra [lossy-intra skip]
- *(av1)* per-superblock delta-Q (TX_MODE_SELECT frame) [lossy-intra P10]
- *(av1)* variable transform size (TX_MODE_SELECT) for lossy intra [lossy-intra P9]
- *(av1)* 32×32 transform blocks (TX_32X32) for lossy intra [lossy-intra P7e]
- *(av1)* 16×16 transform blocks (TX_16X16) for lossy intra [lossy-intra P7d]
- *(av1)* complete the 8×8 luma intra mode surface [lossy-intra P7c]
- *(av1)* 8×8 transform blocks (TX_8X8) for lossy intra [lossy-intra P7b]
- *(av1)* chroma-from-luma (CfL) intra prediction [lossy-intra P14]
- *(av1)* recursive filter-intra prediction [lossy-intra P13]
- *(avif)* expose lossy encoding through the AVIF container

### Other

- *(av1)* [**breaking**] widen reconstruction to u16 for high-bit-depth support
- *(av1)* reconcile STATUS.md with shipped lossy-intra surface
- Merge pull request #49 from justin13888/feat/av1-lossy-p19-cdef
- Merge branch 'master' into feat/av1-lossy-p18-deblock
- vendor dav1d/libavif as submodule FFI oracles for decoder cross-checks
- clarify av1 codec vs avif format distinction
- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate
