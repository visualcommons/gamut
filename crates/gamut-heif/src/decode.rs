//! The decode surfaces: the derivation walk that turns an item into planar samples, and the
//! presentation pipeline that turns those into interleaved RGBA.
//!
//! # Three surfaces
//!
//! - [`HeifImage::decode_item_planar`] — the **raw** surface. It resolves an item through its
//!   derivation (coded → backend; `iden` → source; `grid` → tile assembly in the plane domain)
//!   and returns a [`DecodedFrame`] untouched by colour or transforms, at full bit depth and
//!   native chroma. `iovl` compositing is *not* on this surface (it is defined over RGBA).
//! - [`HeifImage::decode_item_rgba8`] — the **presentation** surface: planar decode (or `iovl`
//!   compositing), colour conversion, alpha merge and un-premultiplication, then the
//!   transformative properties in `ipma` order — those of an `iden`'s source and of a `grid`'s
//!   tiles before the item's own. It presents **8-bit coded frames only**, unless
//!   [`DecodeOptions::narrow_to_8bit`](crate::DecodeOptions::narrow_to_8bit) is set.
//! - [`HeifImage::decode_item_rgba16`] — the same pipeline over 16-bit samples, accepting every
//!   coded depth a [`DecodedFrame`] admits.
//!
//! Each is generic over the [`Codestream`] binding whose coded items it decodes, and takes that
//! binding's backend [`Registry`].

use std::collections::{BTreeMap, BTreeSet};

use gamut_codec_abi::Registry;
use gamut_color::{ChromaSubsampling, ColorRange};
use gamut_core::{Cicp, Dimensions, Error, ImageBuf, Result, Rgba8, Rgba16};
use gamut_isobmff::ColourInformation;

use crate::codestream::{self, Codestream};
use crate::convert::{
    Rgba, RgbaSample, apply_alpha, apply_tile_alpha, apply_transforms, check_alpha, composite_over,
    frame_to_rgba, unpremultiply,
};
use crate::frame::DecodedFrame;
use crate::image::{HeifImage, HeifItem, ItemKind, TransformativeProperty};
use crate::limits::{
    DECODED_ITEM_LIMIT, DERIVED_ITEM_LIMIT, DecodeOptions, charge, check_bytes, check_dimensions,
    check_planar_bytes, rgba_samples, try_filled,
};

/// The maximum derivation-reference nesting depth. A derived item (`grid`/`iden`/`iovl`) may
/// reference other derived items; this bounds the recursion so a deep (or, together with the
/// per-branch cycle check, a self-referential) derivation graph errors instead of overflowing the
/// stack.
pub(crate) const MAX_DERIVATION_DEPTH: usize = 8;

impl HeifImage {
    /// Decodes an item to a raw planar [`DecodedFrame`] — the surface that delivers everything,
    /// with no colour conversion or transformative properties applied (drive those from the
    /// item's [`HeifItem`] accessors).
    ///
    /// The item is resolved through its derivation, recursively, depth-limited (a self- or
    /// mutually-referential `dimg` graph errors rather than recursing forever) and work-limited
    /// (a repeated reference is evaluated again and counted again against `options`' work caps).
    /// Of `options`, only [`limits`](DecodeOptions::limits) and the work caps
    /// ([`max_decoded_items`](DecodeOptions::max_decoded_items),
    /// [`max_derived_items`](DecodeOptions::max_derived_items)) apply here; the presentation
    /// fields are the RGBA surfaces'. By item kind:
    ///
    /// - **Coded** (an item [`C::is_coded_item`](Codestream::is_coded_item) claims): its
    ///   configuration is parsed, the payload checked by
    ///   [`C::validate_still_payload`](Codestream::validate_still_payload), the declared `ispe`
    ///   checked against the limits, and the payload decoded by the first backend in `backends`
    ///   that [`supports`](Codestream::supports) it.
    /// - **`iden`**: the frame of its single `dimg` source.
    /// - **`grid`**: every tile is decoded (row-major `dimg` order) and assembled in the plane
    ///   domain onto a `columns·tile_w × rows·tile_h` canvas, then cropped to the grid's output
    ///   size (ISO/IEC 23008-12 §6.6.2.3.2). All tiles must share chroma layout, bit depth and
    ///   dimensions.
    /// - **`iovl`**: refused — overlay compositing is defined over RGBA.
    ///
    /// # Errors
    ///
    /// Under `C`'s [`ORIGIN`](Codestream::ORIGIN): an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a missing item,
    /// a coded item with no configuration, a derivation cycle, or a malformed derivation; an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for an `iovl`, a coded
    /// item of another codec, an item with an unrecognised essential property, a non-uniform
    /// grid, a derivation nested past the depth limit, an image past the limits or a count past a
    /// work cap, an allocation the system refuses, or no backend accepting an item whose binding
    /// has no built-in decoder ([`NO_BACKEND`](crate::NO_BACKEND)). The binding's and the backend's own errors propagate
    /// unchanged.
    pub fn decode_item_planar<C: Codestream>(
        &self,
        id: u32,
        backends: &Registry<C::Backend>,
        options: DecodeOptions,
    ) -> Result<DecodedFrame> {
        Walk::<C>::new(self, backends, options).planar(id)
    }

    /// Decodes an item to a presentation-ready [`ImageBuf<Rgba8>`]: planar decode (or `iovl`
    /// compositing), colour conversion, alpha-auxiliary merge, then the item's transformative
    /// properties applied in `ipma` order.
    ///
    /// **Colour policy.** Shared with [`decode_item_rgba16`](Self::decode_item_rgba16); this
    /// surface additionally presents **8-bit coded frames only**. The matrix and range come from
    /// the item's [`presentation_colour`](HeifItem::presentation_colour) — its `nclx` `colr`
    /// wherever it sits beside an ICC one. An item with no `nclx` takes that of the item whose
    /// samples it presents (for an `iden` its source, for a `grid` its first tile), followed down
    /// to the first that has one, as libheif has it. With none on the way the colour is the one the
    /// backend reported on the decoded frame ([`DecodedFrame::colour`]) and, where it reported
    /// none, [`C::signalled_colour`](Codestream::signalled_colour) of the coded item reached. One
    /// colour converts every tile of a `grid`.
    ///
    /// An ICC profile states neither matrix nor range, so an ICC-only `colr` counts as none here.
    /// The samples are not converted through the profile: they stay in the colour space it
    /// describes, and [`icc_profile`](HeifItem::icc_profile) returns it.
    ///
    /// - **Matrix 0 (identity / GBR)** — requires 4:4:4; samples are mapped directly
    ///   (`R=Cr, G=Y, B=Cb`), range-expanded for limited range as libavif does.
    /// - **Matrix 1 (BT.709), 2 (unspecified, presented as BT.601), 5/6 (BT.601, BT.470 B,G),
    ///   9 (BT.2020 non-constant luminance)** — with the `full_range` flag selecting
    ///   [`ColorRange`].
    /// - **Monochrome** — luma replicated to gray, range-expanded for limited range.
    /// - Anything else — YCgCo, the chromaticity-derived matrices, or a coded depth CICP does not
    ///   model — is refused.
    ///
    /// **Which conversion runs.** Interpolated 4:2:0 or 4:2:2 chroma goes through the
    /// H.273-derived [`YcbcrMatrix`](gamut_color::YcbcrMatrix), with the interpolated chroma kept
    /// to sixteenths of a code value. Otherwise BT.601 (or unspecified) at 8 bits uses
    /// [`gamut_color::bt601_ycbcr_to_rgb`], the libwebp-exact integer inverse, and every other
    /// (matrix, depth) pair uses [`YcbcrMatrix`](gamut_color::YcbcrMatrix).
    ///
    /// **Chroma upsampling** follows `options.chroma_upsampling`:
    /// [`Interpolated`](gamut_color::ChromaUpsampling::Interpolated) is libavif's bilinear filter
    /// ([`gamut_dsp::upsample::libavif`]) on 4:2:0 and 4:2:2;
    /// [`Nearest`](gamut_color::ChromaUpsampling::Nearest) replicates each chroma sample.
    ///
    /// **Alpha.** The item's alpha auxiliary (if any) is decoded through the same planar path,
    /// must match the master's **pre-transform** dimensions (for an `iden`, its source's as
    /// presented), and its luma plane is rescaled to the surface; transforms on the auxiliary, or
    /// below it, are not applied; [`C::ALPHA`](Codestream::ALPHA) says whether a coloured auxiliary is
    /// accepted. A `grid` with no alpha auxiliary of its own takes its tiles': each tile's
    /// auxiliary, held to that tile's dimensions, fills the tile's rectangle, and a tile without
    /// one is opaque, as libheif has it (libavif drops the alpha of every tile as soon as one has
    /// none). An `iden` with no alpha auxiliary of its own takes its source's, as libheif has it
    /// (libavif does not read `iden`). The two compose: an `iden` over a `grid`, or a tile that is
    /// itself an `iden` or a `grid`, is followed down to the items that carry the alpha. An absent
    /// alpha is opaque. Colour declared premultiplied
    /// ([`is_premultiplied`](Self::is_premultiplied)) by the item, or by any item followed from it
    /// down to the one carrying the alpha, is un-premultiplied after the merge, as libavif does,
    /// unless `options.unpremultiply` is `false`.
    ///
    /// **Transforms** are applied in `ipma` order even when it violates the MIAF constraint.
    /// `clap` crops per ISO/IEC 14496-12 §12.1.4, `irot` rotates anti-clockwise, and `imir`
    /// mirrors per ISO/IEC 23008-12:2022 §6.5.12. A derived item is built from its inputs as
    /// presented, as libheif has it: an `iden` applies its source's transforms, colour and alpha
    /// alike, before its own, and a `grid` applies each tile's before placing it, so its tiles must
    /// be uniform in the dimensions their transforms leave. A `grid` with a transform at or below a
    /// tile is therefore assembled in RGBA, where interpolated chroma does not cross tile edges.
    /// `options.ignore_transformations` skips all three, on the item and on every item below it.
    ///
    /// **Depth.** A frame deeper than 8 bits is refused unless `options.narrow_to_8bit` is set,
    /// when its samples are rescaled round-to-nearest onto `0..=255`.
    ///
    /// # Errors
    ///
    /// As [`decode_item_planar`](Self::decode_item_planar), plus an
    /// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for an unsupported
    /// colour configuration or, without `options.narrow_to_8bit`, a frame deeper than 8 bits, and an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a mismatched
    /// alpha auxiliary or an out-of-range or non-integer `clap`.
    pub fn decode_item_rgba8<C: Codestream>(
        &self,
        id: u32,
        backends: &Registry<C::Backend>,
        options: DecodeOptions,
    ) -> Result<ImageBuf<Rgba8>> {
        let (rgba, dims) = Walk::<C>::new(self, backends, options).present::<u8>(id)?;
        ImageBuf::<Rgba8>::new(rgba, dims)
    }

    /// Decodes an item to a presentation-ready **high-bit-depth** [`ImageBuf<Rgba16>`]: the
    /// pipeline of [`decode_item_rgba8`](Self::decode_item_rgba8) over 16-bit samples.
    ///
    /// **Sample scale.** Samples are normalized to the **full 16-bit range** whatever the coded
    /// depth: a 10-bit sample `s` becomes `(s·65535 + 511)/1023`, a 12-bit sample
    /// `(s·65535 + 2047)/4095`, and an 8-bit sample exactly `s·257`. Read the coded depth from the
    /// planar surface's [`DecodedFrame::bit_depth`].
    ///
    /// **Coded depth.** Any depth [`DecodedFrame`] admits (`8..=16`) is accepted. The matrixed
    /// paths additionally require a CICP-modeled depth (8, 10, 12 or 16); monochrome and identity
    /// work at every depth. Beyond 8 bits every matrix goes through
    /// [`YcbcrMatrix`](gamut_color::YcbcrMatrix).
    ///
    /// # Errors
    ///
    /// As [`decode_item_rgba8`](Self::decode_item_rgba8), except that a frame deeper than 8 bits
    /// is not refused (`options.narrow_to_8bit` has nothing to do here).
    pub fn decode_item_rgba16<C: Codestream>(
        &self,
        id: u32,
        backends: &Registry<C::Backend>,
        options: DecodeOptions,
    ) -> Result<ImageBuf<Rgba16>> {
        let (rgba, dims) = Walk::<C>::new(self, backends, options).present::<u16>(id)?;
        ImageBuf::<Rgba16>::new(rgba, dims)
    }
}

/// The refusal of a `grid` whose tiles differ in shape.
const MIXED_TILES: &str = "HEIF: grid tiles are not uniform in dimensions, chroma, or bit depth";

/// One top-level decode's walk through the derivation graph: the image and backends it reads,
/// the current branch (for the cycle and depth guard), and the work spent so far against the
/// [`DecodeOptions`] work caps. One is created per public call and threaded through every
/// recursive step, so the alpha auxiliary and every repeated reference draw on the same budget.
struct Walk<'a, C: Codestream> {
    image: &'a HeifImage,
    backends: &'a Registry<C::Backend>,
    options: DecodeOptions,
    /// The items being evaluated on the current branch, outermost first.
    stack: Vec<u32>,
    /// Backend decodes made so far.
    decoded: u32,
    /// Derived-item evaluations started so far.
    derived: u32,
    /// The dimensions the tiles of each `grid` assembled so far share, by the grid's id: what
    /// their alpha auxiliaries are held to and placed by.
    grid_tiles: BTreeMap<u32, Dimensions>,
}

/// The relations between an image's items that the RGBA surfaces read, gathered once per top-level
/// call, by [`Walk::present`], so that no step rescans the file.
struct Relations {
    /// The alpha auxiliary of each master.
    alphas: BTreeMap<u32, u32>,
    /// Every item whose presentation applies a transform, its own or that of an item its `dimg`
    /// references lead to; an `irot` of no turns is none. Empty when the options ignore
    /// transformations.
    transformed: BTreeSet<u32>,
}

impl Relations {
    fn new(image: &HeifImage, ignore_transformations: bool) -> Self {
        #[cfg(test)]
        tests::RELATIONS_GATHERED.set(tests::RELATIONS_GATHERED.get() + 1);
        // From each transformed item up through the items derived from it: every item enters
        // `pending` once per `dimg` reference to it at most, so the walk is linear in the file.
        let mut derived: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut pending = Vec::new();
        if !ignore_transformations {
            for item in image.items() {
                for &source in item.derivation_target_ids() {
                    derived.entry(source).or_default().push(item.id());
                }
                let transforms = item.transformative_properties();
                if transforms
                    .iter()
                    .any(|t| *t != TransformativeProperty::Rotation(0))
                {
                    pending.push(item.id());
                }
            }
        }
        let mut transformed = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if transformed.insert(id) {
                pending.extend(derived.remove(&id).unwrap_or_default());
            }
        }
        Self {
            alphas: image.alpha_auxiliaries(),
            transformed,
        }
    }
}

/// What the items a presentation has come through settle for the item it reaches.
#[derive(Clone, Copy)]
struct Outer {
    /// The colour of the nearest item above that carries an `nclx` `colr`, or of a `grid`'s first
    /// tile.
    colour: Option<(u16, ColorRange)>,
    /// Whether an item above carries an alpha auxiliary, which replaces any found below.
    alpha: bool,
    /// Whether an item above declares its colour premultiplied.
    premultiplied: bool,
}

/// An item as presented, transforms included.
struct Layer<T> {
    rgba: Rgba<T>,
    format: Format,
}

/// What the tiles of a `grid` must share beside their dimensions.
#[derive(Clone, Copy, PartialEq)]
struct Format {
    chroma: ChromaSubsampling,
    bit_depth: u8,
    /// The matrix coefficients and range the samples were converted with.
    colour: (u16, ColorRange),
}

/// Where the alpha of an item comes from, once every `iden` without its own is followed to its
/// source.
#[derive(Clone, Copy)]
struct AlphaSource {
    /// The item reached: the one carrying `alpha`, else the first that is not an `iden`.
    id: u32,
    /// The alpha auxiliary of `id`, if it has one.
    alpha: Option<u32>,
    /// Whether any item followed, `id` included, declares its colour premultiplied.
    premultiplied: bool,
}

impl<'a, C: Codestream> Walk<'a, C> {
    fn new(
        image: &'a HeifImage,
        backends: &'a Registry<C::Backend>,
        options: DecodeOptions,
    ) -> Self {
        Self {
            image,
            backends,
            options,
            stack: Vec::new(),
            decoded: 0,
            derived: 0,
            grid_tiles: BTreeMap::new(),
        }
    }

    /// Refuses a `width × height` image past the limits, under the binding's origin.
    fn check(&self, width: u32, height: u32) -> Result<()> {
        check_dimensions(self.options.limits, width, height, C::ORIGIN)
    }

    /// Refuses a planar frame of `width × height` in `chroma` past the byte budget, under the
    /// binding's origin.
    fn check_planar_bytes(&self, width: u32, height: u32, chroma: ChromaSubsampling) -> Result<()> {
        check_planar_bytes(self.options.limits, width, height, chroma, C::ORIGIN)
    }

    /// Refuses a `width × height` RGBA buffer of `T` samples past the byte budget.
    fn check_rgba_bytes<T>(&self, width: u32, height: u32) -> Result<()> {
        let samples = rgba_samples(width, height);
        check_bytes(self.options.limits, samples, size_of::<T>(), C::ORIGIN)
    }

    fn invalid(message: &'static str) -> Error {
        Error::invalid_input(C::ORIGIN, message)
    }

    fn unsupported(message: &'static str) -> Error {
        Error::unsupported(C::ORIGIN, message)
    }

    /// The item `id`, refusing a missing one and one carrying an essential property this reader
    /// does not recognise (MIAF §7.3.6).
    fn renderable(&self, id: u32) -> Result<HeifItem<'a>> {
        let item = self
            .image
            .item(id)
            .ok_or_else(|| Self::invalid("HEIF: item id names no item"))?;
        if item.has_unsupported_essential_property() {
            return Err(Self::unsupported(
                "HEIF: item has an unrecognised essential property",
            ));
        }
        Ok(item)
    }

    /// Runs `step` with `id` on the branch: cycle- and depth-checked on the way in, popped on the
    /// way out whatever `step` returns.
    fn nested<R>(&mut self, id: u32, step: impl FnOnce(&mut Self) -> Result<R>) -> Result<R> {
        if self.stack.contains(&id) {
            return Err(Self::invalid("HEIF: derivation reference cycle"));
        }
        if self.stack.len() >= MAX_DERIVATION_DEPTH {
            return Err(Self::unsupported("HEIF: derivation nested too deeply"));
        }
        self.stack.push(id);
        let out = step(self);
        self.stack.pop();
        out
    }

    /// Counts one derived-item evaluation, refusing it past the cap.
    fn charge_derivation(&mut self) -> Result<()> {
        self.derived = charge(
            self.derived,
            self.options.max_derived_items,
            DERIVED_ITEM_LIMIT,
            C::ORIGIN,
        )?;
        Ok(())
    }

    // ---- planar pipeline ---------------------------------------------------------------------

    fn planar(&mut self, id: u32) -> Result<DecodedFrame> {
        let item = self.renderable(id)?;
        self.nested(id, |walk| walk.planar_kind(id, item))
    }

    fn planar_kind(&mut self, id: u32, item: HeifItem<'a>) -> Result<DecodedFrame> {
        match item.kind() {
            ItemKind::CodedImage { codec } if C::is_coded_item(&codec) => self.coded(item),
            ItemKind::CodedImage { .. } => Err(Self::unsupported(
                "HEIF: coded item is not of this binding's codec",
            )),
            ItemKind::Identity => {
                let source = self.identity_source(item)?;
                self.planar(source)
            }
            ItemKind::Grid => self.grid(id, item),
            ItemKind::Overlay => Err(Self::unsupported(
                "HEIF: overlay compositing is not available on the planar surface (use the RGBA \
                 path)",
            )),
            _ => Err(Self::invalid("HEIF: item is not a decodable image")),
        }
    }

    /// The sole source of the `iden` `item`, whose evaluation this counts.
    fn identity_source(&mut self, item: HeifItem<'a>) -> Result<u32> {
        let [source] = item.derivation_target_ids() else {
            return Err(Self::invalid(
                "HEIF: iden item must reference exactly one source",
            ));
        };
        self.charge_derivation()?;
        Ok(*source)
    }

    /// The configuration and payload of a coded item of this codec.
    fn config(item: HeifItem<'a>) -> Result<(C::Config, &'a [u8])> {
        let (_, data) = item
            .codec_configuration()
            .filter(|(kind, _)| **kind == C::CONFIGURATION_BOX)
            .ok_or_else(|| Self::invalid("HEIF: coded item has no codec configuration"))?;
        Ok((C::parse_config(data)?, &item.as_isobmff_item().payload))
    }

    fn coded(&mut self, item: HeifItem<'a>) -> Result<DecodedFrame> {
        let (config, payload) = Self::config(item)?;
        // The pipeline enforces the still-image constraints before a backend sees the payload.
        C::validate_still_payload(&config, payload)?;
        // The declared size is refused before a backend is asked to allocate it, and the
        // delivered one before anything is derived from it: a backend need not honour `ispe` (or
        // the file need not carry one), so the second check is not redundant. Between the two,
        // the backend is handed the limits for the size only it can read, the codestream's.
        if let Some(declared) = item.dimensions() {
            self.check(declared.width(), declared.height())?;
        }
        self.decoded = charge(
            self.decoded,
            self.options.max_decoded_items,
            DECODED_ITEM_LIMIT,
            C::ORIGIN,
        )?;
        let frame = codestream::run::<C>(self.backends, &config, payload, self.options.limits)?;
        self.check(frame.width(), frame.height())?;
        self.check_planar_bytes(frame.width(), frame.height(), frame.chroma())?;
        Ok(frame)
    }

    /// The assembled `grid`; the dimensions its tiles share are left in `grid_tiles`.
    fn grid(&mut self, id: u32, item: HeifItem<'a>) -> Result<DecodedFrame> {
        self.charge_derivation()?;
        // `grid_for` validates the payload and that the tile count equals rows * columns.
        let grid = self.image.grid_for(id, C::ORIGIN)?;
        let cols = usize::from(grid.columns);
        let rows = usize::from(grid.rows);
        let output = (grid.output_width, grid.output_height);
        // The declared output is refused before a single tile is decoded.
        self.check(output.0, output.1)?;

        // A grid always has >= 1 tile (rows, columns are >= 1), and the first fixes the tile
        // size, so the canvas the tiles fill is checked before a second tile is decoded and
        // every later tile is held to the first's shape as it arrives: the tiles held at once
        // never outgrow the limits.
        let mut tiles: Vec<DecodedFrame> = Vec::with_capacity(cols * rows);
        for &tile_id in item.derivation_target_ids() {
            let tile = self.planar(tile_id)?;
            match tiles.first() {
                None => {
                    let (w, h) = self.check_grid_canvas((cols, rows), tile.dimensions(), output)?;
                    self.check_planar_bytes(w, h, tile.chroma())?;
                }
                Some(first) if !same_shape(first, &tile) => {
                    return Err(Self::unsupported(MIXED_TILES));
                }
                Some(_) => {}
            }
            tiles.push(tile);
        }
        // In range: a grid has at least one tile.
        self.grid_tiles.insert(id, tiles[0].dimensions());
        assemble_grid(&tiles, cols, output, C::ORIGIN)
    }

    /// Checks a grid's tiled canvas — `columns·tile_w × rows·tile_h`, the samples its tiles hold
    /// before the crop — once the first tile has fixed the tile size: the arithmetic is checked,
    /// the declared output must be non-empty and fit within the canvas (ISO/IEC 23008-12
    /// §6.6.2.3.2), and the canvas itself must be within the dimensional limits. Returns its
    /// size.
    ///
    /// Holding the canvas, not only the output, to the limits is what bounds the memory the
    /// decoded tiles occupy together, so the planar path holds its bytes to the budget too, as a
    /// planar frame in the tile's chroma layout. It refuses a grid whose tiles overhang its output
    /// by enough to cross a limit the output itself respects; raise the limits to accept one. The
    /// cropped output frame is no larger than the canvas, so it needs no byte check of its own.
    fn check_grid_canvas(
        &self,
        (cols, rows): (usize, usize),
        tile: Dimensions,
        (ow, oh): (u32, u32),
    ) -> Result<(u32, u32)> {
        let canvas_w = (cols as u32)
            .checked_mul(tile.width())
            .ok_or_else(|| Self::invalid("HEIF: grid canvas width overflow"))?;
        let canvas_h = (rows as u32)
            .checked_mul(tile.height())
            .ok_or_else(|| Self::invalid("HEIF: grid canvas height overflow"))?;
        if ow == 0 || oh == 0 || ow > canvas_w || oh > canvas_h {
            return Err(Self::invalid(
                "HEIF: grid output dimensions exceed the tiled canvas",
            ));
        }
        self.check(canvas_w, canvas_h)?;
        Ok((canvas_w, canvas_h))
    }

    // ---- RGBA pipeline -----------------------------------------------------------------------

    /// The top-level call of the RGBA surfaces: item `id` as presented, under the image's relations
    /// gathered here for every step below.
    fn present<T: RgbaSample>(&mut self, id: u32) -> Result<(Vec<T>, Dimensions)> {
        let relations = Relations::new(self.image, self.options.ignore_transformations);
        self.rgba(id, &relations)
    }

    /// The shared RGBA pipeline, generic over the presentation sample width. Returns the
    /// interleaved buffer and its post-transform dimensions rather than an `ImageBuf`, so the
    /// overlay recursion can composite sub-images without allocating and revalidating one per
    /// sub-item.
    fn rgba<T: RgbaSample>(
        &mut self,
        id: u32,
        relations: &Relations,
    ) -> Result<(Vec<T>, Dimensions)> {
        let item = self.renderable(id)?;
        let (rgba, w, h) = if item.kind() == ItemKind::Overlay {
            self.charge_derivation()?;
            let canvas = self.nested(id, |walk| walk.overlay::<T>(id, item, relations))?;
            self.transform(item, canvas)?
        } else {
            let outer = Outer {
                colour: None,
                alpha: false,
                premultiplied: false,
            };
            self.layer(id, outer, relations)?.rgba
        };
        Ok((rgba, Dimensions::new(w, h)?))
    }

    /// Applies `item`'s own transformative properties, unless the options ignore them.
    fn transform<T: RgbaSample>(&self, item: HeifItem<'a>, rgba: Rgba<T>) -> Result<Rgba<T>> {
        if self.options.ignore_transformations {
            return Ok(rgba);
        }
        apply_transforms(item.transformative_properties(), rgba, C::ORIGIN)
    }

    /// Item `id` as presented under what `outer` settles: its samples, or those of the items it is
    /// derived from as they present, then its own alpha, then its own transforms.
    fn layer<T: RgbaSample>(
        &mut self,
        id: u32,
        outer: Outer,
        relations: &Relations,
    ) -> Result<Layer<T>> {
        let item = self.renderable(id)?;
        let colour = outer.colour.or_else(|| nclx_colour(item));
        let own_alpha = relations.alphas.get(&id).filter(|_| !outer.alpha);
        let inner = Outer {
            colour,
            alpha: outer.alpha || own_alpha.is_some(),
            premultiplied: outer.premultiplied || self.image.is_premultiplied(id),
        };
        let tiles = item.derivation_target_ids();
        let Layer {
            rgba: (mut rgba, w, h),
            format,
        } = match item.kind() {
            ItemKind::Identity => {
                let source = self.identity_source(item)?;
                self.nested(id, |walk| walk.layer(source, inner, relations))?
            }
            ItemKind::Grid if tiles.iter().any(|id| relations.transformed.contains(id)) => {
                self.nested(id, |walk| walk.layered_grid(id, tiles, inner, relations))?
            }
            _ => self.converted(id, inner, relations)?,
        };
        if let Some(&alpha_id) = own_alpha {
            let alpha = self.alpha(alpha_id)?;
            apply_alpha(&mut rgba, (w, h), &alpha, C::ALPHA, C::ORIGIN)?;
            // `prem` names the alpha the colour was multiplied by; with none merged there is
            // nothing to divide by, so the declaration is moot (libavif likewise ignores it).
            if self.options.unpremultiply && inner.premultiplied {
                unpremultiply(&mut rgba);
            }
        }
        Ok(Layer {
            rgba: self.transform(item, (rgba, w, h))?,
            format,
        })
    }

    /// Item `id` decoded in the plane domain and converted, with the alphas of its tiles if it is a
    /// `grid` and `outer` has none; neither its own alpha nor its own transforms are applied.
    fn converted<T: RgbaSample>(
        &mut self,
        id: u32,
        outer: Outer,
        relations: &Relations,
    ) -> Result<Layer<T>> {
        // The planar path applies its own cycle/depth guard for `id`, and its own limits: a frame
        // it returns is within the dimensional ones, so the RGBA buffer sized from it is too. Its
        // bytes are not: four samples a pixel can outgrow a budget the planar frame fits, so the
        // buffer is charged before the conversion allocates it.
        let frame = self.planar(id)?;
        let (w, h) = (frame.width(), frame.height());
        self.check_rgba_bytes::<T>(w, h)?;
        let format = Format {
            chroma: frame.chroma(),
            bit_depth: frame.bit_depth(),
            colour: match outer.colour {
                Some(colour) => colour,
                None => self.inherited_colour(id, &frame)?,
            },
        };
        let mut rgba = frame_to_rgba::<T>(
            &frame,
            format.colour,
            self.options.chroma_upsampling,
            self.options.narrow_to_8bit,
            C::ORIGIN,
        )?;
        if !outer.alpha {
            let source = AlphaSource {
                id,
                alpha: None,
                premultiplied: outer.premultiplied,
            };
            let alphas = &relations.alphas;
            self.merge_tile_alphas(&mut rgba, w as usize, alphas, source, (0, 0), (w, h))?;
        }
        Ok(Layer {
            rgba: (rgba, w, h),
            format,
        })
    }

    /// The `grid` `id` assembled from its `tiles` as they present, for one whose tiles carry
    /// transforms: those apply to a tile before it is placed, and in RGBA, where a crop or a turn
    /// need not respect the chroma sampling. The tiles are decoded and placed one at a time, so no
    /// more than one is held.
    fn layered_grid<T: RgbaSample>(
        &mut self,
        id: u32,
        tiles: &[u32],
        outer: Outer,
        relations: &Relations,
    ) -> Result<Layer<T>> {
        self.charge_derivation()?;
        let grid = self.image.grid_for(id, C::ORIGIN)?;
        let (cols, rows) = (usize::from(grid.columns), usize::from(grid.rows));
        let (ow, oh) = (grid.output_width, grid.output_height);
        // The declared output is refused before a single tile is decoded.
        self.check(ow, oh)?;

        // In range: `grid_for` held the count to `rows · columns`, each at least 1.
        let Layer {
            rgba: (first, tw, th),
            format,
        } = self.layer::<T>(tiles[0], outer, relations)?;
        self.check_grid_canvas((cols, rows), Dimensions::new(tw, th)?, (ow, oh))?;
        self.check_rgba_bytes::<T>(ow, oh)?;
        let len = rgba_samples(ow, oh)
            .ok_or_else(|| Self::unsupported("HEIF: grid output overflows usize"))?;
        let mut canvas = try_filled(len, T::default(), C::ORIGIN)?;
        paste_tile(&mut canvas, ow, &first, tw, (0, 0));
        drop(first);
        // Every tile converts with the first's colour, as in the plane domain.
        let outer = Outer {
            colour: Some(format.colour),
            ..outer
        };
        for (i, &tile_id) in tiles.iter().enumerate().skip(1) {
            let tile = self.layer::<T>(tile_id, outer, relations)?;
            let (rgba, w, h) = tile.rgba;
            if (w, h, tile.format) != (tw, th, format) {
                return Err(Self::unsupported(MIXED_TILES));
            }
            // Inside the canvas `check_grid_canvas` held to `u32` sides.
            let at = ((i % cols) as u32 * tw, (i / cols) as u32 * th);
            paste_tile(&mut canvas, ow, &rgba, tw, at);
        }
        Ok(Layer {
            rgba: (canvas, ow, oh),
            format,
        })
    }

    /// The planar decode of alpha auxiliary `id`, on a branch of its own: it is not derived from
    /// the item it is merged into, so neither the cycle nor the depth guard counts the items above.
    fn alpha(&mut self, id: u32) -> Result<DecodedFrame> {
        let branch = std::mem::take(&mut self.stack);
        let alpha = self.planar(id);
        self.stack = branch;
        alpha
    }

    /// Follows item `id` through every `iden` without an alpha auxiliary of its own to the item
    /// whose alpha it presents. `alphas` is the image's (master, alpha) relation, and
    /// `premultiplied` whether an item `id` was reached from already declared it.
    ///
    /// As for [`inherited_colour`](Self::inherited_colour), the planar walk has followed these same
    /// `dimg` edges under its guard, so the hop bound is never what stops this.
    fn alpha_source(
        &self,
        alphas: &BTreeMap<u32, u32>,
        mut id: u32,
        mut premultiplied: bool,
    ) -> AlphaSource {
        let mut alpha = None;
        for _ in 0..MAX_DERIVATION_DEPTH {
            premultiplied = premultiplied || self.image.is_premultiplied(id);
            alpha = alphas.get(&id).copied();
            let item = self.image.item(id);
            match item.map(|item| (item.kind(), item.derivation_target_ids())) {
                Some((ItemKind::Identity, [source])) if alpha.is_none() => id = *source,
                _ => break,
            }
        }
        AlphaSource {
            id,
            alpha,
            premultiplied,
        }
    }

    /// Merges the alphas of a `grid`'s tiles into an opaque RGBA buffer `canvas_w` pixels wide,
    /// each over the rectangle its master fills; an item that is not a `grid` has none. The grid's
    /// top-left corner lies at `at`, and only the `visible` pixels from there are its to write: a
    /// grid that is itself a tile must not reach its neighbours through the overhang its own
    /// output cropped. The alphas are decoded and merged one at a time, so no more than one is
    /// held.
    ///
    /// The recursion follows the `dimg` edges the planar walk has already followed under its
    /// cycle and depth guard and its work caps, so it is as deep and as long as that walk at most.
    fn merge_tile_alphas<T: RgbaSample>(
        &mut self,
        rgba: &mut [T],
        canvas_w: usize,
        alphas: &BTreeMap<u32, u32>,
        grid: AlphaSource,
        at: (u64, u64),
        visible: (u32, u32),
    ) -> Result<()> {
        let Some(tile) = self.grid_tiles.get(&grid.id).copied() else {
            return Ok(());
        };
        let cols = usize::from(self.image.grid_for(grid.id, C::ORIGIN)?.columns);
        let (tw, th) = (tile.width(), tile.height());
        let targets = self.renderable(grid.id)?.derivation_target_ids();
        for (i, &tile_id) in targets.iter().enumerate() {
            // Inside the canvas `check_grid_canvas` held to `u32` sides.
            let (x, y) = ((i % cols) as u32 * tw, (i / cols) as u32 * th);
            let kept = (
                visible.0.saturating_sub(x).min(tw),
                visible.1.saturating_sub(y).min(th),
            );
            // A sum of at most `MAX_DERIVATION_DEPTH` `u32`s.
            let at = (at.0 + u64::from(x), at.1 + u64::from(y));
            let source = self.alpha_source(alphas, tile_id, grid.premultiplied);
            let Some(alpha_id) = source.alpha else {
                self.merge_tile_alphas(rgba, canvas_w, alphas, source, at, kept)?;
                continue;
            };
            let mut alpha = self.alpha(alpha_id)?;
            check_alpha((tw, th), &alpha, C::ALPHA, C::ORIGIN)?;
            if kept.0 == 0 || kept.1 == 0 {
                // The crop dropped the whole tile.
                continue;
            }
            if kept != (tw, th) {
                alpha = assemble_grid(&[alpha], 1, kept, C::ORIGIN)?;
            }
            // Something is kept, so `at` lies inside the buffer.
            let at = (at.0 as usize, at.1 as usize);
            let premultiplied = self.options.unpremultiply && source.premultiplied;
            apply_tile_alpha(rgba, canvas_w, at, &alpha, premultiplied);
        }
        Ok(())
    }

    fn overlay<T: RgbaSample>(
        &mut self,
        id: u32,
        item: HeifItem<'a>,
        relations: &Relations,
    ) -> Result<Rgba<T>> {
        // `overlay_for` validates the payload holds exactly one offset per `dimg` reference.
        let overlay = self.image.overlay_for(id, C::ORIGIN)?;
        let (ow, oh) = (overlay.output_width, overlay.output_height);
        // The declared canvas is refused before it is allocated (or any input decoded).
        self.check(ow, oh)?;
        let len = rgba_samples(ow, oh)
            .filter(|_| ow != 0 && oh != 0)
            .ok_or_else(|| Self::invalid("HEIF: overlay canvas is empty or too large"))?;
        self.check_rgba_bytes::<T>(ow, oh)?;
        // The `canvas_fill_value` channels are 16-bit; narrowing to a smaller sample takes the
        // most significant bits (ISO/IEC 23008-12 §6.6.2.4), deliberately *not* the
        // round-to-nearest rescale used for coded samples.
        let fill = overlay.canvas_fill_value.map(T::from_canvas_fill);
        let mut canvas = try_filled(len, T::default(), C::ORIGIN)?;
        for px in canvas.as_chunks_mut::<4>().0 {
            *px = fill;
        }
        for (&input_id, offset) in item.derivation_target_ids().iter().zip(&overlay.offsets) {
            let (src, dims) = self.rgba::<T>(input_id, relations)?;
            composite_over(
                &mut canvas,
                (ow, oh),
                &src,
                (dims.width(), dims.height()),
                (offset.horizontal, offset.vertical),
            );
        }
        Ok((canvas, ow, oh))
    }

    /// The matrix coefficients and range the RGBA surfaces de-matrix item `id`'s decoded `frame`
    /// with: the `nclx` `colr` of the first item to carry one on the way from `id` down to the
    /// coded item whose samples it presents, else the colour the backend reported on the frame
    /// ([`DecodedFrame::colour`]), else the colour that coded item's codestream signals. The way
    /// down goes through a `grid`'s **first** tile (the one libheif takes an absent `colr` from,
    /// and libavif an absent signal) and an `iden`'s sole source.
    ///
    /// It is only reached after the planar walk has followed these same `dimg` edges under its
    /// cycle and depth guard, so the chain is at most [`MAX_DERIVATION_DEPTH`] items long and the
    /// hop bound is never what stops it. The bound is there so termination does not rest on that
    /// argument alone (#890).
    fn inherited_colour(&self, mut id: u32, frame: &DecodedFrame) -> Result<(u16, ColorRange)> {
        for _ in 0..MAX_DERIVATION_DEPTH {
            let Some(item) = self.image.item(id) else {
                break;
            };
            if let Some(colour) = nclx_colour(item) {
                return Ok(colour);
            }
            match (item.kind(), item.derivation_target_ids()) {
                (ItemKind::Grid | ItemKind::Identity, [first, ..]) => id = *first,
                _ => break,
            }
        }
        if let Some(reported) = frame.colour() {
            return Ok(matrix_and_range(reported));
        }
        let item = self
            .image
            .item(id)
            .ok_or_else(|| Self::invalid("HEIF: item id names no item"))?;
        let (config, payload) = Self::config(item)?;
        C::signalled_colour(&config, payload).map(matrix_and_range)
    }
}

/// The matrix coefficients and range `item`'s own `nclx` `colr` states, if it carries one. An ICC
/// profile states neither, so an ICC-only `colr` is as good as none.
fn nclx_colour(item: HeifItem<'_>) -> Option<(u16, ColorRange)> {
    match item.presentation_colour() {
        Some(ColourInformation::Nclx(nclx)) => Some(matrix_and_range(*nclx)),
        _ => None,
    }
}

/// The matrix coefficients and range of a CICP signal.
fn matrix_and_range(cicp: Cicp) -> (u16, ColorRange) {
    let range = if cicp.full_range {
        ColorRange::Full
    } else {
        ColorRange::Limited
    };
    (cicp.matrix_coefficients, range)
}

/// Copies an RGBA `tile`, `tile_w` pixels wide, into a `canvas` `canvas_w` pixels wide with its
/// top-left corner at `(x, y)`, dropping what overhangs the canvas.
fn paste_tile<T: RgbaSample>(
    canvas: &mut [T],
    canvas_w: u32,
    tile: &[T],
    tile_w: u32,
    (x, y): (u32, u32),
) {
    let (canvas, tile) = (canvas.as_chunks_mut::<4>().0, tile.as_chunks::<4>().0);
    let rows = canvas.chunks_exact_mut(canvas_w as usize).skip(y as usize);
    for (row, pixels) in rows.zip(tile.chunks_exact(tile_w as usize)) {
        for (to, from) in row.iter_mut().skip(x as usize).zip(pixels) {
            *to = *from;
        }
    }
}

/// Whether two tiles share dimensions, chroma layout and bit depth.
fn same_shape(a: &DecodedFrame, b: &DecodedFrame) -> bool {
    (a.dimensions(), a.chroma(), a.bit_depth()) == (b.dimensions(), b.chroma(), b.bit_depth())
}

/// Assembles uniform `tiles` (row-major, `cols` per row) into a frame cropped to `output`, which
/// the caller has checked lies within the tiled canvas.
fn assemble_grid(
    tiles: &[DecodedFrame],
    cols: usize,
    (ow, oh): (u32, u32),
    origin: &'static str,
) -> Result<DecodedFrame> {
    // In range: `grid` pushes one tile per `dimg` target, `grid_for` held that count to
    // `rows · columns`, and `ImageGrid::parse` reads each as an 8-bit `minus_one` plus one, so
    // there are 1..=65536 tiles.
    let first = &tiles[0];
    let (chroma, bit_depth, tile) = (first.chroma(), first.bit_depth(), first.dimensions());
    let plane = |pick: fn(&DecodedFrame) -> &[u16], (tw, th): (u32, u32), (pw, ph): (u32, u32)| {
        assemble_plane(
            tiles,
            pick,
            cols,
            (tw as usize, th as usize),
            (pw as usize, ph as usize),
            origin,
        )
    };
    let y = plane(DecodedFrame::y, (tile.width(), tile.height()), (ow, oh))?;
    let (cb, cr) = if chroma == ChromaSubsampling::Cs400 {
        (Vec::new(), Vec::new())
    } else {
        let tile_chroma = chroma.chroma_dimensions(tile.width(), tile.height());
        let out_chroma = chroma.chroma_dimensions(ow, oh);
        (
            plane(DecodedFrame::cb, tile_chroma, out_chroma)?,
            plane(DecodedFrame::cr, tile_chroma, out_chroma)?,
        )
    };
    let frame = DecodedFrame::new(Dimensions::new(ow, oh)?, bit_depth, chroma, y, cb, cr)?;
    // The grid presents with its first tile's reported colour, the tile `signalled_colour` reads
    // when none was reported.
    Ok(match first.colour() {
        Some(colour) => frame.with_colour(colour),
        None => frame,
    })
}

/// Assembles one plane of a grid directly into its cropped output: each output sample reads the
/// covering tile's plane, so the tile canvas (`columns·tile_pw × rows·tile_ph`) is sampled and
/// cropped to `out_pw × out_ph` in a single pass. `out_pw <= columns·tile_pw` and
/// `out_ph <= rows·tile_ph` are guaranteed by the caller, so the tile index is always in range.
fn assemble_plane(
    tiles: &[DecodedFrame],
    plane: fn(&DecodedFrame) -> &[u16],
    cols: usize,
    (tile_pw, tile_ph): (usize, usize),
    (out_pw, out_ph): (usize, usize),
    origin: &'static str,
) -> Result<Vec<u16>> {
    // The output is within the caller's `max_pixels`, a `u64` that can exceed a 32-bit `usize`.
    let len = out_pw
        .checked_mul(out_ph)
        .ok_or_else(|| Error::unsupported(origin, "HEIF: grid output overflows usize"))?;
    let mut out = try_filled(len, 0u16, origin)?;
    for (i, sample) in out.iter_mut().enumerate() {
        let (ox, oy) = (i % out_pw, i / out_pw);
        let tile = &tiles[(oy / tile_ph) * cols + ox / tile_pw];
        *sample = plane(tile)[(oy % tile_ph) * tile_pw + ox % tile_pw];
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::{Arc, Mutex};

    use gamut_codec_abi::Registry;
    use gamut_core::{DecodeLimits, ErrorKind, Orientation};
    use gamut_isobmff::{
        ImageGrid, ImageOverlay, IsoBmffImage, Item, ItemReference, OverlayOffset, Property,
        PropertyKind,
    };

    use super::*;
    use crate::invariants::{STUB_ORIGIN, StubBackend, StubCodec};
    use crate::{BACKEND_POISONED, BYTE_LIMIT, DIMENSION_LIMIT, NO_BACKEND, PIXEL_LIMIT};

    std::thread_local! {
        /// How many times [`Relations::new`] has run on this thread.
        pub(super) static RELATIONS_GATHERED: Cell<u32> = const { Cell::new(0) };
    }

    /// The stub's `hvcC` body: `chroma` code (0 4:4:4, 3 monochrome), 8-bit, signalling
    /// `matrix` at full range.
    fn hvcc(chroma: u8, matrix: u8) -> Property {
        Property::new(
            true,
            PropertyKind::CodecConfiguration {
                kind: *b"hvcC",
                data: vec![chroma, 8, matrix, 1],
            },
        )
    }

    /// A monochrome coded item the stub decodes from `payload` (its first two bytes the size).
    fn coded(id: u32, payload: &[u8]) -> Item {
        coded_as(id, payload, hvcc(3, 1))
    }

    fn coded_as(id: u32, payload: &[u8], config: Property) -> Item {
        Item::new(id, *b"hvc1")
            .with_properties(vec![config])
            .with_payload(payload.to_vec())
    }

    fn with(item: Item, kind: PropertyKind) -> Item {
        let mut properties = item.properties.clone();
        properties.push(Property::new(false, kind));
        item.with_properties(properties)
    }

    fn derived(id: u32, item_type: [u8; 4], payload: Vec<u8>, sources: &[u32]) -> Item {
        Item::new(id, item_type)
            .with_references(vec![ItemReference::new(*b"dimg", sources.to_vec())])
            .with_payload(payload)
    }

    fn grid(id: u32, (columns, rows): (u16, u16), output: (u32, u32), tiles: &[u32]) -> Item {
        let payload = ImageGrid {
            rows,
            columns,
            output_width: output.0,
            output_height: output.1,
        }
        .to_bytes()
        .unwrap();
        derived(id, *b"grid", payload, tiles)
    }

    fn image(items: Vec<Item>) -> HeifImage {
        let primary = items[0].id;
        HeifImage::new(IsoBmffImage::new(*b"heic", vec![*b"mif1"], primary, items)).unwrap()
    }

    fn planar(image: &HeifImage, id: u32, options: DecodeOptions) -> Result<DecodedFrame> {
        image.decode_item_planar::<StubCodec>(id, &StubBackend::registry(), options)
    }

    /// Limits bounding each side at `side` and the pixel count at `pixels`.
    fn limits(side: u32, pixels: u64) -> DecodeLimits {
        DecodeLimits::new()
            .with_max_width(side)
            .with_max_height(side)
            .with_max_pixels(pixels)
    }

    /// The default options under [`limits`]`(side, pixels)`.
    fn bounded(side: u32, pixels: u64) -> DecodeOptions {
        DecodeOptions::default().with_limits(limits(side, pixels))
    }

    fn rgba8(image: &HeifImage, id: u32) -> Result<ImageBuf<Rgba8>> {
        image.decode_item_rgba8::<StubCodec>(id, &StubBackend::registry(), DecodeOptions::default())
    }

    /// The refusal `result` carries, checking it names the binding.
    fn refusal<T: core::fmt::Debug>(result: Result<T>) -> (ErrorKind, Option<&'static str>) {
        let error = result.unwrap_err();
        assert_eq!(error.origin(), Some(STUB_ORIGIN), "{error}");
        (error.kind(), error.static_message())
    }

    fn slot(declines: bool) -> Arc<Mutex<StubBackend>> {
        Arc::new(Mutex::new(StubBackend {
            declines,
            ..StubBackend::default()
        }))
    }

    #[test]
    fn a_coded_item_decodes_through_the_first_accepting_backend() {
        let (declining, accepting, later) = (slot(true), slot(false), slot(false));
        let mut backends = Registry::new();
        for s in [&declining, &accepting, &later] {
            backends.push(Arc::clone(s));
        }
        let image = image(vec![coded(1, &[2, 1, 50])]);
        let frame = image
            .decode_item_planar::<StubCodec>(1, &backends, DecodeOptions::default())
            .unwrap();
        assert_eq!((frame.width(), frame.height()), (3, 2));
        assert_eq!(frame.y(), [2, 1, 50, 2, 1, 50]);
        let decoded = |s: &Arc<Mutex<StubBackend>>| s.lock().unwrap().decoded;
        assert_eq!(
            (decoded(&declining), decoded(&accepting), decoded(&later)),
            (0, 1, 0)
        );
    }

    #[test]
    fn no_accepting_or_a_poisoned_backend_is_the_bindings_refusal() {
        let image = image(vec![coded(1, &[0, 0])]);
        let mut declining = Registry::new();
        declining.push(slot(true));
        let none = image.decode_item_planar::<StubCodec>(1, &declining, DecodeOptions::default());
        assert_eq!(refusal(none), (ErrorKind::Unsupported, Some(NO_BACKEND)));

        let poisoned = slot(false);
        let held = Arc::clone(&poisoned);
        let _ = std::thread::spawn(move || {
            let _guard = held.lock().unwrap();
            panic!("poison the backend's lock");
        })
        .join();
        let mut backends = Registry::new();
        backends.push(poisoned);
        let result = image.decode_item_planar::<StubCodec>(1, &backends, DecodeOptions::default());
        assert_eq!(
            refusal(result),
            (ErrorKind::Unsupported, Some(BACKEND_POISONED))
        );
    }

    #[test]
    fn a_backends_own_error_is_returned_unchanged() {
        // The stub hands a 7-bit depth to `DecodedFrame::new`, which refuses it under its own
        // origin: the pipeline must not re-attribute it.
        let config = Property::new(
            true,
            PropertyKind::CodecConfiguration {
                kind: *b"hvcC",
                data: vec![3, 7, 1, 1],
            },
        );
        let error = planar(
            &image(vec![coded_as(1, &[0, 0], config)]),
            1,
            DecodeOptions::default(),
        )
        .unwrap_err();
        assert_eq!(error.origin(), Some("gamut-heif"));
        assert_eq!(
            error.static_message(),
            Some("HEIF: frame bit depth out of range (8..=16)")
        );
    }

    #[test]
    fn items_the_planar_surface_cannot_decode_are_refused_by_kind() {
        let unknown_essential = coded(2, &[0, 0]).with_properties(vec![
            hvcc(3, 1),
            Property::new(
                true,
                PropertyKind::Other {
                    kind: *b"a1op",
                    data: vec![],
                },
            ),
        ]);
        let overlay = ImageOverlay {
            canvas_fill_value: [0; 4],
            output_width: 1,
            output_height: 1,
            offsets: vec![OverlayOffset {
                horizontal: 0,
                vertical: 0,
            }],
        }
        .to_bytes()
        .unwrap();
        let image = image(vec![
            coded(1, &[0, 0]),
            unknown_essential,
            Item::new(3, *b"av01").with_properties(vec![hvcc(3, 1)]),
            Item::new(4, *b"hvc1").with_payload(vec![0]),
            derived(5, *b"iden", vec![], &[1, 1]),
            derived(6, *b"iovl", overlay, &[1]),
            Item::new(7, *b"Exif"),
            coded(8, &[]),
        ]);
        let refused = |id| refusal(planar(&image, id, DecodeOptions::default()));
        assert_eq!(
            refused(99),
            (ErrorKind::InvalidInput, Some("HEIF: item id names no item"))
        );
        assert_eq!(
            refused(2),
            (
                ErrorKind::Unsupported,
                Some("HEIF: item has an unrecognised essential property")
            )
        );
        assert_eq!(
            refused(3),
            (
                ErrorKind::Unsupported,
                Some("HEIF: coded item is not of this binding's codec")
            )
        );
        assert_eq!(
            refused(4),
            (
                ErrorKind::InvalidInput,
                Some("HEIF: coded item has no codec configuration")
            )
        );
        assert_eq!(
            refused(5),
            (
                ErrorKind::InvalidInput,
                Some("HEIF: iden item must reference exactly one source")
            )
        );
        assert_eq!(refused(6).0, ErrorKind::Unsupported);
        assert_eq!(
            refused(7),
            (
                ErrorKind::InvalidInput,
                Some("HEIF: item is not a decodable image")
            )
        );
        // The binding's own still-payload check runs before any backend.
        assert_eq!(refused(8).1, Some("stub: empty payload"));
    }

    #[test]
    fn a_configuration_of_another_box_type_is_not_this_codecs() {
        let foreign = Property::new(
            true,
            PropertyKind::CodecConfiguration {
                kind: *b"av1C",
                data: vec![3, 8, 1, 1],
            },
        );
        let image = image(vec![coded_as(1, &[0, 0], foreign)]);
        assert_eq!(
            refusal(planar(&image, 1, DecodeOptions::default())).1,
            Some("HEIF: coded item has no codec configuration")
        );
    }

    #[test]
    fn a_derivation_cycle_and_an_overdeep_chain_are_refused() {
        let cycle = image(vec![
            derived(1, *b"iden", vec![], &[2]),
            derived(2, *b"iden", vec![], &[1]),
        ]);
        assert_eq!(
            refusal(planar(&cycle, 1, DecodeOptions::default())),
            (
                ErrorKind::InvalidInput,
                Some("HEIF: derivation reference cycle")
            )
        );
        // MAX_DERIVATION_DEPTH items on the branch is the most: a chain of that many `iden`s
        // above a coded item puts one item too many on it.
        let chain = |idens: u32| {
            let mut items: Vec<Item> = (1..=idens)
                .map(|id| derived(id, *b"iden", vec![], &[id + 1]))
                .collect();
            items.push(coded(idens + 1, &[0, 0]));
            image(items)
        };
        let depth = MAX_DERIVATION_DEPTH as u32;
        assert!(planar(&chain(depth - 1), 1, DecodeOptions::default()).is_ok());
        assert_eq!(
            refusal(planar(&chain(depth), 1, DecodeOptions::default())),
            (
                ErrorKind::Unsupported,
                Some("HEIF: derivation nested too deeply")
            )
        );
    }

    #[test]
    fn a_grid_assembles_its_tiles_row_major_and_crops_every_plane() {
        // Two 2×1 4:4:4 tiles side by side, cropped to 3×1. The stub's planes are the payload
        // read cyclically: luma from byte 0, Cb from byte 1, Cr from byte 2.
        let config = || hvcc(0, 1);
        let image = image(vec![
            grid(1, (2, 1), (3, 1), &[2, 3]),
            coded_as(2, &[1, 0], config()),
            coded_as(3, &[17, 0], config()),
        ]);
        let frame = planar(&image, 1, DecodeOptions::default()).unwrap();
        assert_eq!((frame.width(), frame.height()), (3, 1));
        assert_eq!(frame.y(), [1, 0, 17]);
        assert_eq!(frame.cb(), [0, 1, 0]);
        assert_eq!(frame.cr(), [1, 0, 17]);
        // Two rows of one column take the tiles top to bottom.
        let image = self::image(vec![
            grid(1, (1, 2), (2, 2), &[2, 3]),
            coded(2, &[1, 0]),
            coded(3, &[17, 0]),
        ]);
        assert_eq!(
            planar(&image, 1, DecodeOptions::default()).unwrap().y(),
            [1, 0, 17, 0]
        );
    }

    #[test]
    fn a_grid_of_multi_row_tiles_takes_each_tiles_rows_in_turn() {
        // A 2×2 grid of 2×2 tiles: the stub's luma for payload [1, 1, a, b, c] is [1, 1, a, b].
        let tile = |id: u32, t: u8| coded(id, &[1, 1, 10 + t, 20 + t, 0]);
        let image = image(vec![
            grid(1, (2, 2), (3, 4), &[2, 3, 4, 5]),
            tile(2, 0),
            tile(3, 1),
            tile(4, 2),
            tile(5, 3),
        ]);
        let frame = planar(&image, 1, DecodeOptions::default()).unwrap();
        assert_eq!(
            frame.y(),
            [1, 1, 1, 10, 20, 11, 1, 1, 1, 12, 22, 13],
            "rows: tile row 0 (top halves, bottom halves), then tile row 1"
        );
    }

    #[test]
    fn a_grid_of_mismatched_tiles_or_an_overhanging_output_is_refused() {
        let mismatched = image(vec![
            grid(1, (2, 1), (2, 1), &[2, 3]),
            coded(2, &[0, 0]),
            coded_as(3, &[0, 0], hvcc(0, 1)),
        ]);
        assert_eq!(
            refusal(planar(&mismatched, 1, DecodeOptions::default())).1,
            Some("HEIF: grid tiles are not uniform in dimensions, chroma, or bit depth")
        );
        // Two 1×1 tiles cannot fill a 3-wide output.
        let overhang = image(vec![
            grid(1, (2, 1), (3, 1), &[2, 3]),
            coded(2, &[0, 0]),
            coded(3, &[0, 0]),
        ]);
        assert_eq!(
            refusal(planar(&overhang, 1, DecodeOptions::default())).1,
            Some("HEIF: grid output dimensions exceed the tiled canvas")
        );
        // An empty output on either axis is refused by the same check, inside the canvas.
        for output in [(0, 1), (1, 0)] {
            let empty = image(vec![
                grid(1, (2, 1), output, &[2, 3]),
                coded(2, &[0, 0]),
                coded(3, &[0, 0]),
            ]);
            assert_eq!(
                refusal(planar(&empty, 1, DecodeOptions::default())).1,
                Some("HEIF: grid output dimensions exceed the tiled canvas"),
                "{output:?}"
            );
        }
    }

    #[test]
    fn a_grid_canvas_past_the_limits_is_refused_though_its_output_is_inside_them() {
        // Two 6×1 tiles make a 12×1 canvas cropped to 7×1: the output respects a 10-pixel cap,
        // the canvas the tiles fill does not.
        let image = |tile: u8| {
            self::image(vec![
                grid(1, (2, 1), (7, 1), &[2, 3]),
                coded(2, &[tile, 0]),
                coded(3, &[tile, 0]),
            ])
        };
        assert_eq!(
            refusal(planar(&image(5), 1, bounded(10, 100))),
            (ErrorKind::Unsupported, Some(DIMENSION_LIMIT))
        );
        assert!(planar(&image(4), 1, bounded(10, 100)).is_ok());
        // The declared output itself is checked before any tile is decoded.
        assert_eq!(
            refusal(planar(&image(5), 1, bounded(6, 100))).1,
            Some(DIMENSION_LIMIT)
        );
    }

    #[test]
    fn a_declared_size_past_the_limits_is_refused_before_any_backend_runs() {
        let backend = slot(false);
        let mut backends = Registry::new();
        backends.push(Arc::clone(&backend));
        let declared = with(
            coded(1, &[0, 0]),
            PropertyKind::ImageSpatialExtents {
                width: 11,
                height: 1,
            },
        );
        let result =
            image(vec![declared]).decode_item_planar::<StubCodec>(1, &backends, bounded(10, 100));
        assert_eq!(refusal(result).1, Some(DIMENSION_LIMIT));
        assert_eq!(backend.lock().unwrap().decoded, 0);
        // A delivered frame past the limits is refused too, whatever `ispe` said.
        let result = planar(&image(vec![coded(1, &[10, 0])]), 1, bounded(10, 100));
        assert_eq!(refusal(result).1, Some(DIMENSION_LIMIT));
    }

    #[test]
    fn the_backend_is_handed_the_callers_limits() {
        let backend = slot(false);
        let mut backends = Registry::new();
        backends.push(Arc::clone(&backend));
        let options = bounded(10, 99);
        image(vec![coded(1, &[0, 0])])
            .decode_item_planar::<StubCodec>(1, &backends, options)
            .unwrap();
        assert_eq!(backend.lock().unwrap().handed, Some(options.limits));
    }

    /// The default options under a byte budget of `bytes`.
    fn budget(bytes: usize) -> DecodeOptions {
        DecodeOptions::default().with_limits(DecodeLimits::new().with_max_image_bytes(bytes))
    }

    /// A 4:2:0 coded item the stub decodes from `payload`.
    fn coded_420(id: u32, payload: &[u8]) -> Item {
        coded_as(id, payload, hvcc(2, 1))
    }

    #[test]
    fn a_planar_frame_one_byte_past_the_byte_budget_is_refused() {
        // A 3×3 4:2:0 frame: 9 luma and 2 × 2·2 chroma samples, two bytes each — 34 bytes.
        let image = image(vec![coded_420(1, &[2, 2])]);
        assert!(planar(&image, 1, budget(34)).is_ok());
        assert_eq!(
            refusal(planar(&image, 1, budget(33))),
            (ErrorKind::Unsupported, Some(BYTE_LIMIT))
        );
    }

    #[test]
    fn a_grid_canvas_past_the_byte_budget_is_refused_though_its_output_is_inside_it() {
        // Two 4×2 4:2:0 tiles (24 bytes each) make an 8×2 canvas of 16 + 2·4 samples — 48 bytes —
        // cropped to a 7×2 output of 14 + 2·4 samples, 44 bytes.
        let image = image(vec![
            grid(1, (2, 1), (7, 2), &[2, 3]),
            coded_420(2, &[3, 1]),
            coded_420(3, &[3, 1]),
        ]);
        assert!(planar(&image, 1, budget(48)).is_ok());
        assert_eq!(refusal(planar(&image, 1, budget(47))).1, Some(BYTE_LIMIT));
    }

    #[test]
    fn an_rgba_buffer_one_byte_past_the_byte_budget_is_refused() {
        // An 8×8 4:2:0 frame is 2 · (64 + 2·16) = 192 planar bytes, inside every budget below;
        // its RGBA buffer is 256 bytes on the 8-bit surface and 512 on the 16-bit one.
        let image = image(vec![coded_420(1, &[7, 7])]);
        let registry = StubBackend::registry();
        let rgba8 = |bytes| image.decode_item_rgba8::<StubCodec>(1, &registry, budget(bytes));
        let rgba16 = |bytes| image.decode_item_rgba16::<StubCodec>(1, &registry, budget(bytes));
        assert!(rgba8(256).is_ok());
        assert_eq!(
            refusal(rgba8(255)),
            (ErrorKind::Unsupported, Some(BYTE_LIMIT))
        );
        assert!(rgba16(512).is_ok());
        assert_eq!(refusal(rgba16(511)).1, Some(BYTE_LIMIT));
    }

    #[test]
    fn an_overlay_canvas_one_byte_past_the_byte_budget_is_refused() {
        // An 8×8 canvas is 256 bytes of RGBA8; its 1×1 input is 2 planar and 4 RGBA bytes.
        let image = image(vec![
            overlay(1, [0; 4], (8, 8), &[(2, 0, 0)]),
            coded(2, &[0, 0]),
        ]);
        let rgba8 = |bytes| {
            image.decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), budget(bytes))
        };
        assert!(rgba8(256).is_ok());
        assert_eq!(refusal(rgba8(255)).1, Some(BYTE_LIMIT));
    }

    #[test]
    fn repeated_references_are_charged_against_the_work_caps() {
        // A grid naming one tile twice decodes it twice.
        let repeated = image(vec![grid(1, (2, 1), (2, 1), &[2, 2]), coded(2, &[0, 0])]);
        let caps = |decoded, derived| DecodeOptions::default().with_item_limits(decoded, derived);
        assert!(planar(&repeated, 1, caps(2, 1)).is_ok());
        assert_eq!(
            refusal(planar(&repeated, 1, caps(1, 1))).1,
            Some(DECODED_ITEM_LIMIT)
        );
        assert_eq!(
            refusal(planar(&repeated, 1, caps(2, 0))).1,
            Some(DERIVED_ITEM_LIMIT)
        );
        // An `iden` is a derivation too.
        let iden = image(vec![derived(1, *b"iden", vec![], &[2]), coded(2, &[0, 0])]);
        assert!(planar(&iden, 1, caps(1, 1)).is_ok());
        assert_eq!(
            refusal(planar(&iden, 1, caps(1, 0))).1,
            Some(DERIVED_ITEM_LIMIT)
        );
    }

    /// A 1×1 4:4:4 item decoding to Y 0, Cb 0, Cr 10, its codestream signalling `matrix`.
    fn pixel(id: u32, matrix: u8) -> Item {
        coded_as(id, &[0, 0, 10], hvcc(0, matrix))
    }

    fn nclx(matrix_coefficients: u16) -> PropertyKind {
        PropertyKind::Colour(ColourInformation::Nclx(Cicp {
            color_primaries: 1,
            transfer_characteristics: 13,
            matrix_coefficients,
            full_range: true,
        }))
    }

    /// An ICC `colr` of type `prof`.
    fn prof() -> PropertyKind {
        PropertyKind::Colour(ColourInformation::UnrestrictedIcc(vec![1, 2]))
    }

    /// What [`pixel`] presents as under identity (GBR) and under full-range BT.601.
    const AS_IDENTITY: [u8; 4] = [10, 0, 0, 255];

    fn as_bt601() -> Vec<u8> {
        let (r, g, b) = gamut_color::bt601_ycbcr_to_rgb(0, 0, 10, ColorRange::Full);
        vec![r, g, b, 255]
    }

    #[test]
    fn with_no_colr_the_codestreams_signalled_colour_presents() {
        assert_eq!(
            rgba8(&image(vec![pixel(1, 0)]), 1).unwrap().as_samples(),
            AS_IDENTITY
        );
        assert_eq!(
            rgba8(&image(vec![pixel(1, 6)]), 1).unwrap().as_samples(),
            as_bt601()
        );
        // A grid presents with its first tile's signal, an `iden` with its source's.
        let grid = image(vec![
            grid(1, (2, 1), (1, 1), &[2, 3]),
            pixel(2, 0),
            pixel(3, 6),
        ]);
        assert_eq!(rgba8(&grid, 1).unwrap().as_samples(), AS_IDENTITY);
        let iden = image(vec![derived(1, *b"iden", vec![], &[2]), pixel(2, 6)]);
        assert_eq!(rgba8(&iden, 1).unwrap().as_samples(), as_bt601());
    }

    /// Item `id` of `image` on the RGBA8 surface, through one backend reporting `reports`.
    fn rgba8_reporting(image: &HeifImage, id: u32, reports: Cicp) -> Result<ImageBuf<Rgba8>> {
        let mut backends = Registry::new();
        backends.push(Arc::new(Mutex::new(StubBackend {
            reports: Some(reports),
            ..StubBackend::default()
        })));
        image.decode_item_rgba8::<StubCodec>(id, &backends, DecodeOptions::default())
    }

    /// The colour a backend reports for [`pixel`]: identity (GBR), full range.
    const REPORTS_IDENTITY: Cicp = Cicp {
        color_primaries: 1,
        transfer_characteristics: 13,
        matrix_coefficients: 0,
        full_range: true,
    };

    #[test]
    fn with_no_colr_a_backend_reported_colour_wins_over_the_signal() {
        // The codestream signals BT.601; the backend reports identity, and identity presents.
        let coded = image(vec![pixel(1, 6)]);
        assert_eq!(
            rgba8_reporting(&coded, 1, REPORTS_IDENTITY)
                .unwrap()
                .as_samples(),
            AS_IDENTITY
        );
        // An `iden` presents its source's frame, report and all.
        let iden = image(vec![derived(1, *b"iden", vec![], &[2]), pixel(2, 6)]);
        assert_eq!(
            rgba8_reporting(&iden, 1, REPORTS_IDENTITY)
                .unwrap()
                .as_samples(),
            AS_IDENTITY
        );
    }

    #[test]
    fn an_nclx_colr_wins_over_a_backend_reported_colour() {
        let item = with(pixel(1, 0), nclx(6));
        assert_eq!(
            rgba8_reporting(&image(vec![item]), 1, REPORTS_IDENTITY)
                .unwrap()
                .as_samples(),
            as_bt601()
        );
    }

    #[test]
    fn a_grid_carries_its_first_tiles_reported_colour() {
        let grid = image(vec![
            grid(1, (2, 1), (1, 1), &[2, 3]),
            pixel(2, 6),
            pixel(3, 6),
        ]);
        let mut backends = Registry::new();
        backends.push(Arc::new(Mutex::new(StubBackend {
            reports: Some(REPORTS_IDENTITY),
            ..StubBackend::default()
        })));
        let frame = grid
            .decode_item_planar::<StubCodec>(1, &backends, DecodeOptions::default())
            .unwrap();
        assert_eq!(frame.colour(), Some(REPORTS_IDENTITY));
        // With no report there is nothing to carry.
        assert_eq!(
            planar(&grid, 1, DecodeOptions::default()).unwrap().colour(),
            None
        );
    }

    #[test]
    fn an_nclx_colr_wins_over_the_signal_and_over_an_icc_colr_in_either_order() {
        let nclx_first = with(with(pixel(1, 0), nclx(6)), prof());
        let icc_first = with(with(pixel(1, 0), prof()), nclx(6));
        for item in [nclx_first, icc_first] {
            assert_eq!(
                rgba8(&image(vec![item]), 1).unwrap().as_samples(),
                as_bt601()
            );
        }
    }

    #[test]
    fn an_icc_only_colr_presents_as_no_colr_does() {
        let ricc = PropertyKind::Colour(ColourInformation::RestrictedIcc(vec![1, 2]));
        for icc in [prof(), ricc] {
            // Under the codestream's signal, whichever it is.
            for (matrix, expected) in [(0, AS_IDENTITY.to_vec()), (6, as_bt601())] {
                let item = with(pixel(1, matrix), icc.clone());
                assert_eq!(rgba8(&image(vec![item]), 1).unwrap().as_samples(), expected);
            }
            // The backend's report still wins over that signal.
            let item = with(pixel(1, 6), icc);
            let reported = rgba8_reporting(&image(vec![item]), 1, REPORTS_IDENTITY).unwrap();
            assert_eq!(reported.as_samples(), AS_IDENTITY);
        }
    }

    /// An alpha auxiliary of `master` coded under `config`.
    fn alpha_of(id: u32, master: u32, payload: &[u8], config: Property) -> Item {
        let aux = PropertyKind::AuxiliaryType {
            aux_type: "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha".to_owned(),
            aux_subtype: vec![],
        };
        with(coded_as(id, payload, config), aux)
            .with_hidden(true)
            .with_references(vec![ItemReference::new(*b"auxl", vec![master])])
    }

    #[test]
    fn the_alpha_auxiliary_fills_the_alpha_channel_under_the_bindings_policy() {
        let master = coded(1, &[1, 0, 77]);
        let alpha = alpha_of(2, 1, &[1, 0, 200], hvcc(3, 1));
        let rgba = rgba8(&image(vec![master.clone(), alpha]), 1).unwrap();
        // Luma [1, 0] presents as gray 1 and 0; the alpha luma [1, 0] becomes the alpha.
        assert_eq!(rgba.as_samples(), [1, 1, 1, 1, 0, 0, 0, 0]);
        // The stub binding accepts only a monochrome auxiliary.
        let coloured = alpha_of(2, 1, &[1, 0, 200], hvcc(0, 1));
        assert_eq!(
            refusal(rgba8(&image(vec![master.clone(), coloured]), 1)).1,
            Some("HEIF: alpha auxiliary must be monochrome")
        );
        let small = alpha_of(2, 1, &[0, 0], hvcc(3, 1));
        assert_eq!(
            refusal(rgba8(&image(vec![master, small]), 1)).1,
            Some("HEIF: alpha auxiliary dimensions do not match the master image")
        );
    }

    /// The interleaved RGBA of opaque-or-not gray `(luma, alpha)` pixels.
    fn gray_alpha(pixels: &[(u8, u8)]) -> Vec<u8> {
        pixels.iter().flat_map(|&(y, a)| [y, y, y, a]).collect()
    }

    #[test]
    fn a_grid_without_its_own_alpha_takes_its_tiles_alphas() {
        // A 2×2 grid of 2×2 tiles cropped to 3×4; the tile at column 0, row 1 has no alpha.
        let items = || {
            vec![
                grid(1, (2, 2), (3, 4), &[2, 3, 4, 5]),
                coded(2, &[1, 1]),
                coded(3, &[1, 1]),
                coded(4, &[1, 1]),
                coded(5, &[1, 1]),
                alpha_of(6, 2, &[17, 1], hvcc(3, 1)),
                alpha_of(7, 3, &[33, 1], hvcc(3, 1)),
                alpha_of(8, 5, &[49, 1], hvcc(3, 1)),
            ]
        };
        let (top, bottom) = ([(1, 17), (1, 1), (1, 33)], [(1, 255), (1, 255), (1, 49)]);
        let expected = [top, top, bottom, bottom].concat();
        let tiled = image(items());
        assert_eq!(
            rgba8(&tiled, 1).unwrap().as_samples(),
            gray_alpha(&expected)
        );
        // The tiles' alphas draw on the same work budget: seven coded items in all.
        let capped = |decoded| {
            let options = DecodeOptions::default().with_item_limits(decoded, 1);
            tiled.decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), options)
        };
        assert!(capped(7).is_ok());
        assert_eq!(refusal(capped(6)).1, Some(DECODED_ITEM_LIMIT));
        // An alpha of the grid itself wins over its tiles'.
        let mut own = items();
        own.push(alpha_of(9, 1, &[2, 3, 7], hvcc(3, 1)));
        let alphas: Vec<u8> = rgba8(&image(own), 1)
            .unwrap()
            .as_samples()
            .iter()
            .skip(3)
            .step_by(4)
            .copied()
            .collect();
        assert_eq!(alphas, [2, 3, 7].repeat(4));
    }

    #[test]
    fn a_tile_alpha_is_held_to_its_tiles_size_and_the_bindings_policy() {
        let refused = |alpha| {
            let items = vec![
                grid(1, (2, 1), (4, 1), &[2, 3]),
                coded(2, &[1, 0]),
                coded(3, &[1, 0]),
                alpha,
            ];
            refusal(rgba8(&image(items), 1)).1
        };
        assert_eq!(
            refused(alpha_of(4, 3, &[0, 0], hvcc(3, 1))),
            Some("HEIF: alpha auxiliary dimensions do not match the master image")
        );
        assert_eq!(
            refused(alpha_of(4, 3, &[1, 0], hvcc(0, 1))),
            Some("HEIF: alpha auxiliary must be monochrome")
        );
    }

    #[test]
    fn premultiplied_tiles_are_divided_by_their_own_alpha() {
        // 1×1 tiles of gray 64 under alpha 128; `premultiplied` names the items carrying `prem`.
        let present = |premultiplied: &[u32], options: DecodeOptions| {
            let items = vec![
                grid(1, (2, 1), (2, 1), &[2, 3]),
                coded(2, &[64, 0]),
                coded(3, &[64, 0]),
                alpha_of(4, 2, &[128, 0], hvcc(3, 1)),
                alpha_of(5, 3, &[128, 0], hvcc(3, 1)),
            ];
            let items = items
                .into_iter()
                .map(|mut item| {
                    if premultiplied.contains(&item.id) {
                        item.references.push(ItemReference::new(*b"prem", vec![4]));
                    }
                    item
                })
                .collect();
            let rgba = image(items)
                .decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), options)
                .unwrap();
            rgba.as_samples().to_vec()
        };
        let options = DecodeOptions::default();
        let (kept, divided) = ((64, 128), (128, 128));
        assert_eq!(present(&[], options), gray_alpha(&[kept, kept]));
        assert_eq!(present(&[2], options), gray_alpha(&[divided, kept]));
        assert_eq!(present(&[1], options), gray_alpha(&[divided, divided]));
        assert_eq!(
            present(&[1, 2], options.with_unpremultiply(false)),
            gray_alpha(&[kept, kept])
        );
    }

    /// `item` declaring its colour premultiplied by item `alpha`.
    fn prem(mut item: Item, alpha: u32) -> Item {
        item.references
            .push(ItemReference::new(*b"prem", vec![alpha]));
        item
    }

    fn iden(id: u32, source: u32) -> Item {
        derived(id, *b"iden", vec![], &[source])
    }

    #[test]
    fn an_iden_without_its_own_alpha_takes_its_sources() {
        let source = || vec![coded(3, &[1, 0]), alpha_of(4, 3, &[17, 0], hvcc(3, 1))];
        let present = |mut items: Vec<Item>| {
            items.extend(source());
            rgba8(&image(items), 1).unwrap().as_samples().to_vec()
        };
        let inherited = gray_alpha(&[(1, 17), (0, 0)]);
        assert_eq!(present(vec![iden(1, 3)]), inherited);
        assert_eq!(present(vec![iden(1, 2), iden(2, 3)]), inherited);
        // The nearest alpha wins: the `iden`'s own, else that of the `iden` below it.
        let nearest = gray_alpha(&[(1, 33), (0, 0)]);
        let alpha = |master| alpha_of(5, master, &[33, 0], hvcc(3, 1));
        assert_eq!(present(vec![iden(1, 3), alpha(1)]), nearest);
        assert_eq!(present(vec![iden(1, 2), iden(2, 3), alpha(2)]), nearest);
    }

    #[test]
    fn the_transforms_of_an_iden_apply_to_its_sources_alpha() {
        let items = vec![
            with(iden(1, 2), PropertyKind::Rotation(2)),
            coded(2, &[1, 0]),
            alpha_of(3, 2, &[17, 0], hvcc(3, 1)),
        ];
        assert_eq!(
            rgba8(&image(items), 1).unwrap().as_samples(),
            gray_alpha(&[(0, 0), (1, 17)])
        );
    }

    #[test]
    fn an_inherited_alpha_is_held_to_the_images_size() {
        let items = vec![
            iden(1, 2),
            coded(2, &[1, 0]),
            alpha_of(3, 2, &[0, 0], hvcc(3, 1)),
        ];
        assert_eq!(
            refusal(rgba8(&image(items), 1)).1,
            Some("HEIF: alpha auxiliary dimensions do not match the master image")
        );
    }

    #[test]
    fn a_prem_on_the_way_to_the_alpha_divides_the_colour_of_an_iden() {
        let present = |item: Item, source: Item, own: bool| {
            let mut items = vec![item, source, alpha_of(3, 2, &[128, 0], hvcc(3, 1))];
            if own {
                items.push(alpha_of(4, 1, &[128, 0], hvcc(3, 1)));
            }
            rgba8(&image(items), 1).unwrap().as_samples().to_vec()
        };
        let source = || coded(2, &[64, 0]);
        let (kept, divided) = (gray_alpha(&[(64, 128)]), gray_alpha(&[(128, 128)]));
        assert_eq!(present(iden(1, 2), source(), false), kept);
        assert_eq!(present(iden(1, 2), prem(source(), 3), false), divided);
        assert_eq!(present(prem(iden(1, 2), 3), source(), false), divided);
        // A `prem` below the alpha that wins names one that was not merged.
        assert_eq!(present(iden(1, 2), prem(source(), 3), true), kept);
    }

    #[test]
    fn a_grid_and_an_iden_pass_each_others_alphas_on() {
        // An `iden` over a grid whose first tile is an `iden`, premultiplied at its source.
        let items = vec![
            iden(1, 2),
            grid(2, (2, 1), (2, 1), &[3, 5]),
            iden(3, 4),
            prem(coded(4, &[64, 0]), 6),
            coded(5, &[64, 0]),
            alpha_of(6, 4, &[128, 0], hvcc(3, 1)),
            alpha_of(7, 5, &[128, 0], hvcc(3, 1)),
        ];
        assert_eq!(
            rgba8(&image(items), 1).unwrap().as_samples(),
            gray_alpha(&[(128, 128), (64, 128)])
        );
    }

    #[test]
    fn a_grid_used_as_a_tile_keeps_its_tiles_alphas_inside_its_own_output() {
        // A 2×2 grid of 3×3 tiles whose last, reached through an `iden` or directly, is a 3×2 grid
        // of 2×2 tiles cropped to 3×3: its second column and row overhang by one, its third column
        // is cropped away whole. The same grid is also the first tile, whose neighbours are opaque.
        for tile in [4, 5] {
            let items = vec![
                grid(1, (2, 2), (6, 6), &[tile, 2, 2, tile]),
                coded(2, &[2, 2]),
                iden(4, 5),
                grid(5, (3, 2), (3, 3), &[6, 6, 6, 6, 6, 6]),
                coded(6, &[1, 1]),
                alpha_of(7, 6, &[17, 1], hvcc(3, 1)),
            ];
            let rgba = rgba8(&image(items), 1).unwrap();
            let alphas: Vec<u8> = rgba
                .as_samples()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| px[3])
                .collect();
            // Each 2×2 alpha is [17, 1] on both rows.
            let first = [17, 1, 17, 255, 255, 255];
            let last = [255, 255, 255, 17, 1, 17];
            assert_eq!(alphas, [first, first, first, last, last, last].concat());
        }
    }

    /// The size and samples item 1 of `items` presents with, under `options`.
    fn presented(items: Vec<Item>, options: DecodeOptions) -> ((u32, u32), Vec<u8>) {
        let rgba = image(items)
            .decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), options)
            .unwrap();
        ((rgba.width(), rgba.height()), rgba.as_samples().to_vec())
    }

    /// `item` rotated `turns` quarter turns anti-clockwise.
    fn turned(item: Item, turns: u8) -> Item {
        with(item, PropertyKind::Rotation(turns))
    }

    #[test]
    fn an_iden_applies_its_sources_transforms_before_its_own() {
        // A 2×1 source and its alpha, turned to 1×2, then flipped top to bottom by the `iden`:
        // flipped first, the 2×1 row would not change and the turn would leave the halves swapped.
        let items = |between: Vec<Item>, source: u32| {
            let mut items = vec![with(iden(1, source), PropertyKind::Mirror(0))];
            items.extend(between);
            items.push(turned(coded(2, &[1, 0]), 1));
            items.push(alpha_of(3, 2, &[17, 0], hvcc(3, 1)));
            items
        };
        let options = DecodeOptions::default();
        let expected = ((1, 2), gray_alpha(&[(1, 17), (0, 0)]));
        assert_eq!(presented(items(vec![], 2), options), expected);
        assert_eq!(presented(items(vec![iden(4, 2)], 4), options), expected);
        // Ignoring transformations ignores the source's too.
        assert_eq!(
            presented(items(vec![], 2), options.with_ignore_transformations(true)),
            ((2, 1), gray_alpha(&[(1, 17), (0, 0)]))
        );
    }

    #[test]
    fn an_alpha_of_an_iden_itself_covers_its_source_as_presented() {
        let items = |payload: &[u8]| {
            vec![
                iden(1, 2),
                turned(coded(2, &[1, 0]), 1),
                alpha_of(3, 1, payload, hvcc(3, 1)),
            ]
        };
        // The turned source is 1×2, its pixels (0, 1); so is the alpha.
        assert_eq!(
            presented(items(&[0, 1]), DecodeOptions::default()),
            ((1, 2), gray_alpha(&[(0, 0), (1, 1)]))
        );
        assert_eq!(
            refusal(rgba8(&image(items(&[1, 0])), 1)).1,
            Some("HEIF: alpha auxiliary dimensions do not match the master image")
        );
    }

    #[test]
    fn an_alpha_derived_from_the_iden_it_is_reached_through_is_no_cycle() {
        let mut alpha = iden(3, 1);
        alpha.references.push(ItemReference::new(*b"auxl", vec![2]));
        let alpha = with(
            alpha,
            PropertyKind::AuxiliaryType {
                aux_type: "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha".to_owned(),
                aux_subtype: vec![],
            },
        );
        let items = vec![iden(1, 2), coded(2, &[17, 0]), alpha];
        assert_eq!(
            presented(items, DecodeOptions::default()).1,
            gray_alpha(&[(17, 17), (0, 0)])
        );
    }

    #[test]
    fn a_derived_item_without_a_colr_presents_with_the_nearest_below_it() {
        // Every codestream signals identity, and so does the backend's report.
        let present = |items: Vec<Item>| {
            let image = image(items);
            let signalled = rgba8(&image, 1).unwrap().as_samples().to_vec();
            let reported = rgba8_reporting(&image, 1, REPORTS_IDENTITY).unwrap();
            assert_eq!(signalled, reported.as_samples());
            signalled
        };
        let bt601 = || with(pixel(3, 0), nclx(6));
        assert_eq!(present(vec![iden(1, 3), bt601()]), as_bt601());
        assert_eq!(present(vec![iden(1, 2), iden(2, 3), bt601()]), as_bt601());
        // The nearest wins: the `iden`'s own, else that of the `iden` below it.
        let own = |id, source| with(iden(id, source), nclx(0));
        assert_eq!(present(vec![own(1, 3), bt601()]), AS_IDENTITY);
        assert_eq!(present(vec![iden(1, 2), own(2, 3), bt601()]), AS_IDENTITY);
        // A grid takes its first tile's, through an `iden` or not, for every tile.
        for first in [2, 3] {
            let tiled = |own: Option<PropertyKind>| {
                let mut top = grid(1, (2, 1), (2, 1), &[first, 4]);
                if let Some(colr) = own {
                    top = with(top, colr);
                }
                present(vec![top, iden(2, 3), bt601(), pixel(4, 0)])
            };
            assert_eq!(tiled(None), as_bt601().repeat(2));
            assert_eq!(tiled(Some(nclx(0))), AS_IDENTITY.repeat(2));
        }
    }

    #[test]
    fn an_icc_only_colr_on_or_below_a_derived_item_settles_no_colour() {
        // A transformed tile sends a `grid` through the layered walk, an untransformed one through
        // the planar walk; a half turn leaves the one pixel where it was.
        for turns in [None, Some(2)] {
            let source = |matrix| match turns {
                Some(turns) => turned(pixel(2, matrix), turns),
                None => pixel(2, matrix),
            };
            for top in [iden(1, 2), grid(1, (1, 1), (1, 1), &[2])] {
                let shown =
                    |top: Item, source| presented(vec![top, source], DecodeOptions::default()).1;
                // Below: the coded item's signal presents, unless an `nclx` above settles it.
                let below = || with(source(0), prof());
                assert_eq!(shown(top.clone(), below()), AS_IDENTITY);
                assert_eq!(shown(with(top.clone(), nclx(6)), below()), as_bt601());
                // On the derived item itself: the `nclx` below presents, else the signal.
                let own = || with(top.clone(), prof());
                assert_eq!(shown(own(), with(source(0), nclx(6))), as_bt601());
                assert_eq!(shown(own(), source(0)), AS_IDENTITY);
            }
        }
    }

    #[test]
    fn a_grid_places_its_tiles_as_their_transforms_leave_them() {
        // A 2×2 grid of 3×2 tiles turned to 2×3, cropped from 4×6 to 3×5; each tile's last luma
        // names it. Tile 3 takes its turn through an `iden`, and tile 4 has an alpha.
        let tile = |id: u32, name: u8| turned(coded(id, &[2, 1, 30, 40, 50, name]), 1);
        let items = || {
            vec![
                grid(1, (2, 2), (3, 5), &[2, 6, 4, 5]),
                tile(2, 102),
                tile(3, 103),
                tile(4, 104),
                tile(5, 105),
                iden(6, 3),
                alpha_of(7, 4, &[2, 1, 7, 8, 9, 10], hvcc(3, 1)),
            ]
        };
        // Rows [2, 1, 30] and [40, 50, name], turned: [30, name], [1, 50], [2, 40].
        let o = 255;
        let expected = [
            [(30, o), (102, o), (30, o)],
            [(1, o), (50, o), (1, o)],
            [(2, o), (40, o), (2, o)],
            [(30, 7), (104, 10), (30, o)],
            [(1, 1), (50, 9), (1, o)],
        ];
        let options = DecodeOptions::default();
        assert_eq!(
            presented(items(), options),
            ((3, 5), gray_alpha(&expected.concat()))
        );
        // An `iden` over the grid passes it all on, and an alpha of its own replaces the tiles'.
        let mut above = items();
        above[0].id = 8;
        above.insert(0, iden(1, 8));
        assert_eq!(
            presented(above.clone(), options),
            presented(items(), options)
        );
        above.push(alpha_of(9, 1, &[2, 4, 60], hvcc(3, 1)));
        let covered: Vec<(u8, u8)> = expected
            .iter()
            .flat_map(|row| row.iter().zip([2, 4, 60]).map(|(&(y, _), a)| (y, a)))
            .collect();
        assert_eq!(presented(above, options), ((3, 5), gray_alpha(&covered)));
        // Ignoring transformations, the tiles are 3×2 and no longer reach the fifth row.
        let ignoring = image(items()).decode_item_rgba8::<StubCodec>(
            1,
            &StubBackend::registry(),
            options.with_ignore_transformations(true),
        );
        assert_eq!(
            refusal(ignoring).1,
            Some("HEIF: grid output dimensions exceed the tiled canvas")
        );
    }

    #[test]
    fn a_grid_of_transformed_tiles_presents_them_all_in_its_first_tiles_colour() {
        let items = |own: Option<PropertyKind>| {
            let mut top = grid(1, (2, 1), (2, 1), &[2, 3]);
            if let Some(colr) = own {
                top = with(top, colr);
            }
            vec![top, turned(pixel(2, 0), 2), with(pixel(3, 0), nclx(6))]
        };
        let options = DecodeOptions::default();
        assert_eq!(presented(items(None), options).1, AS_IDENTITY.repeat(2));
        assert_eq!(
            presented(items(Some(nclx(6))), options).1,
            as_bt601().repeat(2)
        );
    }

    #[test]
    fn a_prem_of_a_grid_divides_the_colour_of_its_transformed_tiles() {
        let items = |top: Item| {
            vec![
                top,
                turned(coded(2, &[64, 0]), 2),
                coded(3, &[64, 0]),
                alpha_of(4, 2, &[128, 0], hvcc(3, 1)),
            ]
        };
        let top = || grid(1, (2, 1), (2, 1), &[2, 3]);
        let options = DecodeOptions::default();
        assert_eq!(
            presented(items(top()), options).1,
            gray_alpha(&[(64, 128), (64, 255)])
        );
        assert_eq!(
            presented(items(prem(top(), 4)), options).1,
            gray_alpha(&[(128, 128), (64, 255)])
        );
    }

    /// A 2×1 grid of a 2×1 tile turned to 1×2, and of `second`.
    fn turned_pair(output: (u32, u32), second: Item) -> Vec<Item> {
        vec![
            grid(1, (2, 1), output, &[2, 3]),
            turned(coded(2, &[1, 0]), 1),
            second,
        ]
    }

    #[test]
    fn a_grid_of_tiles_their_transforms_leave_mismatched_or_short_of_its_output_is_refused() {
        // Uniform as coded but not as presented, and as presented but for the chroma.
        for second in [
            coded(3, &[1, 0]),
            turned(coded_as(3, &[1, 0], hvcc(0, 1)), 1),
        ] {
            assert_eq!(
                refusal(rgba8(&image(turned_pair((2, 2), second)), 1)),
                (ErrorKind::Unsupported, Some(MIXED_TILES))
            );
        }
        for output in [(3, 2), (2, 3), (0, 2)] {
            let items = turned_pair(output, turned(coded(3, &[1, 0]), 1));
            assert_eq!(
                refusal(rgba8(&image(items), 1)).1,
                Some("HEIF: grid output dimensions exceed the tiled canvas"),
                "{output:?}"
            );
        }
        // A tile leading back to the grid.
        let cycle = vec![grid(1, (1, 1), (1, 1), &[2]), turned(iden(2, 1), 1)];
        assert_eq!(
            refusal(rgba8(&image(cycle), 1)).1,
            Some("HEIF: derivation reference cycle")
        );
    }

    #[test]
    fn a_grid_of_transformed_tiles_is_held_to_the_limits_and_the_work_caps() {
        let present = |output, options| {
            let items = turned_pair(output, turned(coded(3, &[1, 0]), 1));
            image(items).decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), options)
        };
        // The 2×2 canvas crosses a 3-pixel cap its 1×2 output respects.
        assert!(present((1, 2), bounded(2, 4)).is_ok());
        assert_eq!(refusal(present((1, 2), bounded(2, 3))).1, Some(PIXEL_LIMIT));
        // The 2×2 output is 16 bytes of RGBA8; a tile is 8.
        assert!(present((2, 2), budget(16)).is_ok());
        assert_eq!(refusal(present((2, 2), budget(15))).1, Some(BYTE_LIMIT));
        // One derivation and two coded items are charged.
        let caps = |decoded, derived| DecodeOptions::default().with_item_limits(decoded, derived);
        assert!(present((2, 2), caps(2, 1)).is_ok());
        assert_eq!(
            refusal(present((2, 2), caps(2, 0))).1,
            Some(DERIVED_ITEM_LIMIT)
        );
        assert_eq!(
            refusal(present((2, 2), caps(1, 1))).1,
            Some(DECODED_ITEM_LIMIT)
        );
    }

    #[test]
    fn only_a_tile_transform_that_moves_samples_takes_a_grid_out_of_the_plane_domain() {
        // Interpolated chroma crosses the tile edge in the plane domain only.
        let items = |turns: Option<u8>| {
            let mut first = coded_420(2, &[1, 1, 200, 90]);
            if let Some(turns) = turns {
                first = turned(first, turns);
            }
            vec![
                grid(1, (2, 1), (4, 2), &[2, 3]),
                first,
                coded_420(3, &[17, 33, 20, 240]),
            ]
        };
        let options = DecodeOptions::default();
        let (_, plane) = presented(items(None), options);
        assert_eq!(presented(items(Some(0)), options).1, plane);
        // The second tile, which nothing turns, differs only where it met the first's chroma.
        let (_, layered) = presented(items(Some(2)), options);
        assert_ne!(layered[8..12], plane[8..12]);
        assert_eq!(layered[12..16], plane[12..16]);
    }

    #[test]
    fn transforms_apply_after_presentation() {
        let rotated = with(coded(1, &[2, 0, 5]), PropertyKind::Rotation(1));
        let image = image(vec![rotated]);
        let rgba = rgba8(&image, 1).unwrap();
        assert_eq!((rgba.width(), rgba.height()), (1, 3));
        assert_eq!(image.primary_item().orientation(), Orientation::Rotate90Ccw);
        // The planar surface does not transform.
        let frame = planar(&image, 1, DecodeOptions::default()).unwrap();
        assert_eq!((frame.width(), frame.height()), (3, 1));
    }

    #[test]
    fn ignoring_transformations_presents_the_image_as_decoded() {
        let rotated = with(coded(1, &[2, 0, 5]), PropertyKind::Rotation(1));
        let image = image(vec![rotated]);
        let options = DecodeOptions::default().with_ignore_transformations(true);
        let rgba = image
            .decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), options)
            .unwrap();
        assert_eq!((rgba.width(), rgba.height()), (3, 1));
    }

    #[test]
    fn premultiplied_colour_is_divided_by_its_alpha_unless_asked_not_to() {
        // A 1×1 gray 64 premultiplied by alpha 128 (each payload's first byte is its sample, and
        // `64 % 16` and `128 % 16` keep the frame 1×1).
        let master =
            coded(1, &[64, 0]).with_references(vec![ItemReference::new(*b"prem", vec![2])]);
        let image = image(vec![master, alpha_of(2, 1, &[128, 0], hvcc(3, 1))]);
        // round(64·255/128) = round(127.5) = 128.
        assert_eq!(rgba8(&image, 1).unwrap().as_samples(), [128, 128, 128, 128]);
        let kept = DecodeOptions::default().with_unpremultiply(false);
        let rgba = image
            .decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), kept)
            .unwrap();
        assert_eq!(rgba.as_samples(), [64, 64, 64, 128]);
    }

    #[test]
    fn a_deeper_frame_reaches_the_8_bit_surface_only_when_narrowing() {
        // 10-bit monochrome, full range: luma 16 narrows to round(16·255/1023) = 4.
        let image = image(vec![coded_as(
            1,
            &[16, 0],
            Property::new(
                true,
                PropertyKind::CodecConfiguration {
                    kind: *b"hvcC",
                    data: vec![3, 10, 1, 1],
                },
            ),
        )]);
        assert_eq!(
            refusal(rgba8(&image, 1)),
            (ErrorKind::Unsupported, Some(u8::TOO_DEEP))
        );
        let narrow = DecodeOptions::default().with_narrow_to_8bit(true);
        let rgba = image
            .decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), narrow)
            .unwrap();
        assert_eq!(rgba.as_samples(), [4, 4, 4, 255]);
    }

    fn overlay(id: u32, fill: [u16; 4], output: (u32, u32), inputs: &[(u32, i32, i32)]) -> Item {
        let payload = ImageOverlay {
            canvas_fill_value: fill,
            output_width: output.0,
            output_height: output.1,
            offsets: inputs
                .iter()
                .map(|&(_, horizontal, vertical)| OverlayOffset {
                    horizontal,
                    vertical,
                })
                .collect(),
        }
        .to_bytes()
        .unwrap();
        let ids: Vec<u32> = inputs.iter().map(|&(id, _, _)| id).collect();
        derived(id, *b"iovl", payload, &ids)
    }

    #[test]
    fn an_overlay_composites_its_inputs_over_its_fill_on_the_rgba_surfaces() {
        let image = image(vec![
            overlay(1, [0x1000, 0x2000, 0x3000, 0xFFFF], (3, 1), &[(2, 1, 0)]),
            coded(2, &[0, 0, 99]),
        ]);
        // The fill's top byte, then the opaque 1×1 input at x = 1.
        assert_eq!(
            rgba8(&image, 1).unwrap().as_samples(),
            [0x10, 0x20, 0x30, 255, 0, 0, 0, 255, 0x10, 0x20, 0x30, 255]
        );
        let wide = image
            .decode_item_rgba16::<StubCodec>(1, &StubBackend::registry(), DecodeOptions::default())
            .unwrap();
        assert_eq!(&wide.as_samples()[..4], &[0x1000, 0x2000, 0x3000, 0xFFFF]);
        // Not on the planar surface, and not past the limits.
        assert_eq!(
            refusal(planar(&image, 1, DecodeOptions::default())).0,
            ErrorKind::Unsupported
        );
        let refused =
            image.decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), bounded(2, 100));
        assert_eq!(refusal(refused).1, Some(DIMENSION_LIMIT));
        let no_derivations = DecodeOptions::default().with_item_limits(10, 0);
        let refused =
            image.decode_item_rgba8::<StubCodec>(1, &StubBackend::registry(), no_derivations);
        assert_eq!(refusal(refused).1, Some(DERIVED_ITEM_LIMIT));
    }

    #[test]
    fn the_relations_are_gathered_once_however_many_inputs_an_overlay_has() {
        // Repeated inputs, a transformed one and a nested overlay: `Relations::new` scans the whole
        // file, so one scan an input would let a small file cost items times inputs.
        let image = image(vec![
            overlay(
                1,
                [0; 4],
                (2, 2),
                &[(2, 0, 0), (2, 1, 0), (3, 0, 1), (4, 1, 1)],
            ),
            coded(2, &[1, 1, 7]),
            turned(coded(3, &[1, 1, 9]), 1),
            overlay(4, [0; 4], (1, 1), &[(2, 0, 0), (3, 0, 0)]),
        ]);
        let before = RELATIONS_GATHERED.get();
        assert!(rgba8(&image, 1).is_ok());
        assert_eq!(RELATIONS_GATHERED.get() - before, 1);
    }

    #[test]
    fn an_empty_overlay_canvas_is_refused() {
        for output in [(0, 1), (1, 0)] {
            let image = image(vec![
                overlay(1, [0; 4], output, &[(2, 0, 0)]),
                coded(2, &[0, 0]),
            ]);
            assert_eq!(
                refusal(rgba8(&image, 1)).1,
                Some("HEIF: overlay canvas is empty or too large"),
                "{output:?}"
            );
        }
    }

    #[test]
    fn an_overlay_naming_itself_is_a_cycle() {
        let image = image(vec![overlay(1, [0; 4], (1, 1), &[(1, 0, 0)])]);
        assert_eq!(
            refusal(rgba8(&image, 1)).1,
            Some("HEIF: derivation reference cycle")
        );
    }

    /// The pinned-seed driver of `invariants::decoding_stays_within_limits` over generated
    /// coded, `grid`, `iovl` and transformed `iden` files.
    mod limits_law {
        use proptest::collection;
        use proptest::prelude::{Strategy, prop_assert_eq, prop_oneof, proptest};
        use proptest::test_runner::{Config, RngSeed};

        use super::*;
        use crate::invariants::decoding_stays_within_limits;

        /// The looser run's options: limits well past anything generated here.
        fn ceiling() -> DecodeOptions {
            bounded(1024, 1 << 20)
        }

        /// The workspace property-test configuration (`docs/testing.md`): pinned seed, bounded
        /// shrinking, no failure persistence.
        fn config() -> Config {
            Config {
                cases: 512,
                max_shrink_iters: 2048,
                max_shrink_time: 10_000,
                rng_seed: RngSeed::Fixed(0x6761_6D75_745F_6866),
                failure_persistence: None,
                ..Config::default()
            }
        }

        /// A monochrome coded item the stub decodes to `(1 + w % 16) × (1 + h % 16)`,
        /// optionally declaring `ispe`.
        fn coded_with(id: u32, (w, h): (u8, u8), ispe: Option<(u32, u32)>, hidden: bool) -> Item {
            let mut item = coded(id, &[w, h, 0x80]).with_hidden(hidden);
            if let Some((width, height)) = ispe {
                item = with(item, PropertyKind::ImageSpatialExtents { width, height });
            }
            item
        }

        fn file(items: Vec<Item>) -> Vec<u8> {
            IsoBmffImage::new(*b"heic", vec![*b"mif1"], 1, items)
                .to_bytes()
                .expect("the generated model is writable")
        }

        fn frame_bytes() -> impl Strategy<Value = (u8, u8)> {
            (0u8..=255, 0u8..=255)
        }

        fn coded_file() -> impl Strategy<Value = Vec<u8>> {
            let ispe = proptest::option::of((1u32..=48, 1u32..=48));
            (frame_bytes(), ispe)
                .prop_map(|(frame, ispe)| file(vec![coded_with(1, frame, ispe, false)]))
        }

        fn grid_file() -> impl Strategy<Value = Vec<u8>> {
            (1u16..=3, 1u16..=3, frame_bytes(), 1u32..=48, 1u32..=48).prop_map(
                |(rows, columns, frame, ow, oh)| {
                    let tiles: Vec<u32> = (2..2 + u32::from(rows * columns)).collect();
                    let mut items = vec![grid(1, (columns, rows), (ow, oh), &tiles)];
                    items.extend(tiles.iter().map(|&id| coded_with(id, frame, None, true)));
                    file(items)
                },
            )
        }

        fn overlay_file() -> impl Strategy<Value = Vec<u8>> {
            let input = (frame_bytes(), -8i32..=40, -8i32..=40);
            (1u32..=48, 1u32..=48, collection::vec(input, 1..=3)).prop_map(|(ow, oh, inputs)| {
                let placed: Vec<(u32, i32, i32)> = inputs
                    .iter()
                    .zip(2..)
                    .map(|(&(_, x, y), id)| (id, x, y))
                    .collect();
                let mut items = vec![overlay(1, [1000, 2000, 3000, 65535], (ow, oh), &placed)];
                items.extend(
                    placed
                        .iter()
                        .zip(&inputs)
                        .map(|(&(id, _, _), &(frame, _, _))| coded_with(id, frame, None, true)),
                );
                file(items)
            })
        }

        /// An `iden`, itself turned, over a grid of turned tiles.
        fn turned_file() -> impl Strategy<Value = Vec<u8>> {
            (0u8..=3, 0u8..=3, frame_bytes(), 1u32..=48, 1u32..=48).prop_map(
                |(above, below, frame, ow, oh)| {
                    let tile = |id| turned(coded_with(id, frame, None, true), below);
                    file(vec![
                        turned(iden(1, 2), above),
                        grid(2, (2, 1), (ow, oh), &[3, 4]).with_hidden(true),
                        tile(3),
                        tile(4),
                    ])
                },
            )
        }

        /// The property is vacuous if the generated files never decode: pin that one of each
        /// shape does, at the size the stub and the derivation give it.
        #[test]
        fn the_generated_files_decode() {
            let sizes = |bytes: Vec<u8>| {
                let image = HeifImage::new(IsoBmffImage::parse(&bytes).unwrap()).unwrap();
                let rgba = image
                    .decode_item_rgba16::<StubCodec>(1, &StubBackend::registry(), ceiling())
                    .unwrap();
                (rgba.width(), rgba.height())
            };
            assert_eq!(
                sizes(file(vec![coded_with(1, (3, 4), None, false)])),
                (4, 5)
            );
            assert_eq!(
                sizes(file(vec![
                    grid(1, (2, 1), (7, 5), &[2, 3]),
                    coded_with(2, (3, 4), None, true),
                    coded_with(3, (3, 4), None, true),
                ])),
                (7, 5)
            );
            assert_eq!(
                sizes(file(vec![
                    overlay(1, [0; 4], (9, 2), &[(2, 0, 0)]),
                    coded_with(2, (3, 4), None, true),
                ])),
                (9, 2)
            );
            // Two 4×5 tiles turned to 5×4, side by side, cropped and turned.
            assert_eq!(
                sizes(file(vec![
                    turned(iden(1, 2), 1),
                    grid(2, (2, 1), (9, 3), &[3, 4]).with_hidden(true),
                    turned(coded_with(3, (3, 4), None, true), 1),
                    turned(coded_with(4, (3, 4), None, true), 3),
                ])),
                (3, 9)
            );
        }

        proptest! {
            #![proptest_config(config())]

            #[test]
            fn decoding_never_returns_an_image_past_its_limits(
                bytes in prop_oneof![coded_file(), grid_file(), overlay_file(), turned_file()],
                max_dimension in 1u32..=40,
                max_pixels in 1u64..=1600,
            ) {
                let options = bounded(max_dimension, max_pixels);
                prop_assert_eq!(decoding_stays_within_limits(&bytes, options, ceiling()), Ok(()));
            }
        }
    }
}
