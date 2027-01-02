# gamut-jxl

`gamut-jxl` is a memory-safe **JPEG XL (JXL) encoder and decoder**: give it pixels, get a `.jxl`
stream; give it a `.jxl` stream, get pixels back.

It is the one crate in the [gamut](../../README.md) workspace that is **not** a clean-slate,
pure-Rust codec. JPEG XL is a large, evolving ISO/IEC 18181 standard with no reference-quality Rust
*encoder*, so gamut-jxl is a thin, safe layer over the format's own reference implementations —
libjxl for encode, jxl-rs for decode — rather than a from-scratch bitstream implementation. The
departure is deliberate and maintainer-confirmed; see [Why a wrapper](#why-a-wrapper) below.

One part is written here: a small [lossless encoder in pure Rust](#lossless-encoding-without-libjxl),
off by default, for builds that cannot compile libjxl.

## Architecture

Two independent halves. Each is the **built-in tail** of a pushable backend registry (issue #276),
and each is gated behind its own Cargo feature — which selects whether that tail is compiled in, not
whether the direction works:

- **Encode — the reference libjxl.** The `encode` feature wraps **libjxl**, the ISO/IEC
  18181 reference implementation (C++, BSD-3-Clause), statically linked through the
  [`gamut-jxl-sys`](../gamut-jxl-sys) `-sys` crate. libjxl's source is vendored and cmake-built by
  the BSD-3-Clause [`jpegxl-src`](https://crates.io/crates/jpegxl-src) crate (pinned exactly;
  `gamut_jxl::LIBJXL_VERSION` is the version linked),
  which bundles highway, brotli and **skcms** — so there is no lcms2 and no dynamic codec
  dependency beyond the platform C++ runtime (`libstdc++`/`libc++`). Building `encode` therefore
  needs **cmake and a C++ toolchain** at build time.
- **Decode — pure Rust.** The `decode` feature wraps the pure-Rust
  [`jxl` crate v0.8.0](https://crates.io/crates/jxl) (jxl-rs, the libjxl organisation's Rust
  decoder, BSD-3-Clause). It needs no C toolchain and compiles for every target, `wasm32`
  included.

The two are wired so the crate degrades gracefully by target: the encoder is compiled in for
`all(feature = "encode", any(not(target_arch = "wasm32"), target_os = "emscripten"))`. On
**`wasm32-unknown-emscripten`** the full encoder works — libjxl officially supports wasm via
emscripten, and `gamut-jxl-sys` builds it with the emsdk toolchain. On **`wasm32-unknown-unknown`**
(the wasm-bindgen/browser target) libjxl cannot be built, an upstream toolchain boundary (no C/C++
compiler targets that ABI), so the crate decodes there and encodes only through an added backend,
such as the pure-Rust encoder of the `encode-pure` feature.

## Why a wrapper

Every other gamut codec is implemented clean-slate from its spec, precisely so the encode/parse
path is auditable, forkable, and free of C. gamut-jxl departs from that on a maintainer decision
(issue [#243](https://github.com/visualcommons/gamut/issues/243)) for reasons specific to JPEG XL:

- **A conformant JXL encoder is a multi-year effort.** VarDCT, Modular, the ANS/context-modelling
  entropy stack, XYB, splines/patches/noise — reproducing libjxl's rate/quality at reference
  fidelity is not a near-term clean-slate target.
- **libjxl is the ground truth.** It *is* the ISO/IEC 18181 reference implementation, so wrapping
  it is the only spec-faithful encode path — and it is BSD-3-Clause, matching gamut's permissive
  posture (unlike the GPL-3.0 `jpegxl-sys`/`jpegxl-rs` crates, which is why gamut ships its own
  `-sys` layer).
- **Safety matters most where untrusted data enters.** The *decoder* is the hostile-input surface —
  it chews on attacker-controlled bytes — and jxl-rs keeps that path 100% safe Rust. The encoder
  operates on the caller's own pixels, a far smaller attack surface, so accepting a vetted C++
  reference there is the right trade.

## Safety

The crate is `#![deny(unsafe_code)]` (not `forbid`, because the FFI needs a single exception): all
`unsafe` is confined to the one `ffi` module that drives libjxl through `gamut-jxl-sys`, which is
itself declarations-only (`#[repr(C)]` types and `extern "C"` signatures, no bodies). The **decoder
path contains no `unsafe` at all** — it is pure safe Rust end to end. So the surface that ingests
untrusted `.jxl` bytes has the memory-corruption bug class deleted, and the FFI that touches
libjxl is a small, reviewable island.

## Usage

Encode a lossless stream (the default), decode it straight back:

```rust
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_jxl::{JxlDecoder, JxlEncoder};

let dims = Dimensions::new(64, 64).expect("non-zero dimensions");
let pixels: Vec<u8> = vec![0; (64 * 64 * 3) as usize]; // 8-bit interleaved RGB
let image = ImageRef::<Rgb8>::new(&pixels, dims).expect("buffer length matches dimensions");

// Lossless by default; the decoded image is bit-exact to the input.
let stream = JxlEncoder::lossless().encode_to_vec(image).expect("encode");
let decoded: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&stream).expect("decode");
assert_eq!(decoded.as_samples(), pixels.as_slice());
```

A decode never loses part of the file unless asked to. Decoding a stream deeper than 8 bits as an
8-bit layout is an `ErrorKind::Unsupported` error, as is dropping alpha or reducing colour to gray.
`with_convert_policy` permits each loss by name:

```rust
use gamut_core::convert::{ConvertPolicy, DepthPolicy};
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8, Rgb16};
use gamut_jxl::{JxlDecoder, JxlEncoder};

let image = ImageRef::<Rgb16>::new(&[0, 40000, 65535], Dimensions::new(1, 1)?)?;
let stream = JxlEncoder::lossless().encode_to_vec(image)?;

let refused: Result<ImageBuf<Rgb8>, _> = JxlDecoder::new().decode_image(&stream);
assert!(refused.is_err());

// Rounds to nearest. A float stream needs this for the 16-bit layouts too.
let policy = ConvertPolicy::lossless().with_depth(DepthPolicy::Rescale);
let rgb: ImageBuf<Rgb8> = JxlDecoder::new().with_convert_policy(policy).decode_image(&stream)?;
assert_eq!(rgb.as_samples(), [0, 156, 255]);
# Ok::<(), gamut_core::Error>(())
```

Encode a lossy stream with a chosen effort, coding tool and ISO BMFF container framing:

```rust
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_jxl::{Container, Distance, Effort, JxlEncoder, ModularMode};

let dims = Dimensions::new(64, 64).expect("non-zero dimensions");
let pixels = vec![0u8; (64 * 64 * 3) as usize];
let image = ImageRef::<Rgb8>::new(&pixels, dims).expect("buffer length matches dimensions");

// `Distance::new` validates the Butteraugli target; 1.0 is "visually lossless".
let encoder = JxlEncoder::lossy(Distance::new(1.0).expect("valid distance"))
    .with_effort(Effort::Squirrel)        // libjxl effort 1..=10 (default = Squirrel, 7)
    .with_modular(ModularMode::Modular)   // pin the coding tool (default = Auto, libjxl chooses)
    .with_container(Container::IsoBmff);  // .jxl box framing (default: Auto)
let stream = encoder.encode_to_vec(image).expect("encode");
```

Every quality and effort knob, decoded back to RGB. Quality is the Butteraugli `Distance` (or a
`cjxl -q` quality through `Distance::from_quality`), with `AlphaDistance` beside it for images that
carry alpha; `Effort` is libjxl's 1 to 10. libjxl runs on the calling thread here and there is no
thread knob:

```rust
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_jxl::{AlphaDistance, DecodingSpeed, Distance, Effort, FrameSettings, JxlDecoder, JxlEncoder};

let dims = Dimensions::new(64, 64).expect("non-zero dimensions");
let pixels = vec![128u8; (64 * 64 * 3) as usize];
let image = ImageRef::<Rgb8>::new(&pixels, dims).expect("buffer length matches dimensions");

let effort = Effort::from_level(4).expect("1..=10");
let encoder = JxlEncoder::lossy(Distance::from_quality(85.0).expect("lossy quality"))
    .with_alpha_distance(AlphaDistance::LOSSLESS)
    .with_effort(effort)
    .with_frame_settings(FrameSettings::default().with_decoding_speed(DecodingSpeed::Tier0));
let stream = encoder.encode_to_vec(image).expect("encode");
let decoded: ImageBuf<Rgb8> = JxlDecoder::new().decode_image(&stream).expect("decode");
assert_eq!(decoded.dimensions(), dims);
```

Request a progressive stream, or trade density for decode speed, through libjxl's own frame
settings — each one stays unsent (libjxl's default) unless set, except resampling under lossless
alpha (below):

```rust
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_jxl::{DecodingSpeed, Distance, FrameSettings, JxlEncoder, ProgressiveDc, Toggle};

let dims = Dimensions::new(64, 64).expect("non-zero dimensions");
let pixels = vec![0u8; (64 * 64 * 3) as usize];
let image = ImageRef::<Rgb8>::new(&pixels, dims).expect("buffer length matches dimensions");

let settings = FrameSettings::default()
    .with_progressive_ac(Toggle::On)                   // JXL_ENC_FRAME_SETTING_PROGRESSIVE_AC = 1
    .with_progressive_dc(ProgressiveDc::OneLevel)      // PROGRESSIVE_DC = 1
    .with_decoding_speed(DecodingSpeed::Tier2);        // DECODING_SPEED = 2
let stream = JxlEncoder::lossy(Distance::new(1.0).expect("valid distance"))
    .with_frame_settings(settings)
    .encode_to_vec(image)
    .expect("encode");
```

`FrameSettings` also carries `with_keep_invisible` (`KEEP_INVISIBLE`), `with_brotli_effort`
(`BROTLI_EFFORT`, which shapes `recompress_jpeg`'s reconstruction data and compressed metadata boxes),
`with_jpeg_compress_boxes` (`JPEG_COMPRESS_BOXES`; `Off` makes `recompress_jpeg` write plain metadata
boxes) and `with_photon_noise_iso` (`PHOTON_NOISE`, lossy only). The rest of its settings shape the stream more finely:

- `with_group_order`, `with_group_order_center_x` and `_y`: which part of the image comes first.
- `with_resampling`: downsample before compression and upsample in the decoder (lossy only).
- `with_adaptive_noise`, `with_dots`, `with_patches`, `with_edge_preserving_filter`,
  `with_gaborish`: turn a coding tool on or off. The last two are lossy only.
- `with_modular_color_space`, `with_modular_group_size`, `with_modular_predictor`,
  `with_modular_nb_prev_channels`, `with_modular_ma_tree_learning_percent`: tune Modular coding.

A combination that would break losslessness is a typed error, and so is one that would fail in
libjxl, except that a group-order centre inside the image can still fail there with patches or dots
(see `with_group_order_center_x`).

Alpha can be coded at its own distance — losslessly under lossy colour, for instance — with
`with_alpha_distance` (`cjxl -a`). libjxl downsamples by default from colour distance 10; an image
with lossless alpha is encoded without that, so its alpha is exact at every distance:

```rust
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgba8};
use gamut_jxl::{AlphaDistance, Distance, JxlEncoder};

let dims = Dimensions::new(64, 64).expect("non-zero dimensions");
let pixels = vec![0u8; (64 * 64 * 4) as usize];
let image = ImageRef::<Rgba8>::new(&pixels, dims).expect("buffer length matches dimensions");

// Colour at the distance libjxl gives quality 85 (`cjxl -q 85`), alpha bit-exact.
let stream = JxlEncoder::lossy(Distance::from_quality(85.0).expect("lossy quality"))
    .with_alpha_distance(AlphaDistance::LOSSLESS)
    .encode_to_vec(image)
    .expect("encode");
```

Signal colour, orientation, and metadata (the encoder never converts pixels — it declares how they
are to be interpreted), or losslessly re-pack an existing JPEG:

```rust
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb16};
use gamut_jxl::{ColorSpec, JxlEncoder, Orientation};

let dims = Dimensions::new(64, 64).expect("non-zero dimensions");
let pixels = vec![0u16; (64 * 64 * 3) as usize];
let image = ImageRef::<Rgb16>::new(&pixels, dims).expect("buffer length matches dimensions");

// HDR-coded u16 samples signalled as BT.2100 PQ, displayed rotated, with an XMP packet.
let encoder = JxlEncoder::lossless()
    .with_color(ColorSpec::Pq)                   // or LinearSrgb, Hlg, DisplayP3, AdobeRgb; or with_icc_profile(bytes)
    .with_orientation(Orientation::Rotate90Cw)   // the eight EXIF orientations
    .with_xmp(br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"/>"#); // a box, so the output is the container
let stream = encoder.encode_to_vec(image).expect("encode");

// jbrd: reversibly transcode a JPEG — the original .jpg is reconstructible bit-for-bit.
let jpeg: &[u8] = include_bytes!("tests/fixtures/tiny_baseline.jpg");
let mut jxl = Vec::new();
JxlEncoder::new().recompress_jpeg(jpeg, &mut jxl).expect("recompress");
```

`Container::Auto`, the default, writes a bare codestream unless the image or its metadata needs the
ISO BMFF container: Exif or XMP is attached, or the image is past JPEG XL's codestream level 5. That
is more than 12 coded bits when lossless or with alpha, a side above 2^18, more than 2^28 pixels, or
an ICC profile above 4 MiB (which libjxl may still drop from a lossy image, keeping it bare). So 16-bit lossless output is a container. `Container::Codestream` returns
a typed `InvalidInput` error for all of those, and `Container::IsoBmff` always writes the container.

`JxlEncoder` implements [`gamut_core::EncodeImage`] and `JxlDecoder` implements
[`gamut_core::DecodeImage`] for exactly eight pixel layouts — 8- and 16-bit **Gray**, **GrayAlpha**,
**RGB** and **RGBA** — so handing either an unsupported layout is a compile error. `lossy` takes a
validated [`Distance`] in `(0.0, 25.0]` (`0.0`, libjxl's lossless sentinel, is deliberately rejected
so lossless stays a distinct constructor); there is no `0..=100` *quality* dial, because distance is
JPEG XL's native one and a quality scale would only be a lossier spelling of it. A caller whose rate
axis *is* a quality converts with `Distance::from_quality`, which returns exactly the distance
libjxl's `JxlEncoderDistanceFromQuality` (`cjxl -q`) gives and refuses `100` and above — libjxl's
lossless — in favour of `JxlEncoder::lossless`. On the decode side,
`JxlDecoder::embedded_icc_profile` surfaces the exact ICC bytes a stream embeds (`None` for
structured encodings like sRGB/PQ) without decoding pixels, and `JxlInfo::color_encoding`, from
`JxlDecoder::info`, reports a structured encoding as CICP code points:

```rust,no_run
use gamut_jxl::{JxlColorEncoding, JxlDecoder};

let info = JxlDecoder::new().info(&std::fs::read("photo.jxl")?)?;
match info.color_encoding {
    // Primaries 1 with transfer 13 is sRGB, 12 with 13 Display P3, 9 with 16 PQ, 9 with 18 HLG.
    JxlColorEncoding::Cicp(cicp) => println!("CICP {cicp:?}"),
    JxlColorEncoding::Custom(custom) => println!("custom primaries, or a pure gamma: {custom:?}"),
    JxlColorEncoding::Icc => println!("an ICC profile"),
    _ => {}
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

Pixel decoding applies no ICC transform (see [STATUS.md](STATUS.md) for the decode-side CMS
deferral). The samples are in the signalled colour space, except that a lossy (XYB) stream that
holds an ICC profile decodes to **sRGB**, not to the space the profile describes.
`JxlInfo::uses_original_profile` is `false` for a lossy stream. The `JxlDecoder` documentation
lists every case.

### Lossless encoding without libjxl

The `encode-pure` feature adds `PureJxlEncoder`, a lossless encoder in safe Rust. It needs no C++
toolchain and builds for every target, `wasm32-unknown-unknown` included. Add it as a backend, and the
rest of the API stays the same:

```rust,ignore
use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
use gamut_jxl::{JxlEncoder, PureJxlEncoder};

let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(width, height)?)?;
let stream = JxlEncoder::lossless()
    .with_backend(PureJxlEncoder::new())
    .encode_to_vec(image)?;
```

It codes all eight pixel layouts, 8- and 16-bit, and honours `with_color`, `with_orientation` and
`with_bit_depth`. A sample above the declared bit depth is an `ErrorKind::InvalidInput` error.

**Both encoders can be compiled in.** libjxl then stays the default, and an encoder uses
`PureJxlEncoder` only where it was added.

**What still needs libjxl:** lossy encoding, an embedded ICC profile, any `FrameSettings`, and
`recompress_jpeg`. With `encode` compiled in, an encoder that has
`PureJxlEncoder` added passes such a request on to libjxl; without it, the request is an
`ErrorKind::Unsupported` error. `with_effort` is accepted and changes nothing: there is one speed. The
ISO BMFF container, Exif and XMP need no libjxl: this crate writes them itself.

**Files are larger than libjxl's.** The encoder searches nothing: it uses one predictor, one colour
transform and a fixed context tree, with no palette and no LZ77. Its size compared with libjxl
0.13.0's, on 8-bit RGB images:

| Compared with | 21 photographs, in total | A page of text, 3300 × 2400 |
| --- | --- | --- |
| libjxl effort 1 | 13% smaller | 13% smaller |
| libjxl effort 2 | 5% smaller | 15% smaller |
| libjxl effort 3 | 2% larger | 38% smaller |
| libjxl effort 7, the default | 7% larger | 76% larger |
| libjxl effort 9 | 8% larger | 101% larger |

Against effort 7, single photographs range from 6% smaller to 17% larger. The photographs are the held-out set that
[`experiments/1216/fetch.sh`](../../experiments/1216/fetch.sh) downloads (GB82, CC0, 576 × 576 each);
the page is the type specimen of the Red Hat Text font. The photographs took 0.6 s in total on one
core, where libjxl took 0.5 s at effort 3 and 3.6 s at effort 7.

### Pluggable codestream backends

Neither half is a fixed implementation. The seam is the **bare JPEG XL codestream** (signature
`FF 0A`): `JxlEncoder::with_backend` / `JxlDecoder::with_backend` insert a `JxlCodestreamEncoder` /
`JxlCodestreamDecoder` — a platform codec, an alternate library, or a C backend reached through the
shared [`gamut-codec-abi`](../gamut-codec-abi) vtables via `AbiJxlEncoder` / `AbiJxlDecoder`.
Backends are tried in push order through `gamut-codec-abi`'s one `Registry`, and the built-in wrapper
is tried **last**, so adding one is additive. `supports() == false` is the only fall-through; a
backend that accepts a job and then fails — whatever the error, a late `Unsupported` included —
propagates its error rather than being silently retried. `Send` is bound where a backend is added,
not on the traits, and cloning a host copies its backend list while sharing the instances.

This is also how the encode direction works where libjxl cannot be built: on
`wasm32-unknown-unknown` there is no tail, so an added backend, `PureJxlEncoder` for one, *is* the
encoder. With neither, the
direction returns an `ErrorKind::Unsupported` error.

A backend returns a bare codestream, and gamut-jxl writes the ISO BMFF container around it, exactly as
around libjxl's: `Container::IsoBmff`, `with_exif` and `with_xmp` work with any backend, in a build
without libjxl too. Under `Container::Auto` a level-10 image is wrapped as well, since only the
container can state its level. Output that does not start with `FF 0A` is an
`ErrorKind::InvalidInput` error. `recompress_jpeg` alone never reaches a backend: libjxl re-packs the
JPEG and writes the `jbrd` reconstruction data and its container.

`JxlContainer` is that writer, for a codestream from elsewhere:

```rust
use gamut_jxl::{CodestreamLevel, JxlContainer};

# let codestream = [0xFF, 0x0A, 0x00];
let mut file = Vec::new();
JxlContainer::new()
    .with_level(CodestreamLevel::Ten) // 5 unless set
    .with_exif(b"II*\0\x08\0\0\0\0\0")
    .write(&codestream, &mut file)?;
# Ok::<(), gamut_core::Error>(())
```

The same feature opens the `codestream` module, the parts that encoder shares with any other: the
image header, the table of contents, and a writer of Modular sub-streams. An encoder of your own can use
them behind `JxlCodestreamEncoder`.

## Features

| Feature  | Default | What it pulls in | Toolchain / targets |
| -------- | ------- | ---------------- | ------------------- |
| `encode` | yes | the built-in **libjxl** encode tail (`gamut-jxl-sys`) | needs **cmake + a C++ toolchain** (emsdk on `wasm32-unknown-emscripten`); inert — not a build error — on other `wasm32` targets |
| `encode-pure` | no | `PureJxlEncoder`, the [lossless encoder in pure Rust](#lossless-encoding-without-libjxl), a backend to add with `with_backend` | pure safe Rust; builds **everywhere** |
| `decode` | yes | the built-in **jxl-rs** decode tail (the pure-Rust `jxl` crate, with `brotli-decompressor` for compressed metadata boxes), plus the header-only accessors `JxlDecoder::info` (with the signalled colour encoding) / `embedded_icc_profile` and the best-effort `JxlDecoder::decode_partial` | pure safe Rust; builds **everywhere**, every `wasm32` target included |

`encode` and `decode` mean "**include the built-in tail**", not "enable the direction": without `encode`,
`JxlEncoder` still exists and still encodes through any backend added with `with_backend`; without
`decode`, likewise for `JxlDecoder`. With neither a tail nor a backend, that direction returns an
`ErrorKind::Unsupported` error.

For a C-toolchain-free build — a pure-Rust decoder, e.g. for `wasm32` or CI without cmake — depend
with `default-features = false, features = ["decode"]`, and add `"encode-pure"` to write lossless
files too. On `wasm32` the encoder is compiled out
automatically even with `encode` enabled, so the umbrella `gamut` crate's `jxl` feature yields a
decode-only JXL there by construction.

## Decode policies

The decoder converts between the stream's natural layout and the requested one where that is
lossless — grayscale expands to RGB, a missing alpha channel is padded opaque, a present-but-unwanted
alpha is dropped. It refuses to *guess*, returning an `ErrorKind::Unsupported` error rather than fabricating data:

- **Animation** — rejected (gamut is image-first; this is a deliberate policy, additive to relax).
- **Premultiplied (associated) alpha** — rejected (no un-premultiply is performed).
- **Colour-as-grayscale** — a colour stream cannot be decoded into a grayscale layout (no luminance
  is invented).

Oversized streams are bounded by the workspace's `DecodeLimits`, set with `JxlDecoder::with_limits`:
by default 32768 per side and 16384 × 16384 pixels with no byte budget, checked against the parsed header
before any pixel buffer is sized (and against an added backend's raster), beneath a fixed jxl-rs
pixel limit of `1 << 28` samples that no setting raises. The header-only `info` / `embedded_icc_profile` /
`metadata` accessors do not apply those image caps. `metadata` and `metadata_boxes` also read EXIF
and XMP from Brotli-compressed (`brob`) boxes, which together may decompress to at most 16 MiB, or to
the byte budget of the limits where that is smaller. Truncated or malformed input returns a typed `Error`,
never a panic.

### Truncated and partial decode

`DecodeImage` rejects every truncated stream. `JxlDecoder::decode_partial` is the opt-in alternative
for a partly-downloaded, still-arriving or damaged file — it returns a `JxlPartialImage`: the
best-effort image plus a `JxlPartialReport` carrying the completeness flag:

```rust,ignore
use gamut_jxl::JxlDecoder;
use gamut_core::Rgba8;

let partial = JxlDecoder::new().decode_partial::<Rgba8>(&bytes)?;
let (image, report) = (partial.image, partial.report);
if !report.is_complete() {
    // `image` is a preview: correctly sized, but only partly drawn.
}
```

| Where the stream ran out | Result |
| ------------------------ | ------ |
| Before the image headers | `ErrorKind::InvalidInput` — no dimensions, so no buffer to return |
| Before the frame header | `JxlRender::HeaderOnly`: a zero-filled buffer at the declared size |
| Mid-frame | `JxlRender::BestEffort`: whatever groups arrived |
| Not truncated | `JxlRender::Complete`: byte-identical to `decode_image` |

**Best effort is a real qualifier.** A truncated *lossy* (VarDCT) stream renders groups with no
detail pass from the upsampled DC image, so it yields a full-size coarse preview that sharpens
toward the front of the stream; a truncated *lossless* (Modular) stream renders the groups that
arrived exactly and leaves the rest zero. But an image small enough to be coded as a single group
(roughly 256×256 and below) has no partially-decodable structure at all and comes back blank, and
some cut points are indistinguishable from corruption to the decoder and still return an
`ErrorKind::InvalidInput` error. Always check `report.is_complete()`; never assume pixels are present.

This path is always answered by the built-in jxl-rs tail — an added backend is not consulted,
because the shared codec-abi seam has no way to express a partial result. It relaxes *truncation
only*: the animation, premultiplied-alpha, colour-as-grayscale and pixel-limit refusals above are
unchanged.

## MSRV

Rust **1.92**, workspace-wide (inherited via `rust-version.workspace = true`; see the root
[README](../../README.md#minimum-supported-rust-version-msrv)).

## Licensing

gamut-jxl's own source is **MIT OR Apache-2.0** (the workspace default). Building the `encode`
feature statically links libjxl and its bundled libraries, each under its own permissive licence —
**libjxl** (BSD-3-Clause), **highway** (Apache-2.0), **brotli** (MIT), **skcms** (BSD-3-Clause) —
plus the platform C++ runtime. The `decode` feature adds the BSD-3-Clause `jxl` crate and
`brotli-decompressor` (BSD-3-Clause or MIT). Redistributing
a binary that links the encoder therefore means honouring those upstream notices; the details live in
[`gamut-jxl-sys/README.md`](../gamut-jxl-sys/README.md#licensing). A decode-only build
(`default-features = false, features = ["decode"]`) links no C.

## Status

The current surface — supported pixel layouts, lossless/lossy modes, container framing, the differential
oracle regime, and the full deferred/out-of-scope ledger (including the jxl-rs spec-coverage
analysis mandated by issue #243) — is dispositioned row by row in [STATUS.md](STATUS.md).

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).

The weighted predictor of Modular sub-streams follows libjxl, under its BSD 3-clause licence,
[`LICENSE-libjxl`](LICENSE-libjxl).
