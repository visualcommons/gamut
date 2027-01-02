# gamut

`gamut` is the umbrella crate for a collection of space-efficient image encoding libraries. It
re-exports the format-specific crates behind Cargo features, so a consumer compiles only the codecs
they need.

For the full "why gamut" rationale (memory safety, clean license story, WASM-first, encoder-first),
see the [workspace README](../../README.md).

## Goals

Part of the [gamut](../../README.md) workspace, this crate exists to be the **single entry point**
consumers depend on:

- **One dependency, opt-in codecs.** Add `gamut` and turn on only the formats you use; everything is
  feature-gated and `default = []`, so a bare dependency compiles just [`gamut-core`](../gamut-core).
- **A consistent API across formats.** [`gamut::core`] is always available and provides the shared
  `EncodeImage`/`DecodeImage` traits and the common `Error` type, regardless of which formats
  are enabled.
- **Tooling access to the primitives.** The `primitives` feature additionally re-exports the shared
  building blocks — `gamut::color`, `gamut::dsp`, `gamut::bitstream` — for inspection and sandbox use
  (this is what the [`gamut` CLI](../gamut-cli) is built on).

## Features

`default = []` — a bare dependency compiles only `gamut-core`, re-exported unconditionally as
`gamut::core`. This table is the one place the feature-to-crate map is kept; the workspace
documents link here rather than restating it.

Each container primitive (`ifd`, `riff`, `isobmff`, `heif`) is re-exported as `gamut::<name>`
under the feature of its own name and under no other: a format feature compiles the container
its crate builds on without exposing it. The container types a format crate's own signatures
reach are re-exported from that format's module instead, so naming them needs no `ifd` feature.
`gamut::tiff` and `gamut::dng` share `gamut-ifd`'s structural core (`Ifd`, `Field`, `Value`,
`ByteOrder`, `Variant`, the `DeconstructReport` family) and its C2PA summary surface
(`c2pa_summary`, `C2paExclusions`, …); beyond that core each carries what only its own
signatures reach — `gamut::tiff` the tag-value codes (`Compression`, `Predictor`, …) and the
`c2pa_exclusions` locator, `gamut::dng` the `TiffFile` that `DngRewrite` edits and the
`C2PA_MANIFEST_STORE` tag.

| Feature      | Enables                                                                  |
| ------------ | ------------------------------------------------------------------------ |
| `avif`       | AVIF encoder + decoder, with pluggable AV1 backends (`gamut-avif`)       |
| `av1`        | Standalone AV1 still-image encoder + decoder (`gamut-av1`)               |
| `webp`       | WebP VP8/VP8L encoder + decoder (`gamut-webp`)                           |
| `jxl`        | JPEG XL encoder (libjxl wrap) + decoder (`gamut-jxl`); with `dng`, also DNG's JPEG XL encode path (`gamut-dng/jxl-encode`) |
| `jxl-encode-pure` | JPEG XL decoder + pure-Rust lossless encoder, `gamut::jxl::PureJxlEncoder` (`gamut-jxl/encode-pure`). Needs no C++ toolchain on its own; with `jxl`, both encoders are there and the caller picks one |
| `heic`       | HEIC decoder over pluggable HEVC backends (`gamut-heic`)                 |
| `vvc`        | VVC / H.266 (`gamut-vvc`) — placeholder                                  |
| `av2`        | AV2 (`gamut-av2`) — placeholder                                          |
| `tiff`       | TIFF 6.0 encoder + decoder (`gamut-tiff`)                                |
| `dng`        | DNG 1.7.1 raw encoder + decoder (`gamut-dng`)                            |
| `png`        | PNG encoder + decoder (`gamut-png`)                                      |
| `jpeg`       | JPEG-1 (ITU-T T.81) codec (`gamut-jpeg`)                                 |
| `ifd`        | TIFF/IFD directory container primitive (`gamut-ifd`)                     |
| `riff`       | RIFF chunk container primitive (`gamut-riff`)                            |
| `isobmff`    | ISOBMFF still-image box-tree container primitive (`gamut-isobmff`)       |
| `heif`       | HEIF/MIAF item layer shared by AVIF and HEIC (`gamut-heif`)              |
| `metadata`   | Metadata facade + primitives (`gamut-metadata` + `exif`/`xmp`/`icc`/`iptc`), plus the `metadata` feature of every enabled format crate that has one, and `gamut::capability` (which format crate locates or writes which carrier) |
| `exif-describe` | `metadata` plus EXIF tag-value descriptions (`gamut_metadata::exif::describe`, via `gamut-metadata/exif-describe`) |
| `cmm`        | ICC colour management module (`gamut-cmm`) plus the `gamut-icc` profiles its constructors take (`gamut::icc`, also under `metadata`); with `jpeg`, also `JpegDecoder::decode_srgb` |
| `tonemap`    | Tone curves, RGB tone mappers and HDR→SDR conversion (`gamut-tonemap`)   |
| `primitives` | Re-export `color` / `dsp` / `bitstream` for tooling                      |
| `codec-abi`  | Shared codestream-backend seam for backend implementors (`gamut-codec-abi`) |
| `all`        | Every feature above                                                      |

## Usage

```sh
cargo add gamut -F avif
```

```rust
use gamut::avif::AvifEncoder;
use gamut::core::{Dimensions, EncodeImage, ImageRef, Rgb8};

let dims = Dimensions::new(64, 64)?;
let rgb = vec![0u8; 64 * 64 * 3]; // 8-bit interleaved RGB

let mut out = Vec::new();
AvifEncoder::new().encode_image(ImageRef::<Rgb8>::new(&rgb, dims)?, &mut out)?;
# Ok::<(), gamut::core::Error>(())
```

## Use cases

The programs in [`examples/`](https://github.com/visualcommons/gamut/tree/master/crates/gamut/examples)
are whole jobs people do with gamut, such as serving one upload in three formats or removing a photo's
location before publishing it. Each one runs on every pull request, with exactly the features it declares.
If your use case is there, an upgrade that breaks it is a bug or a breaking release, never a surprise. It
does not cover your own files, so keep a small test on those.

Yours is not there? [Share it](https://github.com/visualcommons/gamut/issues/new?template=use_case.yml).

## Status

Every format feature above gates an implemented crate except `vvc` and `av2`, whose crates are
placeholders with no items yet. What each format crate implements is its own `STATUS.md`'s to
say; the [workspace README](../../README.md#crates) carries the per-crate status table.

## Versioning

`gamut` re-exports other crates, so a breaking release of any of them is a breaking release of `gamut`:
a minor version while it is below 1.0.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
