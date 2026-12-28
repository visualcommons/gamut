# gamut-av1

`gamut-av1` is a pure-Rust AV1 still-image codec. AVIF relies on AV1 intra-frame coding, so this
crate is usable standalone as well as through [`gamut-avif`](../gamut-avif). The encoder is
complete for its documented scope; the **decoder** is being built out slice by slice under
[issue #259](https://github.com/visualcommons/gamut/issues/259).

If you want a complete `.avif` file, use [`gamut-avif`](../gamut-avif). Reach for this crate when you
need the **raw AV1 still bitstream** itself — to embed in your own container or build another
AV1-based format. It operates on `Planar8` / `Planar16` planes and emits an AV1 temporal unit, not
a container.

## Goals

Part of the [gamut](../../README.md) workspace, this crate exists to provide AV1 **still-image
encoding** that is:

- **Memory-safe on hostile input.** `#![forbid(unsafe_code)]` across the whole encode path, deleting
  the memory-corruption bug class that has repeatedly bitten the C AV1 codecs.
- **Clean-slate from the spec.** Implemented directly from the AV1 Bitstream & Decoding Process
  Specification ([`../../references/av1/`](../../references/av1)) rather than wrapping libaom, so it
  is auditable and forkable. Modules mirror the spec: `headers` = OBU framing + sequence/frame
  headers (§5.3/§5.5/§5.9), `tile` = partition/prediction/coefficient coding (§5.11), `cdf` =
  default CDF + scan + context tables (§9.2/§9.4/§8.3.2).
- **Verified against the AV1 reference codec.** Output is checked bit-exact against real decoders —
  `libaom` (the AOMedia reference codec, the definitive oracle) and `dav1d` — linked from vendored
  `third_party/` submodules, never from system-installed binaries. See
  [`references/av1`](../../references/av1/README.md).
- **Buildable anywhere `cargo` is.** No C, no nasm — cross-compiles cleanly (wasm32, aarch64, musl).

## Usage

```rust,no_run
use gamut_av1::{Av1EncodeConfig, encode_still};
use gamut_color::Planar8;

// 8-bit interleaved RGB -> identity 4:4:4 planes -> lossless AV1 keyframe.
let (width, height) = (64u32, 64u32);
let rgb = vec![0u8; (width * height * 3) as usize];
let dims = gamut_core::Dimensions::new(width, height).expect("non-zero dimensions");
let planes = Planar8::from_rgb8_identity(&rgb, dims).expect("valid input");

let still = encode_still(&planes, &Av1EncodeConfig::lossless()).expect("encode");
// `still.obus` is the AV1 temporal unit; `still.config` carries the sequence-header
// values that `gamut-avif` mirrors into the `av1C`/`colr` boxes.
std::fs::write("out.obu", &still.obus).unwrap();
```

## Status

The encoder codes **lossless and lossy all-intra keyframes**, producing the AV1 temporal unit that
`gamut-avif` wraps in an AVIF still image. One entry point per sample width — `encode_still` for
`Planar8`, `encode_still16` for `Planar16`, each with a `_with_recon` twin that also returns the
encoder's reconstruction — takes an `Av1EncodeConfig` carrying every knob below:

- **Lossless** (`Av1EncodeConfig::lossless()`, i.e. `qindex = 0`): identity matrix, full range,
  `DC_PRED` and the forced `TX_4X4` Walsh–Hadamard transform.
- **Lossy** (`Av1EncodeConfig::new(qindex)`): the eight directional modes with `angle_delta`,
  `SMOOTH`/`SMOOTH_V`/`SMOOTH_H`/`PAETH`, recursive filter-intra, chroma-from-luma and palette;
  DCT/ADST transforms with variable `tx_depth` and type selection from `TX_SET_INTRA_2`;
  recursive partitioning; uniform multi-tile; and the in-loop filters (deblocking, CDEF, loop
  restoration, superres). Quantizer matrices (§9.5) coarsen the high frequencies, by a level the
  quantizer picks, and `IDTX`, which takes no matrix, is not tried. From `Effort::Balanced` up, luma
  coefficient levels are weighed against the bits they cost. Each 64×64 superblock takes a finer
  quantizer the smoother its luma, coded as `delta_q`; 8×8 blocks of variance below 1 in 8-bit units
  are not counted, and a superblock of nothing else keeps the frame's quantizer.
- **Adapting CDFs** (`disable_cdf_update = 0`, AV1 §8.2.6): each tile starts from the §9.4
  defaults and nudges every context toward what it codes.
- **Colour signalling**: `Av1EncodeConfig::with_color` takes an `Av1Color` (the CICP
  primaries/transfer/matrix triple plus the signal range, each replaceable through
  `with_primaries`/`with_transfer`/`with_matrix`/`with_range`) and mirrors it into the sequence
  header's `color_config()` and the `av1C`/`colr` values `gamut-avif` stamps.
- **Chroma sampling** comes from the buffer: 4:4:4, 4:2:2 and 4:2:0 are all coded, and
  **monochrome** (`mono_chrome = 1`) from a `ChromaSubsampling::Cs400` buffer — use
  `Av1Color::monochrome()`, since §6.4.2 permits `MC_IDENTITY` only at 4:4:4. The identity matrix
  is refused below 4:4:4.
- **Bit depth** comes from the buffer too: `Planar8` codes 8-bit, and `encode_still16` codes a
  `gamut_color::Planar16` at 10 or 12 bits. `BitDepth::Sixteen` is not an AV1 depth and is
  rejected; superres (`Av1EncodeConfig::with_superres`) is coded for lossy 8-bit 4:4:4 sources only.
- **`seq_profile`** is a joint function of the two (Annex A.2): Main (0) for 4:2:0 and monochrome,
  High (1) for 4:4:4, and Professional (2) for 4:2:2 or any layout at 12 bits.
- **Encode effort** is an `Effort` preset (`Av1EncodeConfig::with_effort`): each step down from
  `Effort::Thorough` prunes the lossy mode-decision search; the default is `Effort::Balanced`.
- **Tiling and threads** are `Av1EncodeConfig::with_tiling` / `with_threads`: a `Tiling` picks
  the uniform tile layout, and `threads` caps how many tiles are coded concurrently. The stream
  depends on the layout only, never on the thread count. The default is `Tiling::SINGLE`, one
  tile, as libaom and libavif default to: more tiles buy parallelism at some cost in size.

```rust,ignore
let planes = Planar16::from_planes(w, h, BitDepth::Twelve, [y, u, v])?;
let StillWithRecon { still, recon, .. } =
    encode_still16_with_recon(&planes, &Av1EncodeConfig::new(qindex))?;
```

The remaining surface (the AVIF-level alpha/metadata/container features) is tracked row by row in [`gamut-avif/STATUS.md`](../gamut-avif/STATUS.md), whose section N is the
decoder's ledger. The crate docs carry the per-tool detail.

## Decoding

Behind the default-on `decode` feature. Today it reads the **framing and header layer** of an AV1
still — the OBU walk (§5.3), the full sequence header (§5.5) in both its reduced and general
forms, the full uncompressed frame header (§5.9), and tile-group framing (§5.11.1):

```rust
use gamut_av1::Av1Decoder;

# fn main() -> Result<(), gamut_core::Error> {
# let temporal_unit: &[u8] = &[];
# if !temporal_unit.is_empty() {
let info = Av1Decoder::new().inspect(temporal_unit)?;
println!(
    "{}x{} at {}-bit",
    info.frame.upscaled_width,
    info.frame.frame_height,
    info.sequence.color.bit_depth.bits(),
);
# }
# Ok(())
# }
```

`Av1Decoder::decode16` goes on to reconstruct the samples into a `Planar16` at the stream's own
bit depth (8, 10 or 12), and `Av1Decoder::decode` into a `Planar8` for an 8-bit stream (a deeper
one it refuses, rather than drop the low bits): the tile body (§5.11),
intra prediction including chroma-from-luma, recursive filter intra, palette (§7.11.4) and the
intra edge filter (§7.11.2), every intra transform type (`TX_SET_INTRA_1` included), segmentation
and per-superblock `delta_q` / `delta_lf`, and dequantization plus the inverse transforms (§7.12.3,
§7.13) — the 4×4 Walsh–Hadamard transform for lossless blocks — then the deblocking filter (§7.14)
and CDEF (§7.15) the frame header signals, superres upscaling (§7.16) and loop restoration
(§7.17: Wiener and self-guided units on every plane, `RESTORE_SWITCHABLE` included). Quantizer
matrices (§9.5) are applied per plane at every level. Either superblock
size (64×64 or 128×128) is decoded. Streams are accepted at every bit depth and chroma layout
(4:2:0, 4:2:2, 4:4:4, monochrome) and so every `seq_profile`, with intra key frames; every other
tool is refused with a typed `ErrorKind::Unsupported` error
naming it, never approximated. `default-features = false` drops the decoder entirely and leaves the
encoder-only crate unchanged.

It is checked against **libaom**, the AV1 reference codec, in the direction that matters for a
decoder: libaom *encodes* the stills and its own decoder says what they mean, so the suite
exercises tools this crate's encoder never emits. Reconstructed planes are compared sample for
sample against libaom's decoder and, as an independent corroboration, **dav1d** on libaom-encoded
4:2:0 and 4:4:4 stills (`tests/decode_profile0.rs`), including per-superblock `delta_q` and
`delta_lf`, lossless stills, non-adapting CDFs, tile rows, explicit tile spacing, and deblocking
plus CDEF at libaom's choices, and on libaom's 10- and 12-bit, 4:2:2 and monochrome stills
(`tests/decode_profile0/formats.rs`). Loop restoration and superres are held to libaom's
self-guided, Wiener (luma and chroma) and `RESTORE_SWITCHABLE` stills, and to its 4:2:0 and 4:2:2
superres stills at 8, 10 and 12 bits, some over two tile columns, plus this crate's own
8-bit 4:4:4 superres and luma-Wiener encodes (`tests/decode_profile0/restoration.rs`).
libaom's one-pass all-intra encoder codes no segmentation, so the
segmented streams are this crate's own syntax-exercise encodes, held to libaom and dav1d first.

## Roadmap

- #259: the pure-Rust decoder — headers ✅, 8-bit 4:2:0/4:4:4 reconstruction without in-loop
  filters ✅ (#1013), deblocking and CDEF ✅ (#1294), the full intra tool set ✅ (#1295), the
  10/12-bit + 4:2:2/monochrome pixel-format matrix through `decode16` ✅ (#1297), loop
  restoration and superres ✅ (#1324).

Inter coding is out of scope: gamut is image-first, so animated AVIF is not planned.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
