# gamut

Memory-safe, spec-compliant still-image codecs and colour primitives in Rust, tuned for small output.

> **Status:** early development, working toward full spec compliance across modern still-image
> formats. API stability varies by crate; see [Crates](#crates) and [Versioning](#versioning).

## Scope

### Formats

| Format      | Encode | Decode | Notes                                                                    |
| ----------- | ------ | ------ | ------------------------------------------------------------------------ |
| AVIF        | yes    | yes    | The AV1 decoder returns a typed error for [coding tools it lacks][av1-decoder-ledger]; you can plug in another |
| WebP        | yes    | yes    | Still images only, no animation                                          |
| JPEG        | yes    | yes    |                                                                          |
| PNG         | yes    | yes    | An APNG decodes as its default image                                      |
| JPEG XL     | yes    | yes    | Wraps libjxl (encode) and jxl-rs (decode); see below                     |
| TIFF 6.0    | yes    | yes    | YCbCr (outside JPEG) and Lab are deferred                                |
| DNG 1.7.1   | yes    | yes    | Camera raw                                                               |
| HEIC        | no     | yes    | Parses the container; you supply the HEVC decoder                        |

**JPEG XL** is the one format that mostly wraps existing implementations. `gamut-jxl` also has an
opt-in, pure-Rust lossless encoder (`encode-pure`, or `jxl-encode-pure` on the umbrella crate). As of
December 2026, prefer the libjxl encoder.

**AV2 and VVC** are placeholders, and may move or be dropped.

### Metadata and colour

- **EXIF, XMP, IPTC and ICC** each have a crate, with `gamut-metadata` as a single entry point. They
  are tested against exiv2 and Little-CMS. The long-term goal is exiftool-class coverage; what
  remains is mostly vendor MakerNotes and less common tags (#416).
- **Colour management** is in `gamut-cmm`, which applies ICC transforms. It is tested against
  Little-CMS but is still much slower.

See which [format crates support typed metadata](crates/gamut-metadata/README.md#consumer-integration)
and which [MakerNote vendors are decoded](crates/gamut-exif/README.md#scope).

### Still images only

AV1, AV2, VVC and HEVC are video codecs, but gamut covers only the intra-frame subset that
still-image formats use. Inter-frame prediction, video sequences and animation (including animated
WebP) are out of scope.

## Usage

Add the umbrella `gamut` crate and enable only the formats you need:

```sh
cargo add gamut -F png,avif,webp
```

Every codec uses the same `EncodeImage` and `DecodeImage` traits over typed pixel buffers, so a
decoded image can go to any encoder. This converts a PNG to lossy AVIF and lossless WebP:

```rust,no_run
use gamut::avif::AvifEncoder;
use gamut::core::{DecodeImage, EncodeImage, ImageBuf, Rgba8};
use gamut::png::PngDecoder;
use gamut::webp::WebpEncoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let png = std::fs::read("input.png")?;

    // Decode into the pixel layout you ask for. Widening (grey, RGB, palette → RGBA) is
    // automatic; a lossy change such as 16 → 8 bits is an error unless you opt in.
    let image: ImageBuf<Rgba8> = PngDecoder::new().decode_image(&png)?;

    let avif = AvifEncoder::lossy(80).encode_to_vec(image.as_ref())?;
    let webp = WebpEncoder::lossless().encode_to_vec(image.as_ref())?;

    std::fs::write("output.avif", &avif)?;
    std::fs::write("output.webp", &webp)?;
    Ok(())
}
```

The umbrella crate has no default features, so on its own it compiles only `gamut-core`. `all` enables
everything, and `primitives` exposes the shared building blocks (`gamut::color`, `gamut::dsp`,
`gamut::bitstream`). See the [full feature list](crates/gamut/README.md#features).

For complete programs, see the [use cases](crates/gamut/README.md#use-cases). CI runs them on every pull
request, and you can suggest your own.

## Why gamut?

libaom, libwebp and libjpeg-turbo are mature and fast, and gamut is not trying to beat decades of
hand-tuned SIMD on encode speed. It exists for what they leave open:

- **Memory safety.** Image parsers read untrusted bytes, and C codecs have a long CVE record:
  libwebp's CVE-2023-4863, a heap overflow exploited in the wild, forced emergency patches across
  browsers, Electron apps and mobile OSes. Safe Rust rules out that class of bug.
- **Small files first.** Most Rust imaging crates only decode, and leave encoding to C wrappers.
  gamut puts encoders first and optimizes output size at a given quality and speed. It adds decoders
  where Rust lacks a strong, complete one.
- **Simple builds, WASM included.** `cargo` is the only toolchain you need: no CMake, no nasm, no
  system libraries. CI [checks](.github/workflows/extended.yml) WebAssembly, ARM64 Linux and musl
  targets nightly.
- **Permissive licensing.** The code is MIT or Apache-2.0, and the published crates pull in no GPL or LGPL code.
- **One readable codebase.** Codecs are written from the official specs in `references/` and share
  their colour, DSP, bitstream and container code, so behaviour is consistent and a bug is fixed once.

The exception is `gamut-jxl`'s optional `encode` feature. It statically builds libjxl (BSD-3-Clause)
and its dependencies (highway, brotli and skcms), so it needs CMake and a C++ toolchain.
(There are plans to gradually build a smoother and equally complete pure-Rust solution but the timeline is far.)

### Author's Remarks

`gamut` started in 2026, when there were no robust, well-tested Rust implementations of many
image and colour primitives. We want it to be the de facto, permissively licensed choice for most
colour and image needs, primarily for professional image use cases. Building an ecosystem of crates this
size without commercial backing is feasible because image formats are spec-driven, and because LLM
agents, used correctly, speed the work up considerably.

## Crates

**Stable** means 1.0 or later: breaking changes come only in a new major version. A 0.x crate may
break in any minor version. The table describes this source tree, which may be ahead of crates.io.
Each crate's own documentation says what it supports and what it defers.

| Crate             | Purpose                                                                | Status                                 |
| ----------------- | ---------------------------------------------------------------------- | -------------------------------------- |
| `gamut`           | Umbrella crate re-exporting the library crates behind Cargo features ([feature map](crates/gamut/README.md#features)) | 0.x |
| `gamut-core`      | Encoder and decoder traits, image buffers, pixel conversion and errors | stable                                 |
| `gamut-color`     | Coded-plane formats, CICP code points and colour science               | stable                                 |
| `gamut-dsp`       | Shared transform, upsampling and rounding kernels                      | stable                                 |
| `gamut-bitstream` | Bit readers and writers, and entropy coders                            | 0.x by design; no 1.0 is planned       |
| `gamut-tonemap`   | Tone mapping for HDR→SDR                                               | stable                                 |
| `gamut-codec-abi` | The seam through which a foreign or alternate codestream backend plugs into a format crate | stable             |
| `gamut-isobmff`   | ISOBMFF container utilities (AVIF, HEIC, JPEG XL)                      | stable                                 |
| `gamut-riff`      | RIFF container utilities (WebP)                                        | stable                                 |
| `gamut-av1`       | AV1 still-image encoder and decoder, the codec layer beneath AVIF      | 0.x; the [decoder ledger][av1-decoder-ledger] lists the tools it refuses |
| `gamut-av2`       | AV2 still-image codec                                                  | placeholder                            |
| `gamut-avif`      | AVIF encoder and decoder                                               | released, but its API is not frozen (#1355) |
| `gamut-jxl`       | JPEG XL encoder and decoder, wrapping libjxl and jxl-rs; `encode-pure` adds a pure-Rust lossless encoder | stable                                 |
| `gamut-jxl-sys`   | Static libjxl build and FFI declarations for `gamut-jxl`               | 0.x                                    |
| `gamut-meridian`  | Experimental lossy JPEG XL encoder for camera photographs              | experimental; not published           |
| `gamut-jpeg`      | JPEG-1 (ISO/IEC 10918-1) encoder and decoder                           | stable                                 |
| `gamut-webp`      | WebP encoder and decoder                                               | stable                                 |
| `gamut-heic`      | HEIC decoder; HEVC decoding comes from a pluggable backend             | 0.x; no encoder, by charter            |
| `gamut-heif`      | HEIF/MIAF still-image layer shared by `gamut-avif` and `gamut-heic`    | 0.x                                    |
| `gamut-vvc`       | VVC (H.266) still-image codec                                          | placeholder                            |
| `gamut-ifd`       | TIFF/IFD container core, shared by TIFF, DNG and EXIF                  | stable                                 |
| `gamut-exif`      | EXIF parser and serializer, built on `gamut-ifd`                       | stable                                 |
| `gamut-icc`       | ICC colour profile parser and serializer                               | stable                                 |
| `gamut-cmm`       | ICC colour management: transforms built from `gamut-icc` profiles      | 0.x                                    |
| `gamut-xmp`       | XMP parser and serializer                                              | stable                                 |
| `gamut-iptc`      | IPTC photo metadata parser and serializer                              | stable                                 |
| `gamut-metadata`  | One facade over EXIF, XMP, ICC and IPTC                                | stable                                 |
| `gamut-tiff`      | TIFF 6.0 encoder and decoder                                           | stable                                 |
| `gamut-dng`       | DNG 1.7.1 raw encoder and decoder                                      | stable                                 |
| `gamut-deflate`   | DEFLATE/zlib encoder, the compression under gamut's own writers        | stable; no in-house decoder, by design |
| `gamut-png`       | PNG encoder and decoder                                                | stable                                 |
| `gamut-cli`       | The `gamut` command: convert, inspect, and try the primitives          | 0.x                                    |
| `gamut-ffi`       | C API                                                                  | 0.x; codecs beyond AVIF encode pending (#242) |
| `gamut-uniffi`    | UniFFI bindings, generated for Python, Swift and Kotlin                | not published                          |

## Minimum Supported Rust Version (MSRV)

Rust 1.92, edition 2024.

## Development

Install [rustup](https://rustup.rs) and [mise](https://mise.jdx.dev), then run this in your clone:

```sh
mise trust && mise install   # install the remaining dev tools
mise tasks                   # list available tasks
```

## Versioning

- Each crate is versioned **independently** under [SemVer](https://semver.org). Expect breaking API
  changes in crates below 1.0.
- A stable crate has at most one major version every six months, counted from the first release after
  28 December 2026. Security fixes and fixes for wrong output don't wait.
- A planned major version is a release candidate (such as `5.0.0-rc.1`) for at least two weeks first.
  Please try it and [tell us](https://github.com/visualcommons/gamut/issues/new/choose) what breaks.
- Version numbers differ between crates, but all `gamut` crates are kept compatible with one another.
- Depend on just the format crates you use (e.g. `gamut-jxl`, `gamut-webp`), or pin the umbrella
  `gamut` crate.
- Changelogs are generated from commit messages, so the API itself, which is mostly
  self-documenting, is usually the better guide to what changed.

## Contributing

Contributions are welcome. Please start with a GitHub issue or discussion, and get confirmation
before opening a pull request.

### AI Policy

LLM-developed contributions are acceptable as long as you vouch for the work and it follows the
guidelines in [AGENTS.md](AGENTS.md). CI and the git hooks enforce only the bare minimum; passing
them is necessary but not sufficient.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

[av1-decoder-ledger]: crates/gamut-avif/STATUS.md#n-pure-rust-av1-codestream-decoder-issue-259
