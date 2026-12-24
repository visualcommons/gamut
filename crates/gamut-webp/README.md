# gamut-webp

`gamut-webp` is a pure-Rust WebP **encoder and decoder** — a VP8/VP8L still-image bitstream wrapped
in a RIFF container.

## Goals

Part of the [gamut](../../README.md) workspace, this crate provides WebP encoding (and, unusually for
the encoder-first workspace, decoding) that is:

- **Memory-safe on hostile input.** `#![forbid(unsafe_code)]`, deleting the memory-corruption bug
  class behind libwebp's CVE record (e.g. the zero-click, wormable CVE-2023-4863). Because every
  WebP decoder in the Rust ecosystem ultimately wraps libwebp, a clean-slate safe decoder is worth
  carrying here.
- **Clean-slate from the spec.** Implemented directly from the VP8 / VP8L bitstream specs (see
  [`../../references/`](../../references)) rather than wrapping libwebp.
- **Layered on shared crates.** The container comes from [`gamut-riff`](../gamut-riff); color
  handling and pixel clamping from [`gamut-color`](../gamut-color); integer-DSP helpers from
  [`gamut-dsp`](../gamut-dsp); the VP8L LSB-first bit reader from
  [`gamut-bitstream`](../gamut-bitstream) (`LsbBitReader`). (The VP8 boolean arithmetic coder and
  the VP8L bit writer have no other user and live in-crate.)
- **Buildable anywhere `cargo` is.** No C, no nasm — cross-compiles cleanly (wasm32, aarch64, musl).
  (The differential test suite is the one exception: it builds libwebp via `libwebp-sys` as a
  dev-dependency, so running `cargo test` needs a C toolchain. The shipped library does not.)

WebP is one of gamut's three initial focus formats (alongside AVIF and JPEG).

## Usage

The public API follows the same shape as [`gamut-avif`](../gamut-avif): a `WebpEncoder` implementing
[`gamut_core::EncodeImage`] and a `WebpDecoder` implementing [`gamut_core::DecodeImage`], both
reachable through the umbrella crate's `webp` feature. **Both codecs are fully implemented**, taking
a typed `ImageRef` and returning a typed `ImageBuf`, for RGB and RGBA:

- **VP8L lossless** — `WebpEncoder::lossless` emits a conformant bit-exact stream; `WebpDecoder`
  decodes any conformant VP8L stream.
- **VP8 lossy** — `WebpEncoder::lossy(quality)` runs the full intra key-frame codec (DC/V/H/TM and
  per-4×4 B_PRED prediction, the simple and normal loop filters with per-macroblock deltas,
  segmentation, token partitions, and skip); `WebpDecoder` decodes any conformant key frame.
- **Alpha** — `EncodeImage<Rgba8>` / `DecodeImage<Rgba8>`. A transparent lossy image uses the extended
  (`VP8X`) format with an `ALPH` chunk (raw or lossless); an opaque one stays a simple file.
  Alpha is stored exactly at the default alpha quality `100`; `WebpEncoder::with_alpha_quality(q)`
  (libwebp's `alpha_quality`, libvips' `alpha_q`) trades that away below it, reducing the lossy
  image's alpha plane to at most `2 + q / 5` levels up to `70` and `16 + (q − 70) · 8` above —
  the same plane libwebp produces. Lossless encodes keep alpha bit-exact regardless.
- **Transparent colour** — `WebpEncoder::with_exact(Exact)` is libwebp's `exact`: whether the RGB
  under `alpha = 0` pixels is preserved or cleaned so it costs fewer bits. The default,
  `Exact::ByMode`, **cleans lossy** encodes (libwebp's default; a port of its
  `WebPCleanupTransparentArea`) and **preserves lossless** ones, so lossless stays bit-exact
  including the invisible colour; `Exact::Clean` cleans lossless too, setting every `alpha = 0`
  pixel to transparent black (`WebPReplaceTransparentPixels`) and then, as libwebp's VP8L predictor
  does, coding a zero colour residual for it wherever the spatial predictor runs, so it decodes to
  its prediction's colour — not necessarily black — under `alpha = 0`. Pixels with `alpha > 0` are
  never touched.
- **Compression effort** — `WebpEncoder::with_effort(Effort)` is libwebp's `method` dial, `0..=6`,
  defaulting to `4`. It applies to both codestreams. Lossless stays bit-exact at every rung; lossy
  rungs 4–6 trade distortion for rate, so at a given quality they write a smaller file that usually
  also scores lower, and what improves is the size at an equal score. The lossless rungs race
  candidate encodings (transform chain, palette ordering, colour-cache size, entropy grouping, LZ77
  depth) and keep the smallest — each rung's candidates are a superset of the rung below's, so
  **size is non-increasing in effort by construction**. The lossy rungs add 4×4 prediction search,
  then coefficient probabilities derived from the coded frame and a measured skip probability, then
  (rung 4, the default) libwebp's rate–distortion mode decision, and at rung 6 trellis quantization.
  On the 24 Kodak images the default rung needs 10% less rate than the previous decision at equal
  SSIMULACRA 2, and 4% less than `cwebp -m 4`
  ([experiment #1284](../../experiments/1284/RESULTS.md)). On a 256×256 gradient, lossless costs
  ~9 ms at rung 0, ~156 ms at the default and ~290 ms at rung 6; lossy, on a 768×512 photograph,
  takes about three times as long at rung 4 as at rung 3. Rungs 0–2 are the
  escape hatch when encode time matters more than bytes.
- **Near-lossless** — `WebpEncoder::with_near_lossless(Some(NearLossless::new(n)?))` rounds the
  source's colour channels to a coarser grid before lossless coding, on libwebp's `0..=99` strength
  scale. The stream stays bit-exact — to the quantized image. Red/green/blue move by at most
  `NearLossless::max_deviation()`; **alpha is never touched**. Turning it on can never enlarge a
  file: the encoder codes both ways and keeps the smaller.
- **Decode limits** — a few header bytes can declare a 16384×16384 frame (1 GiB of RGBA), so
  `WebpDecoder` refuses, with `Unsupported`, any frame over the `DecodeLimits` set with
  `with_limits`: dimension and pixel caps — by default the workspace's 32768 per side and
  16384 × 16384 pixels, which admit every frame the format can declare — and an opt-in byte budget,
  charged at four bytes per pixel whether or not the file is opaque. All are checked against
  the `VP8 `/`VP8L` header before any frame-sized allocation and before a backend sees the job.
- **Embedded metadata** — `WebpEncoder::with_icc_profile` / `with_exif` / `with_xmp` embed the `ICCP`,
  `EXIF`, and `XMP ` chunks; `WebpDecoder::metadata` reads them back out of any WebP file, as a
  `RawMetadata`, without decoding pixels. Payloads are carried **verbatim** — never parsed or
  reserialized — so they can be borrowed straight into [`gamut-metadata`](../gamut-metadata)'s
  `MetadataBlock`; with the `metadata` feature `WebpEncoder` is that facade's `MetadataSink`.
  Embedding promotes a simple file to the extended format, derives the `VP8X` feature flags from the
  chunks present, and emits everything in the spec's canonical order.
- **C2PA manifest stores** — `WebpEncoder::with_c2pa` embeds a finished manifest store as a `C2PA`
  chunk (C2PA 2.4 §A.3.7) and `with_c2pa_reserved` leaves room for one that cannot exist yet,
  because its hard binding digests the finished file. `encode_with_report` appends the file to the
  caller's buffer and reports its length and the chunk's whole byte range, header included (which conflicts with C2PA 2.4 §18.5.1's rule
  that a `c2pa.hash.data` exclusion not overlap a header or length field; open), and
  `gamut_webp::c2pa_span` recovers that range from any WebP file. The chunk goes last, as §A.3.7
  requires, and no `VP8X` flag advertises it, RFC 9649 defining no C2PA feature bit. A file carries
  exactly one store: `with_unknown_chunks` refuses every FourCC the container defines, the container
  writer gives the configured store that slot, and `encode_with_report` re-reads its own output and
  will not report a range that is not over the configured bytes. gamut carries the store; building,
  hashing, signing and validating it belong to a C2PA implementation.

### Every quality, effort and thread knob

`WebpConfig::quality` is libwebp's 0 to 100 and means a different thing in each mode. Lossy, it is
the fidelity, with the alpha plane's own `with_alpha_quality`. Lossless, it is the search budget: a
higher one takes longer, never codes a larger file, and leaves the pixels exact.
`WebpEncoder::lossless()` searches at 75; set another through `WebpEncoder::from_config`, or take a
`cwebp -z` level's effort and quality together with `WebpConfig::with_lossless_preset`. Lossless also
has an optional near-lossless strength, which does change pixels.

A lossy encode can aim at a result instead of a quality: `with_target_size` (bytes) or
`with_target_psnr` searches the quality over at most `with_passes` encodes, three by default, so each
pass costs a whole encode.

`Effort` (levels 0 to 6, or `Effort::from_level`) is libwebp's `method` for both modes.
`with_threads` caps the threads a lossless search and a transparent image's alpha plane may use; the
default is one, and the output bytes do not depend on the count:

```rust
use std::num::NonZeroUsize;

use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_webp::{Effort, NearLossless, Psnr, WebpConfig, WebpDecoder, WebpEncoder};

let (w, h) = (32, 32);
let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i / 12) as u8).collect();
let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;
let threads = NonZeroUsize::new(4).unwrap();

let mut config = WebpConfig::default(); // lossless
config.quality = 100; // the widest search, not a fidelity
let lossless = WebpEncoder::from_config(config)
    .with_effort(Effort::Slowest)
    .with_threads(threads);
let decoded: ImageBuf<Rgb8> = WebpDecoder::new().decode_image(&lossless.encode_to_vec(image)?)?;
assert_eq!(decoded.as_samples(), rgb);

let near_lossless = lossless.with_near_lossless(Some(NearLossless::new(60)?));
let lossy = WebpEncoder::lossy(80)
    .with_alpha_quality(90) // no effect on this image, which has no alpha
    .with_effort(Effort::Default)
    .with_threads(threads);
let to_size = lossy.clone().with_target_size(Some(1_000)).with_passes(6);
let to_psnr = lossy.clone().with_target_psnr(Psnr::from_db(40.0)).with_passes(6);
for encoder in [near_lossless, lossy, to_size, to_psnr] {
    let decoded: ImageBuf<Rgb8> = WebpDecoder::new().decode_image(&encoder.encode_to_vec(image)?)?;
    assert_eq!(decoded.dimensions(), image.dimensions());
}
# Ok::<(), gamut_core::Error>(())
```

### Pluggable codestream backends

The container and the coded picture are separable. `WebpDecoder::with_backend` /
`WebpEncoder::with_backend` add a `WebpCodestreamDecoder` / `WebpCodestreamEncoder` — one trait
pair, discriminated by `WebpCodestream` (`Vp8` or `Vp8l`) — that handles the raw `VP8 ` / `VP8L`
chunk payload: a stateless-V4L2-style hardware VP8 decoder, say, or libwebp as an alternate VP8L
software path. Backends are tried in the order they are added; `supports() == false` is the only
fall-through, and a backend that accepts and then fails returns its error unchanged; the crate's
own `vp8`/`vp8l` codecs are the implicit tails, so the default output is unchanged. Backends
written against the shared [`gamut-codec-abi`](../gamut-codec-abi) seam plug in through
`AbiWebpDecoder` / `AbiWebpEncoder`, under the big-endian codec ids `VP8_CODEC_ID` /
`VP8L_CODEC_ID`. `ALPH` alpha stays container-side and never crosses the seam. A VP8 raster
crosses it as `Vp8Planes`, BT.601 planes that are 4:2:0 by construction: a backend builds one from
its samples with `Vp8Planes::from_planes`, or admits a `Planar8` with `Vp8Planes::try_from`, which
refuses any other chroma layout, so the rasters' `dimensions()` accessors are infallible.

## Status

The intra-frame still-image surface and its milestones (M0 VP8L lossless → M1 VP8L full → M2 VP8
lossy → M3 extended container + alpha) are tracked component-by-component in [`STATUS.md`](STATUS.md).
Every component is validated against libwebp as an oracle via `libwebp-sys`, **bit-exact in both
directions** (gamut↔libwebp, at the YUV-plane level for lossy), backed by internal forward/inverse
round-trips, the in-crate decoder, and a malformed-input robustness corpus.

**Non-core feature paths** are decided in [`STATUS.md`](STATUS.md#scope-decisions--non-core-feature-paths):
alpha/transparency (`VP8X` + `ALPH`) and color/metadata chunks (`ICCP` ICC profiles, `EXIF`, `XMP `,
and the `C2PA` manifest store) are **in scope** — embedded on encode and preserved on decode. Animation (`ANIM`/`ANMF`) is **out of
scope** under the image-first charter (each frame is an independent keyframe, but multi-frame
sequences don't fit the single-image API); its chunks are tracked only for container completeness.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
