# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0](https://github.com/visualcommons/gamut/compare/gamut-png-v1.0.0...gamut-png-v2.0.0) - 2027-01-02

### Added

- *(gamut-png)* convert gamut_core::Cicp to and from PNG's Cicp ([#1509](https://github.com/visualcommons/gamut/pull/1509))

### Fixed

- [**breaking**] raise the crates that expose gamut-exif or gamut-jxl types ([#1552](https://github.com/visualcommons/gamut/pull/1552))

### Other

- run the affected crates' tests on pull requests ([#1536](https://github.com/visualcommons/gamut/pull/1536))
- trim repeated encodes in the webp, png and avif slow suites ([#1528](https://github.com/visualcommons/gamut/pull/1528))
- cut every crate manifest's comments to one or two lines
- read back the options that no test would have missed ([#1510](https://github.com/visualcommons/gamut/pull/1510))
- correct stale docs and comments, and remove small leftovers ([#1415](https://github.com/visualcommons/gamut/pull/1415))
- *(gamut-png)* race a palette that loses the raw estimate ([#1410](https://github.com/visualcommons/gamut/pull/1410))
- *(gamut-png)* race a palette against a colour key ([#1407](https://github.com/visualcommons/gamut/pull/1407))
- *(deps)* update quick-xml to 0.43, md-5 to 0.11 and miniz_oxide to 0.9
- *(png)* re-measure the concurrent brute-force trials with eight candidates
- correct stale riff, isobmff and color STATUS rows and move the PNG bench re-run to #1363

## [1.0.0](https://github.com/visualcommons/gamut/compare/gamut-png-v0.1.0...gamut-png-v1.0.0) - 2026-12-25

### Added

- [**breaking**] finalize the codec public APIs and release six crates at 1.0.0
- *(gamut-core)* add DecodeLimits::admits_bytes and migrate decoders' byte-budget checks onto it
- *(gamut-core)* [**breaking**] one DecodeLimits for every decoder, defaulting to libavif's dimension and pixel caps
- *(gamut-png)* read and write the mDCV and cLLI HDR chunks
- *(gamut-codec-abi)* [**breaking**] accept a struct_size prefix and carry CICP on ImageDesc
- *(gamut-png)* opt-in modified-Zeng reorder of a caller-supplied palette ([#901](https://github.com/visualcommons/gamut/pull/901))
- *(gamut-png)* measure the #480 filter-selection techniques and ship the winner ([#893](https://github.com/visualcommons/gamut/pull/893))
- *(gamut-metadata)* [**breaking**] wire the facade into png, webp, avif and tiff ([#866](https://github.com/visualcommons/gamut/pull/866))
- *(libpng-oracle)* read back metadata chunks so preservation is oracle-tested ([#845](https://github.com/visualcommons/gamut/pull/845))
- *(gamut-png)* surface sBIT/bKGD/pHYs/tIME on the read side and carry them in with_metadata ([#833](https://github.com/visualcommons/gamut/pull/833))
- *(cli)* report a PNG's C2PA manifest store in gamut inspect ([#784](https://github.com/visualcommons/gamut/pull/784))
- *(png)* compose the encoder's size and time knobs into a preset
- *(png)* let a caller set the IDAT optimal-parse limit
- *(png)* clean a caller-supplied palette before writing it
- *(png)* preserve metadata across a re-encode, and refuse the chunk pairs the spec forbids
- *(png)* fill a reserved C2PA store in place
- *(png)* name the inflation-ratio refusal apart from the byte budget
- *(png)* carry the C2PA manifest store in the caBX chunk
- *(png)* seal FilterStrategy, and clear only the bigram words a row dirtied
- *(png)* bound the deconstruct walk and name what it actually read
- *(png)* clean invisible colour on the 16-bit paths too
- *(png)* entropy and bigram filter heuristics
- *(png)* order the palette, and close the colour-key mutation gaps
- *(png)* reduce binary alpha to a tRNS colour key
- *(cli)* inspect PNG byte accounting
- *(png)* opt-in cleanup of invisible pixel colour
- *(png)* account every byte of a PNG with deconstruct
- *(gamut-png)* read metadata without decoding pixels
- *(png)* extend lossless auto-reduce to grey and 16-bit inputs
- *(png)* route typed presentation through gamut-core convert
- *(png)* plumb DEFLATE effort through PngEncoder::with_effort
- *(core)* add structured error diagnostics

### Fixed

- *(gamut-png)* preserve a trial's panic payload past an earlier BruteForce error ([#946](https://github.com/visualcommons/gamut/pull/946))
- *(gamut-png)* hold the iCCP profile name to the keyword's §11.3.2.3 rule ([#823](https://github.com/visualcommons/gamut/pull/823))
- *(gamut-png)* compile analyze8/analyze16 only for tests and test-support ([#805](https://github.com/visualcommons/gamut/pull/805))
- *(png)* bound the top rung's optimal-parse span
- *(png)* keep the palette entry a colour-form background names
- *(png)* trim the trailing opaque alphas without a loop that can hang
- *(png)* race the input layout even where it is outside the profile's family
- *(png)* refuse a null only in a text annotation that is written
- *(png)* keep auto-reduce in the colour family the ICC profile names
- *(png)* write the iCCP profile name as Latin-1, the encoding the reader decodes
- *(png)* drop a text string's null instead of refusing the encode
- *(png)* check a C2PA reservation's length before allocating it
- *(png)* rescale bKGD when auto-reduce lowers the depth
- *(png)* reject a C2PA store past the 2^31 - 1 byte chunk limit
- *(png)* [**breaking**] carry an XMP packet's framing, and report what §11.3.3 only advises
- *(png)* [**breaking**] implement §11.3.3's text clauses and stop refusing the colour pair
- *(png)* count every ignored C2PA store, and say what is not counted
- *(png)* reject a C2PA span the chunk's own length contradicts
- *(png)* never read a caBX after IDAT as the manifest store
- *(png)* end the C2PA store walk with the datastream
- *(png)* count IHDR against the walk's chunk ceiling
- *(png)* charge the tally's probe counter per entry examined
- *(png)* keep the byte-exact encoding when cleanup ties on size
- *(png)* race the chunk-free reduction the raw estimate eliminated
- *(png)* resolve a background against the written palette's alpha and origin
- *(png)* count chunks, not segments, against max_chunks
- *(png)* bound the filter scan's inflation by the stream that claims it
- *(png)* emit bKGD and sBIT for the colour type actually written
- *(png)* race the cleaned encoding instead of assuming it wins
- *(png-cli)* say why the filter scan was skipped
- *(png)* budget the quantity the decoder budgets
- *(png)* emit a filtered row when every filter candidate ties
- *(png)* keep the palette only when it is actually smaller

### Other

- correct and consolidate the root README and the png, avif, webp and deflate documents
- *(gamut-png)* persist size_contract's encodes in an on-disk memo
- *(gamut-png)* audit the PNG decoder's limits, indexing, arithmetic and allocation sites
- *(gamut-png)* cross-check mDCV/cLLI values against libpng 1.6.46 both ways
- split exif_xmp.rs, the gamut-png oracle tests and gamut-tonemap invariants under the file-length limit
- *(gamut-png)* [**breaking**] with_level setter and non-exhaustive PngImage
- *(gamut-png)* [**breaking**] report C2PA spans as Range<u64> file offsets ([#1224](https://github.com/visualcommons/gamut/pull/1224))
- squash mutation survivors in the restructured codec crates ([#1197](https://github.com/visualcommons/gamut/pull/1197))
- *(gamut-webp)* [**breaking**] private codec internals, shared limits, metadata and backend seam ([#1164](https://github.com/visualcommons/gamut/pull/1164))
- *(gamut-jpeg)* [**breaking**] shared chroma, metadata, limits and backend seam; own lossless JPEG ([#1158](https://github.com/visualcommons/gamut/pull/1158))
- *(gamut-png)* split encoder, ancillary and decoder modules by concern ([#1159](https://github.com/visualcommons/gamut/pull/1159))
- *(gamut-png)* [**breaking**] workspace knobs, typed ancillary setters, shared registry and metadata sink ([#1155](https://github.com/visualcommons/gamut/pull/1155))
- *(gamut-metadata)* [**breaking**] one MetadataSink for encoders, transparent errors, capability to the umbrella ([#1150](https://github.com/visualcommons/gamut/pull/1150))
- *(gamut-icc)* [**breaking**] named tag table, repr'd header enums, core Cicp/Error, split builtin ([#1146](https://github.com/visualcommons/gamut/pull/1146))
- *(gamut-deflate)* [**breaking**] own the bounded inflate; Copy config ([#1143](https://github.com/visualcommons/gamut/pull/1143))
- correct per-crate prose that contradicts shipped code ([#1127](https://github.com/visualcommons/gamut/pull/1127))
- *(gamut-core)* [**breaking**] opaque Error, private Dimensions fields, shared vocabulary ([#1126](https://github.com/visualcommons/gamut/pull/1126))
- *(gamut-codec-abi)* [**breaking**] own the backend registry, codec ids and pixel-format tags ([#1125](https://github.com/visualcommons/gamut/pull/1125))
- pin bounded-inflate behaviour in png, tiff and dng ([#1120](https://github.com/visualcommons/gamut/pull/1120))
- *(c2pa)* pin the moov-then-store position and the disclaimer text ([#1118](https://github.com/visualcommons/gamut/pull/1118))
- pin backend registry fall-through, clone and poison behaviour ([#1123](https://github.com/visualcommons/gamut/pull/1123))
- bring repository-wide docs in line with the shipped code ([#1114](https://github.com/visualcommons/gamut/pull/1114))
- *(gamut-png)* re-measure the peak-RSS figures with the Best match cache ([#1002](https://github.com/visualcommons/gamut/pull/1002))
- *(gamut-deflate)* search each optimal-parse span once ([#971](https://github.com/visualcommons/gamut/pull/971))
- *(gamut-png)* stop paying Level::Best where the coverage-gate tests never needed it ([#961](https://github.com/visualcommons/gamut/pull/961))
- *(gamut-png)* carry the eight-candidate BruteForce memory figures into doc comments ([#948](https://github.com/visualcommons/gamut/pull/948))
- *(gamut-png)* re-measure BruteForce peak memory with eight candidates ([#947](https://github.com/visualcommons/gamut/pull/947))
- *(gamut-png)* race the encoder's own BRUTE_FORCE_STRATEGIES in the encode bench ([#943](https://github.com/visualcommons/gamut/pull/943))
- *(gamut-png)* run the BruteForce filter trials on scoped threads ([#848](https://github.com/visualcommons/gamut/pull/848))
- *(gamut-png)* drop intra-doc links to private analyze8_for/analyze16_for ([#939](https://github.com/visualcommons/gamut/pull/939))
- *(gamut-png)* whole-crate mutation survey, and its one survivor ([#935](https://github.com/visualcommons/gamut/pull/935))
- *(gamut-png)* correct and qualify the citations check-citations listed as KNOWN ([#889](https://github.com/visualcommons/gamut/pull/889))
- *(gamut-png)* measure modified-Zeng palette ordering (negative) ([#884](https://github.com/visualcommons/gamut/pull/884))
- *(gamut-png)* [**breaking**] fold the XMP packet into texts ([#878](https://github.com/visualcommons/gamut/pull/878))
- *(gamut-png)* measure racing an equal-raw-size runner-up (negative) ([#865](https://github.com/visualcommons/gamut/pull/865))
- *(gamut-png)* hold bKGD/sBIT to libpng's acceptance via the oracle ([#822](https://github.com/visualcommons/gamut/pull/822))
- release ([#412](https://github.com/visualcommons/gamut/pull/412))
- *(png)* bring gamut-png and gamut-deflate inside the rustdoc and README-doctest gates ([#803](https://github.com/visualcommons/gamut/pull/803))
- *(png)* adopt gamut-core's shared Segment and covers tiling primitive ([#761](https://github.com/visualcommons/gamut/pull/761))
- *(png)* pin both ends of the top rung's parse span
- *(png)* record the row the top rung's parse span costs bytes on
- *(png)* measure the parse span where it is live, and where a rung buys nothing
- *(png)* print the size table the ladder's documented command promises
- *(png)* measure what the Small to Smallest step costs time from
- *(png)* state the ordering the ladder can actually keep
- *(png)* wrap an assert the formatter reflows
- *(png)* record what each rung of the effort ladder costs and buys
- *(png)* cite tRNS and bKGD by the vendored 3rd edition's numbering
- *(png)* describe the truncate-form trim and narrow the palette cost claim
- *(png)* renumber the background unconditionally
- *(png)* say which background forms cleaning keeps, and name OPAQUE once
- *(png)* record what cleaning a caller's palette buys
- *(png)* give the trailing-opaque tRNS trim one owner
- Merge remote-tracking branch 'origin/feat/440-png-cabx' into fix/483-png-metadata-preservation
- *(png)* resolve the two intra-doc links this change broke, and name itxt_entry
- *(png)* let the notice list stay the enum's, and name both payloads a null drops
- *(png)* name the conformance clause, and stop contradicting the colour record
- *(png)* cite the sections the vendored spec actually numbers
- *(png)* say whose job the colour-chunk ranking is
- *(png)* pin both readings of an XMP chunk's iTXt framing
- *(png)* correct what preservation carries and what it only reports
- *(png)* give the C2PA store-location rule one owner
- Merge remote-tracking branch 'origin/feat/224-png-encoder-efficiency' into feat/440-png-cabx
- *(png)* cite §11.3 chunk clauses by the vendored 3rd edition's numbering
- *(png)* align C2PA read rule, fill step and counts with the code
- *(png)* format the missing-IEND accounting test
- *(png)* pin is_intact's IEND conjunct with a clean-EOF datastream
- *(png)* point the colour-key race tests at reduce::Reductions
- *(png)* state the tie order's reason as the module doc does, and match the README range to the table
- *(png)* pin what end_carry separates and what a dropped payload is called
- *(png)* record the clauses metadata preservation implements
- *(png)* pin Latin-1 text, the refused chunk pairs, and what a re-encode carries
- *(png)* read the C2PA chunk header as bytes, not offsets
- *(png)* pin the exact fit in the C2PA fill's bounds check
- *(png)* separate C2PA carriage from what a decode admits
- *(png)* name what a metadata walk returns
- Merge remote-tracking branch 'origin/feat/224-png-encoder-efficiency' into feat/440-png-cabx
- *(png)* state the tie-break rule once, without appealing to encode order
- *(png)* say what moving the chunk ceiling into push actually fixed
- Merge remote-tracking branch 'origin/feat/224-png-encoder-efficiency' into feat/440-png-cabx
- *(png)* rustfmt the chunk-ceiling closure and its boundary test
- *(png)* shrink the distinct-type fixture to the count it needs
- *(png)* qualify the bKGD/sBIT contract by axis and state what a bomb still costs
- *(png)* count the tally's lookup probes instead of trusting its shape
- *(png)* a grey sBIT needs all three channels to agree, not two
- *(png)* [**breaking**] record FilterStrategy as non-exhaustive
- *(png)* record what the races cost and how the chunks follow them
- *(png)* pin the chunk tally's constant-time lookup structurally
- *(png)* kill the five mutants the new walk code left alive
- *(png)* correct the cost model and the size claim against the encoder
- *(png)* pin the greyscale colour key the race declines
- *(png)* drop a palette sort key that cannot change the order
- *(png)* pin the walk's ceilings, its saturation and the unread verdict
- *(png)* pin the cleanup tie-break and the entropy weighting
- merge origin/master into feat/224-png-encoder-efficiency
- *(png)* drop a stray blank line in the size contract
- *(png)* say which efficiency tables are gated and which only report
- *(png)* derive every size budget from its measurement
- *(png)* delete choose_min_sum_abs
- *(png)* re-pin sub-byte indexed auto-reduce
- *(png)* pin the size race a colour key can lose
- *(png)* cover the greyscale colour key
- settle the counter rule, the png authority row and two counts
- *(png)* index the chunk tally by type
- *(png)* separate palette ordering from discovery order
- *(png)* make the colour-key arms total instead of unreachable
- *(png)* read the bigram index as one big-endian pair
- *(png)* pin the tRNS overhead term with a translucent palette
- Merge pull request #486 from visualcommons/chore/110-survey-tier1-rest
- *(png)* close the remaining survivors of the first survey
- *(png)* pin the encoding analyze8 chooses, not just that it reduces
- *(png)* refresh the efficiency tables after palette ordering
- *(png)* record the colour key in the axis scorecard
- *(png)* close the mutation gaps in the new efficiency code
- record the gamut-png efficiency baseline and the benchmarking convention
- *(png)* accelerate CRC-32 and the scanline filter loops
- *(png)* pin the output size against libpng at maximum compression
- *(png)* benchmark encode size, bpp and per-stage throughput
- *(png)* expose the encoder stages behind test-support
- deny unsafe in the hot-path crates instead of forbidding it
- *(png)* pin each auto-reduce claim separately
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/268-pixel-conversion
- close the mutation-testing gaps in the conversion paths
- *(png)* close the mutation gaps in the reduce/decoder extension

### Added

- *(gamut-png)* read and write the PNG 3rd edition `mDCV` and `cLLI` HDR chunks
  ([#1244](https://github.com/visualcommons/gamut/issues/1244)): `PngMetadata::mastering_display`
  (`gamut_core::MasteringDisplay`, re-exported) and `PngMetadata::content_light_level`
  (`ContentLightLevelInfo`, in the chunk's 0.0001 cd/m² units, with an exact conversion from
  `gamut_core::ContentLightLevel`); `PngEncoder::with_mastering_display` and
  `with_content_light_level` write them before `PLTE`, and `with_png_metadata` carries them.

## [0.2.0](https://github.com/visualcommons/gamut/compare/gamut-png-v0.1.0...gamut-png-v0.2.0) - 2026-10-12

### Added

- *(cli)* report a PNG's C2PA manifest store in gamut inspect ([#784](https://github.com/visualcommons/gamut/pull/784))
- *(png)* compose the encoder's size and time knobs into a preset
- *(png)* let a caller set the IDAT optimal-parse limit
- *(png)* clean a caller-supplied palette before writing it
- *(png)* preserve metadata across a re-encode, and refuse the chunk pairs the spec forbids
- *(png)* fill a reserved C2PA store in place
- *(png)* name the inflation-ratio refusal apart from the byte budget
- *(png)* carry the C2PA manifest store in the caBX chunk
- *(png)* seal FilterStrategy, and clear only the bigram words a row dirtied
- *(png)* bound the deconstruct walk and name what it actually read
- *(png)* clean invisible colour on the 16-bit paths too
- *(png)* entropy and bigram filter heuristics
- *(png)* order the palette, and close the colour-key mutation gaps
- *(png)* reduce binary alpha to a tRNS colour key
- *(cli)* inspect PNG byte accounting
- *(png)* opt-in cleanup of invisible pixel colour
- *(png)* account every byte of a PNG with deconstruct
- *(gamut-png)* read metadata without decoding pixels
- *(png)* extend lossless auto-reduce to grey and 16-bit inputs
- *(png)* route typed presentation through gamut-core convert
- *(png)* plumb DEFLATE effort through PngEncoder::with_effort
- *(core)* add structured error diagnostics

### Fixed

- *(gamut-png)* compile analyze8/analyze16 only for tests and test-support ([#805](https://github.com/visualcommons/gamut/pull/805))
- *(png)* bound the top rung's optimal-parse span
- *(png)* keep the palette entry a colour-form background names
- *(png)* trim the trailing opaque alphas without a loop that can hang
- *(png)* race the input layout even where it is outside the profile's family
- *(png)* refuse a null only in a text annotation that is written
- *(png)* keep auto-reduce in the colour family the ICC profile names
- *(png)* write the iCCP profile name as Latin-1, the encoding the reader decodes
- *(png)* drop a text string's null instead of refusing the encode
- *(png)* check a C2PA reservation's length before allocating it
- *(png)* rescale bKGD when auto-reduce lowers the depth
- *(png)* reject a C2PA store past the 2^31 - 1 byte chunk limit
- *(png)* [**breaking**] carry an XMP packet's framing, and report what §11.3.3 only advises
- *(png)* [**breaking**] implement §11.3.3's text clauses and stop refusing the colour pair
- *(png)* count every ignored C2PA store, and say what is not counted
- *(png)* reject a C2PA span the chunk's own length contradicts
- *(png)* never read a caBX after IDAT as the manifest store
- *(png)* end the C2PA store walk with the datastream
- *(png)* count IHDR against the walk's chunk ceiling
- *(png)* charge the tally's probe counter per entry examined
- *(png)* keep the byte-exact encoding when cleanup ties on size
- *(png)* race the chunk-free reduction the raw estimate eliminated
- *(png)* resolve a background against the written palette's alpha and origin
- *(png)* count chunks, not segments, against max_chunks
- *(png)* bound the filter scan's inflation by the stream that claims it
- *(png)* emit bKGD and sBIT for the colour type actually written
- *(png)* race the cleaned encoding instead of assuming it wins
- *(png-cli)* say why the filter scan was skipped
- *(png)* budget the quantity the decoder budgets
- *(png)* emit a filtered row when every filter candidate ties
- *(png)* keep the palette only when it is actually smaller

### Other

- *(png)* bring gamut-png and gamut-deflate inside the rustdoc and README-doctest gates ([#803](https://github.com/visualcommons/gamut/pull/803))
- *(png)* adopt gamut-core's shared Segment and covers tiling primitive ([#761](https://github.com/visualcommons/gamut/pull/761))
- *(png)* pin both ends of the top rung's parse span
- *(png)* record the row the top rung's parse span costs bytes on
- *(png)* measure the parse span where it is live, and where a rung buys nothing
- *(png)* print the size table the ladder's documented command promises
- *(png)* measure what the Small to Smallest step costs time from
- *(png)* state the ordering the ladder can actually keep
- *(png)* wrap an assert the formatter reflows
- *(png)* record what each rung of the effort ladder costs and buys
- *(png)* cite tRNS and bKGD by the vendored 3rd edition's numbering
- *(png)* describe the truncate-form trim and narrow the palette cost claim
- *(png)* renumber the background unconditionally
- *(png)* say which background forms cleaning keeps, and name OPAQUE once
- *(png)* record what cleaning a caller's palette buys
- *(png)* give the trailing-opaque tRNS trim one owner
- Merge remote-tracking branch 'origin/feat/440-png-cabx' into fix/483-png-metadata-preservation
- *(png)* resolve the two intra-doc links this change broke, and name itxt_entry
- *(png)* let the notice list stay the enum's, and name both payloads a null drops
- *(png)* name the conformance clause, and stop contradicting the colour record
- *(png)* cite the sections the vendored spec actually numbers
- *(png)* say whose job the colour-chunk ranking is
- *(png)* pin both readings of an XMP chunk's iTXt framing
- *(png)* correct what preservation carries and what it only reports
- *(png)* give the C2PA store-location rule one owner
- Merge remote-tracking branch 'origin/feat/224-png-encoder-efficiency' into feat/440-png-cabx
- *(png)* cite §11.3 chunk clauses by the vendored 3rd edition's numbering
- *(png)* align C2PA read rule, fill step and counts with the code
- *(png)* format the missing-IEND accounting test
- *(png)* pin is_intact's IEND conjunct with a clean-EOF datastream
- *(png)* point the colour-key race tests at reduce::Reductions
- *(png)* state the tie order's reason as the module doc does, and match the README range to the table
- *(png)* pin what end_carry separates and what a dropped payload is called
- *(png)* record the clauses metadata preservation implements
- *(png)* pin Latin-1 text, the refused chunk pairs, and what a re-encode carries
- *(png)* read the C2PA chunk header as bytes, not offsets
- *(png)* pin the exact fit in the C2PA fill's bounds check
- *(png)* separate C2PA carriage from what a decode admits
- *(png)* name what a metadata walk returns
- Merge remote-tracking branch 'origin/feat/224-png-encoder-efficiency' into feat/440-png-cabx
- *(png)* state the tie-break rule once, without appealing to encode order
- *(png)* say what moving the chunk ceiling into push actually fixed
- Merge remote-tracking branch 'origin/feat/224-png-encoder-efficiency' into feat/440-png-cabx
- *(png)* rustfmt the chunk-ceiling closure and its boundary test
- *(png)* shrink the distinct-type fixture to the count it needs
- *(png)* qualify the bKGD/sBIT contract by axis and state what a bomb still costs
- *(png)* count the tally's lookup probes instead of trusting its shape
- *(png)* a grey sBIT needs all three channels to agree, not two
- *(png)* [**breaking**] record FilterStrategy as non-exhaustive
- *(png)* record what the races cost and how the chunks follow them
- *(png)* pin the chunk tally's constant-time lookup structurally
- *(png)* kill the five mutants the new walk code left alive
- *(png)* correct the cost model and the size claim against the encoder
- *(png)* pin the greyscale colour key the race declines
- *(png)* drop a palette sort key that cannot change the order
- *(png)* pin the walk's ceilings, its saturation and the unread verdict
- *(png)* pin the cleanup tie-break and the entropy weighting
- merge origin/master into feat/224-png-encoder-efficiency
- *(png)* drop a stray blank line in the size contract
- *(png)* say which efficiency tables are gated and which only report
- *(png)* derive every size budget from its measurement
- *(png)* delete choose_min_sum_abs
- *(png)* re-pin sub-byte indexed auto-reduce
- *(png)* pin the size race a colour key can lose
- *(png)* cover the greyscale colour key
- settle the counter rule, the png authority row and two counts
- *(png)* index the chunk tally by type
- *(png)* separate palette ordering from discovery order
- *(png)* make the colour-key arms total instead of unreachable
- *(png)* read the bigram index as one big-endian pair
- *(png)* pin the tRNS overhead term with a translucent palette
- Merge pull request #486 from visualcommons/chore/110-survey-tier1-rest
- *(png)* close the remaining survivors of the first survey
- *(png)* pin the encoding analyze8 chooses, not just that it reduces
- *(png)* refresh the efficiency tables after palette ordering
- *(png)* record the colour key in the axis scorecard
- *(png)* close the mutation gaps in the new efficiency code
- record the gamut-png efficiency baseline and the benchmarking convention
- *(png)* accelerate CRC-32 and the scanline filter loops
- *(png)* pin the output size against libpng at maximum compression
- *(png)* benchmark encode size, bpp and per-stage throughput
- *(png)* expose the encoder stages behind test-support
- deny unsafe in the hot-path crates instead of forbidding it
- *(png)* pin each auto-reduce claim separately
- adopt as_chunks for constant-size slice chunking
- merge origin/master into feat/268-pixel-conversion
- close the mutation-testing gaps in the conversion paths
- *(png)* close the mutation gaps in the reduce/decoder extension

## [0.1.0](https://github.com/justin13888/gamut/releases/tag/gamut-png-v0.1.0) - 2026-07-18

### Added

- *(png)* ancillary raw-payload exposure via a rich decode entry point
- *(png)* Adam7 de-interlacing
- *(png)* palette, tRNS, and indexed decode
- *(png)* scanline defilter and raw-sample decode for non-interlaced images
- *(png)* chunk-stream parser and IHDR validation
- *(png)* wire PNG into the umbrella crate and the CLI
- *(png)* add lossless reductions and brute-force filter selection
- *(png)* embed EXIF, ICC profiles, and XMP metadata
- *(png)* add standard ancillary chunks (colour, physical, timing, text)
- *(png)* add sub-byte bit depths (1-bit bilevel, 1/2/4-bit indexed)
- *(png)* add indexed colour with PLTE and palette transparency
- *(png)* support all non-indexed colour types at 8 and 16 bits
- *(png)* add the five scanline filters with MinSumAbs selection
- *(png)* scaffold gamut-png with RGB8 keystone + libpng oracle

### Other

- *(png)* close every diff-scoped mutation gap
- reflect the gamut-png decode surface in the workspace README and AGENTS.md
- *(png)* malformed-input rejection corpus
- *(png)* libpng differential conformance suite over generated fixtures
- apply nightly rustfmt import grouping across the workspace
- *(mise)* port justfile recipes to mise tasks
