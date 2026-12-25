//! VP8L image-data encoder.
//!
//! Produces a conformant, bit-exact-lossless VP8L bitstream: [`encode`] codes the image under every
//! candidate plan and keeps the shortest. A plan applies its forward transforms, emitting each with
//! its sub-resolution data, then codes the residual image as literals, LZ77 backward references and
//! colour-cache hits under one or more prefix-code groups.
//!
//! Each channel's prefix code is built from the true histogram via
//! [`build_length_limited_lengths`] and written
//! with the normal code-length code. Single-symbol codes (e.g. a solid color, or the unused distance
//! code) consume no bits, exactly as the decoder expects.

use core::num::NonZeroUsize;

use gamut_core::{Dimensions, Error, Result};

use crate::config::Effort;
use crate::parallel::for_each_in_order;
use crate::vp8l::bit_io::BitWriter;
use crate::vp8l::cluster::cluster;
use crate::vp8l::color_cache::{ColorCache, MAX_CACHE_BITS};
use crate::vp8l::div_round_up;
use crate::vp8l::header::Vp8lHeader;
use crate::vp8l::lz77::{
    DistanceCodes, Match, Matches, SymbolCosts, cheapest_copies, value_to_prefix,
};
use crate::vp8l::near_lossless::{Allowance, ResidualQuantizer};
use crate::vp8l::plan::{
    CacheBits, DEFAULT_PREFIX_BITS, Grouping, PaletteOrder, Structure, Vp8lPlan, enumerate,
};
use crate::vp8l::prefix::{
    MAX_CODE_LENGTH, NUM_DISTANCE_CODES, NUM_LENGTH_CODES, NUM_LITERAL_CODES, PrefixEncoder,
    build_length_limited_lengths, green_alphabet_size, write_prefix_code,
};
use crate::vp8l::transform::{
    COLOR_INDEXING_TRANSFORM, COLOR_TRANSFORM, PREDICTOR_TRANSFORM, SUBTRACT_GREEN_TRANSFORM,
    alpha, blue, forward_color, forward_color_indexing, forward_predictor, forward_subtract_green,
    green, red, subtract_pixels,
};

/// Block-size exponent for the predictor/color sub-images (16×16 blocks). Optimal block sizing is a
/// density tuning knob deferred to issue #31.
const TRANSFORM_SIZE_BITS: u8 = 4;

/// Maximum number of distinct colors for the color-indexing (palette) transform (RFC 9649 §4.4).
const MAX_PALETTE_SIZE: usize = 256;

/// First green-alphabet symbol denoting an LZ77 length code.
const LENGTH_CODE_BASE: usize = NUM_LITERAL_CODES;
/// First green-alphabet symbol denoting a color-cache index.
const CACHE_CODE_BASE: usize = NUM_LITERAL_CODES + NUM_LENGTH_CODES;

/// Cap on prefix-code groups; beyond this the encoder falls back to a single group rather than pay
/// the per-group overhead. [`Grouping::Clustered`] weighs that overhead instead.
const MAX_GROUPS: u32 = 256;

/// Most meta-blocks [`cluster_groups`] keeps a histogram for: the bound libwebp's
/// `MAX_HUFF_IMAGE_SIZE` sets. A histogram takes up to 12.5 kB, so they stay within 33 MB.
const MAX_CLUSTERED_BLOCKS: u32 = 2600;

/// One coding decision for the entropy-coded pixel stream.
pub(super) enum Token {
    /// A literal ARGB pixel (green, red, blue, alpha symbols).
    Literal(u32),
    /// An LZ77 backward reference: copy `len` pixels from `dist` pixels back.
    Copy { len: u32, dist: u32 },
    /// A color-cache hit at the given slot.
    CacheIndex(u16),
}

impl Token {
    /// Number of output pixels this token produces.
    fn pixel_count(&self) -> usize {
        match self {
            Token::Copy { len, .. } => *len as usize,
            Token::Literal(_) | Token::CacheIndex(_) => 1,
        }
    }

    /// The green-alphabet symbol this token codes (literal green, length code, or cache index) —
    /// used as a cheap per-block signature for grouping.
    fn green_symbol(&self) -> usize {
        match *self {
            Token::Literal(p) => green(p) as usize,
            Token::Copy { len, .. } => LENGTH_CODE_BASE + value_to_prefix(len).0 as usize,
            Token::CacheIndex(idx) => CACHE_CODE_BASE + idx as usize,
        }
    }
}

/// Encodes an ARGB image (scan order, `0xAARRGGBB`) to a VP8L bitstream body — the bytes that go
/// inside the `VP8L` chunk, signature byte included — searching the candidates [`enumerate`] offers
/// at `effort` and lossless `quality` (`0..=100`, clamped), up to `threads` of them at once. The
/// bytes do not depend on `threads`.
///
/// `exact` is libwebp's `exact` inside the codestream: off, the spatial predictor codes a zero RGB
/// residual for every `alpha = 0` pixel ([`forward_predictor`]), so such a pixel decodes to its
/// prediction's colour rather than its own; on, every pixel decodes bit-exactly.
///
/// `near_lossless` is how far each colour sample of `argb` may move; alpha never does. A plan with a
/// predictor quantizes its residuals, and any other plan codes the rounded image
/// ([`near_lossless`](crate::vp8l::near_lossless)).
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
/// `argb.len()` does not equal `width * height`, or the dimensions are out of the VP8L range.
pub fn encode(
    argb: &[u32],
    dims: Dimensions,
    effort: Effort,
    quality: u8,
    threads: NonZeroUsize,
    exact: bool,
    near_lossless: Option<&Allowance>,
) -> Result<Vec<u8>> {
    check_dimensions(argb, dims)?;
    let alpha_is_used = argb.iter().any(|&p| alpha(p) != 0xff);
    let header = Vp8lHeader::from_dimensions(dims, alpha_is_used)?;
    let mut w = BitWriter::new();
    header.write(&mut w);
    // The header is exactly 40 bits and therefore byte-aligned (see `Vp8lHeader::write`), so the
    // body can be encoded independently and concatenated rather than spliced bit by bit — which is
    // what lets candidate bodies be measured against each other before one is chosen.
    let mut out = w.finish();
    let source = Source::new(argb, dims, exact, near_lossless);
    out.extend_from_slice(&best_body(&source, effort, quality, threads));
    Ok(out)
}

/// Encodes an ARGB image to a **headerless** VP8L image-stream — the transform chain plus the
/// spatially-coded image, without the dimension-carrying header. This is the form a
/// lossless-compressed `ALPH` chunk takes (RFC 9649 §2.7.1, implicit dimensions); the header in a
/// full [`encode`] is exactly five (byte-aligned) bytes, so this is that output minus those bytes.
/// It codes every pixel exactly: an `ALPH` plane carries its samples in green under opaque alpha.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
/// `argb.len()` does not equal `width * height`.
pub fn encode_image(
    argb: &[u32],
    dims: Dimensions,
    effort: Effort,
    quality: u8,
    threads: NonZeroUsize,
) -> Result<Vec<u8>> {
    check_dimensions(argb, dims)?;
    let source = Source::new(argb, dims, true, None);
    Ok(best_body(&source, effort, quality, threads))
}

/// The image every candidate plan codes, and what the plans share about it.
struct Source<'a> {
    argb: &'a [u32],
    dims: Dimensions,
    /// The colours of [`rounded`](Self::rounded), when they are few enough for a palette.
    palette: Option<Vec<u32>>,
    /// Whether the spatial predictor codes the colour under `alpha = 0` ([`forward_predictor`]).
    exact: bool,
    near_lossless: Option<&'a Allowance>,
}

impl<'a> Source<'a> {
    fn new(
        argb: &'a [u32],
        dims: Dimensions,
        exact: bool,
        near_lossless: Option<&'a Allowance>,
    ) -> Self {
        let mut source = Self {
            argb,
            dims,
            palette: None,
            exact,
            near_lossless,
        };
        // Every palette candidate needs it, and it is an O(n) hash pass.
        source.palette = build_palette(source.rounded());
        source
    }

    /// The pixels a plan without a predictor codes.
    fn rounded(&self) -> &[u32] {
        self.near_lossless
            .map_or(self.argb, |allowance| &allowance.rounded)
    }
}

/// Encodes the image body under every candidate plan [`enumerate`] offers for `effort` and
/// `quality` and returns the shortest, ties going to the earliest plan in the ladder's order.
///
/// Candidates are compared in **bits**, not bytes: the body is byte-padded only once, when it is
/// flushed, and `ceil` is monotone, so minimising bits also minimises the finished chunk.
///
/// Up to `threads` plans are coded at once ([`for_each_in_order`]); their results are compared in
/// ladder order all the same, so the body chosen — and every byte of it — is the one a single
/// thread chooses.
fn best_body(source: &Source<'_>, effort: Effort, quality: u8, threads: NonZeroUsize) -> Vec<u8> {
    let mut best: Option<(usize, Vec<u8>)> = None;
    let code = |plan: &Vp8lPlan| {
        let mut w = BitWriter::new();
        // `None` when the plan does not apply to this image (a palette plan without a palette).
        write_image_body(&mut w, source, plan).then(|| (w.bit_len(), w.finish()))
    };
    for_each_in_order(threads, &enumerate(effort, quality), &code, |body| {
        if let Some((bits, bytes)) = body
            && best.as_ref().is_none_or(|(best_bits, _)| bits < *best_bits)
        {
            best = Some((bits, bytes));
        }
    });
    // `enumerate` always offers at least one plan, and `Structure::Auto` always applies.
    best.map(|(_, bytes)| bytes).unwrap_or_default()
}

/// Validates that `argb` holds exactly `width * height` pixels.
fn check_dimensions(argb: &[u32], dims: Dimensions) -> Result<()> {
    if (dims.width() as usize).checked_mul(dims.height() as usize) == Some(argb.len()) {
        Ok(())
    } else {
        Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "VP8L: pixel buffer does not match dimensions",
        ))
    }
}

/// Writes the image body (transforms + spatially-coded image) under `plan`.
///
/// Returns `false` without writing anything when the plan does not apply to this image — a palette
/// plan for an image with too many distinct colours — so the driver can skip it. Applicability
/// depends only on the pixels, never on the effort level, which is what keeps a rung's candidate
/// list a superset of the rung below's after filtering.
///
/// [`Source::exact`] reaches only the spatial predictor: a palette plan runs no predictor
/// transform, so it codes the colour under transparency exactly whatever `exact` says.
fn write_image_body(w: &mut BitWriter, source: &Source<'_>, plan: &Vp8lPlan) -> bool {
    match plan.structure {
        Structure::Auto => match &source.palette {
            Some(palette) => encode_palette(w, source, palette, PaletteOrder::FirstSeen, plan),
            None => encode_spatial(w, source, FULL_SPATIAL_CHAIN, plan),
        },
        Structure::Palette { order } => match &source.palette {
            Some(palette) => encode_palette(w, source, palette, order, plan),
            None => return false,
        },
        Structure::Spatial {
            subtract_green,
            predictor,
            color,
        } => encode_spatial(
            w,
            source,
            SpatialChain {
                subtract_green,
                predictor,
                color,
            },
            plan,
        ),
    }
    true
}

/// The spatial transforms a single encode applies, in emission order.
#[derive(Clone, Copy)]
struct SpatialChain {
    subtract_green: bool,
    predictor: Option<u8>,
    color: Option<u8>,
}

/// The historical full chain, which `Structure::Auto` falls back to.
const FULL_SPATIAL_CHAIN: SpatialChain = SpatialChain {
    subtract_green: true,
    predictor: Some(TRANSFORM_SIZE_BITS),
    color: Some(TRANSFORM_SIZE_BITS),
};

/// Encodes via the spatial transforms (subtract-green, predictor, color) applied in read order; the
/// decoder inverts them last-first.
///
/// Each transform is independently optional: emitting one is not free — the predictor and colour
/// transforms each carry a sub-resolution image — so a transform that does not pay for itself is
/// better omitted than applied with a degenerate sub-image.
fn encode_spatial(w: &mut BitWriter, source: &Source<'_>, chain: SpatialChain, plan: &Vp8lPlan) {
    let (width, height) = (source.dims.width(), source.dims.height());
    // The predictor quantizes its own residuals, so it starts from the image itself.
    let mut pixels = match chain.predictor {
        Some(_) => source.argb.to_vec(),
        None => source.rounded().to_vec(),
    };

    if chain.subtract_green {
        forward_subtract_green(&mut pixels);
        write_transform_tag(w, SUBTRACT_GREEN_TRANSFORM);
    }

    if let Some(bits) = chain.predictor {
        // Subtract-green leaves alpha alone, so the predictor sees the source's `alpha = 0` pixels.
        let quantizer = source.near_lossless.map(|allowance| ResidualQuantizer {
            steps: &allowance.steps,
            subtract_green: chain.subtract_green,
        });
        let (residual, predictor_sub) =
            forward_predictor(&mut pixels, width, height, bits, source.exact, quantizer);
        pixels = residual;
        write_transform_tag(w, PREDICTOR_TRANSFORM);
        w.write_bits(u32::from(bits - 2), 3);
        write_sub_image(w, &predictor_sub);
    }

    if let Some(bits) = chain.color {
        let color_sub = forward_color(&mut pixels, width, height, bits);
        write_transform_tag(w, COLOR_TRANSFORM);
        w.write_bits(u32::from(bits - 2), 3);
        write_sub_image(w, &color_sub);
    }

    w.write_bits(0, 1); // End of transforms.
    write_main_image(w, &pixels, width, plan);
}

/// Encodes via the color-indexing (palette) transform: the subtraction-coded palette followed by the
/// bundled index image (RFC 9649 §4.4).
fn encode_palette(
    w: &mut BitWriter,
    source: &Source<'_>,
    palette: &[u32],
    order: PaletteOrder,
    plan: &Vp8lPlan,
) {
    let palette = order_palette(palette, order);
    write_transform_tag(w, COLOR_INDEXING_TRANSFORM);
    w.write_bits((palette.len() - 1) as u32, 8);

    // The palette is stored as a height-1 image, subtraction-coded onto the previous entry.
    let mut palette_image = vec![0u32; palette.len()];
    palette_image[0] = palette[0];
    for i in 1..palette.len() {
        palette_image[i] = subtract_pixels(palette[i], palette[i - 1]);
    }
    write_sub_image(w, &palette_image);

    let (width, height) = (source.dims.width(), source.dims.height());
    let (bundled, bundled_width) =
        forward_color_indexing(source.rounded(), width, height, &palette);
    w.write_bits(0, 1); // End of transforms.
    write_main_image(w, &bundled, bundled_width, plan);
}

/// Reorders a palette.
///
/// The ordering is a free encoder choice — the decoder just reads the table — but it changes two
/// costs at once: the palette is stored subtraction-coded onto the previous entry, so sorting
/// shrinks those deltas, and the index image is spatially predicted, so putting similar colours on
/// adjacent indices makes its residuals smaller too.
fn order_palette(palette: &[u32], order: PaletteOrder) -> Vec<u32> {
    let mut out = palette.to_vec();
    match order {
        PaletteOrder::FirstSeen => {}
        PaletteOrder::Ascending => out.sort_unstable(),
    }
    out
}

/// Collects the distinct colors in first-seen order, or `None` if there are more than
/// [`MAX_PALETTE_SIZE`] (in which case the palette transform does not apply). Sorting the palette for
/// denser subtraction coding is deferred to issue #31.
fn build_palette(pixels: &[u32]) -> Option<Vec<u32>> {
    use std::collections::HashSet;
    let mut seen = HashSet::new();
    let mut palette = Vec::new();
    for &p in pixels {
        if seen.insert(p) {
            if palette.len() == MAX_PALETTE_SIZE {
                return None;
            }
            palette.push(p);
        }
    }
    Some(palette)
}

/// Writes a "transform present" bit followed by the 2-bit transform type.
fn write_transform_tag(w: &mut BitWriter, transform_type: u8) {
    w.write_bits(1, 1);
    w.write_bits(u32::from(transform_type), 2);
}

/// Per-channel histograms used to build one prefix-code group.
pub(super) struct Histograms {
    green: Vec<u32>,
    red: Vec<u32>,
    blue: Vec<u32>,
    alpha: Vec<u32>,
    distance: Vec<u32>,
}

impl Histograms {
    pub(super) fn new(cache_size: usize) -> Self {
        Self {
            green: vec![0; green_alphabet_size(cache_size)],
            red: vec![0; NUM_LITERAL_CODES],
            blue: vec![0; NUM_LITERAL_CODES],
            alpha: vec![0; NUM_LITERAL_CODES],
            distance: vec![0; NUM_DISTANCE_CODES],
        }
    }

    /// Accumulates a token's symbols.
    pub(super) fn add(&mut self, token: &Token, distances: &DistanceCodes) {
        match *token {
            Token::Literal(p) => {
                self.green[green(p) as usize] += 1;
                self.red[red(p) as usize] += 1;
                self.blue[blue(p) as usize] += 1;
                self.alpha[alpha(p) as usize] += 1;
            }
            Token::Copy { len, dist } => {
                self.green[LENGTH_CODE_BASE + value_to_prefix(len).0 as usize] += 1;
                let dist_code = distances.code(dist);
                self.distance[value_to_prefix(dist_code).0 as usize] += 1;
            }
            Token::CacheIndex(idx) => self.green[CACHE_CODE_BASE + idx as usize] += 1,
        }
    }

    /// The five channels in bitstream order.
    pub(super) fn channels(&self) -> [&[u32]; 5] {
        [
            &self.green,
            &self.red,
            &self.blue,
            &self.alpha,
            &self.distance,
        ]
    }

    /// Whether no token was added: every token has a green symbol.
    pub(super) fn is_empty(&self) -> bool {
        self.green.iter().all(|&count| count == 0)
    }

    /// Adds `other`'s counts.
    pub(super) fn merge(&mut self, other: &Self) {
        for (into, from) in [
            (&mut self.green, &other.green),
            (&mut self.red, &other.red),
            (&mut self.blue, &other.blue),
            (&mut self.alpha, &other.alpha),
            (&mut self.distance, &other.distance),
        ] {
            for (into, from) in into.iter_mut().zip(from) {
                *into += from;
            }
        }
    }

    /// Builds the five prefix codes.
    fn build(&self) -> CodeGroup {
        CodeGroup {
            green: build_code(&self.green),
            red: build_code(&self.red),
            blue: build_code(&self.blue),
            alpha: build_code(&self.alpha),
            distance: build_code(&self.distance),
        }
    }
}

/// A built prefix-code group ready to emit symbols with.
struct CodeGroup {
    green: PrefixEncoder,
    red: PrefixEncoder,
    blue: PrefixEncoder,
    alpha: PrefixEncoder,
    distance: PrefixEncoder,
}

impl CodeGroup {
    /// Writes the five code descriptions in bitstream order.
    fn write_descriptions(&self, w: &mut BitWriter) {
        write_prefix_code(w, self.green.lengths());
        write_prefix_code(w, self.red.lengths());
        write_prefix_code(w, self.blue.lengths());
        write_prefix_code(w, self.alpha.lengths());
        write_prefix_code(w, self.distance.lengths());
    }

    /// Emits one token's symbols (and any LZ77 extra bits).
    fn write_token(&self, w: &mut BitWriter, token: &Token, distances: &DistanceCodes) {
        match *token {
            Token::Literal(p) => {
                self.green.write_symbol(w, green(p) as usize);
                self.red.write_symbol(w, red(p) as usize);
                self.blue.write_symbol(w, blue(p) as usize);
                self.alpha.write_symbol(w, alpha(p) as usize);
            }
            Token::Copy { len, dist } => {
                let (len_code, len_bits, len_extra) = value_to_prefix(len);
                self.green
                    .write_symbol(w, LENGTH_CODE_BASE + len_code as usize);
                w.write_bits(len_extra, u32::from(len_bits));
                let (dist_sym, dist_bits, dist_extra) = value_to_prefix(distances.code(dist));
                self.distance.write_symbol(w, dist_sym as usize);
                w.write_bits(dist_extra, u32::from(dist_bits));
            }
            Token::CacheIndex(idx) => self.green.write_symbol(w, CACHE_CODE_BASE + idx as usize),
        }
    }
}

/// Writes a sub-resolution image (predictor/color sub-images, palette, entropy image) as literal
/// pixels: no color cache, no meta prefix codes (the decoder reads these with `allow_meta = false`).
fn write_sub_image(w: &mut BitWriter, pixels: &[u32]) {
    w.write_bits(0, 1); // No color cache.
    // A sub-image is coded as pure literals, so no distance code is ever emitted; the table's
    // width is irrelevant here and 1 keeps it a single allocation.
    let distances = DistanceCodes::new(1);
    let mut hist = Histograms::new(0);
    for &p in pixels {
        hist.add(&Token::Literal(p), &distances);
    }
    let codes = hist.build();
    codes.write_descriptions(w);
    for &p in pixels {
        codes.write_token(w, &Token::Literal(p), &distances);
    }
}

/// Writes the top-level image with a color cache, LZ77 backward references, and (when the encoder
/// splits the image into multiple statistical regions) a meta-prefix entropy image.
fn write_main_image(w: &mut BitWriter, pixels: &[u32], width: u32, plan: &Vp8lPlan) {
    let cache_bits = resolve_cache_bits(plan.cache, pixels.len());
    let cache_size = if cache_bits > 0 {
        1usize << cache_bits
    } else {
        0
    };
    if cache_bits > 0 {
        w.write_bits(1, 1);
        w.write_bits(cache_bits, 4);
    } else {
        w.write_bits(0, 1);
    }

    let distances = DistanceCodes::new(width);
    let slots = cache_slots(pixels, cache_bits);
    let matches = Matches::new(pixels, width, plan.lz77.max_chain);
    let mut tokens = tokenize(pixels, &slots, |pos| {
        greedy_copy(&matches, plan.lz77.lazy, pos)
    });
    let height = (pixels.len() as u32).checked_div(width).unwrap_or(0);
    let group = |tokens: &[Token]| {
        assign_groups(
            tokens,
            width,
            height,
            &plan.grouping,
            cache_size,
            &distances,
        )
    };
    let mut groups = group(&tokens);
    for _ in 0..plan.lz77.passes {
        let costs: Vec<SymbolCosts> =
            group_histograms(&tokens, &groups, width, cache_size, &distances)
                .iter()
                .map(|histograms| SymbolCosts::new(histograms.channels()))
                .collect();
        let copies = cheapest_copies(pixels, width, &matches, &distances, &slots, |pos| {
            &costs[groups.group_at(pos, width)]
        });
        tokens = tokenize(pixels, &slots, |pos| copies[pos]);
        groups = group(&tokens);
    }

    if groups.num_groups > 1 {
        w.write_bits(1, 1); // Meta prefix codes present.
        w.write_bits(groups.prefix_bits - 2, 3);
        write_sub_image(w, &groups.entropy_image());
    } else {
        w.write_bits(0, 1); // Single meta prefix code.
    }

    // Histogram tokens into their groups (a copy's symbols use its start-position group), build a
    // code group each, emit the descriptions, then replay the tokens.
    let histograms = group_histograms(&tokens, &groups, width, cache_size, &distances);
    let code_groups: Vec<CodeGroup> = histograms.iter().map(Histograms::build).collect();
    for group in &code_groups {
        group.write_descriptions(w);
    }
    let mut pos = 0usize;
    for token in &tokens {
        code_groups[groups.group_at(pos, width)].write_token(w, token, &distances);
        pos += token.pixel_count();
    }
}

/// The symbols of each group's tokens; a copy's count in the group of the pixel it starts at.
fn group_histograms(
    tokens: &[Token],
    groups: &GroupAssignment,
    width: u32,
    cache_size: usize,
    distances: &DistanceCodes,
) -> Vec<Histograms> {
    let mut histograms: Vec<Histograms> = (0..groups.num_groups)
        .map(|_| Histograms::new(cache_size))
        .collect();
    let mut pos = 0usize;
    for token in tokens {
        histograms[groups.group_at(pos, width)].add(token, distances);
        pos += token.pixel_count();
    }
    histograms
}

/// The assignment of image meta-blocks to prefix-code groups.
struct GroupAssignment {
    prefix_bits: u32,
    grid_width: u32,
    block_group: Vec<u32>,
    num_groups: u32,
}

impl GroupAssignment {
    /// The group for the meta-block containing pixel index `pos`.
    fn group_at(&self, pos: usize, width: u32) -> usize {
        if self.num_groups <= 1 || width == 0 {
            return 0;
        }
        let block = self.block_at(pos, width);
        self.block_group.get(block).copied().unwrap_or(0) as usize
    }

    /// The index of the meta-block containing pixel index `pos`.
    fn block_at(&self, pos: usize, width: u32) -> usize {
        let x = pos as u32 % width;
        let y = pos as u32 / width;
        ((y >> self.prefix_bits) * self.grid_width + (x >> self.prefix_bits)) as usize
    }

    /// Builds the entropy image: one pixel per meta-block with the group id in the green channel.
    fn entropy_image(&self) -> Vec<u32> {
        self.block_group
            .iter()
            .map(|&g| crate::vp8l::transform::make_argb(0xff, 0, g as u8, 0))
            .collect()
    }
}

/// The degenerate assignment: every meta-block in one prefix-code group, so no entropy image is
/// emitted and the image carries exactly one set of code descriptions.
fn single_group(prefix_bits: u32, width: u32, height: u32) -> GroupAssignment {
    let grid_width = div_round_up(width, 1 << prefix_bits);
    let grid_height = div_round_up(height, 1 << prefix_bits);
    let num_blocks = (grid_width as usize) * (grid_height as usize);
    GroupAssignment {
        prefix_bits,
        grid_width,
        block_group: vec![0; num_blocks.max(1)],
        num_groups: 1,
    }
}

/// Assigns meta-blocks to groups by estimated bit cost ([`cluster`]), in blocks of
/// `1 << prefix_bits` pixels or the smallest larger size that leaves at most
/// [`MAX_CLUSTERED_BLOCKS`].
fn cluster_groups(
    tokens: &[Token],
    width: u32,
    height: u32,
    mut prefix_bits: u32,
    cache_size: usize,
    distances: &DistanceCodes,
) -> GroupAssignment {
    let blocks = |bits| div_round_up(width, 1u32 << bits) * div_round_up(height, 1u32 << bits);
    while blocks(prefix_bits) > MAX_CLUSTERED_BLOCKS {
        prefix_bits += 1;
    }
    let mut assignment = single_group(prefix_bits, width, height);
    let mut histograms: Vec<Histograms> = (0..assignment.block_group.len())
        .map(|_| Histograms::new(cache_size))
        .collect();
    let mut pos = 0usize;
    for token in tokens {
        histograms[assignment.block_at(pos, width)].add(token, distances);
        pos += token.pixel_count();
    }
    assignment.block_group = cluster(&histograms, cache_size);
    assignment.num_groups = assignment.block_group.iter().max().map_or(1, |g| g + 1);
    assignment
}

/// Assigns meta-blocks to groups as `grouping` says: all to one, by estimated cost
/// ([`cluster_groups`]), or by a cheap signature, each block's most frequent green symbol.
///
/// Distinct signatures become distinct groups; if every block matches, a single group is used (no
/// entropy-image overhead).
fn assign_groups(
    tokens: &[Token],
    width: u32,
    height: u32,
    grouping: &Grouping,
    cache_size: usize,
    distances: &DistanceCodes,
) -> GroupAssignment {
    use std::collections::HashMap;
    let prefix_bits = match *grouping {
        // One group for the whole image: no entropy image and no per-group code descriptions, which
        // is the cheaper choice whenever the image has no strong statistical regions.
        Grouping::Single => return single_group(DEFAULT_PREFIX_BITS, width, height),
        Grouping::Signature { prefix_bits } => prefix_bits,
        Grouping::Clustered { prefix_bits } => {
            return cluster_groups(tokens, width, height, prefix_bits, cache_size, distances);
        }
    };
    let grid_width = div_round_up(width, 1 << prefix_bits);
    let grid_height = div_round_up(height, 1 << prefix_bits);
    let num_blocks = (grid_width as usize) * (grid_height as usize);
    let single = single_group(prefix_bits, width, height);
    if num_blocks <= 1 || width == 0 {
        return single;
    }

    // Per-block green-symbol counts → most frequent symbol as the block signature.
    let mut counts: Vec<HashMap<usize, u32>> = (0..num_blocks).map(|_| HashMap::new()).collect();
    let mut pos = 0usize;
    for token in tokens {
        let x = pos as u32 % width;
        let y = pos as u32 / width;
        let block = ((y >> prefix_bits) * grid_width + (x >> prefix_bits)) as usize;
        if let Some(counter) = counts.get_mut(block) {
            *counter.entry(token.green_symbol()).or_insert(0) += 1;
        }
        pos += token.pixel_count();
    }

    let mut signature_group: HashMap<usize, u32> = HashMap::new();
    let mut block_group = vec![0u32; num_blocks];
    let mut num_groups = 0u32;
    for (block, counter) in counts.iter().enumerate() {
        // Ties must break on the symbol, not on `HashMap` iteration order: that order is seeded
        // per process, so leaving it to `max_by_key` alone makes the encoder emit different bytes
        // for the same input from one run to the next.
        let signature = counter
            .iter()
            .max_by_key(|&(&sym, &count)| (count, std::cmp::Reverse(sym)))
            .map_or(0, |(&sym, _)| sym);
        let group = match signature_group.get(&signature) {
            Some(&g) => g,
            None => {
                let id = num_groups;
                signature_group.insert(signature, id);
                num_groups += 1;
                id
            }
        };
        block_group[block] = group;
    }

    if num_groups <= 1 || num_groups > MAX_GROUPS {
        return single;
    }
    GroupAssignment {
        prefix_bits,
        grid_width,
        block_group,
        num_groups,
    }
}

/// The colour-cache slot that hits at each position, if any.
///
/// The decoder inserts every pixel it produces, however it was coded, so the cache's state at a
/// position does not depend on the parse.
fn cache_slots(pixels: &[u32], cache_bits: u32) -> Vec<Option<u16>> {
    // `ColorCache::new` rejects 0 bits, which stands for no cache.
    let Ok(mut cache) = ColorCache::new(cache_bits) else {
        return vec![None; pixels.len()];
    };
    let hit = |&pixel: &u32| {
        let slot = cache.slot(pixel) as u16;
        let hit = cache.lookup(u32::from(slot)) == pixel;
        cache.insert(pixel);
        hit.then_some(slot)
    };
    pixels.iter().map(hit).collect()
}

/// The shortest copy the greedy parse takes. It knows no costs, and a shorter copy from far back
/// often takes more bits than the literals it replaces.
const MIN_GREEDY_COPY: u32 = 5;

/// The copy the greedy parse starts at `pos`, of length 0 for none: the longest match, unless `lazy`
/// and a literal here lets a longer one start at the next pixel.
fn greedy_copy(matches: &Matches, lazy: bool, pos: usize) -> Match {
    let found = matches.at(pos);
    if found.len < MIN_GREEDY_COPY || (lazy && matches.at(pos + 1).len > found.len) {
        return Match::default();
    }
    found
}

/// Codes `pixels` as the copies `copy_at` starts at each position reached, and as colour-cache hits
/// and literals where it starts none.
fn tokenize(pixels: &[u32], slots: &[Option<u16>], copy_at: impl Fn(usize) -> Match) -> Vec<Token> {
    let mut tokens = Vec::new();
    // The first position the tokens so far leave uncoded.
    let mut next = 0;
    for (pos, (&pixel, &slot)) in pixels.iter().zip(slots).enumerate() {
        if pos < next {
            continue;
        }
        let token = match (copy_at(pos), slot) {
            (Match { len: 0, .. }, Some(slot)) => Token::CacheIndex(slot),
            (Match { len: 0, .. }, None) => Token::Literal(pixel),
            (Match { len, dist }, _) => Token::Copy { len, dist },
        };
        next = pos + token.pixel_count();
        tokens.push(token);
    }
    tokens
}

/// Chooses a color-cache size for an image of `num_pixels` pixels: off for tiny images, otherwise
/// roughly `ceil(log2(num_pixels))` capped to 10. Optimal sizing is deferred to issue #31.
fn pick_cache_bits(num_pixels: usize) -> u32 {
    if num_pixels < 16 {
        0
    } else {
        (usize::BITS - (num_pixels - 1).leading_zeros()).clamp(1, 10)
    }
}

/// Resolves a plan's [`CacheBits`] against the image actually being coded.
///
/// The heuristic self-caps at 10 while the spec allows 11 (`MAX_CACHE_BITS`), so a positive delta
/// can reach a size the heuristic never picks. A resolved value of 0 means no cache at all.
fn resolve_cache_bits(cache: CacheBits, num_pixels: usize) -> u32 {
    match cache {
        CacheBits::Auto => pick_cache_bits(num_pixels),
        CacheBits::Off => 0,
        CacheBits::AutoDelta(delta) => {
            let base = pick_cache_bits(num_pixels);
            if base == 0 {
                // The image is too small for a cache to pay for its own code; a delta must not
                // conjure one, or the tiny-image plans all degrade.
                return 0;
            }
            (i64::from(base) + i64::from(delta)).clamp(1, MAX_CACHE_BITS as i64) as u32
        }
    }
}

/// Builds a [`PrefixEncoder`] from a histogram, forcing a valid single-symbol-0 code if the
/// histogram is empty (so an unused alphabet still emits a complete code).
fn build_code(histogram: &[u32]) -> PrefixEncoder {
    let mut lengths = build_length_limited_lengths(histogram, MAX_CODE_LENGTH as u8);
    // An all-zero histogram yields an empty code; code symbol 0 at length 1 so the tree is valid.
    if !lengths.is_empty() && lengths.iter().all(|&l| l == 0) {
        lengths[0] = 1;
    }
    PrefixEncoder::from_lengths(&lengths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_QUALITY;
    use crate::vp8l::decoder::decode;
    use crate::vp8l::plan::Lz77Params;
    use crate::vp8l::transform::make_argb;

    fn round_trip(argb: &[u32], width: u32, height: u32) {
        let dims = Dimensions::new(width, height).unwrap();
        let bitstream = encode(
            argb,
            dims,
            Effort::default(),
            DEFAULT_QUALITY,
            NonZeroUsize::MIN,
            true,
            None,
        )
        .expect("encode");
        let (decoded_dims, pixels) = decode(&bitstream).expect("decode");
        assert_eq!(decoded_dims, dims);
        assert_eq!(pixels, argb, "round-trip mismatch at {width}x{height}");
    }

    /// The tokens of the greedy parse of `pixels`, as one row, without a colour cache.
    fn greedy_shape(pixels: &[u32], lazy: bool) -> Vec<(u32, u32)> {
        let matches = Matches::new(pixels, pixels.len() as u32, 32);
        let slots = cache_slots(pixels, 0);
        tokenize(pixels, &slots, |pos| greedy_copy(&matches, lazy, pos))
            .iter()
            .map(|token| match *token {
                Token::Copy { len, dist } => (len, dist),
                Token::Literal(_) => (0, 0),
                Token::CacheIndex(_) => panic!("no cache"),
            })
            .collect()
    }

    const LITERAL: (u32, u32) = (0, 0);

    #[test]
    fn a_lazy_parse_defers_to_a_strictly_longer_match_one_pixel_later() {
        // At the last 1, `1 2 3 4 5` matches the start, and `2 3 .. 8` from the next pixel matches
        // more.
        let mut px = vec![1, 2, 3, 4, 5, 90, 2, 3, 4, 5, 6, 7, 8, 91];
        px.extend([1, 2, 3, 4, 5, 6, 7, 8]);
        let first = 14;
        assert_eq!(greedy_shape(&px, false).split_off(first)[0], (5, 14));
        let lazy = greedy_shape(&px, true).split_off(first);
        assert_eq!(lazy[..2], [LITERAL, (7, 9)]);

        // An equally long match one pixel later is not worth a literal.
        let mut px = vec![1, 2, 3, 4, 5, 90, 2, 3, 4, 5, 6, 91];
        px.extend([1, 2, 3, 4, 5, 6]);
        assert_eq!(greedy_shape(&px, true), greedy_shape(&px, false));
    }

    #[test]
    fn the_greedy_parse_leaves_copies_under_five_pixels_as_literals() {
        let repeated = |len| {
            let mut px: Vec<u32> = (0..len).collect();
            px.push(90);
            px.extend(0..len);
            greedy_shape(&px, false).pop()
        };
        assert_eq!(repeated(4), Some(LITERAL));
        assert_eq!(repeated(5), Some((5, 6)));
    }

    #[test]
    fn a_cache_slot_hits_where_the_pixel_was_the_last_one_in_it() {
        let hits = |bits| -> Vec<bool> {
            let slots = cache_slots(&[7, 7, 8, 7], bits);
            slots.iter().map(Option::is_some).collect()
        };
        // 7 and 8 share the only bit's slot, and not the slots of ten.
        assert_eq!(hits(10), [false, true, false, true]);
        assert_eq!(hits(0), [false; 4]);
        let cache = ColorCache::new(10).unwrap();
        assert_eq!(cache_slots(&[7, 7], 10)[1], Some(cache.slot(7) as u16));
    }

    #[test]
    fn a_cost_model_pass_shrinks_a_parse_and_round_trips() {
        // Rows that repeat an earlier row with a few pixels changed: the greedy parse takes the
        // longest copy, not the cheapest.
        let (w, h) = (96u32, 64u32);
        let mut state = 7u32;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            state >> 16
        };
        let mut img: Vec<u32> = Vec::new();
        for y in 0..h {
            for _ in 0..w {
                let noise = next();
                let up = (1 + noise % 7) * w;
                let pixel = if y < 8 || noise.is_multiple_of(5) {
                    make_argb(0xff, (noise >> 3) as u8 & 0x1f, 0, (noise >> 9) as u8 & 7)
                } else {
                    img[img.len() - up as usize]
                };
                img.push(pixel);
            }
        }
        let dims = Dimensions::new(w, h).unwrap();
        let mut plan = enumerate(Effort::default(), DEFAULT_QUALITY)[0];
        plan.structure = Structure::Spatial {
            subtract_green: false,
            predictor: None,
            color: None,
        };
        let size = |passes| {
            let mut plan = plan;
            plan.lz77.passes = passes;
            let mut bw = BitWriter::new();
            Vp8lHeader::from_dimensions(dims, false)
                .unwrap()
                .write(&mut bw);
            let source = Source::new(&img, dims, true, None);
            assert!(write_image_body(&mut bw, &source, &plan));
            let bytes = bw.finish();
            assert_eq!(decode(&bytes).expect("decode").1, img, "{passes} passes");
            bytes.len()
        };
        let sizes = [0, 1, 2].map(size);
        assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
    }

    /// The cache-size deltas, exercised directly. Whether an `AutoDelta` plan wins an image is a
    /// race against every other plan; the resolution rule itself is not, and the module doc makes
    /// a specific claim about it — the heuristic self-caps at 10 while the spec allows 11, so a
    /// positive delta reaches a size `Auto` never picks.
    #[test]
    fn cache_bits_deltas_move_off_the_heuristic_in_both_directions() {
        let pixels = 96 * 80;
        let base = resolve_cache_bits(CacheBits::Auto, pixels);
        assert_eq!(base, 10, "the heuristic self-caps at 10");
        assert_eq!(
            resolve_cache_bits(CacheBits::AutoDelta(-1), pixels),
            base - 1
        );
        assert_eq!(
            resolve_cache_bits(CacheBits::AutoDelta(1), pixels),
            base + 1
        );
        // The spec ceiling, which a delta can reach but the heuristic never does.
        assert_eq!(
            resolve_cache_bits(CacheBits::AutoDelta(2), pixels),
            MAX_CACHE_BITS
        );
        assert_eq!(resolve_cache_bits(CacheBits::Off, pixels), 0);
        // An image too small for a cache stays without one: a delta must not conjure one.
        assert_eq!(resolve_cache_bits(CacheBits::Auto, 4), 0);
        assert_eq!(resolve_cache_bits(CacheBits::AutoDelta(3), 4), 0);
    }

    #[test]
    fn round_trips_single_pixel() {
        round_trip(&[make_argb(0xff, 0x12, 0x34, 0x56)], 1, 1);
    }

    #[test]
    fn round_trips_gradient() {
        let (w, h) = (8u32, 5u32);
        let img: Vec<u32> = (0..w * h)
            .map(|i| make_argb(0xff, (i * 3) as u8, (i * 7) as u8, i as u8))
            .collect();
        round_trip(&img, w, h);
    }

    #[test]
    fn round_trips_solid_color() {
        let img = vec![make_argb(0xff, 9, 9, 9); 17 * 9];
        round_trip(&img, 17, 9);
    }

    /// The entropy image's block-size exponent goes out as `prefix_bits - 2`.
    ///
    /// Driven straight rather than through `encode`, for the reason the lazy-matching test above
    /// gives: plans race for the whole image, so whether one with a given `prefix_bits` ever wins
    /// depends on the fixture. Here the plan is handed in.
    ///
    /// It also has to be a plan whose `prefix_bits` distinguishes `- 2` from `/ 2`, and most do
    /// not: `4 - 2` and `4 / 2` are both 2, and `3 - 2` and `3 / 2` are both 1.
    /// `DEFAULT_PREFIX_BITS` is 4, so every default encode writes the same field either way --
    /// which is why this went untested. Only 2 and 5 separate them, and they appear on
    /// higher-effort plans that reach this line only when they win the race (#110). 2 gives
    /// 4-pixel blocks, so a 64x64 fixture has 256 of them and the signatures genuinely differ.
    #[test]
    fn the_entropy_image_block_size_is_written_as_prefix_bits_minus_two() {
        use crate::vp8l::bit_io::BitReader;

        // Four 32x32 quadrants of clearly different green, so blocks at `prefix_bits = 5`
        // (32-pixel blocks) get different signatures and more than one group is assigned.
        let (w, h) = (64u32, 64u32);
        let pixels: Vec<u32> = (0..(w * h))
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let quadrant = (x / 32) + 2 * (y / 32);
                make_argb(0xff, 0x10, (quadrant as u8) * 60 + (i % 7) as u8, 0x20)
            })
            .collect();

        {
            let prefix_bits = 2u32;
            let plan = Vp8lPlan {
                structure: Structure::Auto,
                cache: CacheBits::Auto,
                grouping: Grouping::Signature { prefix_bits },
                lz77: Lz77Params {
                    max_chain: 32,
                    lazy: false,
                    passes: 0,
                },
            };
            let mut bw = BitWriter::new();
            write_main_image(&mut bw, &pixels, w, &plan);
            let bytes = bw.finish();

            let mut r = BitReader::new(&bytes);
            // The colour-cache header comes first: a flag, plus four bits of size when set.
            if r.read_bits(1).expect("cache flag") == 1 {
                r.read_bits(4).expect("cache size");
            }
            assert_eq!(
                r.read_bits(1).expect("meta flag"),
                1,
                "this fixture must produce more than one entropy group at prefix_bits={prefix_bits}"
            );
            assert_eq!(
                r.read_bits(3).expect("block-size exponent"),
                prefix_bits - 2,
                "the block size is written as prefix_bits - 2"
            );
        }
    }

    #[test]
    fn round_trips_many_colors_via_spatial_path() {
        // > 256 distinct colors forces the spatial-transform path (subtract-green/predictor/color).
        let (w, h) = (64u32, 48u32);
        let img: Vec<u32> = (0..(w * h))
            .map(|i| {
                make_argb(
                    0xff,
                    (i & 0xff) as u8,
                    ((i >> 8) & 0xff) as u8,
                    (i * 13) as u8,
                )
            })
            .collect();
        assert!(
            build_palette(&img).is_none(),
            "test image must exceed the palette limit"
        );
        round_trip(&img, w, h);
    }

    #[test]
    fn round_trips_repetitive_spatial_with_backward_refs() {
        // A >256-color tile repeated horizontally, so the spatial residual has LZ77 matches.
        let (tile_w, h) = (40u32, 12u32);
        let tile: Vec<u32> = (0..(tile_w * h))
            .map(|i| {
                make_argb(
                    0xff,
                    (i & 0xff) as u8,
                    ((i >> 8) & 0xff) as u8,
                    (i * 7) as u8,
                )
            })
            .collect();
        let w = tile_w * 2;
        let img: Vec<u32> = (0..(w * h))
            .map(|i| {
                let (x, y) = (i % w, i / w);
                tile[(y * tile_w + x % tile_w) as usize]
            })
            .collect();
        assert!(build_palette(&img).is_none());
        round_trip(&img, w, h);
    }

    #[test]
    fn round_trips_repetitive_palette_with_backward_refs() {
        // A repetitive few-color image: palette path with the cache + LZ77 on the bundled indices.
        let palette = [
            make_argb(0xff, 1, 2, 3),
            make_argb(0xff, 4, 5, 6),
            make_argb(0xff, 7, 8, 9),
        ];
        let (w, h) = (32u32, 8u32);
        let img: Vec<u32> = (0..(w * h)).map(|i| palette[(i % 3) as usize]).collect();
        round_trip(&img, w, h);
    }

    #[test]
    fn round_trips_horizontal_run() {
        // Long horizontal runs of one color exercise distance-1 (run-length) backward references.
        let (w, h) = (50u32, 4u32);
        let img: Vec<u32> = (0..(w * h))
            .map(|i| {
                if (i / w) % 2 == 0 {
                    make_argb(0xff, 200, 100, 50)
                } else {
                    make_argb(0xff, 10, 20, 30)
                }
            })
            .collect();
        round_trip(&img, w, h);
    }

    #[test]
    fn distinct_regions_use_multiple_groups() {
        // A 32-color image (palette path, no bundling) whose top and bottom halves draw their
        // indices from disjoint ranges, scattered so they stay literals rather than LZ77 runs. The
        // first-seen palette order maps the top colors to low indices and the bottom colors to high
        // ones, so the meta-blocks have clearly different green statistics → multiple groups.
        let palette: Vec<u32> = (0..32)
            .map(|i| make_argb(0xff, i as u8, (i * 7) as u8, (i * 13) as u8))
            .collect();
        let (w, h) = (32u32, 32u32);
        let img: Vec<u32> = (0..(w * h))
            .map(|i| {
                let (x, y) = ((i % w) as usize, (i / w) as usize);
                let scatter = (x * 7 + y * 11) % 16;
                let idx = if y < 16 { scatter } else { 16 + scatter };
                palette[idx]
            })
            .collect();

        // Replicate the encoder's internal grouping to assert it splits into multiple groups.
        let detected = build_palette(&img).expect("few-color image has a palette");
        let (bundled, bundled_width) = forward_color_indexing(&img, w, h, &detected);
        let plan = enumerate(Effort::default(), DEFAULT_QUALITY)[0];
        let slots = cache_slots(&bundled, pick_cache_bits(bundled.len()));
        let tokens = tokenize(&bundled, &slots, |_| Match::default());
        let assignment = assign_groups(
            &tokens,
            bundled_width,
            bundled.len() as u32 / bundled_width,
            &plan.grouping,
            0,
            &DistanceCodes::new(bundled_width),
        );
        assert!(
            assignment.num_groups >= 2,
            "expected multiple groups, got {}",
            assignment.num_groups
        );

        round_trip(&img, w, h);
    }

    #[test]
    fn assign_groups_merges_uniform_blocks() {
        // All-literal tokens with the same green symbol must collapse to a single group.
        let tokens: Vec<Token> = (0..1024)
            .map(|_| Token::Literal(make_argb(0xff, 0, 7, 0)))
            .collect();
        let spine = enumerate(Effort::default(), DEFAULT_QUALITY)[0];
        let assignment =
            assign_groups(&tokens, 32, 32, &spine.grouping, 0, &DistanceCodes::new(32));
        assert_eq!(assignment.num_groups, 1);
    }

    /// A noisy image whose left half is dark and right half bright, so its blocks need two codes.
    fn two_populations(w: u32, h: u32) -> Vec<u32> {
        let mut state = 1u32;
        (0..w * h)
            .map(|i| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let noise = (state >> 27) as u8;
                let level = if i % w < w / 2 { noise } else { 200 + noise };
                make_argb(0xff, level, level ^ 5, level ^ 9)
            })
            .collect()
    }

    #[test]
    fn a_clustered_plan_codes_several_groups_and_round_trips() {
        let (w, h) = (128u32, 96u32);
        let img = two_populations(w, h);
        let mut plan = enumerate(Effort::default(), DEFAULT_QUALITY)[0];
        plan.structure = Structure::Spatial {
            subtract_green: false,
            predictor: None,
            color: None,
        };
        plan.grouping = Grouping::Clustered { prefix_bits: 4 };
        let mut bw = BitWriter::new();
        let dims = Dimensions::new(w, h).unwrap();
        Vp8lHeader::from_dimensions(dims, false)
            .unwrap()
            .write(&mut bw);
        let source = Source::new(&img, dims, true, None);
        assert!(write_image_body(&mut bw, &source, &plan));
        let (_, pixels) = decode(&bw.finish()).expect("decode");
        assert_eq!(pixels, img);

        let tokens = tokenize(&img, &cache_slots(&img, 0), |_| Match::default());
        let distances = DistanceCodes::new(w);
        let groups = assign_groups(&tokens, w, h, &plan.grouping, 0, &distances);
        assert_eq!((groups.prefix_bits, groups.num_groups), (4, 2));
        let row: Vec<u32> = [[0; 4], [1; 4]].concat();
        assert_eq!(groups.block_group, row.repeat(6));
    }

    #[test]
    fn clustered_blocks_grow_until_their_histograms_fit_the_bound() {
        // 52 × 50 blocks of 4 pixels are exactly the bound; one more row of them is over it.
        let bits = |w, h| {
            let distances = DistanceCodes::new(w);
            cluster_groups(&[], w, h, 2, 0, &distances).prefix_bits
        };
        assert_eq!(bits(208, 200), 2);
        assert_eq!(bits(208, 201), 3);
    }

    #[test]
    fn a_tied_block_signature_resolves_to_the_lower_symbol() {
        // A block whose most-frequent green symbol is tied must resolve the tie on the symbol
        // value, not on `HashMap` iteration order — that order is seeded per process, so the
        // encoder would otherwise emit different bytes for the same input from run to run.
        //
        // Observable consequence: block 0 ties greens 3 and 7 while block 1 is all green 3. If the
        // tie resolves low, both blocks share a signature and collapse to one group; if it resolves
        // high (or arbitrarily), they split into two.
        let (w, h) = (32u32, 16u32);
        let tokens: Vec<Token> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let g = if x < 16 {
                    if (x + y) % 2 == 0 { 3 } else { 7 }
                } else {
                    3
                };
                Token::Literal(make_argb(0xff, 0, g, 0))
            })
            .collect();
        let spine = enumerate(Effort::default(), DEFAULT_QUALITY)[0];
        let assignment = assign_groups(&tokens, w, h, &spine.grouping, 0, &DistanceCodes::new(w));
        assert_eq!(
            assignment.num_groups, 1,
            "tied signatures must resolve to the lower green symbol"
        );
    }

    #[test]
    fn round_trips_two_color_palette() {
        // A 2-color image bundles 8 pixels per byte (width_bits = 3).
        let (a, b) = (make_argb(0xff, 0, 0, 0), make_argb(0xff, 255, 255, 255));
        let img: Vec<u32> = (0..30).map(|i| if i % 3 == 0 { a } else { b }).collect();
        round_trip(&img, 6, 5);
    }

    /// On noise over a slope, which a predictor averages, quantizing the residual codes smaller than
    /// predicting the rounded image does at the same step (issue #1369).
    #[test]
    fn quantizing_the_residual_beats_rounding_before_prediction() {
        let mut state = 0x1369u32;
        let img: Vec<u32> = (0..64u32 * 64)
            .map(|i| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let level = (i % 64 + i / 64 + (state >> 28)) as u8;
                make_argb(0xff, level, level + 9, level + 40)
            })
            .collect();
        let dims = Dimensions::new(64, 64).unwrap();
        let allowance = Allowance::new(&img, dims, 2);
        let size = |argb: &[u32], near_lossless| {
            encode(
                argb,
                dims,
                Effort::default(),
                DEFAULT_QUALITY,
                NonZeroUsize::MIN,
                true,
                near_lossless,
            )
            .expect("encode")
            .len()
        };
        let (quantized, rounded) = (size(&img, Some(&allowance)), size(&allowance.rounded, None));
        assert!(quantized < rounded, "{quantized} against {rounded}");
    }

    /// The bound holds for every plan, not only for the one that wins the race: it is decided in the
    /// predictor for some and before the plan for the rest.
    #[test]
    fn every_plan_keeps_a_near_lossless_image_within_its_bound() {
        let mut state = 0x1369u32;
        let img: Vec<u32> = (0..40u32 * 24)
            .map(|i| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = |shift: u32| (state >> shift) as u8 & 0x1f;
                let (x, y) = ((i % 40) as u8, (i / 40) as u8);
                make_argb(noise(7), 5 * x + noise(17), 9 * y + noise(22), noise(27))
            })
            .collect();
        let dims = Dimensions::new(40, 24).unwrap();
        for bits in 1..=5u8 {
            let allowance = Allowance::new(&img, dims, bits);
            let source = Source::new(&img, dims, true, Some(&allowance));
            for plan in enumerate(Effort::Slowest, 100) {
                let mut w = BitWriter::new();
                Vp8lHeader::from_dimensions(dims, true)
                    .unwrap()
                    .write(&mut w);
                if !write_image_body(&mut w, &source, &plan) {
                    continue;
                }
                let decoded = decode(&w.finish()).expect("decode").1;
                assert_ne!(decoded, img, "{plan:?} quantized nothing");
                for (&got, &want) in decoded.iter().zip(&img) {
                    assert_eq!(alpha(got), alpha(want), "{plan:?}");
                    for channel in [red, green, blue] {
                        let error = channel(got).abs_diff(channel(want));
                        assert!(error <= 1 << (bits - 1), "{bits} bits, {plan:?}: {error}");
                    }
                }
            }
        }
    }

    #[test]
    fn preserves_non_opaque_alpha() {
        let img: Vec<u32> = (0..16)
            .map(|i| make_argb((i * 16) as u8, i as u8, (255 - i) as u8, 0))
            .collect();
        round_trip(&img, 4, 4);
        // The header's alpha hint should be set when any pixel is non-opaque.
        let bitstream = encode(
            &img,
            Dimensions::new(4, 4).unwrap(),
            Effort::default(),
            DEFAULT_QUALITY,
            NonZeroUsize::MIN,
            true,
            None,
        )
        .unwrap();
        let mut r = crate::vp8l::bit_io::BitReader::new(&bitstream);
        let header = Vp8lHeader::read(&mut r).unwrap();
        assert!(header.alpha_is_used);
    }

    #[test]
    fn rejects_dimension_mismatch() {
        assert!(matches!(
            encode(
                &[0, 0, 0],
                Dimensions::new(2, 2).unwrap(),
                Effort::default(),
                DEFAULT_QUALITY,
                NonZeroUsize::MIN,
                true,
                None,
            ),
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
    }
}
