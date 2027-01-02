# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.6.1](https://github.com/visualcommons/gamut/compare/gamut-av1-v0.6.0...gamut-av1-v0.6.1) - 2027-01-02

### Added

- *(gamut-av1)* make variance delta-q the lossy default ([#1430](https://github.com/visualcommons/gamut/pull/1430))
- *(gamut-av1)* sharper deblocking by default and every partition at Thorough ([#1411](https://github.com/visualcommons/gamut/pull/1411))
- *(gamut-av1)* tune the lossy quantisation on photographs ([#1400](https://github.com/visualcommons/gamut/pull/1400))

### Other

- run the affected crates' tests on pull requests ([#1536](https://github.com/visualcommons/gamut/pull/1536))
- *(gamut-av1)* remove duplicate and oversized encodes from the oracle suites ([#1526](https://github.com/visualcommons/gamut/pull/1526))
- cut every crate manifest's comments to one or two lines
- read back the options that no test would have missed ([#1510](https://github.com/visualcommons/gamut/pull/1510))
- *(gamut-av1)* name the libaom cpu-used each effort preset compares with ([#1485](https://github.com/visualcommons/gamut/pull/1485))
- *(gamut-av1)* sweep the rate-distortion multiplier per effort preset ([#1467](https://github.com/visualcommons/gamut/pull/1467))
- *(gamut-av1)* survey the decoder's tile and predictor mutants

## [0.6.0](https://github.com/visualcommons/gamut/compare/gamut-av1-v0.5.0...gamut-av1-v0.6.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-av1)* decode quantizer matrices
- *(gamut-avif)* decode with gamut-av1 when no backend is pushed
- *(gamut-av1)* decode loop restoration and superres
- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-av1)* decode 10/12-bit, 4:2:2 and monochrome stills with Av1Decoder::decode16
- *(gamut-av1)* decode 128x128 superblocks, segmentation, delta_lf and lossless stills
- *(gamut-av1)* decode the full intra tool set (TX_SET_INTRA_1, filter intra, palette)
- *(gamut-av1)* decode stills with deblocking and CDEF on
- *(gamut-av1)* reconstruct 8-bit 4:2:0 and 4:4:4 intra stills with the in-loop filters off
- *(gamut-core)* [**breaking**] one DecodeLimits for every decoder, defaulting to libavif's dimension and pixel caps
- *(gamut-av1)* [**breaking**] default to one tile like libaom and add Av1Color primaries/transfer setters
- *(gamut-av1)* report each OBU's size-field flag and raw span ([#1177](https://github.com/visualcommons/gamut/pull/1177))

### Fixed

- *(gamut-av1)* gate decoder-only items on `decode` and lint the encode-only build
- *(gamut-av1)* bound every decoded plane and record the pixel path's security verdicts
- *(gamut-av1)* stop overrun tiles, bound the padded frame, and record coefficient-layer security verdicts
- *(gamut-av1)* audit the AV1 decoder against the #311 checklist
- iterate slices in needless_range_loop loops flagged by Clippy 1.100 ([#1170](https://github.com/visualcommons/gamut/pull/1170))
- *(gamut-av1)* code every lossy block at the frame quantizer and loop-filter level ([#1045](https://github.com/visualcommons/gamut/pull/1045))

### Other

- correct three out-of-date source comments
- *(gamut-av1)* hold Wiener, switchable and superres decode to libaom stills
- *(gamut-av1)* share one set of intra predictors between encoder and decoder
- *(gamut-av1)* pin palette neighbour state at tile edges with a 2x2-tile fixture
- *(gamut-av1)* assert two restored units on the superres Wiener stills
- *(rd-harness)* add the shared rate-distortion toolkit and measure preset_rd and experiment_29 through it
- *(gamut-av1)* read lossy-encode decisions from one EncodePolicy
- [**breaking**] unify color spelling, with_* setters and explicit enum repr
- *(gamut-av1)* finish the whole-crate mutation survey (shards 3/8-7/8) ([#1200](https://github.com/visualcommons/gamut/pull/1200))
- *(gamut-av1)* whole-crate mutation survey and survivor resolution ([#1198](https://github.com/visualcommons/gamut/pull/1198))
- *(gamut-avif)* [**breaking**] AV1 binding over gamut-heif with an AvifDecoder ([#1174](https://github.com/visualcommons/gamut/pull/1174))
- *(gamut-av1)* split tile, cdf, encoder and header modules by concern ([#1152](https://github.com/visualcommons/gamut/pull/1152))
- *(gamut-av1)* [**breaking**] one config-driven still encode per depth and a typed header surface ([#1147](https://github.com/visualcommons/gamut/pull/1147))
- *(gamut-color)* [**breaking**] type ChromaSubsampling::factors as Dimensions ([#1145](https://github.com/visualcommons/gamut/pull/1145))
- *(gamut-bitstream)* [**breaking**] mirrored reader/writer verbs and named Huffman types ([#1141](https://github.com/visualcommons/gamut/pull/1141))
- *(gamut-color)* [**breaking**] one chroma/CICP vocabulary, kernels to gamut-dsp, Color spelling ([#1135](https://github.com/visualcommons/gamut/pull/1135))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(gamut-av1)* mutation survey of tile.rs shard 7/8, and its palette-mark survivors ([#933](https://github.com/visualcommons/gamut/pull/933))
- *(gamut-av1)* mutation survey of tile.rs shard 6/8, and its survivors ([#932](https://github.com/visualcommons/gamut/pull/932))
- *(gamut-av1)* mutation survey of tile.rs shard 5/8, and its survivors and TIMEOUT ([#931](https://github.com/visualcommons/gamut/pull/931))
- *(gamut-av1)* mutation survey of tile.rs shard 4/8, and its survivors ([#930](https://github.com/visualcommons/gamut/pull/930))
- *(gamut-av1)* mutation survey of tile.rs shard 3/8, and its survivors ([#929](https://github.com/visualcommons/gamut/pull/929))
- *(gamut-av1)* mutation survey of tile.rs shard 2/8, and its four survivors ([#928](https://github.com/visualcommons/gamut/pull/928))
- *(gamut-av1)* mutation survey of tile.rs shard 1/8, and its survivors and TIMEOUTs ([#927](https://github.com/visualcommons/gamut/pull/927))
- *(gamut-av1)* mutation survey of tile.rs shard 0/8, and its seven survivors ([#926](https://github.com/visualcommons/gamut/pull/926))
- *(gamut-av1)* mutation survey of decode/header.rs shard 0/2, and its survivor and TIMEOUT ([#925](https://github.com/visualcommons/gamut/pull/925))
- *(gamut-av1)* mutation survey of decode/ and the filter.rs tail, and its 26 survivors ([#913](https://github.com/visualcommons/gamut/pull/913))
- *(gamut-av1)* mutation survey of headers, transform, geom and quant, and its two loop TIMEOUTs ([#912](https://github.com/visualcommons/gamut/pull/912))
- *(gamut-av1)* partial mutation survey and its six loop TIMEOUTs ([#909](https://github.com/visualcommons/gamut/pull/909))

### Added

- *(gamut-av1)* `Av1Color::with_primaries` and `Av1Color::with_transfer`, completing the `const`
  setters beside `with_matrix` and `with_range` (issue #1227).

### Changed

- *(gamut-av1)* [**breaking**] **output-changing for default encodes:** `Tiling::DEFAULT` (and so
  `Tiling::default()` and `Av1EncodeConfig::new`) is now `Tiling::SINGLE`, one tile, matching
  libaom's `tile_columns`/`tile_rows` and libavif's `tileColsLog2`/`tileRowsLog2` defaults. It was
  `Tiling::new(1, 0)`, two tile columns once the frame was at least two superblocks wide, so every
  default encode of a frame wider than 64 samples (bar widths 65–71 and 129–135, which already
  coded one tile) changes its bytes. A default config now codes with one
  tile-coding thread whatever `threads` says; ask for `Tiling::new(1, 0)` to keep the previous
  layout and its bytes (issue #1227).

## [0.5.0](https://github.com/visualcommons/gamut/compare/gamut-av1-v0.4.1...gamut-av1-v0.5.0) - 2026-10-12

### Added

- *(gamut-av1)* [**breaking**] default Speed to Balanced and record the loop-filter search cost ([#807](https://github.com/visualcommons/gamut/pull/807))
- *(av1)* configurable tile layout and tile-parallel encode ([#722](https://github.com/visualcommons/gamut/pull/722))
- *(av1)* Speed presets that prune the intra mode-decision search ([#690](https://github.com/visualcommons/gamut/pull/690))
- *(avif)* typed AV1 sequence header per item, colour from it when colr is absent ([#679](https://github.com/visualcommons/gamut/pull/679))
- *(av1)* encode 10- and 12-bit samples
- *(av1)* encode monochrome still pictures
- *(avif)* complete the 4:2:2 coding path
- *(avif)* [**breaking**] default lossy output to 4:2:0 and expose the chroma format
- *(av1)* encode 4:2:0 chroma
- *(av1)* parse OBUs and the AV1 sequence and frame headers
- *(av1)* add the 32-coefficient eob CDF and complete Max_Tx_Size_Rect
- *(av1)* [**breaking**] give every coded plane its own sample geometry
- *(av1)* adapt CDFs while coding tiles
- *(avif)* code the lossy path in YCbCr
- *(av1)* parameterise the still encoder's colour signalling
- *(core)* add structured error diagnostics

### Fixed

- *(av1)* name monochrome when the decoder refuses a monochrome stream
- *(av1)* check every OBU's trailing bits against its declared size
- *(av1)* close two conformance gaps the subsampled path opened
- *(av1)* step the deblock neighbour by the plane's subsampling

### Other

- *(av1)* hold the preset rate-distortion ladder to qindex 240 ([#796](https://github.com/visualcommons/gamut/pull/796))
- *(av1)* choose the in-loop filters against the source ([#793](https://github.com/visualcommons/gamut/pull/793))
- *(av1)* decide partitions and transform depth by rate-distortion trial ([#783](https://github.com/visualcommons/gamut/pull/783))
- *(av1)* rank intra mode decisions by rate-distortion cost ([#763](https://github.com/visualcommons/gamut/pull/763))
- gate rustdoc warnings and compile README code blocks as doctests ([#713](https://github.com/visualcommons/gamut/pull/713))
- *(av1,avif)* state the AV1 decoder and the shipped AVIF encode surface ([#717](https://github.com/visualcommons/gamut/pull/717))
- *(av1)* separate CDF adaptation from context independence
- merge feat/397-avif-alpha-aux into feat/398-av1-high-bitdepth
- Merge pull request #403 from visualcommons/feat/391-avif-422-profile2
- Merge pull request #402 from visualcommons/feat/390-avif-420-profile0
- *(av1)* kill the mutants the header layer pulled into the diff
- *(av1)* pin the vertical-split decision where it is observable
- Merge branch 'feat/390-avif-420-profile0' into feat/391-avif-422-profile2
- *(av1)* drop the surface entries this slice implements
- Merge remote-tracking branch 'origin/master' into feat/390-avif-420-profile0
- *(av1)* correct the sequence-header docs for the 10/12-bit profiles
- *(av1)* supply the monochrome flag at the header parse call sites
- Merge remote-tracking branch 'origin/master' into feat/259-avif-decoder
- *(av1)* kill the mutants the high-bit-depth slice pulled into the diff
- *(av1)* record the high-bit-depth sample path
- *(av1)* check the 10- and 12-bit path against libaom and dav1d
- merge feat/390-avif-420-profile0 into feat/391-avif-422-profile2
- *(av1)* shape the CfL selection so its conditions are testable
- *(av1)* kill the surviving tile-spacing and lr_params mutants
- merge feat/390-avif-420-profile0 into feat/391-avif-422-profile2
- make the last three chroma mutants observable
- merge feat/390-avif-420-profile0 into feat/391-avif-422-profile2
- close the remaining chroma mutation gaps
- *(av1)* kill the mutants the monochrome slice pulled into the diff
- *(av1)* record monochrome encoding in the README and status ledger
- *(av1)* cover the header syntax the encoders never emit
- cover the chroma derivations directly, not through an encode
- *(av1)* check the decoder's header layer against libaom
- *(av1)* code the residual, contexts and CfL per plane
- Merge pull request #394 from visualcommons/feat/389-av1-per-plane-geometry
- *(av1)* kill the mutants the geometry refactor pulled into the diff
- mark the aom/dav1d submodules `update = none`
- Merge branch 'master' into feat/335-avif-ycbcr-matrix
- *(av1)* record CDF adaptation in STATUS and README
- *(avif)* record the YCbCr matrix surface

## [0.4.1](https://github.com/justin13888/gamut/compare/gamut-av1-v0.4.0...gamut-av1-v0.4.1) - 2026-07-20

### Other

- updated the following local packages: gamut-core, gamut-color, gamut-bitstream

## [0.4.0](https://github.com/justin13888/gamut/compare/gamut-av1-v0.3.0...gamut-av1-v0.4.0) - 2026-07-18

### Other

- *(dsp)* [**breaking**] namespace the surface into av1, math, and mulaw spec-family modules
- *(tooling)* finish just/lefthook references left from the migration
- apply nightly rustfmt import grouping across the workspace
- *(av1)* vendor libaom as the definitive AV1 reference oracle
- Merge branch 'master' into test/mutants-av1
- *(av1)* close mutation gaps in tile.rs (block coding + entropy)
- *(av1)* close mutation gaps in filter.rs (in-loop filters)
- *(av1)* close mutation gaps in quant, transform, headers, encoder, cdf

## [0.3.0](https://github.com/justin13888/gamut/compare/gamut-av1-v0.2.0...gamut-av1-v0.3.0) - 2026-06-12

### Added

- *(av1)* [**breaking**] type ReconImage.bit_depth as BitDepth; add Planar8 view ctor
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
- *(av1)* complete directional intra modes (D45/D67/D203) [lossy-intra P12b]
- *(av1)* directional intra modes V/H/D135/D113/D157 [lossy-intra P12a]
- *(av1)* non-directional luma intra modes (PAETH/SMOOTH) [lossy-intra P11]
- *(av1)* per-block transform-type selection from TX_SET_INTRA_2
- *(av1)* extend lossy quantizer range to all four CDF contexts
- *(av1)* lossy intra reconstruction pivot (DCT + quant), bit-exact
- *(av1)* add 2-D transform assembly (inverse + forward)
- *(av1)* add quantizer tables, dequant, and encoder quantizer

### Fixed

- *(av1)* force-split partition blocks that extend past the frame edge

### Other

- *(av1)* [**breaking**] widen reconstruction to u16 for high-bit-depth support
- *(av1)* reconcile STATUS.md with shipped lossy-intra surface
- *(av1)* use shared dsp/color scalar primitives
- Merge pull request #49 from justin13888/feat/av1-lossy-p19-cdef
- Merge branch 'master' into feat/av1-lossy-p18-deblock
- vendor dav1d/libavif as submodule FFI oracles for decoder cross-checks
- clarify av1 codec vs avif format distinction
- Merge pull request #20 from justin13888/docs/crate-readmes
- add structurally consistent README to every crate
