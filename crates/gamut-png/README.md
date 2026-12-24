# gamut-png

`gamut-png` is a pure-Rust, research-grade **PNG codec**: a space-efficient encoder and a
spec-compliant decoder.

## Goals

Part of the [gamut](../../README.md) workspace, this crate reads and writes PNG (Portable Network
Graphics, W3C 3rd edition) images:

- **Space-efficient encoding** (issue #24). Built on [`gamut-deflate`](../gamut-deflate)'s
  zopfli-class compression, with adaptive scanline filtering and lossless bit-depth/palette
  reduction, targeting output sizes on par with the best PNG encoders. Encode time is a secondary
  concern at higher levels.
- **Spec-compliant decoding** (issue #249). Every colour type and bit depth, Adam7 interlacing,
  all five filters, and ancillary metadata surfaced as raw payloads (eXIf, inflated iCCP, XMP,
  tEXt/zTXt/iTXt, and the C2PA manifest store in `caBX`) ready for
  `gamut_metadata::MetadataBlock`, plus parsed gAMA/cHRM/sRGB/cICP values and the
  mDCV/cLLI HDR static metadata. Hostile input is
  bounded: configurable dimension caps and byte budgets guard every allocation, and zlib bombs
  (IDAT or metadata) fail cleanly. Inflation uses `gamut-deflate`'s bounded `inflate_zlib`
  over `miniz_oxide`, the workspace's one decode-side inflate.
- **C2PA carriage** (issue #440). The manifest store is located, bounded, carried and reserved —
  never parsed or judged. `with_c2pa` / `with_c2pa_reserved` put it as the last chunk before
  `IDAT`; `encode_with_report` / `PngReport::c2pa` name the chunk's whole span (length, type,
  payload, CRC) for the `c2pa.hash.data` exclusion, as `Range<u64>` file offsets like the
  `gamut-isobmff` and `gamut-riff` C2PA spans; and `fill_c2pa` writes the signed store into that
  span in place, changing no byte outside it. On read the store is the first CRC-valid `caBX`
  before `IDAT`; every other one in the datastream is counted in `c2pa_ignored`, never surfaced.
  Validation is `c2pa-rs`'s.
- **Memory-safe.** 100% safe Rust (`#![deny(unsafe_code)]`).

## Usage

```rust
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_png::{DecodeLimits, Effort, PngDecoder, PngEncoder};

# let (w, h) = (4, 3);
# let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i * 7) as u8).collect();
let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;
let mut png = Vec::new();
PngEncoder::new().encode_image(image, &mut png)?;

// Or pick a point on the size/time ladder instead of setting five knobs by hand.
// `Effort::Balanced` is the default above, byte for byte.
let mut small = Vec::new();
PngEncoder::new()
    .with_effort(Effort::Smallest)
    .encode_image(image, &mut small)?;

// Typed decode: lossless widening only (e.g. greyscale or palette as RGBA).
let decoded: ImageBuf<Rgb8> = PngDecoder::new().decode_image(&png)?;

// Rich decode: native layout + palette/tRNS + raw metadata payloads.
let limits = DecodeLimits::new().with_max_width(8192).with_max_height(8192);
let rich = PngDecoder::new().with_limits(limits).decode(&png)?;
# assert_eq!(decoded.as_samples(), rgb.as_slice());
# let _ = rich;
# Ok::<(), gamut_core::Error>(())
```

The typed `DecodeImage<P>` implementations accept any file `P` can hold **losslessly** — palette
and tRNS expand to RGB(A), greyscale replicates into RGB, an opaque alpha channel can be added,
sub-byte greys scale exactly to 8 bits and 8-bit samples to 16 by ×257 — and refuse lossy
requests (16-bit files as 8-bit layouts, dropping alpha or transparency) with an
`ErrorKind::Unsupported` error. Format-agnostic *lossy* pixel conversion is deliberately out of
scope here and belongs in a shared gamut-core facility.

### Every quality, effort and thread knob

PNG is lossless, so there is no quality to set. `Effort` (levels 0 to 3) is the size/time dial and
`with_threads` caps the threads the `Smallest` rung's filter search may use. The default is one
thread, and the output bytes do not depend on the count:

```rust
use std::num::NonZeroUsize;

use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_png::{Effort, PngDecoder, PngEncoder};

let (w, h) = (16, 16);
let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i * 7) as u8).collect();
let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h)?)?;

let png = PngEncoder::new()
    .with_effort(Effort::Smallest)                      // or `Effort::from_level(3)`
    .with_threads(NonZeroUsize::new(4).unwrap())
    .encode_to_vec(image)?;

let decoded: ImageBuf<Rgb8> = PngDecoder::new().decode_image(&png)?;
assert_eq!(decoded.as_samples(), rgb);
# Ok::<(), gamut_core::Error>(())
```

An `Effort` sets five knobs that can also be set one at a time after it: `with_level`,
`with_deflate_passes`, `with_filter`, `with_optimal_parse_limit` and `with_auto_reduce`.

## Status

Built incrementally; each phase is conformance-checked against libpng (see [STATUS.md](STATUS.md)).
Encoder scope: all five colour types, bit depths 1/2/4/8/16, palette (a caller-supplied one
cleaned losslessly, and optionally reordered by modified-Zeng adjacency with
`PngEncoder::with_palette_order`), the five scanline filters,
lossless reductions over every input layout (palette, grey, alpha drop, sub-byte grey packing,
16→8 demotion), the standard colour/text ancillary chunks, and embedded metadata
(eXIf/iCCP/iTXt, and the C2PA manifest store with a reserve-then-fill slot). Encoding effort is
either five independent knobs or one `Effort` rung composing them — `Fast`, `Balanced`, `Small`,
`Smallest` — measured in [STATUS.md](STATUS.md#the-effort-ladder-issue-484); the ladder is steep in
time and shallow in size, so the rung is a real choice rather than a formality. Decoder scope:
everything above plus Adam7 **decoding** and decode limits.
Out of scope: Adam7 *encoding* and animation (APNG decodes as its default image).

## Validation

A differential oracle (`tooling/libpng-oracle`, a vendored static libpng) proves both directions:
libpng decodes the encoder's output pixel-exact, and a libpng *reference encoder* generates the
decoder's conformance fixtures (interlaced, sub-byte, forced-filter, metadata-laden) which both
decoders must read identically — no vendored image corpus. A hand-crafted malformed-input corpus
pins the rejection policy. Output size is measured against libpng at zlib level 9 by
`cargo bench -p gamut-png`, and **enforced** by `tests/size_contract.rs`, whose per-case budgets
each carry a written justification — a regression in the crate's reason to exist fails the build.
`STATUS.md` records the measured table; gamut is smaller than libpng-9 on every corpus entry, by
4-85% wherever a reduction or a filter choice applies (4.1% on `sprite_rgba8` and 13.8% on the
16×16 `tiny_rgb8`, 28.8-84.5% on the other five) and by 0.2% on the incompressible noise row,
where there is nothing for either encoder to find.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
