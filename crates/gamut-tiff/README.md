# gamut-tiff

`gamut-tiff` is a pure-Rust TIFF 6.0 (Tagged Image File Format) image **encoder and decoder**.

## Goals

Part of the [gamut](../../README.md) workspace, this crate provides TIFF reading and writing that
is:

- **Memory-safe on hostile input.** `#![forbid(unsafe_code)]` — TIFF's offset-driven structure is
  a classic source of parser exploits, so the decoder is built to be robust against malformed
  IFDs, offset loops, and truncation.
- **Clean-slate from the spec.** Implemented directly from the TIFF 6.0 specification
  ([`../../references/tiff/tiff6.pdf`](../../references/tiff)) rather than wrapping libtiff.
- **Container-native.** TIFF's Image File Directory (IFD) / tag structure *is* its container, so —
  unlike [`gamut-avif`](../gamut-avif)/[`gamut-heic`](../gamut-heic) (ISOBMFF) or
  [`gamut-webp`](../gamut-webp) (RIFF) — there is no separate box/chunk container. That IFD core
  is the shared [`gamut-ifd`](../gamut-ifd) primitive (also the basis for EXIF and DNG), consumed
  with its `bigtiff` feature; codec primitives come from [`gamut-core`](../gamut-core),
  [`gamut-bitstream`](../gamut-bitstream), [`gamut-jpeg`](../gamut-jpeg), and
  [`gamut-deflate`](../gamut-deflate) — its encoder, and its bounded `inflate_zlib_into` over the
  pure-Rust `miniz_oxide` inflater.
- **Permissively licensed**, matching the royalty-free TIFF format.

Unlike the video-derived still-image codecs in the workspace, TIFF is **natively a still-image
format** — a good long-term fit for gamut's image-first focus.

## Usage

[`TiffEncoder`] (implementing [`gamut_core::EncodeImage`] per pixel layout) writes 8-bit grayscale,
RGB, RGBA, CMYK, palette, and 1-bit bilevel images (and more; see Status), and [`TiffDecoder`] (implementing
[`gamut_core::DecodeImage`]) reads them back — both reachable through the umbrella crate's `tiff`
feature:

```rust
use gamut_core::{DecodeImage, Dimensions, EncodeImage, ImageBuf, ImageRef, Rgb8};
use gamut_tiff::{Compression, TiffDecoder, TiffEncoder};

let dims = Dimensions::new(2, 2).expect("non-zero dimensions");
let pixels = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
let image = ImageRef::<Rgb8>::new(&pixels, dims).expect("pixel buffer matches dimensions");

let mut tiff = Vec::new();
TiffEncoder::new()
    .with_compression(Compression::PackBits)
    .encode_image(image, &mut tiff)
    .expect("encode");

let decoded: ImageBuf<Rgb8> = TiffDecoder::new().decode_image(&tiff).expect("decode");
assert_eq!(decoded.as_samples(), &pixels[..]);
```

The same example is compile-checked as the crate-level doctest. The deferred colour modes and
compression schemes land additively on this frozen surface (see Status).

## Status

**Implemented and conformance-checked against libtiff** (issue #107):

- **Structure** — byte-order header, IFD/tag read & write, strips and tiles, chunky or separate
  planes (`PlanarConfiguration` 1 or 2, `with_separate_planes`), multi-page documents
  of any encodable pixel layout (`TiffEncoder::encode_pages`).
- **Colour modes** — grayscale, grey + alpha, RGB and RGBA at 8 and 16 bits;
  CMYK (8-bit encode, 8- or 16-bit decode); 8-bit palette; 4-bit grayscale (`encode_gray4`);
  1-bit bilevel. Alpha is
  read by its `ExtraSamples` code and presented unassociated: premultiplied alpha is
  un-premultiplied, as libtiff's RGBA reader reads it. Cross-depth requests resolve rather than fail: 8-bit
  widens to 16-bit exactly (`×257`), 16-bit narrows to 8-bit by truncation (lossy).
- **Sample format** — `SampleFormat` (339) is honoured: signed-integer, IEEE-float and 32-bit
  samples are refused with a typed error naming the offending tag, never truncated or
  reinterpreted. `TiffDecoder::info` reports a page's declared depth and format from tags alone —
  including for pages the decoder declines — so callers can dispatch before decoding.
- **Compression** — uncompressed, PackBits, LZW (+ strip predictor), and Adobe Deflate
  (+ horizontal differencing on strips or tiles), plus the bilevel CCITT schemes Modified Huffman,
  Group 3 (T.4, one- and two-dimensional) and Group 4 (T.6).
- **JPEG** (`Compression = 7`, TIFF Technical Note 2, lossy) — reads 8-bit grey, YCbCr (presented
  as RGB), RGB and CMYK pages with shared or per-strip tables; writes grey, and RGB as YCbCr
  (`with_jpeg_quality`, `with_jpeg_subsampling`), or any 8-bit layout as separate planes. gamut and
  libtiff decode each other's files to identical samples.
- **Metadata** — `TiffEncoder::with_tiff_metadata` / `TiffDecoder::metadata` carry the EXIF as
  the shared `Exif` model (`TiffMetadata::exif`, gamut-exif's type, as `gamut-dng` holds it): its
  Exif sub-IFD as `ExifIFD` (34665), its GPS sub-IFD as `GPSInfo` (34853) and its 0th-IFD fields
  in the page's own IFD 0, limited to the descriptive EXIF 2.32 §4.6.4 Table 4 tags of
  `IFD0_EXIF_TAGS` — `ImageDescription`, `Make`, `Model`, `Orientation`, `Software`, `DateTime`,
  `Artist`, `WhitePoint`, `PrimaryChromaticities`, `Copyright`. Any other 0th-IFD tag, and a
  thumbnail (which would be a page of its own), is left behind and named by
  `TiffEncoder::metadata_notices` rather than refused, because the rest of IFD 0 is the
  encoder's. Opaque XMP (700), IPTC-IIM (33723) and ICC (34675) payloads — the raw blocks the
  workspace's metadata facade consumes — are also set by the raw `with_xmp`, `with_iptc_iim` and
  `with_icc_profile` (and `with_exif` parses an EXIF stream into the model); the C2PA store
  (52545) a file carries is read back, and set for an encoder's own output with `with_c2pa`. Byte
  payloads are verbatim; the Exif directory's *entries* are carried unchanged but its ordering is
  normalised (ascending tag, duplicate tags collapsed, a child's next-IFD pointer ignored), and a
  tag the caller gave both a field and a sub-IFD group is refused rather than normalised — that
  would be two entries under one tag, and no reader keeps both. The
  blocks live in **IFD 0 only**, so a reader decoding page 3 of a multi-page document alone must
  look at IFD 0 for them.
  Which pointers are resolved depends on the level, because the two levels answer opposite
  questions. **Inside the returned Exif and GPS directories all four standard pointer tags** —
  `SubIFDs` (330), `ExifIFD` (34665), `GPSInfo` (34853), `InteroperabilityIFD` (40965) — come back
  as child directories rather than as stale offsets, since anything left unresolved there is
  handed to the caller as an absolute offset into the source file. **At IFD 0 only `ExifIFD` and
  `GPSInfo` are followed**, since no other target feeds the seam and a broken one would otherwise
  hide the blocks. The price is stated: an unreadable `ExifIFD` or `GPSInfo` target, or one under
  any of the four inside those directories, fails the read.
  A *vendor-private* tag whose value happens to be an offset is not a pointer to anything this
  crate can see, so it is carried through and re-encoded verbatim, still holding the source file's
  offset — a round trip through such a field is **not** proof the result is pointer-safe.
  What the encoder writes the decoder reads back, and the writer is bounded by exactly what the
  reader would misread. The Exif directory may nest one further directory
  (`InteroperabilityIFD`, EXIF 2.3 §4.6.3, is the one a camera writes), which is as deep as the
  reader walks; it may hang a group only off a standard pointer tag; it may not give one tag both
  a field and a group; and it may not carry a *plain field* under one of those four tags whose
  **on-disk type code** is a pointer's own (`LONG` 4, `IFD` 13, `LONG8` 16, `IFD8` 18), because
  the reader decides "pointer" from the entry it parses and would follow that integer as a file
  offset. It is the code (`Value::type_code`) that is checked, since that is what the reader
  classifies by; `gamut_ifd::UnknownValue::new` refuses every recognised code, so a
  `Value::Unknown` can never stand in for a pointer-typed entry. A value of any other type under those tags is not a pointer to either side and
  round-trips unchanged. A caller's directory nested deeper, hung off any other tag, repeating a
  tag, or carrying such a field is refused by the encode — with its own message per case — rather
  than written into a file this crate could not read back unchanged.
  The C2PA manifest store follows C2PA 2.4 §A.3.6 through the shared gamut-ifd C2PA helpers it
  and `gamut-dng` both call: the entry in the last IFD of the main
  chain, the store at the end of the file, and the two §18.5.5 exclusion ranges reported by
  `TiffEncoder::encode_with_report` or recovered from any file by `gamut_tiff::c2pa_exclusions`.
  `with_c2pa_reserved` writes a zero-filled reservation for an external signer to overwrite in
  place; because it is an infallible builder, a length no buffer could hold — or, in a classic
  TIFF, none its 32-bit `count` word could describe — is refused by the encode that follows
  rather than panicking or costing a whole image's compression first.
- The decoder is hardened against hostile input (`#![forbid(unsafe_code)]`, a size cap, and a
  byte-flip fuzz corpus).

**Deferred — planned, additive** (see the [STATUS.md](STATUS.md) scope ledger): YCbCr (§21)
outside JPEG,
CIE L\*a\*b\* / RGB colorimetry (§20, §23), and smaller items (IEEE-float and 32-bit samples,
`FillOrder = 2`, halftone hints). The byte payloads are carried as raw bytes rather than parsed here; the optional
`metadata` feature wires them to the typed [`gamut-metadata`](../gamut-metadata) facade
(`TiffMetadata` implements `TypedMetadata`, and `TiffEncoder` is a `MetadataSink`, whose
`with_metadata` / `with_encoded_metadata` embed a facade `Metadata` through the raw setters).
**Permanently out of scope:** old-style JPEG (§22, `Compression = 6`), deprecated and
unimplementable-as-specified per TIFF Technical Note 2.

## Roadmap

The deferred TIFF 6.0 features each land as a follow-up PR that plugs into the same strip/tile
pipeline and libtiff oracle: the colour spaces (YCbCr, L\*a\*b\*) need `gamut-color` conversions
matched to libtiff's integer math.

Correctness is pinned with a differential oracle against **libtiff**: gamut-encode → libtiff-decode
and libtiff-encode → gamut-decode must agree pixel-for-pixel on every lossless path.

## Versioning

This crate's API uses types of other gamut crates, such as `gamut-exif`'s `Exif`, so a breaking release
of any of them is a major version here.

## License

MIT or Apache-2.0, at your option — see the [workspace README](../../README.md#license).
