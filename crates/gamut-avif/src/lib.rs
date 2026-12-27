//! AVIF (AV1 Image File Format) encoder and **decoder** — AV1 intra-frame bitstreams
//! wrapped in an ISOBMFF/MIAF container.
//!
//! The encode surface is [`AvifEncoder`], which implements [`gamut_core::EncodeImage`] for
//! [`Rgb8`](gamut_core::Rgb8), [`Rgba8`](gamut_core::Rgba8), [`Gray8`](gamut_core::Gray8),
//! [`Rgb16`](gamut_core::Rgb16) and [`Rgba16`](gamut_core::Rgba16), so
//! the input is a typed [`ImageRef`](gamut_core::ImageRef) and handing it an unsupported pixel
//! layout is a compile error. The crate is orchestration only: [`gamut_color`] maps pixels to
//! planes — identity GBR at 4:4:4, or YCbCr through a CICP matrix at the configured chroma
//! sampling, for colour; monochrome for alpha and grayscale — [`gamut_av1`] encodes each AV1
//! temporal unit, and [`gamut_isobmff`] writes the container. An alpha channel becomes its own
//! monochrome **auxiliary image item** (AVIF v1.2.0 §4.1), not a fourth plane — unless every
//! alpha sample is fully opaque, in which case the input is coded as the RGB image it is
//! indistinguishable from, with no auxiliary at all
//! ([`AvifEncoder::with_opaque_alpha`] keeps it).
//!
//! A caller already holding YCbCr planes skips the colour conversion entirely:
//! [`AvifEncoder::encode_raw_planes`] codes a [`RawPlanes`] view — borrowed
//! [`Planar8`] or 10/12-bit [`Planar16`] planes, an
//! optional alpha plane, and the CICP matrix and range they were produced under — as given, and
//! writes `colr nclx` from that declaration.
//!
//! # The decode surface
//!
//! gamut-avif is the AV1 binding over [`gamut_heif`], the HEIF/MIAF layer it shares with
//! `gamut-heic`: the container and everything around the coded picture are decoded there, in pure
//! Rust, and the AV1 codestream itself by [`gamut_av1::Av1Decoder`] — or by the
//! [`Av1CodestreamDecoder`] backends the caller adds ahead of it (a platform hardware decoder,
//! dav1d, …). Three pieces:
//!
//! - [`AvifDecoder`] — the [`DecodeImage`](gamut_core::DecodeImage) entry point for the primary
//!   image, to [`Rgba8`](gamut_core::Rgba8) or [`Rgba16`](gamut_core::Rgba16) (colour conversion,
//!   alpha, `iovl` compositing, `clap`/`irot`/`imir`), to [`Rgb8`](gamut_core::Rgb8) or
//!   [`Rgb16`](gamut_core::Rgb16), which refuse real transparency unless
//!   [`AvifDecoder::with_convert_policy`] says how to remove it, or to its planar samples with
//!   [`AvifDecoder::decode_planar`]; [`AvifDecoder::metadata`] reads the Exif/XMP/ICC payloads.
//! - [`AvifContainer`] — the **total, byte-accounting** representation: every input byte maps to
//!   exactly one [`Segment`] (box / appended motion-photo stream / trailer), and unconsumed
//!   `meta` boxes surface as [`UnknownBox`]es — it is structurally impossible to ignore bits. Its
//!   [`image`](AvifContainer::image) is the role-typed [`HeifImage`]; the AV1-specific lenses are
//!   [`AvifContainer::av1_config`], [`AvifContainer::av1_sequence_header`] and
//!   [`AvifContainer::is_av1_still`].
//! - [`Av1`] — the binding itself, which decodes **any** item of a [`HeifImage`] through
//!   `gamut-heif`'s surfaces.
//!
//! The whole pipeline is validated differentially against **libavif + dav1d**
//! (`tests/conformance.rs`). Every surface decodes under the workspace's [`DecodeLimits`] —
//! libavif's default dimension and pixel caps, checked before the buffer they size is allocated —
//! and the [`DecodeOptions`] per-call caps on AV1 decodes and derived-item evaluations, so a
//! hostile file is refused with a typed error rather than exhausting memory or time.
//!
//! # Examples
//!
//! Decode an AVIF file through a caller-supplied [`Av1CodestreamDecoder`]. The stub here returns a
//! solid-gray monochrome frame; a real decoder wraps a platform AV1 decoder (dav1d,
//! VideoToolbox, VAAPI, MediaCodec, …), typically bridging the config + payload into one stream
//! with [`Av1Config::full_stream`].
//!
//! ```
//! use gamut_avif::{
//!     Av1CodestreamDecoder, Av1Config, AvifContainer, AvifDecoder, DecodeLimits, DecodedFrame,
//! };
//! use gamut_color::ChromaSubsampling;
//! use gamut_core::{DecodeImage, Dimensions, ImageBuf, Result, Rgba8};
//! use gamut_isobmff::{IsoBmffImage, Item, Property, PropertyKind};
//!
//! // A stub AV1 decoder: ignores the codestream and returns a 2x2 solid-gray monochrome frame.
//! struct GrayStub;
//! impl Av1CodestreamDecoder for GrayStub {
//!     fn supports(&mut self, _config: &Av1Config) -> bool {
//!         true
//!     }
//!     fn decode_still(&mut self, _config: &Av1Config, _payload: &[u8], _limits: DecodeLimits) -> Result<DecodedFrame> {
//!         let size = Dimensions::new(2, 2)?;
//!         DecodedFrame::new(size, 8, ChromaSubsampling::Cs400, vec![128; 4], vec![], vec![])
//!     }
//! }
//!
//! // A minimal AV1 still: one av01 item with a monochrome av1C and a conforming payload
//! // (a reduced-still-picture sequence header OBU + a frame OBU).
//! let img = IsoBmffImage::new(
//!     *b"avif",
//!     vec![*b"avif", *b"mif1", *b"miaf"],
//!     1,
//!     vec![
//!         Item::new(1, *b"av01")
//!             .with_properties(vec![Property::new(
//!                 true,
//!                 PropertyKind::CodecConfiguration {
//!                     kind: *b"av1C",
//!                     // marker+version; profile 0; monochrome, subsampling (1,1)
//!                     data: vec![0x81, 0x00, 0x1C, 0x00],
//!                 },
//!             )])
//!             // Sequence header OBU (reduced_still_picture_header = 1, 2x2, 8-bit monochrome, no
//!             // colour description, studio range) + frame OBU.
//!             .with_payload(vec![0x0A, 0x04, 0x18, 0x00, 0x30, 0x11, 0x32, 0x03, 0xAA, 0xBB, 0xCC]),
//!     ],
//! );
//! let bytes = img.to_bytes().unwrap();
//!
//! let container = AvifContainer::parse(&bytes).unwrap();
//! assert!(container.is_av1_still());
//! assert_eq!(container.image().primary_item().id(), 1);
//!
//! // The item has no `colr`, so the RGBA surface takes its colour from this sequence header.
//! let header = container.av1_sequence_header(1).unwrap();
//! assert_eq!((header.max_frame_width, header.max_frame_height), (2, 2));
//! assert_eq!(header.color.bit_depth, gamut_color::BitDepth::Eight);
//! assert!(!header.color.cicp.full_range);
//!
//! // Decode the primary image to RGBA through the stub decoder.
//! let rgba: ImageBuf<Rgba8> = AvifDecoder::new().with_backend(GrayStub).decode_image(&bytes).unwrap();
//! assert_eq!((rgba.width(), rgba.height()), (2, 2));
//! assert_eq!(rgba.as_samples()[3], 255); // opaque (no alpha auxiliary)
//! ```
//!
//! # The encode-backend seam (issue #274)
//!
//! Symmetrically, the AV1 codestream on the **write** side is pluggable: [`AvifEncoder`] encodes
//! with [`gamut_av1`] by default, and [`AvifEncoder::with_backend`] adds
//! [`Av1CodestreamEncoder`] backends that are tried ahead of it in the order they were added
//! (`gamut-av1` is the implicit tail). [`AbiAv1Encoder`] bridges the shared
//! [`gamut_codec_abi`] seam — and hence any C/`-sys` encoder — onto that trait, as
//! [`AbiAv1Decoder`] does for a decoder and [`Av1CodestreamDecoder`]. An encoder with no
//! backend is byte-for-byte the encoder this crate has always been. Both directions share the
//! workspace's registry contract: `supports` returning `false` is the only fall-through, and a
//! backend that accepts a job and then fails returns its error unchanged.
//!
//! Encoding:
//!
//! ```
//! use gamut_avif::AvifEncoder;
//! use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8};
//!
//! // A 2×2 8-bit RGB image, row-major (red, green, blue, yellow).
//! let pixels = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
//! let image = ImageRef::<Rgb8>::new(&pixels, Dimensions::new(2, 2)?)?;
//!
//! // Lossless by default; `AvifEncoder::lossy(quality)` trades fidelity for a smaller file.
//! let avif = AvifEncoder::new().encode_to_vec(image)?;
//! assert_eq!(&avif[4..8], b"ftyp");
//! # Ok::<(), gamut_core::Error>(())
//! ```
//!
//! # Content credentials (C2PA)
//!
//! A C2PA manifest store is bound to the finished file, so it cannot be handed to the encoder
//! complete. The encoder therefore **reserves**: [`AvifEncoder::with_c2pa_reserved`] writes the
//! C2PA `ContentProvenanceBox` — a top-level `uuid` box with user type [`C2PA_UUID`], after
//! `ftyp` (C2PA 2.4 §A.5.1, §A.5.3) — around a slot of zero bytes, and
//! [`AvifEncoder::encode_with_report`] appends the bytes `encode_image` would and reports the
//! slot's range ([`AvifEncodeReport::c2pa`]), which an external signer patches in place; nothing
//! after the slot moves. [`AvifEncoder::with_c2pa`] writes a store already computed over this exact
//! output. On read, [`AvifContainer::c2pa_slot`] / [`AvifContainer::c2pa_slots`] report each
//! located [`C2paSlot`] — slot bytes, file range and [`C2paBoxPurpose`], with
//! [`C2paSlot::store`] trimming the slot to the store's own JUMBF length. The framing is
//! `gamut-isobmff`'s, the same lens `gamut-heic` reads through, and
//! [`AvifContainer::c2pa_summary`] is `gamut-heif`'s shared [`C2paSummary`]. The store is
//! opaque throughout: nothing here validates it, and the range is for patching and byte
//! accounting, not a hash exclusion range (BMFF assets bind by box path, §18.6).
//!
//! # Supported / deferred
//!
//! gamut is image-first, so only the still-image (intra) subset of AV1 is in scope — no sequences or
//! animation. **Supported:** 8- and 16-bit RGB and RGBA input and 8-bit grayscale (the five
//! layouts above), and caller-supplied 8/10/12-bit YCbCr or GBR planes ([`RawPlanes`]); **lossless** (the default, decoded output bit-exact to the input at the coded depth)
//! and **lossy** ([`AvifEncoder::lossy`], `quality` `0..=100`) AV1 intra coding — lossless at
//! 4:4:4 through the identity matrix, lossy through **BT.709 YCbCr** by default, with BT.601 /
//! BT.2020-NCL and studio range selectable ([`AvifEncoder::with_matrix`] /
//! [`AvifEncoder::with_range`]) at 4:2:0 (the lossy default), 4:2:2 or 4:4:4
//! ([`AvifEncoder::with_chroma`]); a coded depth of 8, 10 or 12 bits
//! ([`AvifEncoder::with_bit_depth`]); **alpha** as a monochrome auxiliary item with its own
//! quality and premultiplication mode ([`AvifEncoder::with_alpha_quality`] /
//! [`AvifEncoder::with_alpha_mode`]); an encode-**effort** preset trading mode-decision search for
//! time ([`AvifEncoder::with_effort`], `gamut-av1`'s [`Effort`]); a **tile layout**, fixed or
//! libavif's size-picked one ([`AvifEncoder::with_tiling`] over `gamut-av1`'s [`Tiling`] /
//! [`AvifEncoder::with_auto_tiling`]), that a thread budget ([`AvifEncoder::with_threads`])
//! codes in parallel without changing a byte; `irot`/`imir` display
//! orientation ([`AvifEncoder::with_orientation`]), a `clap` crop and a `pasp` pixel aspect ratio
//! ([`AvifEncoder::with_clean_aperture`] / [`AvifEncoder::with_pixel_aspect_ratio`]), and a
//! **thumbnail** item ([`AvifEncoder::with_thumbnail`]); the **colour and metadata surface** — CICP primaries and transfer
//! ([`AvifEncoder::with_primaries`] / [`AvifEncoder::with_transfer`]), HDR `clli` / `mdcv`
//! metadata ([`AvifEncoder::with_content_light_level`] /
//! [`AvifEncoder::with_mastering_display`]), an embedded ICC profile
//! ([`AvifEncoder::with_icc_profile`]), Exif / XMP items
//! ([`AvifEncoder::with_exif`] / [`AvifEncoder::with_xmp`]), and a reserved or written C2PA
//! manifest store (above) — with the optional **`metadata`** Cargo feature, the same items are
//! also wired to the `gamut-metadata` facade's typed models (`AvifEncoder` implements its
//! `MetadataSink`, whose `with_metadata` / `with_encoded_metadata` embed a unified `Metadata`,
//! and the [`RawMetadata`] [`AvifDecoder::metadata`] returns parses into one through its
//! `TypedMetadata`); and the **container decode surface** above (full read of items,
//! properties, derivations, and metadata; planar, 8-bit and high-bit-depth RGBA presentation around
//! `gamut-av1`'s decoder or a caller's). Output is validated end-to-end against `libavif` (its dav1d-backed reference
//! container decoder); the wrapped AV1 bitstream is cross-checked against `libaom` — the AV1
//! reference codec — and `dav1d` via [`gamut_av1`].
//!
//! **Deferred, planned** (tracked row-by-row against the specs in `STATUS.md`, whose disposition
//! ledger is the authority): the HDR surface beyond CICP tagging and `clli`/`mdcv` (the
//! `cclv`/`amve`/`reve`/`ndwt` properties and film grain), `grid` / `tmap` (gain-map) / `sato` derivations on the encode side, layered/progressive still images, and rate control. The built-in decoder, `gamut_av1::Av1Decoder`,
//! reconstructs 8-, 10- and 12-bit 4:2:0, 4:2:2, 4:4:4 and monochrome intra stills with every
//! in-loop filter they signal, and refuses the rest — intra block copy and film
//! grain among it — with a typed error naming the tool (`STATUS.md` §N); a pushed backend decodes
//! those. The API is not frozen: a deferred feature lands additively where it can and in a new major where it cannot.
//!
//! **Permanently out of scope** (workspace charter — gamut is image-first): image sequences and
//! tracks (the `avis`/`avio` brands) and AV1 inter-frame coding. An `avis` file that also carries
//! a `meta` primary still item is read for that still, which decodes like any other;
//! [`AvifContainer::has_image_sequence`] reports the track it leaves undecoded.
#![forbid(unsafe_code)]

// Compiles README.md's code blocks as doctests; exists only while rustdoc collects them.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod av1c;
mod backend;
mod c2pa;
mod clean_alpha;
mod config;
mod container;
mod decoder;
mod encoder;
mod info;
/// Executable laws for this crate's sample transforms, shared by its property tests and the
/// out-of-tree fuzz tier (`test-support`). Not part of the stable API; see `docs/testing.md`.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod invariants;

pub use av1c::Av1Config;
pub use backend::{
    AV1_CODEC_ID, AbiAv1Decoder, AbiAv1Encoder, Av1CodestreamDecoder, Av1CodestreamEncoder,
    Av1EncodeRequest,
};
pub use config::{AlphaMode, AvifConfig, AvifMode, OpaqueAlpha};
pub use container::AvifContainer;
pub use decoder::{Av1, AvifDecoder};
pub use encoder::{AvifEncodeReport, AvifEncoder, RawPlanes};
// The foreign types this crate's signatures name, so a caller needs no direct dependency to spell
// them.
pub use gamut_av1::{ColorConfig, Effort, SequenceHeader, Tiling};
pub use gamut_color::{
    BitDepth, ChromaSubsampling, ChromaUpsampling, ColorPrimaries, ColorRange, MatrixCoefficients,
    Planar8, Planar16, TransferCharacteristics,
};
// The workspace's one decode-limits shape, shared with every other decoder.
pub use gamut_core::{DecodeLimits, Dimensions, Orientation, RawMetadata};
// The shared HEIF layer: the item model `AvifContainer::image` returns, the decode-surface types,
// and the C2PA summary `AvifContainer::c2pa_summary` returns.
pub use gamut_heif::{
    C2PA_NOT_VALIDATED, C2paBoxPosition, C2paMerkleBox, C2paPresence, C2paStoreSummary,
    C2paSummary, C2paUnreadBox, DecodeOptions, DecodedFrame, HeifImage, HeifItem, ItemKind,
};
// The C2PA `ContentProvenanceBox` framing, the HDR and presentation property values and the segment
// walk are `gamut-isobmff`'s.
pub use gamut_isobmff::{
    C2PA_UUID, C2paBoxPurpose, C2paSlot, C2paUnreadReason, CleanAperture, ContentLightLevel,
    MasteringDisplay, PixelAspectRatio, Segment, SegmentKind, UnknownBox, UnknownBoxLocation,
};
// The facade types named in the `metadata`-feature signatures, and the two traits a caller needs
// in scope: `MetadataSink` for `AvifEncoder::with_metadata`, and `TypedMetadata` to parse the
// `RawMetadata` `AvifDecoder::metadata` returns.
#[cfg(feature = "metadata")]
pub use gamut_metadata::{EncodedMetadata, Metadata, MetadataSink, TypedMetadata};
pub use info::AvifInfo;
