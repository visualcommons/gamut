# gamut-avif

`gamut-avif` is a pure-Rust, memory-safe AVIF encoder and **decoder**: AV1 intra-frame
bitstreams wrapped in an ISOBMFF/MIAF container.

This is the high-level crate most users want: give it pixels, get a complete `.avif` file — or
give it a `.avif` file, get pixels. It is orchestration only —
[`gamut-av1`](../gamut-av1) does the AV1 coding and [`gamut-isobmff`](../gamut-isobmff)
reads/writes the container. On the decode side `gamut-av1`'s pure-Rust `Av1Decoder` is the
built-in codestream decoder: it reconstructs 8-, 10- and 12-bit 4:2:0, 4:2:2, 4:4:4 and
monochrome intra stills with their in-loop filters, and refuses what it does not implement
(intra block copy, film grain, …) with a typed error. The pluggable
`Av1CodestreamDecoder` seam puts another decoder (a platform hardware decoder, dav1d, …) ahead of
it.

## Goals

Part of the [gamut](../../README.md) workspace, this crate exists to provide AVIF **encoding** that
is:

- **Memory-safe on hostile input.** `#![forbid(unsafe_code)]` end to end — the entire encode and
  container path is safe Rust, deleting the spatial/temporal memory-corruption bug class that has
  repeatedly bitten the C image codecs.
- **Buildable anywhere `cargo` is.** No C, no autotools/CMake, no nasm — just Rust, so it
  cross-compiles cleanly (wasm32, aarch64, musl) for serverless/edge image optimization.
- **Encoder-first and size-first.** The product is the encoder and the bytes it emits; the
  space/time tradeoff of each mode is documented as it lands.
- **Clean-slate from the official specs.** Implemented directly from the AV1 Bitstream &
  Decoding Process Specification and the AVIF / AV1-ISOBMFF bindings (see `../../references/`), so
  it is auditable and forkable rather than a wrapper over libaom/libavif.
- **Permissively licensed** (MIT OR Apache-2.0), matching the royalty-free AV1/AVIF formats.

It wraps the AV1 keyframes [`gamut-av1`](../gamut-av1) encodes in the container
[`gamut-isobmff`](../gamut-isobmff) writes.

## Usage

```rust,no_run
use gamut_avif::AvifEncoder;
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};

let (width, height) = (64u32, 64);
let rgb: Vec<u8> = vec![0; (width * height * 3) as usize]; // 8-bit interleaved RGB
let dims = Dimensions::new(width, height).expect("non-zero dimensions");
let image = ImageRef::<Rgb8>::new(&rgb, dims).expect("buffer length matches dimensions");

// Lossless by default. `AvifEncoder::lossy(quality)` (0..=100) trades fidelity for a smaller
// file; `with_orientation` adds the display-orientation transforms, `with_clean_aperture` a crop,
// `with_pixel_aspect_ratio` a pixel shape and `with_thumbnail` a preview you have already scaled.
let avif = AvifEncoder::new().encode_to_vec(image).expect("encode");
std::fs::write("out.avif", &avif).unwrap();
```

`AvifEncoder` implements [`gamut_core::EncodeImage`] for `Rgb8`, `Rgba8`, `Gray8`, `Rgb16` and
`Rgba16`, so the input is a typed [`gamut_core::ImageRef`] and handing it an unsupported pixel
layout is a compile error. `Rgba8`/`Rgba16` split into a colour item, coded as the RGB inputs are, plus a
full-resolution monochrome **alpha auxiliary item** (`auxC`/`auxl`, with `prem` when `with_alpha_mode` declares the colour
premultiplied — `AlphaMode::Premultiplied` for colour the caller already premultiplied,
`AlphaMode::PremultiplyOnEncode` to have the encoder premultiply unassociated colour first, which is
lossy in the colour channels even on the lossless path); `Gray8` is a single monochrome item rather than R=G=B replication. A profile
brand constrains every image item in the file and a monochrome item is AV1 Main Profile, so a 4:4:4
colour item beside its alpha auxiliary signals only the general AVIF brands (AVIF v1.2.0 §8), while
the lossy default's 4:2:0 one is Main too and keeps `MA1B`.

The 16-bit inputs carry samples on `gamut-core`'s full 16-bit scale, while AV1 codes 8, 10 or 12.
`with_bit_depth` picks the coded depth (10 or 12, default **12**) and the encoder narrows by
**truncation**, so a lossless encode is bit-exact *at the coded depth*, not to the 16-bit input.
`with_chroma` reaches every RGB and RGBA path, so a high-bit-depth item can be 4:2:2 or 4:2:0 — the
chroma is averaged *after* narrowing, with the same box filter the 8-bit path uses. As on that path
the identity matrix stays 4:4:4 (AV1 §6.4.2), and `AvifEncoder::lossy` defaults to 4:2:0.
The 8-bit inputs code at 8 bits unless `with_bit_depth` asks for 10 or 12; they are then widened
by bit replication before colour conversion, which lowers banding on the lossy path and stays
exact on the lossless one (narrowing the decoded samples back to 8 bits gives the input):

```rust,ignore
let avif = AvifEncoder::new()
    .with_bit_depth(BitDepth::Ten)
    .encode_to_vec(ImageRef::<Rgb16>::new(&rgb16, dims)?)?;
```

A caller that already holds YCbCr planes — a transcoder, a video-frame grab — hands them over
without a colour round trip (issue #660): `RawPlanes::eight` / `RawPlanes::high` borrow a
`gamut_color::Planar8` or 10/12-bit `Planar16` (plus an optional same-depth `Cs400` alpha plane)
with the CICP matrix and range they were produced under, and `encode_raw_planes_to_vec` codes them
as given, writing `colr nclx` from that declaration. Lossless is bit-exact to the planes at 4:4:4;
an alpha plane of another size or depth is refused with a typed `InvalidInput`:

```rust
use gamut_avif::{AvifEncoder, RawPlanes};
use gamut_color::{ChromaSubsampling, ColorRange, MatrixCoefficients, Planar8};

// 2×2 BT.709 studio-range YCbCr at 4:2:0: four luma samples, one Cb and one Cr.
let planes = Planar8::from_planes_subsampled(
    gamut_core::Dimensions::new(2, 2)?,
    ChromaSubsampling::Cs420,
    [vec![16, 64, 128, 235], vec![128], vec![128]],
)?;
let raw = RawPlanes::eight(&planes, None, MatrixCoefficients::Bt709, ColorRange::Limited)?;
let avif = AvifEncoder::lossy(80).encode_raw_planes_to_vec(raw)?;
assert_eq!(&avif[4..8], b"ftyp");
# Ok::<(), gamut_core::Error>(())
```

Decoding: gamut-avif is the AV1 binding over [`gamut-heif`](../gamut-heif), the HEIF/MIAF layer it
shares with `gamut-heic`. `AvifDecoder::new()` implements `DecodeImage` for `Rgb8`, `Rgb16`,
`Rgba8` and `Rgba16` (the RGB pair refuses real transparency unless `with_convert_policy` says how
to lose it) and offers `decode_planar`, decoding each coded item with `gamut-av1` — or, after
`with_backend(..)`, handing its `Av1Config` + OBU payload to your `Av1CodestreamDecoder` (a
`gamut-codec-abi` C decoder through `AbiAv1Decoder`) — and
reassembling the result with colour conversion, alpha merge, and
the `clap`/`irot`/`imir` transforms. `AvifContainer::parse` gives the byte-accounting view and the
role-typed `HeifImage` (primary item, alpha/depth auxiliaries, thumbnails, Exif/XMP,
grid/overlay), with the typed `av1C` and sequence header on the container. See the crate docs for
a worked example.

### Every quality, effort and thread knob

Quality is 0 to 100 for the colour and, separately, for the alpha; `Effort` (levels 0 to 3, or
`Effort::from_level`) is the size/time dial. A still is coded one thread per tile, so a thread cap
only helps with tiles: they cost some size, and the bytes depend on the tiling but never on the
threads. The default is one thread:

```rust
use std::num::NonZeroUsize;

use gamut_avif::{AvifDecoder, AvifEncoder, Effort};
use gamut_color::ChromaSubsampling;
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};

let (w, h) = (64, 64);
let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i / 48) as u8).collect();
let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;

let avif = AvifEncoder::lossy(80)
    .with_alpha_quality(Some(90)) // no effect on this image, which has no alpha
    .with_chroma(ChromaSubsampling::Cs444)
    .with_effort(Effort::Fast)
    .with_auto_tiling(true)
    .with_threads(NonZeroUsize::new(4).unwrap())
    .encode_to_vec(image)?;

let decoded: ImageBuf<Rgb8> = AvifDecoder::new().decode_image(&avif)?;
assert_eq!(decoded.dimensions(), image.dimensions());
# Ok::<(), gamut_core::Error>(())
```

## Status

**The API is not frozen.** This crate is released so that it can be used and measured, and a later
major may still change any of it. What an `Effort` preset searches, and so its bytes and its time,
may change in any release.

**Current major's surface.** The encoder produces **lossless** (the default) and **lossy**
(`AvifEncoder::lossy(quality)`) still images: 8-bit RGB mapped to AV1 planes and wrapped as a
single `av01` item in a conformant MIAF/AVIF container. Lossless codes the identity matrix at
4:4:4, so its output is bit-exact to the input; lossy codes **BT.709 YCbCr at 4:2:0** by default —
the luma–chroma decorrelation is worth a large fraction of the bitrate, and 4:2:0 is AV1 **Main**
profile, the only one many hardware still-image decoders accept — with BT.601 / BT.2020-NCL,
studio range and 4:4:4 / 4:2:2 selectable via `with_matrix` / `with_range` / `with_chroma`.
4:2:2 is AV1 Professional profile, which matches no AVIF profile brand, and AV1 forbids
taller-than-wide partitions there — so it costs the encoder half its rectangular partition set and
is offered for pipelines that need it rather than as a default. Lossy trades fidelity for size on a
`0..=100` quality scale (higher = closer to the source; the `quality → base_q_idx` mapping and its
silent clamp above 100 are a contract of the current major, defined in
[`references/avif`](../../references/avif/README.md)). `irot`/`imir` display orientation is
supported.

**Colour and metadata.** CICP colour primaries and transfer characteristics are selectable with
`with_primaries` / `with_transfer` — tags, not conversions, so unlike the matrix and range knobs
they apply on the lossless path too. `with_icc_profile` embeds an ICC profile as a `colr` box of
type `prof`, kept alongside the CICP box rather than replacing it. `with_exif` (a bare TIFF stream;
the encoder adds HEIF's 4-byte offset prefix) and `with_xmp` attach metadata items carrying a
`cdsc` reference to the primary image. All five carry their payloads verbatim and leave the
codestream untouched; libavif reads every one of them back byte-for-byte.

**Content credentials (C2PA).** A C2PA manifest store cannot be handed to an encoder complete —
its hard binding digests the finished file — so the encoder reserves rather than receives:
`with_c2pa_reserved(len)` writes a top-level `uuid` `ContentProvenanceBox` (C2PA 2.4 §A.5.1) after
`ftyp` around a slot of `len` zero bytes, and `encode_with_report` appends the same bytes
`encode_image` would and reports the slot's byte range, which a signer then patches in place;
nothing else in the file moves. `with_c2pa(bytes)` writes a store the caller has already computed over
this exact output. A `len` that could never hold a store — below the 8-byte JUMBF box header, or
beyond what a buffer holds — is refused when the reservation is set; on 64-bit targets a third refusal, `ErrorKind::Unsupported` and made before the slot is
allocated, is a box at or beyond 4 GiB, which a top-level box's 32-bit size field cannot express
(on 32-bit targets such as `wasm32` a buffer holds under 2 GiB, so the other refusal is the limit
and the 4 GiB one is never reached). That minimum bounds
the *reservation* alone: `with_c2pa(bytes)` carries a supplied slice verbatim. On read, `AvifContainer::c2pa_slot` reports the located slot's bytes, purpose and
range, and demands nothing of its length: a degenerate slot that is genuinely there is reported
as found. The store is opaque here — gamut locates and carries, it never validates — and the range
is for patching and byte accounting, not a hash exclusion range (BMFF assets bind by box path,
§18.6).

Output is verified against real decoders (`libavif`, `dav1d`, `libaom`), linked from vendored
`third_party/` submodules rather than system-installed binaries.

**Decode surface.** The container read + codestream decode over `gamut-heif`: byte-accounting
parse, the full item/property/derivation model, the typed `av1C` layer with the AVIF still-image
payload validation, planar decode with grid/identity reassembly, and the RGBA presentation paths —
8-bit and high-bit-depth (`AvifDecoder`'s `DecodeImage<Rgba8>` / `DecodeImage<Rgba16>`, and the
`Rgb8` / `Rgb16` pair derived from them, 10/12-bit
normalized to full-range 16-bit), with identity / BT.601 / BT.709 / BT.2020-NCL / monochrome
colour, libavif's bilinear chroma upsampling by default (nearest-neighbour through
`with_chroma_upsampling`), alpha merge, overlay compositing, `clap`/`irot`/`imir`. Validated differentially against
libavif + dav1d over the libavif conformance corpus (`tests/conformance.rs`).
`AvifDecoder::info` reports the coded depths, the CICP signal, the ICC profile, premultiplication
and whether there is a gain map, without decoding.

Everything beyond is dispositioned in [STATUS.md](STATUS.md), row by row against the relevant
specs: **deferred, planned** features (the HDR
metadata properties beyond CICP tagging and `clli`/`mdcv`, gain maps, layered/progressive images,
…) land additively where they can and in a new major where
they cannot, while image sequences/tracks and AV1 inter coding are **permanently out of scope** per
the image-first workspace charter.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
