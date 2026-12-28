//! The pluggable [`Av1CodestreamDecoder`] hook and the decode pipeline (issue #250).
//!
//! A `Mock` decoder derives a **deterministic position-dependent gradient** frame from the coded
//! payload (the frame OBU encodes `(base, width, height)`, the `av1C` the chroma/bit-depth), so
//! every test asserts golden-exact samples/pixels and a placement/rotation/crop error cannot hide
//! behind a solid colour. The grid tests compare against independently-written references.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::Decode;
use gamut_av1::{Obu, ObuIter};
use gamut_avif::{
    Av1CodestreamDecoder, Av1Config, AvifContainer, AvifDecoder, AvifEncoder, ChromaUpsampling,
    DecodeLimits, DecodeOptions, DecodedFrame, HeifImage,
};
use gamut_color::{ChromaSubsampling, ColorRange, bt601_ycbcr_to_rgb};
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, Error, ErrorKind, ImageBuf, ImageRef, Result, Rgb8,
    Rgba8, Rgba16,
};
use gamut_isobmff::{
    CleanAperture, ImageGrid, ImageOverlay, IsoBmffImage, Item, ItemReference, OverlayOffset,
    Property, PropertyKind,
};

// ---- deterministic mock decoder --------------------------------------------------------------

/// The luma value the mock produces at `(x, y)` for a frame keyed by `base`, masked to
/// `bit_depth`.
fn ey(base: u8, x: u32, y: u32, bd: u8) -> u16 {
    ((u32::from(base) + x * 3 + y * 17) as u16) & mask_for(bd)
}
/// The Cb value the mock produces at chroma `(x, y)`.
fn ecb(base: u8, x: u32, y: u32, bd: u8) -> u16 {
    ((u32::from(base) + 40 + x * 5 + y * 11) as u16) & mask_for(bd)
}
/// The Cr value the mock produces at chroma `(x, y)`.
fn ecr(base: u8, x: u32, y: u32, bd: u8) -> u16 {
    ((u32::from(base) + 90 + x * 7 + y * 13) as u16) & mask_for(bd)
}
fn mask_for(bd: u8) -> u16 {
    if bd >= 16 { 0xFFFF } else { (1u16 << bd) - 1 }
}

fn build_frame(
    base: u8,
    w: u32,
    h: u32,
    chroma: ChromaSubsampling,
    bd: u8,
) -> Result<DecodedFrame> {
    let (wu, hu) = (w as usize, h as usize);
    let y: Vec<u16> = (0..wu * hu)
        .map(|i| ey(base, (i % wu) as u32, (i / wu) as u32, bd))
        .collect();
    let (cb, cr) = if chroma == ChromaSubsampling::Cs400 {
        (Vec::new(), Vec::new())
    } else {
        let (cw, ch) = chroma.chroma_dimensions(w, h);
        let (cwu, chu) = (cw as usize, ch as usize);
        let cb = (0..cwu * chu)
            .map(|i| ecb(base, (i % cwu) as u32, (i / cwu) as u32, bd))
            .collect();
        let cr = (0..cwu * chu)
            .map(|i| ecr(base, (i % cwu) as u32, (i / cwu) as u32, bd))
            .collect();
        (cb, cr)
    };
    common::decoded_frame(w, h, bd, chroma, y, cb, cr)
}

/// A recorded `decode_still` invocation, for asserting the pipeline hands the hook the right
/// inputs.
struct Call {
    payload: Vec<u8>,
    chroma: ChromaSubsampling,
    bit_depth: u8,
}

#[derive(Default)]
struct Mock {
    calls: Vec<Call>,
}

impl Av1CodestreamDecoder for Mock {
    fn supports(&mut self, _config: &Av1Config) -> bool {
        true
    }

    fn decode_still(
        &mut self,
        config: &Av1Config,
        payload: &[u8],
        _limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        // Frame OBU payload = [base, width, height].
        let frame = ObuIter::new(payload)
            .filter_map(|o| o.ok())
            .find(|o| o.obu_type == Obu::FRAME)
            .ok_or_else(|| Error::invalid_input(env!("CARGO_PKG_NAME"), "mock: no frame OBU"))?;
        let (base, w, h) = (
            frame.payload[0],
            u32::from(frame.payload[1]),
            u32::from(frame.payload[2]),
        );
        self.calls.push(Call {
            payload: payload.to_vec(),
            chroma: config.chroma_subsampling(),
            bit_depth: config.bit_depth(),
        });
        build_frame(base, w, h, config.chroma_subsampling(), config.bit_depth())
    }
}

/// A mock that panics if invoked — proves the pipeline rejects a payload before the codec hook.
#[derive(Default)]
struct NeverCalled;
impl Av1CodestreamDecoder for NeverCalled {
    fn supports(&mut self, _config: &Av1Config) -> bool {
        true
    }

    fn decode_still(
        &mut self,
        _c: &Av1Config,
        _p: &[u8],
        _limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        panic!("decoder must not be invoked");
    }
}

// ---- fixture builders ------------------------------------------------------------------------

/// An `av1C` record for the given chroma layout (`0` mono, `1` 4:2:0, `2` 4:2:2, `3` 4:4:4) and
/// bit depth (8/10/12).
fn av1c_record(chroma_idc: u8, bit_depth: u8) -> Vec<u8> {
    let b1 = if bit_depth == 12 { 2 << 5 } else { 0 }; // 12-bit needs the professional profile
    let depth_bits = match bit_depth {
        10 => 0x40, // high_bitdepth
        12 => 0x60, // high_bitdepth + twelve_bit
        _ => 0x00,  // 8-bit
    };
    let chroma_bits = match chroma_idc {
        0 => 0x1C, // monochrome + subsampling (1, 1)
        1 => 0x0C, // subsampling (1, 1)
        2 => 0x08, // subsampling (1, 0)
        _ => 0x00, // subsampling (0, 0)
    };
    vec![0x81, b1, depth_bits | chroma_bits, 0x00]
}

/// Appends the minimal `leb128()` encoding of `value`.
fn leb128(mut value: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

/// A size-fielded OBU of the given type.
fn obu(ty: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![(ty << 3) | 0x02];
    leb128(payload.len(), &mut v);
    v.extend_from_slice(payload);
    v
}

/// A most-significant-bit-first bit packer for hand-built OBU payloads.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: u32,
}

impl Bits {
    /// Appends the low `n` bits of `value`, most significant first.
    fn put(&mut self, n: u32, value: u32) -> &mut Self {
        for i in (0..n).rev() {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << (7 - self.used % 8);
            self.used += 1;
        }
        self
    }

    /// AV1 `trailing_bits()` (§5.3.4): a one bit, then zeros to the byte boundary.
    fn finish(&mut self) -> Vec<u8> {
        self.put(1, 1);
        std::mem::take(&mut self.bytes)
    }
}

/// The colour signalling a [`seq_header`] codes in its `color_config()`.
#[derive(Clone, Copy)]
struct SeqColour {
    /// `(color_primaries, transfer_characteristics, matrix_coefficients)`, or `None` for
    /// `color_description_present_flag = 0` (all three unspecified).
    cicp: Option<(u8, u8, u8)>,
    /// `color_range`.
    full_range: bool,
}

/// What every fixture without an explicit colour codes: no colour description (so matrix 2,
/// unspecified, which the RGBA surface presents as BT.601) and studio range.
const SEQ_UNSPECIFIED_LIMITED: SeqColour = SeqColour {
    cicp: None,
    full_range: false,
};

/// A conformant reduced-still-picture sequence header OBU payload (AV1 §5.5) for the fixture
/// chroma layout (`0` mono, `1` 4:2:0, `2` 4:2:2, `3` 4:4:4) and bit depth, with a 1×1 maximum
/// frame size — the profile is the one §5.5.2 requires for that layout.
fn seq_header(chroma_idc: u8, bd: u8, colour: SeqColour) -> Vec<u8> {
    let profile = match (chroma_idc, bd) {
        (_, 12) | (2, _) => 2,
        (3, _) => 1,
        _ => 0,
    };
    let mut b = Bits::default();
    // seq_profile | still_picture | reduced_still_picture_header | seq_level_idx[0]
    b.put(3, profile).put(1, 1).put(1, 1).put(5, 0);
    // frame_{width,height}_bits_minus_1 = 0, max_frame_{width,height}_minus_1 = 0
    b.put(4, 0).put(4, 0).put(1, 0).put(1, 0);
    // use_128x128_superblock, enable_{filter_intra,intra_edge_filter,superres,cdef,restoration}
    b.put(6, 0);
    // color_config(): high_bitdepth, twelve_bit (profile 2 only), mono_chrome (not profile 1)
    b.put(1, u32::from(bd > 8));
    if profile == 2 && bd > 8 {
        b.put(1, u32::from(bd == 12));
    }
    if profile != 1 {
        b.put(1, u32::from(chroma_idc == 0));
    }
    match colour.cicp {
        Some((cp, tc, mc)) => {
            b.put(1, 1)
                .put(8, cp.into())
                .put(8, tc.into())
                .put(8, mc.into());
        }
        None => {
            b.put(1, 0);
        }
    }
    // The §5.5.2 sRGB shortcut (BT.709 / sRGB / identity) codes neither range nor subsampling;
    // the fixtures never use it, and a mistaken one would desync every later bit.
    assert_ne!(colour.cicp, Some((1, 13, 0)), "fixture: sRGB shortcut");
    b.put(1, u32::from(colour.full_range)); // color_range
    if chroma_idc != 0 {
        if profile == 2 && bd == 12 {
            // subsampling_x, then subsampling_y when x is set
            match chroma_idc {
                3 => b.put(1, 0),
                2 => b.put(1, 1).put(1, 0),
                _ => b.put(1, 1).put(1, 1),
            };
        }
        if chroma_idc == 1 {
            b.put(2, 0); // chroma_sample_position
        }
        b.put(1, 0); // separate_uv_delta_q
    }
    b.put(1, 0); // film_grain_params_present
    b.finish()
}

/// A conforming still payload carrying `(base, w, h)` for the mock: a sequence header OBU coding
/// `colour` for the given layout, followed by a frame OBU.
fn coded_payload_with(
    chroma_idc: u8,
    bd: u8,
    colour: SeqColour,
    base: u8,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let mut p = obu(1, &seq_header(chroma_idc, bd, colour));
    p.extend_from_slice(&obu(6, &[base, w as u8, h as u8]));
    p
}

/// [`coded_payload_with`] at the fixtures' default colour, [`SEQ_UNSPECIFIED_LIMITED`].
fn coded_payload(chroma_idc: u8, bd: u8, base: u8, w: u32, h: u32) -> Vec<u8> {
    coded_payload_with(chroma_idc, bd, SEQ_UNSPECIFIED_LIMITED, base, w, h)
}

fn prop_av1c(data: Vec<u8>) -> Property {
    Property::new(
        true,
        PropertyKind::CodecConfiguration {
            kind: *b"av1C",
            data,
        },
    )
}

fn dimg(to: &[u32]) -> ItemReference {
    ItemReference::new(*b"dimg", to.to_vec())
}

fn base_item(id: u32, item_type: [u8; 4]) -> Item {
    Item::new(id, item_type)
}

/// One `iovl` placement offset, `(horizontal, vertical)`.
fn offset(horizontal: i32, vertical: i32) -> OverlayOffset {
    OverlayOffset {
        horizontal,
        vertical,
    }
}

/// A coded `av01` item with the given chroma/bit-depth config and `(base, w, h)` payload.
fn coded_item(
    id: u32,
    chroma_idc: u8,
    bd: u8,
    base: u8,
    w: u32,
    h: u32,
    extra: Vec<Property>,
) -> Item {
    let mut properties = vec![prop_av1c(av1c_record(chroma_idc, bd))];
    properties.extend(extra);
    base_item(id, *b"av01")
        .with_properties(properties)
        .with_payload(coded_payload(chroma_idc, bd, base, w, h))
}

/// Item `id`'s 8-bit RGBA presentation with nearest-neighbour chroma: the colour-conversion
/// goldens below compute their expectation from one chroma sample per pixel.
fn rgba8_nearest(
    container: &AvifContainer<'_>,
    id: u32,
) -> gamut_core::ImageBuf<gamut_core::Rgba8> {
    let options = DecodeOptions::default().with_chroma_upsampling(ChromaUpsampling::Nearest);
    container
        .image()
        .rgba8_with_options(id, &mut Mock::default(), options)
        .unwrap()
}

fn file(primary_id: u32, items: Vec<Item>) -> Vec<u8> {
    IsoBmffImage::new(
        *b"avif",
        vec![*b"avif", *b"mif1", *b"miaf"],
        primary_id,
        items,
    )
    .to_bytes()
    .expect("write model")
}

// ---- coded-item planar decode ----------------------------------------------------------------

#[test]
fn coded_planar_passes_exact_config_and_payload_and_gradient() {
    let payload = coded_payload(1, 8, 20, 4, 4);
    let item = coded_item(1, 1, 8, 20, 4, 4, vec![]); // 4:2:0, 8-bit
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();

    let mut mock = Mock::default();
    let frame = container.planar(1, &mut mock).unwrap();

    // The hook saw the item's exact payload and the config-derived chroma / bit depth.
    assert_eq!(mock.calls.len(), 1);
    assert_eq!(mock.calls[0].payload, payload);
    assert_eq!(mock.calls[0].chroma, ChromaSubsampling::Cs420);
    assert_eq!(mock.calls[0].bit_depth, 8);

    // The returned frame is the deterministic gradient, exact.
    assert_eq!((frame.width(), frame.height()), (4, 4));
    assert_eq!(frame.chroma(), ChromaSubsampling::Cs420);
    assert_eq!(frame.chroma_dimensions(), (2, 2));
    assert_eq!(frame.dimensions().width(), 4);
    for y in 0..4 {
        for x in 0..4 {
            assert_eq!(frame.y()[(y * 4 + x) as usize], ey(20, x, y, 8));
        }
    }
    for cy in 0..2 {
        for cx in 0..2 {
            assert_eq!(frame.cb()[(cy * 2 + cx) as usize], ecb(20, cx, cy, 8));
            assert_eq!(frame.cr()[(cy * 2 + cx) as usize], ecr(20, cx, cy, 8));
        }
    }
}

#[test]
fn non_conforming_payload_never_reaches_the_decoder() {
    // A payload whose only frame precedes its sequence header must be refused by the pipeline
    // (validate_still_payload) before the codec hook is asked to decode it.
    let mut payload = obu(6, &[0x10, 4, 4]);
    payload.extend_from_slice(&obu(1, &seq_header(1, 8, SEQ_UNSPECIFIED_LIMITED)));
    let item = base_item(1, *b"av01")
        .with_properties(vec![prop_av1c(av1c_record(1, 8))])
        .with_payload(payload);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    // `NeverCalled` panics if invoked; the error proves it was not.
    assert!(matches!(
        container.planar(1, &mut NeverCalled),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
}

#[test]
fn essential_unknown_property_is_refused() {
    let bad = Property::new(
        true,
        PropertyKind::Other {
            kind: *b"a1op", // the layered-image operating-point property (not yet typed)
            data: vec![1],
        },
    );
    let item = coded_item(1, 1, 8, 0, 4, 4, vec![bad]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
}

#[test]
fn non_av1_coded_item_is_unsupported() {
    let item = base_item(1, *b"hvc1")
        .with_properties(vec![Property::new(
            true,
            PropertyKind::CodecConfiguration {
                kind: *b"hvcC",
                data: vec![1, 2, 3],
            },
        )])
        .with_payload(vec![0xAA]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
}

#[test]
fn av1_item_without_av1c_is_invalid() {
    let item = base_item(1, *b"av01").with_payload(coded_payload(1, 8, 1, 2, 2));
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut NeverCalled),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
}

// ---- DecodedFrame::new validation ------------------------------------------------------------

#[test]
fn decoded_frame_new_validates_plane_lengths_and_bit_depth() {
    // 4:4:4 — chroma == luma.
    assert!(
        common::decoded_frame(
            2,
            2,
            8,
            ChromaSubsampling::Cs444,
            vec![0; 4],
            vec![0; 4],
            vec![0; 4]
        )
        .is_ok()
    );
    // 4:2:2 — chroma ceil(w/2) x h = 1 x 2.
    assert!(
        common::decoded_frame(
            2,
            2,
            8,
            ChromaSubsampling::Cs422,
            vec![0; 4],
            vec![0; 2],
            vec![0; 2]
        )
        .is_ok()
    );
    // 4:2:0 even — 2 x 2 chroma.
    assert!(
        common::decoded_frame(
            4,
            4,
            8,
            ChromaSubsampling::Cs420,
            vec![0; 16],
            vec![0; 4],
            vec![0; 4]
        )
        .is_ok()
    );
    // 4:2:0 ODD dims — ceiling division: 5x3 luma ⇒ 3x2 chroma = 6.
    assert!(
        common::decoded_frame(
            5,
            3,
            8,
            ChromaSubsampling::Cs420,
            vec![0; 15],
            vec![0; 6],
            vec![0; 6]
        )
        .is_ok()
    );
    assert!(
        common::decoded_frame(
            5,
            3,
            8,
            ChromaSubsampling::Cs420,
            vec![0; 15],
            vec![0; 4],
            vec![0; 4]
        )
        .is_err()
    );
    // Monochrome — chroma must be empty.
    assert!(
        common::decoded_frame(
            2,
            2,
            8,
            ChromaSubsampling::Cs400,
            vec![0; 4],
            vec![],
            vec![]
        )
        .is_ok()
    );
    assert!(
        common::decoded_frame(
            2,
            2,
            8,
            ChromaSubsampling::Cs400,
            vec![0; 4],
            vec![0],
            vec![]
        )
        .is_err()
    );
    // Wrong luma length.
    assert!(
        common::decoded_frame(
            2,
            2,
            8,
            ChromaSubsampling::Cs444,
            vec![0; 3],
            vec![0; 4],
            vec![0; 4]
        )
        .is_err()
    );
    // Bit-depth bounds: 8 and 16 ok; 7 and 17 rejected.
    assert!(
        common::decoded_frame(
            1,
            1,
            16,
            ChromaSubsampling::Cs400,
            vec![0; 1],
            vec![],
            vec![]
        )
        .is_ok()
    );
    assert!(
        common::decoded_frame(
            1,
            1,
            7,
            ChromaSubsampling::Cs400,
            vec![0; 1],
            vec![],
            vec![]
        )
        .is_err()
    );
    assert!(
        common::decoded_frame(
            1,
            1,
            17,
            ChromaSubsampling::Cs400,
            vec![0; 1],
            vec![],
            vec![]
        )
        .is_err()
    );
    // Zero dimensions rejected.
    assert!(
        common::decoded_frame(0, 2, 8, ChromaSubsampling::Cs400, vec![], vec![], vec![]).is_err()
    );
}

// ---- grid ------------------------------------------------------------------------------------

fn grid_item(id: u32, rows: u16, columns: u16, ow: u32, oh: u32, tiles: &[u32]) -> Item {
    let payload = ImageGrid {
        rows,
        columns,
        output_width: ow,
        output_height: oh,
    }
    .to_bytes()
    .unwrap();
    base_item(id, *b"grid")
        .with_references(vec![dimg(tiles)])
        .with_payload(payload)
}

/// A hidden monochrome tile of the given base at 2x2.
fn mono_tile(id: u32, base: u8) -> Item {
    coded_item(id, 0, 8, base, 2, 2, vec![]).with_hidden(true)
}

/// The tile bases a 2x2 grid of 2x2 monochrome tiles is built from.
///
/// Distinct bases give each tile a distinct gradient, so a swapped or misplaced tile shows up as a
/// wrong pixel rather than as a coincidence.
const GRID_TILE_BASES: [u8; 4] = [10, 40, 70, 100];

/// A 2x2 grid of 2x2 monochrome tiles: a 4x4 canvas declared as a 3x3 output.
///
/// Shared by the two claims below so neither carries a container construction that is the other's
/// subject.
fn cropped_grid_frame() -> gamut_avif::DecodedFrame {
    let grid = grid_item(1, 2, 2, 3, 3, &[2, 3, 4, 5]);
    let bytes = file(
        1,
        vec![
            grid,
            mono_tile(2, GRID_TILE_BASES[0]),
            mono_tile(3, GRID_TILE_BASES[1]),
            mono_tile(4, GRID_TILE_BASES[2]),
            mono_tile(5, GRID_TILE_BASES[3]),
        ],
    );
    AvifContainer::parse(&bytes)
        .unwrap()
        .planar(1, &mut Mock::default())
        .unwrap()
}

#[test]
fn a_grid_is_cropped_to_its_declared_output_size() {
    // The canvas is 4x4; the `grid` item declares 3x3. The extra row and column are dropped, not
    // returned as padding -- independent of whether the tiles landed in the right places.
    let frame = cropped_grid_frame();

    assert_eq!((frame.width(), frame.height()), (3, 3));
    assert_eq!(frame.chroma(), ChromaSubsampling::Cs400);
}

#[test]
fn a_grid_places_its_tiles_in_row_major_order() {
    // Independent reference: each output pixel is recomputed from its covering tile's own
    // gradient, so a transposed or rotated tile order is caught pixel by pixel. This can fail
    // while the crop above is perfectly correct.
    let frame = cropped_grid_frame();

    for oy in 0..3u32 {
        for ox in 0..3u32 {
            let (trow, iy) = (oy / 2, oy % 2);
            let (tcol, ix) = (ox / 2, ox % 2);
            let base = GRID_TILE_BASES[(trow * 2 + tcol) as usize];
            assert_eq!(
                frame.y()[(oy * 3 + ox) as usize],
                ey(base, ix, iy, 8),
                "px ({ox},{oy})"
            );
        }
    }
}

#[test]
fn grid_non_uniform_tiles_are_unsupported() {
    // Mixed tile size.
    let big = coded_item(3, 0, 8, 40, 2, 3, vec![]).with_hidden(true);
    let g = grid_item(1, 1, 2, 4, 2, &[2, 3]);
    let bytes = file(1, vec![g, mono_tile(2, 10), big]);
    let c = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        c.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));

    // Mixed chroma.
    let chroma_tile = coded_item(3, 1, 8, 40, 2, 2, vec![]).with_hidden(true);
    let g = grid_item(1, 1, 2, 4, 2, &[2, 3]);
    let bytes = file(1, vec![g, mono_tile(2, 10), chroma_tile]);
    let c = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        c.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));

    // Mixed bit depth.
    let deep = coded_item(3, 0, 10, 40, 2, 2, vec![]).with_hidden(true);
    let g = grid_item(1, 1, 2, 4, 2, &[2, 3]);
    let bytes = file(1, vec![g, mono_tile(2, 10), deep]);
    let c = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        c.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
}

#[test]
fn grid_exact_fit_colour_assembles_all_planes() {
    // A 1x2 grid of 2x2 4:4:4 tiles whose output *exactly* fills the 4x2 tiled canvas. Two facets
    // are pinned: (1) the output-vs-canvas comparisons are `>` (strict) — an exact fit must be
    // accepted, killing the `> -> ==`/`>=` mutants; (2) a *colour* grid takes the non-monochrome
    // assembly branch, so the `chroma == Monochrome` test's `== -> !=` inversion (which would
    // drop the chroma planes and fail `DecodedFrame::new`) is caught by asserting exact Cb/Cr
    // samples.
    let color_tile = |id: u32, base: u8| coded_item(id, 3, 8, base, 2, 2, vec![]).with_hidden(true);
    let grid = grid_item(1, 1, 2, 4, 2, &[2, 3]);
    let bytes = file(1, vec![grid, color_tile(2, 10), color_tile(3, 40)]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let frame = container.planar(1, &mut Mock::default()).unwrap();

    assert_eq!((frame.width(), frame.height()), (4, 2));
    assert_eq!(frame.chroma(), ChromaSubsampling::Cs444);
    for oy in 0..2u32 {
        for ox in 0..4u32 {
            let base = if ox < 2 { 10 } else { 40 };
            let (ix, iy) = (ox % 2, oy);
            let i = (oy * 4 + ox) as usize;
            assert_eq!(frame.y()[i], ey(base, ix, iy, 8), "y ({ox},{oy})");
            assert_eq!(frame.cb()[i], ecb(base, ix, iy, 8), "cb ({ox},{oy})");
            assert_eq!(frame.cr()[i], ecr(base, ix, iy, 8), "cr ({ox},{oy})");
        }
    }
}

#[test]
fn grid_output_dimension_guard_rejects_each_violation_individually() {
    // One violated condition at a time for `ow == 0 || oh == 0 || ow > cw || oh > ch` on a 1x2
    // grid of 2x2 tiles (canvas 4x2), always asserting the guard's *own* message. Because `&&`
    // binds tighter than `||`, each `|| -> &&` mutation fuses one adjacent pair, so only a
    // fixture violating exactly that one condition exposes it.
    for (ow, oh) in [(0u32, 2u32), (4, 0), (5, 2), (4, 3)] {
        let grid = grid_item(1, 1, 2, ow, oh, &[2, 3]);
        let bytes = file(1, vec![grid, mono_tile(2, 10), mono_tile(3, 40)]);
        let container = AvifContainer::parse(&bytes).unwrap();
        let err = container.planar(1, &mut Mock::default()).unwrap_err();
        assert!(
            err.to_string().contains("output dimensions exceed"),
            "({ow},{oh}): unexpected error: {err}"
        );
    }
}

// ---- iden ------------------------------------------------------------------------------------

#[test]
fn iden_planar_is_a_pure_passthrough() {
    // iden (id 1) → coded source (id 2): the planar surface returns the source frame untouched.
    let source = coded_item(2, 3, 8, 30, 4, 2, vec![]).with_hidden(true);
    let iden = base_item(1, *b"iden").with_references(vec![dimg(&[2])]);
    let bytes = file(1, vec![iden, source]);
    let container = AvifContainer::parse(&bytes).unwrap();

    let via_iden = container.planar(1, &mut Mock::default()).unwrap();
    let via_source = container.planar(2, &mut Mock::default()).unwrap();
    assert_eq!(via_iden, via_source);
}

#[test]
fn iden_requires_exactly_one_source() {
    let iden = base_item(1, *b"iden").with_references(vec![dimg(&[2, 3])]);
    let s = |id| coded_item(id, 0, 8, 1, 2, 2, vec![]).with_hidden(true);
    let bytes = file(1, vec![iden, s(2), s(3)]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
}

// ---- overlay is planar-unsupported -----------------------------------------------------------

#[test]
fn overlay_via_planar_is_unsupported() {
    let a = coded_item(2, 3, 8, 10, 2, 2, vec![]).with_hidden(true);
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2])])
        .with_payload(
            ImageOverlay {
                canvas_fill_value: [0; 4],
                output_width: 4,
                output_height: 4,
                offsets: vec![offset(0, 0)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, a]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
}

// ---- metadata items are not decodable --------------------------------------------------------

#[test]
fn metadata_item_is_not_a_decodable_image() {
    let exif = base_item(2, *b"Exif")
        .with_hidden(true)
        .with_references(vec![ItemReference::new(*b"cdsc", vec![1])])
        .with_payload(b"\x00\x00\x00\x00MM\x00*".to_vec());
    let bytes = file(1, vec![coded_item(1, 0, 8, 1, 2, 2, vec![]), exif]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(2, &mut NeverCalled),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
    // A missing id is invalid, too.
    assert!(matches!(
        container.planar(99, &mut NeverCalled),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
}

// ---- derivation cycles & depth ---------------------------------------------------------------

#[test]
fn mutual_dimg_cycle_errors_without_overflow() {
    // 1 (iden) → 2 (iden) → 1 …
    let a = base_item(1, *b"iden").with_references(vec![dimg(&[2])]);
    let b = base_item(2, *b"iden")
        .with_hidden(true)
        .with_references(vec![dimg(&[1])]);
    let bytes = file(1, vec![a, b]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
}

#[test]
fn derivation_depth_is_bounded() {
    // A chain 1→2→…→8 of idens onto a coded leaf 9 exceeds the depth limit; a shallow chain
    // works.
    let mut items = Vec::new();
    for id in 1..=8u32 {
        items.push(
            base_item(id, *b"iden")
                .with_hidden(id != 1)
                .with_references(vec![dimg(&[id + 1])]),
        );
    }
    items.push(coded_item(9, 0, 8, 5, 2, 2, vec![]).with_hidden(true));
    let bytes = file(1, items);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.planar(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));

    // A 2-deep iden chain onto the same leaf decodes fine.
    let i1 = base_item(1, *b"iden").with_references(vec![dimg(&[2])]);
    let i2 = base_item(2, *b"iden")
        .with_hidden(true)
        .with_references(vec![dimg(&[3])]);
    let leaf = coded_item(3, 0, 8, 5, 2, 2, vec![]).with_hidden(true);
    let bytes = file(1, vec![i1, i2, leaf]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(container.planar(1, &mut Mock::default()).is_ok());
}

// ---- RGBA fixtures ---------------------------------------------------------------------------

fn colr(matrix: u16, full: bool) -> Property {
    Property::new(
        false,
        PropertyKind::Colour(gamut_isobmff::ColourInformation::Nclx(gamut_core::Cicp {
            color_primaries: 1,
            transfer_characteristics: 13,
            matrix_coefficients: matrix,
            full_range: full,
        })),
    )
}

fn irot(turns: u8) -> Property {
    Property::new(true, PropertyKind::Rotation(turns))
}
fn imir(axis: u8) -> Property {
    Property::new(true, PropertyKind::Mirror(axis))
}
#[allow(clippy::too_many_arguments)]
fn clap(wn: u32, wd: u32, hn: u32, hd: u32, hon: u32, hod: u32, von: u32, vod: u32) -> Property {
    Property::new(
        true,
        PropertyKind::CleanAperture(CleanAperture {
            width_n: wn,
            width_d: wd,
            height_n: hn,
            height_d: hd,
            horiz_off_n: hon,
            horiz_off_d: hod,
            vert_off_n: von,
            vert_off_d: vod,
        }),
    )
}

/// An alpha auxiliary of the given chroma layout and bit depth, `auxl`-referencing `master`.
fn alpha_aux_full(id: u32, master: u32, base: u8, w: u32, h: u32, chroma_idc: u8, bd: u8) -> Item {
    let auxc = Property::new(
        false,
        PropertyKind::AuxiliaryType {
            aux_type: "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha".to_string(),
            aux_subtype: vec![],
        },
    );
    coded_item(id, chroma_idc, bd, base, w, h, vec![auxc])
        .with_hidden(true)
        .with_references(vec![ItemReference::new(*b"auxl", vec![master])])
}

/// A monochrome 8-bit alpha auxiliary (the canonical shape).
fn alpha_aux(id: u32, master: u32, base: u8, w: u32, h: u32) -> Item {
    alpha_aux_full(id, master, base, w, h, 0, 8)
}

/// The RGBA the identity (mc=0, 4:4:4) colour path yields for the mock's gradient: R=Cr, G=Y,
/// B=Cb.
fn identity_base_rgba(base: u8, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            out[o] = ecr(base, x, y, 8) as u8;
            out[o + 1] = ey(base, x, y, 8) as u8;
            out[o + 2] = ecb(base, x, y, 8) as u8;
            out[o + 3] = 255;
        }
    }
    out
}

/// Independent 90° CCW rotation by forward scatter (input `(x,y)` → output `(y, w-1-x)`).
fn ref_rotate_ccw(src: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (wu, hu) = (w as usize, h as usize);
    let (nw, nh) = (hu, wu);
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..hu {
        for x in 0..wu {
            let (ox, oy) = (y, wu - 1 - x);
            out[(oy * nw + ox) * 4..(oy * nw + ox) * 4 + 4]
                .copy_from_slice(&src[(y * wu + x) * 4..(y * wu + x) * 4 + 4]);
        }
    }
    (out, h, w)
}

/// Independent mirror by forward scatter.
fn ref_mirror(src: &[u8], w: u32, h: u32, axis: u8) -> Vec<u8> {
    let (wu, hu) = (w as usize, h as usize);
    let mut out = vec![0u8; wu * hu * 4];
    for y in 0..hu {
        for x in 0..wu {
            let (dx, dy) = if axis == 1 {
                (wu - 1 - x, y)
            } else {
                (x, hu - 1 - y)
            };
            out[(dy * wu + dx) * 4..(dy * wu + dx) * 4 + 4]
                .copy_from_slice(&src[(y * wu + x) * 4..(y * wu + x) * 4 + 4]);
        }
    }
    out
}

fn ref_crop(src: &[u8], w: u32, left: u32, top: u32, cw: u32, ch: u32) -> Vec<u8> {
    let (wu, cwu) = (w as usize, cw as usize);
    let mut out = vec![0u8; (cw * ch * 4) as usize];
    for y in 0..ch as usize {
        for x in 0..cwu {
            let si = ((top as usize + y) * wu + (left as usize + x)) * 4;
            out[(y * cwu + x) * 4..(y * cwu + x) * 4 + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    out
}

fn expand_limited(y: u16) -> u8 {
    (((i32::from(y) - 16) * 255 + 109) / 219).clamp(0, 255) as u8
}

fn decode_rgba_with_props(base: u8, w: u32, h: u32, props: Vec<Property>) -> (Vec<u8>, u32, u32) {
    let mut properties = vec![colr(0, true)];
    properties.extend(props);
    let item = coded_item(1, 3, 8, base, w, h, properties); // identity 4:4:4
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let buf = container.rgba8(1, &mut Mock::default()).unwrap();
    (buf.as_samples().to_vec(), buf.width(), buf.height())
}

// ---- grid planar/RGBA agreement --------------------------------------------------------------

#[test]
fn grid_planar_and_rgba_agree() {
    let tiles = [
        mono_tile(2, 10),
        mono_tile(3, 40),
        mono_tile(4, 70),
        mono_tile(5, 100),
    ];
    let grid = grid_item(1, 2, 2, 3, 3, &[2, 3, 4, 5]);
    let bytes = file(
        1,
        vec![
            grid,
            tiles[0].clone(),
            tiles[1].clone(),
            tiles[2].clone(),
            tiles[3].clone(),
        ],
    );
    let container = AvifContainer::parse(&bytes).unwrap();

    let planar = container.planar(1, &mut Mock::default()).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!((rgba.width(), rgba.height()), (3, 3));
    // Grid has no colr ⇒ default BT.601 limited ⇒ monochrome luma is range-expanded to gray.
    for i in 0..9usize {
        let g = expand_limited(planar.y()[i]);
        let px = &rgba.as_samples()[i * 4..i * 4 + 4];
        assert_eq!(px, &[g, g, g, 255]);
    }
    // Pin the expansion with a literal anchor: pixel (0,0) has luma ey(10,0,0)=10 ⇒
    // (10-16)*255/219 clamps to 0.
    assert_eq!(planar.y()[0], 10);
    assert_eq!(rgba.as_samples()[0], 0);
}

// ---- iden RGBA -------------------------------------------------------------------------------

#[test]
fn iden_rgba_applies_its_own_transforms() {
    // iden (id 1, irot=1) → coded source (id 2). RGBA applies iden's rotation to the source's
    // identity-mapped pixels.
    let source = coded_item(2, 3, 8, 30, 4, 2, vec![colr(0, true)]).with_hidden(true);
    let iden = base_item(1, *b"iden")
        .with_references(vec![dimg(&[2])])
        .with_properties(vec![irot(1), colr(0, true)]);
    let bytes = file(1, vec![iden, source]);
    let container = AvifContainer::parse(&bytes).unwrap();

    let base = identity_base_rgba(30, 4, 2);
    let (want, ww, wh) = ref_rotate_ccw(&base, 4, 2);
    let got = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!((got.width(), got.height()), (ww, wh));
    assert_eq!(got.as_samples(), &want[..]);
}

// ---- transformative properties (on RGBA) -----------------------------------------------------

#[test]
fn irot_all_four_rotations_are_golden() {
    let base = identity_base_rgba(50, 4, 2);
    for turns in 0..=3u8 {
        let mut want = base.clone();
        let (mut ww, mut wh) = (4u32, 2u32);
        for _ in 0..turns {
            let r = ref_rotate_ccw(&want, ww, wh);
            want = r.0;
            ww = r.1;
            wh = r.2;
        }
        let (got, gw, gh) = decode_rgba_with_props(50, 4, 2, vec![irot(turns)]);
        assert_eq!((gw, gh), (ww, wh), "turns {turns}");
        assert_eq!(got, want, "turns {turns}");
    }
}

#[test]
fn imir_both_axes_are_golden() {
    let base = identity_base_rgba(60, 4, 2);
    for axis in 0..=1u8 {
        let want = ref_mirror(&base, 4, 2, axis);
        let (got, gw, gh) = decode_rgba_with_props(60, 4, 2, vec![imir(axis)]);
        assert_eq!((gw, gh), (4, 2), "axis {axis}");
        assert_eq!(got, want, "axis {axis}");
    }
}

#[test]
fn clap_signed_offset_crop_is_golden() {
    // 4x2 image, crop 2x2. left = (4-2)/2 + horizOff. With horizOff_n = -1 ⇒ left = 0; top = 0.
    let base = identity_base_rgba(70, 4, 2);
    let want = ref_crop(&base, 4, 0, 0, 2, 2);
    let neg_one = (-1i32) as u32;
    let (got, gw, gh) = decode_rgba_with_props(70, 4, 2, vec![clap(2, 1, 2, 1, neg_one, 1, 0, 1)]);
    assert_eq!((gw, gh), (2, 2));
    assert_eq!(got, want);

    // horizOff_n = +1 ⇒ left = 2, crop the right half.
    let want = ref_crop(&base, 4, 2, 0, 2, 2);
    let (got, _, _) = decode_rgba_with_props(70, 4, 2, vec![clap(2, 1, 2, 1, 1, 1, 0, 1)]);
    assert_eq!(got, want);
}

#[test]
fn clap_fractional_denominators_crop_is_golden() {
    // width_n/width_d = 4/2 and height_n/height_d = 4/2 both reduce to a 2x2 crop at (1, 0). The
    // `/ -> *` mutants on the crop-size divisions blow the crop past the image, so the exact
    // cropped pixels pin both integer divisions.
    let base = identity_base_rgba(91, 4, 2);
    let want = ref_crop(&base, 4, 1, 0, 2, 2);
    let (got, gw, gh) = decode_rgba_with_props(91, 4, 2, vec![clap(4, 2, 4, 2, 0, 1, 0, 1)]);
    assert_eq!((gw, gh), (2, 2));
    assert_eq!(got, want);
}

#[test]
fn clap_offset_denominator_is_golden() {
    // A horizontal offset with denominator 2 (horizOff = 0/2) still centres the 2x2 crop at
    // left = 1. The offset numerator `(dim - crop) * off_d` and the denominator `2 * off_d` both
    // multiply by off_d; the `* -> /` mutants make the offset non-integer or out of bounds, so
    // the exact crop pins both multiplications.
    let base = identity_base_rgba(92, 4, 2);
    let want = ref_crop(&base, 4, 1, 0, 2, 2);
    let (got, gw, gh) = decode_rgba_with_props(92, 4, 2, vec![clap(2, 1, 2, 1, 0, 2, 0, 1)]);
    assert_eq!((gw, gh), (2, 2));
    assert_eq!(got, want);
}

/// Decodes a 4x2 identity image carrying a single `clap`, returning the (expected-`Err`) error.
fn clap_error(clap_prop: Property) -> Error {
    let item = coded_item(1, 3, 8, 0, 4, 2, vec![colr(0, true), clap_prop]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    container.rgba8(1, &mut Mock::default()).unwrap_err()
}

#[test]
fn clap_guard_messages_pin_each_disjunction() {
    // Each `clap` validation guard ORs several conditions; a single failing condition must fire
    // that guard's *own* message. Relaxing any `||` to `&&` lets the input slip to a later guard
    // with a different message, so asserting the exact message kills the `||` mutants one guard
    // at a time.
    let neg = |v: i32| v as u32;

    // Zero denominators, one at a time (width_d / height_d / horiz_off_d / vert_off_d).
    for zeroed in [
        clap(2, 0, 2, 1, 0, 1, 0, 1),
        clap(2, 1, 2, 0, 0, 1, 0, 1),
        clap(2, 1, 2, 1, 0, 0, 0, 1),
        clap(2, 1, 2, 1, 0, 1, 0, 0),
    ] {
        let e = clap_error(zeroed);
        assert!(e.to_string().contains("zero denominator"), "{e}");
    }

    // Non-integer width only (3/2): the integer-value guard.
    let e = clap_error(clap(3, 2, 2, 1, 0, 1, 0, 1));
    assert!(e.to_string().contains("width/height is not integer"), "{e}");

    // Zero-sized crop (width_n = 0): the zero-crop guard.
    let e = clap_error(clap(0, 1, 2, 1, 0, 1, 0, 1));
    assert!(e.to_string().contains("zero-sized crop"), "{e}");

    // Non-integer offset (0.5 via horizOff 1/2 on an even (w-crop)).
    let e = clap_error(clap(2, 1, 2, 1, 1, 2, 0, 1));
    assert!(e.to_string().contains("offset is not integer"), "{e}");

    // Negative left only (horizOff = -2 ⇒ left = -1): the out-of-bounds guard's
    // `left < 0 || top < 0` disjunction.
    let e = clap_error(clap(2, 1, 2, 1, neg(-2), 1, 0, 1));
    assert!(e.to_string().contains("outside the image"), "{e}");

    // Height overshoot only (top = 1, crop_h = 2 on a 2-tall image ⇒ top + crop_h = 3 > 2).
    let e = clap_error(clap(2, 1, 2, 1, neg(-1), 1, 1, 1));
    assert!(e.to_string().contains("outside the image"), "{e}");

    // Width overshoot only: left = 1, crop_w = 4 on a 4-wide image ⇒ left + crop_w = 5 > 4.
    //
    // Its own case, because the height overshoot above does not stand in for it: the two are
    // separate disjuncts, and the width one was unreached, which left all three of its mutants
    // alive (#110). The numbers are chosen so the arithmetic mutants disagree with the real
    // comparison rather than happening to agree with it -- `1 * 4` is 4, which is *not* greater
    // than 4, and `1 - 4` is negative, so both let the input through where `1 + 4` rejects it.
    let e = clap_error(clap(4, 1, 2, 1, 1, 1, 0, 1));
    assert!(e.to_string().contains("outside the image"), "{e}");
}

#[test]
fn combined_transforms_apply_in_ipma_order() {
    // MIAF order [clap, irot, imir].
    let base = identity_base_rgba(80, 4, 2);
    let cropped = ref_crop(&base, 4, 1, 0, 2, 2);
    let (rot, rw, rh) = ref_rotate_ccw(&cropped, 2, 2);
    let want = ref_mirror(&rot, rw, rh, 0);
    let (got, gw, gh) = decode_rgba_with_props(
        80,
        4,
        2,
        vec![clap(2, 1, 2, 1, 0, 1, 0, 1), irot(1), imir(0)],
    );
    assert_eq!((gw, gh), (rw, rh));
    assert_eq!(got, want);

    // Non-MIAF order [irot, clap]: applied exactly as listed. irot(1) makes 4x2 → 2x4, then clap
    // crops a 2x2 window at top = (4-2)/2 = 1.
    let (rot, rw, _) = ref_rotate_ccw(&base, 4, 2);
    let want = ref_crop(&rot, rw, 0, 1, 2, 2);
    let (got, gw, gh) =
        decode_rgba_with_props(80, 4, 2, vec![irot(1), clap(2, 1, 2, 1, 0, 1, 0, 1)]);
    assert_eq!((gw, gh), (2, 2));
    assert_eq!(got, want);
}

// ---- colour conversion -----------------------------------------------------------------------

#[test]
fn bt601_limited_and_full_range_are_golden() {
    use gamut_color::{ColorRange, bt601_ycbcr_to_rgb};
    // 4x4, 4:2:0, matrix 6 (BT.601). Limited vs full must differ; assert both against
    // gamut_color.
    for full in [false, true] {
        let range = if full {
            ColorRange::Full
        } else {
            ColorRange::Limited
        };
        let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(6, full)]);
        let bytes = file(1, vec![item]);
        let container = AvifContainer::parse(&bytes).unwrap();
        let rgba = rgba8_nearest(&container, 1);
        for y in 0..4u32 {
            for x in 0..4u32 {
                let (cx, cy) = (x / 2, y / 2);
                let yv = ey(15, x, y, 8) as u8;
                let cb = ecb(15, cx, cy, 8) as u8;
                let cr = ecr(15, cx, cy, 8) as u8;
                let (r, g, b) = bt601_ycbcr_to_rgb(yv, cb, cr, range);
                let o = ((y * 4 + x) * 4) as usize;
                assert_eq!(
                    &rgba.as_samples()[o..o + 4],
                    &[r, g, b, 255],
                    "full={full} ({x},{y})"
                );
            }
        }
    }
    // The two ranges genuinely differ somewhere (guards against a range-ignoring conversion).
    let li = {
        let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(6, false)]);
        let b = file(1, vec![item]);
        let c = AvifContainer::parse(&b).unwrap();
        c.rgba8(1, &mut Mock::default()).unwrap().into_samples()
    };
    let fu = {
        let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(6, true)]);
        let b = file(1, vec![item]);
        let c = AvifContainer::parse(&b).unwrap();
        c.rgba8(1, &mut Mock::default()).unwrap().into_samples()
    };
    assert_ne!(li, fu);
}

#[test]
fn bt709_and_bt2020_are_golden_against_the_h273_matrix() {
    use gamut_color::{BitDepth, ColorRange, MatrixCoefficients, YcbcrMatrix};
    // The matrices this crate's own lossy encoder can emit. 4x4, 4:2:0, both signal ranges,
    // asserted per pixel against `gamut_color`'s H.273 derivation — the same transform the encoder
    // ran forward, so this closes the encode→decode loop through the container's RGBA surface.
    for (code, matrix) in [
        (1u16, MatrixCoefficients::Bt709),
        (9, MatrixCoefficients::Bt2020Ncl),
    ] {
        for full in [false, true] {
            let range = if full {
                ColorRange::Full
            } else {
                ColorRange::Limited
            };
            let m = YcbcrMatrix::new(matrix, range, BitDepth::Eight).unwrap();
            let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(code, full)]);
            let bytes = file(1, vec![item]);
            let container = AvifContainer::parse(&bytes).unwrap();
            let rgba = rgba8_nearest(&container, 1);
            for y in 0..4u32 {
                for x in 0..4u32 {
                    let (cx, cy) = (x / 2, y / 2);
                    let (r, g, b) =
                        m.to_rgb(ey(15, x, y, 8), ecb(15, cx, cy, 8), ecr(15, cx, cy, 8));
                    let (r, g, b) = (r as u8, g as u8, b as u8);
                    let o = ((y * 4 + x) * 4) as usize;
                    assert_eq!(
                        &rgba.as_samples()[o..o + 4],
                        &[r, g, b, 255],
                        "matrix {code} full={full} ({x},{y})"
                    );
                }
            }
        }
    }
    // The three supported matrices are genuinely distinct on the same coded samples — a lookup
    // that collapsed them would still satisfy the per-pixel assertions above.
    let decode = |code: u16| {
        let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(code, true)]);
        let bytes = file(1, vec![item]);
        AvifContainer::parse(&bytes)
            .unwrap()
            .rgba8(1, &mut Mock::default())
            .unwrap()
            .into_samples()
    };
    let (bt709, bt601, bt2020) = (decode(1), decode(6), decode(9));
    assert_ne!(bt709, bt601);
    assert_ne!(bt709, bt2020);
    assert_ne!(bt601, bt2020);
}

#[test]
fn bt601_444_uses_full_chroma_resolution() {
    use gamut_color::{ColorRange, bt601_ycbcr_to_rgb};
    // A 4:4:4 BT.601 frame: the chroma column index must be `x` (not `x / 2`). Deleting the
    // `Yuv444` match arm falls through to the subsampled `x / 2`, reading the wrong Cb/Cr column
    // — caught by a golden that varies the chroma across adjacent columns.
    let item = coded_item(1, 3, 8, 15, 3, 2, vec![colr(6, false)]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    for y in 0..2u32 {
        for x in 0..3u32 {
            let yv = ey(15, x, y, 8) as u8;
            let cb = ecb(15, x, y, 8) as u8; // 4:4:4: chroma index == luma index
            let cr = ecr(15, x, y, 8) as u8;
            let (r, g, b) = bt601_ycbcr_to_rgb(yv, cb, cr, ColorRange::Limited);
            let o = ((y * 3 + x) * 4) as usize;
            assert_eq!(&rgba.as_samples()[o..o + 4], &[r, g, b, 255], "({x},{y})");
        }
    }
}

#[test]
fn identity_matrix_maps_gbr_directly() {
    let item = coded_item(1, 3, 8, 33, 3, 2, vec![colr(0, true)]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!(rgba.as_samples(), &identity_base_rgba(33, 3, 2)[..]);
}

#[test]
fn identity_matrix_requires_444() {
    // mc=0 on a 4:2:0 frame is refused on the RGBA surface (identity is defined over 4:4:4);
    // planar still delivers.
    let item = coded_item(1, 1, 8, 33, 4, 4, vec![colr(0, true)]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(container.planar(1, &mut Mock::default()).is_ok());
    assert!(matches!(
        container.rgba8(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
}

#[test]
fn monochrome_limited_expansion_is_golden() {
    // No colr ⇒ default BT.601 limited ⇒ monochrome luma range-expanded.
    let item = coded_item(1, 0, 8, 125, 3, 2, vec![]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    for y in 0..2u32 {
        for x in 0..3u32 {
            let g = expand_limited(ey(125, x, y, 8));
            let o = ((y * 3 + x) * 4) as usize;
            assert_eq!(&rgba.as_samples()[o..o + 4], &[g, g, g, 255]);
        }
    }
    // Literal anchor: pixel (0,0) luma = 125 ⇒ (125-16)*255/219 = 127.
    assert_eq!(rgba.as_samples()[0], 127);
}

#[test]
fn unsupported_colour_falls_back_to_planar_only() {
    // YCgCo (matrix 8) is a different transform family, and BT.2020 constant-luminance (matrix 10)
    // is not a `Kr`/`Kb` de-matrixing at all: planar decodes; both RGBA surfaces refuse.
    for matrix in [8u16, 10] {
        let item = coded_item(1, 1, 8, 10, 4, 4, vec![colr(matrix, false)]);
        let bytes = file(1, vec![item]);
        let container = AvifContainer::parse(&bytes).unwrap();
        assert!(
            container.planar(1, &mut Mock::default()).is_ok(),
            "matrix {matrix}"
        );
        assert!(
            matches!(
                container.rgba8(1, &mut Mock::default()),
                Err(error) if error.kind() == ErrorKind::Unsupported
            ),
            "matrix {matrix} rgba8"
        );
        assert!(
            matches!(
                container.rgba16(1, &mut Mock::default()),
                Err(error) if error.kind() == ErrorKind::Unsupported
            ),
            "matrix {matrix} rgba16"
        );
    }
}

#[test]
fn ten_bit_frame_is_rejected_by_the_eight_bit_surface() {
    let item = coded_item(1, 1, 10, 200, 4, 4, vec![colr(6, false)]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let frame = container.planar(1, &mut Mock::default()).unwrap();
    assert_eq!(frame.bit_depth(), 10);
    // Narrowing to 8 bits would be silent quality loss, so the narrow surface still declines...
    assert!(matches!(
        container.rgba8(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
    // ...while the wide surface presents it.
    let rgba = container.rgba16(1, &mut Mock::default()).unwrap();
    assert_eq!((rgba.width(), rgba.height()), (4, 4));
    assert_eq!(rgba.as_samples().len(), 4 * 4 * 4);
}

#[test]
fn high_bit_depth_matches_an_independent_reference() {
    // The same H.273 §8.3 reference conversion the gamut-heic surface is checked against, applied
    // to 10-bit BT.709 and BT.2020 (both ranges) and to 12-bit.
    fn luma_weights(matrix: u16) -> (f64, f64) {
        match matrix {
            1 => (0.2126, 0.0722),
            2 | 5 | 6 => (0.299, 0.114),
            9 => (0.2627, 0.0593),
            other => panic!("no reference weights for matrix {other}"),
        }
    }
    fn ref_rgb16(matrix: u16, full: bool, bd: u8, y: u16, cb: f64, cr: f64) -> (u16, u16, u16) {
        let (kr, kb) = luma_weights(matrix);
        let max_in = f64::from((1u32 << bd) - 1);
        let (yn, cbn, crn) = if full {
            let mid = f64::from(1u32 << (bd - 1));
            (
                f64::from(y) / max_in,
                (cb - mid) / max_in,
                (cr - mid) / max_in,
            )
        } else {
            let s = f64::from(1u32 << (bd - 8));
            (
                (f64::from(y) - 16.0 * s) / (219.0 * s),
                (cb - 128.0 * s) / (224.0 * s),
                (cr - 128.0 * s) / (224.0 * s),
            )
        };
        let kg = 1.0 - kr - kb;
        let r = yn + 2.0 * (1.0 - kr) * crn;
        let b = yn + 2.0 * (1.0 - kb) * cbn;
        let g = yn - (2.0 * kb * (1.0 - kb) / kg) * cbn - (2.0 * kr * (1.0 - kr) / kg) * crn;
        let q = |v: f64| {
            let max = max_in as u32;
            let coded = (v.clamp(0.0, 1.0) * max_in).round() as u32;
            ((u64::from(coded) * 65535 + u64::from(max) / 2) / u64::from(max)) as u16
        };
        (q(r), q(g), q(b))
    }

    // The chroma under pixel `(x, y)` of a 4x4 4:2:0 frame, as a real-valued sample: the nearest
    // chroma sample, or libavif's 9/3/3/1 bilinear blend of the four nearest (the adjacent column
    // and row lie on the far side of the pixel, clamped to the 2x2 plane).
    fn chroma(plane: impl Fn(u32, u32) -> u16, x: u32, y: u32, interpolated: bool) -> f64 {
        let (cx, cy) = (x / 2, y / 2);
        let adjacent = |p: u32, c: u32| {
            if p.is_multiple_of(2) {
                c.saturating_sub(1)
            } else {
                (c + 1).min(1)
            }
        };
        let s = |cx: u32, cy: u32| f64::from(plane(cx, cy));
        if interpolated {
            let (ax, ay) = (adjacent(x, cx), adjacent(y, cy));
            (9.0 * s(cx, cy) + 3.0 * s(ax, cy) + 3.0 * s(cx, ay) + s(ax, ay)) / 16.0
        } else {
            s(cx, cy)
        }
    }

    // Matrix 6 at 10 bits is load-bearing: it is the pair that must leave the 8-bit libwebp path
    // and take the generic converter.
    for (matrix, full, bd, upsampling) in [
        (1u16, false, 10u8, ChromaUpsampling::Nearest),
        (6, false, 10, ChromaUpsampling::Nearest),
        (9, false, 10, ChromaUpsampling::Nearest),
        (9, true, 10, ChromaUpsampling::Nearest),
        (1, false, 12, ChromaUpsampling::Nearest),
        (1, false, 10, ChromaUpsampling::Interpolated),
        (6, true, 10, ChromaUpsampling::Interpolated),
        (9, false, 12, ChromaUpsampling::Interpolated),
    ] {
        let item = coded_item(1, 1, bd, 200, 4, 4, vec![colr(matrix, full)]);
        let bytes = file(1, vec![item]);
        let container = AvifContainer::parse(&bytes).unwrap();
        let options = DecodeOptions::default().with_chroma_upsampling(upsampling);
        let got = container
            .image()
            .rgba16_with_options(1, &mut Mock::default(), options)
            .unwrap()
            .into_samples();
        // Tolerance is one coded-depth LSB on the 16-bit surface: the surface's precision is
        // inherently that of the coded frame.
        let tol = (65535 / ((1u32 << bd) - 1)) as u16 + 1;
        let interpolated = upsampling == ChromaUpsampling::Interpolated;
        for y in 0..4u32 {
            for x in 0..4u32 {
                let want = ref_rgb16(
                    matrix,
                    full,
                    bd,
                    ey(200, x, y, bd),
                    chroma(|cx, cy| ecb(200, cx, cy, bd), x, y, interpolated),
                    chroma(|cx, cy| ecr(200, cx, cy, bd), x, y, interpolated),
                );
                let o = ((y * 4 + x) * 4) as usize;
                for (c, want) in [want.0, want.1, want.2].into_iter().enumerate() {
                    assert!(
                        got[o + c].abs_diff(want) <= tol,
                        "matrix={matrix} full={full} bd={bd} {upsampling:?} ({x},{y}) ch{c}: got {} \
                         want {want}",
                        got[o + c]
                    );
                }
                assert_eq!(got[o + 3], 65535);
            }
        }
    }
    // The matrix argument is load-bearing, not decorative.
    let of = |m: u16| {
        let item = coded_item(1, 1, 10, 200, 4, 4, vec![colr(m, false)]);
        let bytes = file(1, vec![item]);
        AvifContainer::parse(&bytes)
            .unwrap()
            .rgba16(1, &mut Mock::default())
            .unwrap()
            .into_samples()
    };
    assert_ne!(of(1), of(6));
    assert_ne!(of(6), of(9));
    assert_ne!(of(1), of(9));
}

#[test]
fn eight_bit_widens_exactly_by_257() {
    // 8-bit content is carried losslessly onto the wide surface, because 65535 == 255 * 257.
    for (chroma_idc, matrix) in [(3u8, 0u16), (1, 1), (1, 6), (1, 9), (0, 6)] {
        for full in [false, true] {
            let props = vec![colr(matrix, full)];
            let item = coded_item(1, chroma_idc, 8, 33, 4, 4, props.clone());
            let bytes = file(1, vec![item]);
            let container = AvifContainer::parse(&bytes).unwrap();
            let narrow = container
                .rgba8(1, &mut Mock::default())
                .unwrap()
                .into_samples();
            let item = coded_item(1, chroma_idc, 8, 33, 4, 4, props);
            let bytes = file(1, vec![item]);
            let container = AvifContainer::parse(&bytes).unwrap();
            let wide = container
                .rgba16(1, &mut Mock::default())
                .unwrap()
                .into_samples();
            assert_eq!(narrow.len(), wide.len());
            for (i, (&n, &w)) in narrow.iter().zip(&wide).enumerate() {
                assert_eq!(
                    u16::from(n) * 257,
                    w,
                    "matrix={matrix} full={full} sample {i}"
                );
            }
        }
    }
}

#[test]
fn bt601_at_eight_bit_still_uses_the_libwebp_inverse() {
    // The deliberate carve-out: off the interpolated path (here, `ChromaUpsampling::Nearest`),
    // 8-bit BT.601 keeps gamut-color's libwebp-exact integer inverse, so the output this crate has
    // always produced there stays byte-identical. Everything else routes through the H.273-derived
    // converter.
    for full in [false, true] {
        let range = if full {
            ColorRange::Full
        } else {
            ColorRange::Limited
        };
        let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(6, full)]);
        let bytes = file(1, vec![item]);
        let container = AvifContainer::parse(&bytes).unwrap();
        let rgba = rgba8_nearest(&container, 1);
        for y in 0..4u32 {
            for x in 0..4u32 {
                let (cx, cy) = (x / 2, y / 2);
                let (r, g, b) = bt601_ycbcr_to_rgb(
                    ey(15, x, y, 8) as u8,
                    ecb(15, cx, cy, 8) as u8,
                    ecr(15, cx, cy, 8) as u8,
                    range,
                );
                let o = ((y * 4 + x) * 4) as usize;
                assert_eq!(&rgba.as_samples()[o..o + 4], &[r, g, b, 255]);
            }
        }
    }
}

#[test]
fn monochrome_ten_bit_expansion_is_golden() {
    let item = coded_item(1, 0, 10, 200, 3, 2, vec![]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let got = container
        .rgba16(1, &mut Mock::default())
        .unwrap()
        .into_samples();
    let widen = |coded: i64| ((coded as u64 * 65535 + 511) / 1023) as u16;
    for y in 0..2u32 {
        for x in 0..3u32 {
            // Studio swing at 10-bit — black 64, span 876 — expanded at the coded depth, then
            // widened, which is the precision model the whole surface uses.
            let luma = i64::from(ey(200, x, y, 10));
            let coded = (((luma - 64) * 1023 + 438) / 876).clamp(0, 1023);
            let want = widen(coded);
            let o = ((y * 3 + x) * 4) as usize;
            assert_eq!(&got[o..o + 4], &[want, want, want, 65535], "({x},{y})");
        }
    }
    // Literal anchor: pixel (0,0) luma = 200 ⇒ (200-64)*1023/876 = 159 coded ⇒ 10186.
    assert_eq!(got[0], 10186);
    // Full range is a plain rescale of the same planes, and differs.
    let item = coded_item(1, 0, 10, 200, 3, 2, vec![colr(6, true)]);
    let bytes = file(1, vec![item]);
    let full = AvifContainer::parse(&bytes)
        .unwrap()
        .rgba16(1, &mut Mock::default())
        .unwrap()
        .into_samples();
    assert_ne!(got, full);
    assert_eq!(
        full[0],
        ((u64::from(ey(200, 0, 0, 10)) * 65535 + 511) / 1023) as u16
    );
}

#[test]
fn overlay_blend_rounding_is_observable_on_a_translucent_canvas() {
    // Every other overlay test composites onto an *opaque* canvas, where `da · (MAX - sa)` is
    // always a multiple of MAX and the source-over rounding addends cancel exactly. This one uses
    // a nearly-transparent canvas fill so both addends change the result.
    let src = coded_item(2, 3, 8, 0, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let src_alpha = alpha_aux(3, 2, 0, 2, 2);
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2])])
        .with_payload(
            ImageOverlay {
                // (2, 1, 0) at alpha 1 after `>> 8`.
                canvas_fill_value: [0x0200, 0x0100, 0x0000, 0x0100],
                output_width: 2,
                output_height: 2,
                offsets: vec![offset(0, 0)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, src, src_alpha]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let got = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!(&got.as_samples()[0..4], &[2, 1, 0, 1]);
    assert_eq!(&got.as_samples()[4..8], &[73, 3, 34, 4]);
    assert_eq!(&got.as_samples()[8..12], &[97, 16, 48, 18]);
    assert_eq!(&got.as_samples()[12..16], &[105, 19, 53, 21]);
}

#[test]
fn overlay_composites_at_sixteen_bit_across_mixed_depths() {
    // An `iovl` may composite sub-items of different coded depths — only `grid` requires
    // uniformity. Normalizing every sub-item to the full 16-bit range is what makes that work.
    let a = coded_item(2, 3, 8, 50, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let b = coded_item(3, 3, 10, 130, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2, 3])])
        .with_payload(
            ImageOverlay {
                // On the 16-bit surface the fill channels are used verbatim, not shifted down.
                canvas_fill_value: [0x1234, 0x5678, 0x9ABC, 0xFFFF],
                output_width: 4,
                output_height: 4,
                offsets: vec![offset(-1, -1), offset(1, 1)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, a, b]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let got = container.rgba16(1, &mut Mock::default()).unwrap();
    assert_eq!((got.width(), got.height()), (4, 4));

    let widen8 = |s: u16| s * 257;
    let widen10 = |s: u16| ((u64::from(s) * 65535 + 511) / 1023) as u16;
    let samples = got.as_samples();
    for y in 0..4u32 {
        for x in 0..4u32 {
            let o = ((y * 4 + x) * 4) as usize;
            let want = if (x, y) == (0, 0) {
                [
                    widen8(ecr(50, 1, 1, 8)),
                    widen8(ey(50, 1, 1, 8)),
                    widen8(ecb(50, 1, 1, 8)),
                    65535,
                ]
            } else if (1..3).contains(&x) && (1..3).contains(&y) {
                let (sx, sy) = (x - 1, y - 1);
                [
                    widen10(ecr(130, sx, sy, 10)),
                    widen10(ey(130, sx, sy, 10)),
                    widen10(ecb(130, sx, sy, 10)),
                    65535,
                ]
            } else {
                [0x1234, 0x5678, 0x9ABC, 0xFFFF]
            };
            assert_eq!(&samples[o..o + 4], &want, "({x},{y})");
        }
    }
}

#[test]
fn the_decoders_primary_rgba16_is_the_primary_items_decode() {
    let item = coded_item(7, 1, 10, 200, 4, 4, vec![colr(9, false)]);
    let bytes = file(7, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let by_id = container
        .rgba16(7, &mut Mock::default())
        .unwrap()
        .into_samples();
    let primary: ImageBuf<Rgba16> = AvifDecoder::new()
        .with_backend(Mock::default())
        .decode_image(&bytes)
        .unwrap();
    assert_eq!(by_id, primary.into_samples());
}

#[test]
fn the_decoders_chroma_upsampling_reaches_both_rgba_surfaces() {
    // `AvifDecoder` decodes the primary item under the upsampling it was built with: the default
    // gives the item's default decode, and `Nearest` gives the item's nearest decode, which
    // differs on this 4:2:0 frame.
    let item = coded_item(7, 1, 8, 15, 4, 4, vec![colr(1, false)]);
    let bytes = file(7, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let image = container.image();
    let nearest = DecodeOptions::default().with_chroma_upsampling(ChromaUpsampling::Nearest);
    let decoder = |upsampling| {
        AvifDecoder::new()
            .with_backend(Mock::default())
            .with_chroma_upsampling(upsampling)
    };
    let rgba8 = |upsampling| {
        let decoded: ImageBuf<Rgba8> = decoder(upsampling).decode_image(&bytes).unwrap();
        decoded.into_samples()
    };
    let (default8, nearest8) = (
        rgba8(ChromaUpsampling::Interpolated),
        rgba8(ChromaUpsampling::Nearest),
    );
    assert_eq!(
        default8,
        image.rgba8(7, &mut Mock::default()).unwrap().into_samples()
    );
    assert_eq!(nearest8, rgba8_nearest(&container, 7).into_samples());
    assert_ne!(default8, nearest8);

    let rgba16 = |upsampling| {
        let decoded: ImageBuf<Rgba16> = decoder(upsampling).decode_image(&bytes).unwrap();
        decoded.into_samples()
    };
    let (default16, nearest16) = (
        rgba16(ChromaUpsampling::Interpolated),
        rgba16(ChromaUpsampling::Nearest),
    );
    let item16 = |o| {
        image
            .rgba16_with_options(7, &mut Mock::default(), o)
            .unwrap()
            .into_samples()
    };
    assert_eq!(default16, item16(DecodeOptions::default()));
    assert_eq!(nearest16, item16(nearest));
    assert_ne!(default16, nearest16);
}

// ---- alpha -----------------------------------------------------------------------------------

#[test]
fn alpha_auxiliary_merges_as_gradient() {
    let master = coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)]);
    let bytes = file(1, vec![master, alpha_aux(2, 1, 77, 2, 2)]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    let base = identity_base_rgba(33, 2, 2);
    for y in 0..2u32 {
        for x in 0..2u32 {
            let o = ((y * 2 + x) * 4) as usize;
            assert_eq!(rgba.as_samples()[o], base[o]); // colour untouched
            assert_eq!(rgba.as_samples()[o + 1], base[o + 1]);
            assert_eq!(rgba.as_samples()[o + 2], base[o + 2]);
            // Alpha is the auxiliary's luma gradient (8-bit, no expansion).
            assert_eq!(rgba.as_samples()[o + 3], ey(77, x, y, 8) as u8);
        }
    }
}

#[test]
fn non_monochrome_alpha_uses_only_the_luma_plane() {
    // Real-world AVIF alpha items are often coded 4:2:0/4:4:4 with meaningless chroma; the merge
    // must accept them and read only Y (a divergence from the HEIF surface, which requires
    // monochrome). The resulting alpha equals the monochrome case exactly.
    let master = || coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)]);
    let via_mono = {
        let bytes = file(1, vec![master(), alpha_aux(2, 1, 77, 2, 2)]);
        let c = AvifContainer::parse(&bytes).unwrap();
        c.rgba8(1, &mut Mock::default()).unwrap().into_samples()
    };
    let via_420 = {
        let bytes = file(1, vec![master(), alpha_aux_full(2, 1, 77, 2, 2, 1, 8)]);
        let c = AvifContainer::parse(&bytes).unwrap();
        c.rgba8(1, &mut Mock::default()).unwrap().into_samples()
    };
    assert_eq!(via_mono, via_420);
    assert_eq!(via_mono[3], ey(77, 0, 0, 8) as u8);
}

#[test]
fn alpha_ten_bit_rescale_is_golden() {
    // A 10-bit alpha auxiliary exercises the depth-rescale arithmetic `(s*255 + max/2) / max`
    // with `max = 1023` — where an 8-bit auxiliary is the identity and masks every operator. The
    // mock's samples at base 255 are [255, 258, 272, 275], rescaling to [64, 64, 68, 69].
    let master = coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)]);
    let alpha = alpha_aux_full(2, 1, 255, 2, 2, 0, 10);
    let bytes = file(1, vec![master, alpha]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    let base = identity_base_rgba(33, 2, 2);
    let want_alpha = [64u8, 64, 68, 69];
    for i in 0..4usize {
        assert_eq!(
            &rgba.as_samples()[i * 4..i * 4 + 3],
            &base[i * 4..i * 4 + 3]
        );
        assert_eq!(rgba.as_samples()[i * 4 + 3], want_alpha[i], "alpha px {i}");
    }
}

#[test]
fn alpha_dimension_mismatch_one_axis_at_a_time() {
    // A width-only (and separately height-only) mismatch must still be rejected: the
    // alpha-dimension guard ORs the two axis checks, so an `||`->`&&` mutation (which would
    // require *both* axes to differ) is caught by a single-axis mismatch.
    let master = || coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)]);
    for bad in [
        alpha_aux(2, 1, 77, 3, 2),
        alpha_aux(2, 1, 77, 2, 3),
        alpha_aux(2, 1, 77, 3, 3),
    ] {
        let bytes = file(1, vec![master(), bad]);
        let container = AvifContainer::parse(&bytes).unwrap();
        assert!(matches!(
            container.rgba8(1, &mut Mock::default()),
            Err(error) if error.kind() == ErrorKind::InvalidInput
        ));
    }
}

#[test]
fn absent_alpha_is_opaque() {
    let item = coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    assert!(
        rgba.as_samples()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[3] == 255)
    );
}

#[test]
fn premultiplied_flag_is_queryable() {
    let master = coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)])
        .with_references(vec![ItemReference::new(*b"prem", vec![2])]);
    let bytes = file(1, vec![master, alpha_aux(2, 1, 77, 2, 2)]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(container.image().is_premultiplied(1));
    // Decoding succeeds and the alpha is still the auxiliary's gradient: un-premultiplying (on by
    // default) divides the colour, never the alpha.
    let rgba = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!(rgba.as_samples()[3], ey(77, 0, 0, 8) as u8);
}

// ---- overlay (iovl) --------------------------------------------------------------------------

#[test]
fn overlay_composites_with_fill_clipping_and_alpha() {
    // Canvas 4x4, fill (10,20,30,255). Input A (opaque, id 2) at (-1,-1): only its (1,1) pixel
    // lands at canvas (0,0). Input B (id 3) has an alpha auxiliary (id 4) at (1,1), so it blends
    // over the fill.
    let a = coded_item(2, 3, 8, 50, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let b = coded_item(3, 3, 8, 130, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let b_alpha = alpha_aux(4, 3, 90, 2, 2);
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2, 3])])
        .with_payload(
            ImageOverlay {
                canvas_fill_value: [0x0A00, 0x1400, 0x1E00, 0xFF00], // (10, 20, 30, 255) after >> 8
                output_width: 4,
                output_height: 4,
                offsets: vec![offset(-1, -1), offset(1, 1)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, a, b, b_alpha]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let got = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!((got.width(), got.height()), (4, 4));

    // Independent float reference: fill, then A over, then B over (source-over, unassociated
    // alpha).
    let a_rgba = identity_base_rgba(50, 2, 2); // opaque
    let mut b_rgba = identity_base_rgba(130, 2, 2);
    for i in 0..4usize {
        b_rgba[i * 4 + 3] = ey(90, (i % 2) as u32, (i / 2) as u32, 8) as u8;
    }
    let mut want = vec![0f64; 4 * 4 * 4];
    for px in want.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[10.0, 20.0, 30.0, 255.0]);
    }
    for (src, (ox, oy)) in [(&a_rgba, (-1i32, -1i32)), (&b_rgba, (1, 1))] {
        for sy in 0..2i32 {
            for sx in 0..2i32 {
                let (x, y) = (ox + sx, oy + sy);
                if x < 0 || y < 0 || x >= 4 || y >= 4 {
                    continue;
                }
                let si = ((sy * 2 + sx) * 4) as usize;
                let di = ((y * 4 + x) * 4) as usize;
                let sa = f64::from(src[si + 3]) / 255.0;
                let da = want[di + 3] / 255.0;
                let out_a = sa + da * (1.0 - sa);
                for c in 0..3 {
                    let sc = f64::from(src[si + c]);
                    let dc = want[di + c];
                    want[di + c] = if out_a > 0.0 {
                        (sc * sa + dc * da * (1.0 - sa)) / out_a
                    } else {
                        0.0
                    };
                }
                want[di + 3] = out_a * 255.0;
            }
        }
    }
    for (g, w) in got.as_samples().iter().zip(&want) {
        assert!((f64::from(*g) - w).abs() <= 1.0, "got {g} want {w}");
    }

    // Literal placement anchors: canvas (0,0) is A's opaque pixel (1,1); canvas (3,0) is fill.
    let a_pixel_11 = &identity_base_rgba(50, 2, 2)[12..16]; // pixel index 1*2+1 = 3
    assert_eq!(&got.as_samples()[0..4], a_pixel_11);
    assert_eq!(&got.as_samples()[12..16], &[10, 20, 30, 255]); // canvas pixel index 0*4+3 = 3
}

#[test]
fn overlay_zero_height_canvas_is_rejected_by_its_own_guard() {
    // An overlay canvas with a zero height: the `ow != 0 && oh != 0` guard must reject it. The
    // `&& -> ||` mutant lets the degenerate canvas through, failing later with a different
    // ("zero-sized image") error — so the exact guard message pins it.
    let src = coded_item(2, 3, 8, 10, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2])])
        .with_payload(
            ImageOverlay {
                canvas_fill_value: [0; 4],
                output_width: 4,
                output_height: 0,
                offsets: vec![offset(0, 0)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, src]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let err = container.rgba8(1, &mut Mock::default()).unwrap_err();
    assert!(
        err.to_string().contains("overlay canvas is empty"),
        "unexpected error: {err}"
    );
}

#[test]
fn composite_over_fully_transparent_pixel_clears_in_place() {
    // A transparent source pixel over a transparent (but non-black) canvas produces a fully
    // transparent output pixel, taking the `out_a == 0` fast path that writes
    // `canvas[di..di+4]`. The `+ -> -`/`*` mutants on that slice bound write to the wrong pixel
    // (or panic), so pinning the cleared pixel — and that its neighbour is untouched — kills
    // them.
    let src = coded_item(2, 3, 8, 167, 2, 1, vec![colr(0, true)]).with_hidden(true);
    // Alpha auxiliary base 253 ⇒ alpha (0,0) = 253, alpha (1,0) = (253 + 3) & 0xFF = 0.
    let src_alpha = alpha_aux(3, 2, 253, 2, 1);
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2])])
        .with_payload(
            ImageOverlay {
                canvas_fill_value: [0x0A00, 0x1400, 0x1E00, 0x0000], // (10, 20, 30, 0) after >> 8
                output_width: 2,
                output_height: 1,
                offsets: vec![offset(0, 0)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, src, src_alpha]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let got = container.rgba8(1, &mut Mock::default()).unwrap();
    // Canvas pixel (1,0) is the transparent source pixel over the transparent fill ⇒ cleared.
    assert_eq!(&got.as_samples()[4..8], &[0, 0, 0, 0]);
}

#[test]
fn composite_over_source_over_rounding_is_golden() {
    // A semi-transparent (alpha 128) source over an opaque black canvas. The channel blend
    // `(num + out_a/2) / out_a` rounds half up; dropping the half (`out_a / 2 -> out_a % 2`)
    // shifts every channel down by one. The exact blended pixel pins the rounding.
    let src = coded_item(2, 3, 8, 167, 1, 1, vec![colr(0, true)]) // identity ⇒ [R=1, G=167, B=207]
        .with_hidden(true);
    let src_alpha = alpha_aux(3, 2, 128, 1, 1); // alpha 128
    let ov = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2])])
        .with_payload(
            ImageOverlay {
                canvas_fill_value: [0, 0, 0, 0xFF00], // opaque black
                output_width: 1,
                output_height: 1,
                offsets: vec![offset(0, 0)],
            }
            .to_bytes()
            .unwrap(),
        );
    let bytes = file(1, vec![ov, src, src_alpha]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let got = container.rgba8(1, &mut Mock::default()).unwrap();
    assert_eq!(got.as_samples(), &[1, 84, 104, 255]);
}

#[test]
fn essential_unknown_property_is_refused_on_rgba_too() {
    let bad = Property::new(
        true,
        PropertyKind::Other {
            kind: *b"a1lx",
            data: vec![1],
        },
    );
    let item = coded_item(1, 1, 8, 0, 4, 4, vec![bad]);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(matches!(
        container.rgba8(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::Unsupported
    ));
}

#[test]
fn primary_rgba_decodes_the_primary_item() {
    let primary = coded_item(1, 3, 8, 42, 2, 2, vec![colr(0, true)]);
    let other = coded_item(2, 3, 8, 99, 2, 2, vec![colr(0, true)]).with_hidden(true);
    let bytes = file(1, vec![primary, other]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let rgba = container.primary_rgba8(&mut Mock::default()).unwrap();
    assert_eq!(rgba.as_samples(), &identity_base_rgba(42, 2, 2)[..]);
}

#[test]
fn unspecified_matrix_falls_back_to_bt601() {
    // CICP matrix 2 (unspecified) is treated exactly as BT.601 — libavif's fallback — so the two
    // decode identically; real-world AVIFs commonly stamp CICP 2/2/2.
    let decode = |matrix: u16| {
        let item = coded_item(1, 1, 8, 15, 4, 4, vec![colr(matrix, true)]);
        let bytes = file(1, vec![item]);
        AvifContainer::parse(&bytes)
            .unwrap()
            .rgba8(1, &mut Mock::default())
            .unwrap()
            .into_samples()
    };
    assert_eq!(decode(2), decode(6));
}

// ---- colour: behaviour pinned before the shared HEIF layer (#1056) ---------------------------
//
// gamut-avif and gamut-heic each carry a copy of the planar-to-RGBA conversion and of the `colr`
// selection, and the copies disagree. These pins record this crate's side of each disagreement as
// it stands, so the shared layer that replaces both copies changes any of them on purpose: a pin
// that has to flip is flipped in the change that reconciles it, never silently.

/// Item 1's 8-bit RGBA samples on the default surface, decoded from a one-item file holding
/// `item`.
fn rgba8_of_item(item: Item) -> Result<Vec<u8>> {
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes)?;
    Ok(container.rgba8(1, &mut Mock::default())?.into_samples())
}

/// Item 1's 16-bit RGBA samples on the default surface, decoded from a one-item file holding
/// `item`.
fn rgba16_of_item(item: Item) -> Result<Vec<u16>> {
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes)?;
    Ok(container.rgba16(1, &mut Mock::default())?.into_samples())
}

/// An ICC `colr` (`prof`) carrying `profile`.
fn icc_colr(profile: &[u8]) -> Property {
    Property::new(
        false,
        PropertyKind::Colour(gamut_isobmff::ColourInformation::UnrestrictedIcc(
            profile.to_vec(),
        )),
    )
}

#[test]
fn colr_matrix_2_presents_as_matrix_6_at_ten_bits() {
    // Off the 8-bit libwebp path the unspecified matrix still resolves to BT.601 through the
    // generic converter. gamut-heic refuses matrix 2 on both RGBA surfaces instead.
    for full in [false, true] {
        let of = |matrix| rgba16_of_item(coded_item(1, 1, 10, 200, 4, 4, vec![colr(matrix, full)]));
        assert_eq!(of(2).unwrap(), of(6).unwrap(), "full={full}");
    }
}

#[test]
fn colr_matrix_5_presents_exactly_as_matrix_6_at_eight_bits() {
    // BT.470 B,G (5) and BT.601 (6) share Kr/Kb, and both take the same 8-bit converter.
    for full in [false, true] {
        let of = |matrix| rgba8_of_item(coded_item(1, 1, 8, 70, 4, 4, vec![colr(matrix, full)]));
        assert_eq!(of(5).unwrap(), of(6).unwrap(), "full={full}");
    }
}

#[test]
fn rgba_presentation_prefers_the_nclx_colr_in_either_order() {
    // The shared HEIF layer presents with the nclx `colr` whichever order it sits in beside an ICC
    // one (D17: AVIF used to refuse an ICC box ahead of the nclx one).
    let nclx_only = rgba8_of_item(coded_item(1, 3, 8, 33, 3, 2, vec![colr(0, true)])).unwrap();
    let nclx_first = rgba8_of_item(coded_item(
        1,
        3,
        8,
        33,
        3,
        2,
        vec![colr(0, true), icc_colr(b"second")],
    ))
    .unwrap();
    assert_eq!(nclx_first, nclx_only);
    let icc_first = rgba8_of_item(coded_item(
        1,
        3,
        8,
        33,
        3,
        2,
        vec![icc_colr(b"first"), colr(0, true)],
    ))
    .unwrap();
    assert_eq!(icc_first, nclx_only);
}

#[test]
fn bt601_limited_420_presents_these_exact_samples() {
    // A literal reference for the shared converter: the 4x4 4:2:0 gradient keyed by base 70 at
    // 8-bit BT.601 limited range, on the default surface, which interpolates chroma (gamut-heic
    // replicates it). Base 70 keeps every channel of every pixel off 0 and 255, so no sample is a
    // clamp that hides the matrix.
    let got = rgba8_of_item(coded_item(1, 1, 8, 70, 4, 4, vec![colr(6, false)])).unwrap();
    assert_eq!(got, BT601_LIMITED_420_BASE70);
}

#[test]
fn bt601_limited_444_presents_these_exact_samples() {
    // A literal reference for the shared converter: the 3x2 4:4:4 gradient keyed by base 70 at
    // 8-bit BT.601 limited range, again with no channel clamped.
    let got = rgba8_of_item(coded_item(1, 3, 8, 70, 3, 2, vec![colr(6, false)])).unwrap();
    assert_eq!(got, BT601_LIMITED_444_BASE70);
}

/// The RGBA samples `bt601_limited_420_presents_these_exact_samples` pins.
///
/// Only the four corner pixels, where the bilinear filter's clamped neighbours all equal the
/// pixel's own chroma sample, match gamut-heic's nearest-neighbour pin of the same frame.
#[rustfmt::skip]
const BT601_LIMITED_420_BASE70: [u8; 64] = [
    114, 44, 27, 255,   120, 45, 33, 255,   129, 45, 41, 255,   136, 47, 47, 255,
    139, 60, 52, 255,   145, 62, 58, 255,   154, 61, 66, 255,   161, 63, 72, 255,
    169, 72, 83, 255,   175, 74, 89, 255,   184, 74, 97, 255,   191, 75, 103, 255,
    194, 88, 108, 255,  200, 90, 114, 255,  209, 90, 123, 255,  216, 91, 129, 255,
];

/// The RGBA samples `bt601_limited_444_presents_these_exact_samples` pins: the same bytes as
/// gamut-heic's pin of the same frame, since 4:4:4 needs no upsampling.
#[rustfmt::skip]
const BT601_LIMITED_444_BASE70: [u8; 24] = [
    114, 44, 27, 255,   129, 40, 40, 255,   143, 36, 54, 255,
    155, 49, 69, 255,   169, 45, 82, 255,   184, 41, 96, 255,
];

// ---- the AV1 sequence header: typed per item, and the colour of a `colr`-less item (#651) -----

/// BT.709 primaries, transfer and matrix at full range — a header that moves a presentation off
/// the BT.601-limited one on both axes at once.
const SEQ_BT709_FULL: SeqColour = SeqColour {
    cicp: Some((1, 1, 1)),
    full_range: true,
};

/// A coded 4:2:0 8-bit 4x4 item whose sequence header codes `seq`, carrying `props`.
fn seq_coloured_item(id: u32, seq: SeqColour, props: Vec<Property>) -> Item {
    coded_item(id, 1, 8, 15, 4, 4, props).with_payload(coded_payload_with(1, 8, seq, 15, 4, 4))
}

/// The 8-bit RGBA samples of item 1 of a file holding `items`.
fn rgba_of(items: Vec<Item>) -> Vec<u8> {
    let bytes = file(1, items);
    AvifContainer::parse(&bytes)
        .unwrap()
        .rgba8(1, &mut Mock::default())
        .unwrap()
        .into_samples()
}

#[test]
fn colr_less_item_presents_with_its_sequence_headers_matrix_and_range() {
    let from_header = rgba_of(vec![seq_coloured_item(1, SEQ_BT709_FULL, vec![])]);
    let from_colr = rgba_of(vec![seq_coloured_item(
        1,
        SEQ_UNSPECIFIED_LIMITED,
        vec![colr(1, true)],
    )]);
    assert_eq!(from_header, from_colr);
    // The header moved the result: it is not the BT.601-limited presentation of the same samples.
    let bt601_limited = rgba_of(vec![seq_coloured_item(
        1,
        SEQ_UNSPECIFIED_LIMITED,
        vec![colr(6, false)],
    )]);
    assert_ne!(from_header, bt601_limited);
}

#[test]
fn colr_less_item_takes_the_range_of_a_header_without_a_colour_description() {
    // color_description_present_flag = 0 leaves the matrix unspecified (presented as BT.601), but
    // the coded color_range still applies.
    let seq = SeqColour {
        cicp: None,
        full_range: true,
    };
    assert_eq!(
        rgba_of(vec![seq_coloured_item(1, seq, vec![])]),
        rgba_of(vec![seq_coloured_item(
            1,
            SEQ_UNSPECIFIED_LIMITED,
            vec![colr(6, true)]
        )]),
    );
}

#[test]
fn a_present_colr_wins_over_the_sequence_header() {
    assert_eq!(
        rgba_of(vec![seq_coloured_item(
            1,
            SEQ_BT709_FULL,
            vec![colr(6, false)]
        )]),
        rgba_of(vec![seq_coloured_item(
            1,
            SEQ_UNSPECIFIED_LIMITED,
            vec![colr(6, false)]
        )]),
    );
}

#[test]
fn colr_less_grid_takes_its_colour_from_the_first_tiles_header() {
    // The tiles disagree; libavif harvests an absent colr from the first, so must this.
    let grid = |grid_props: Vec<Property>, first: SeqColour, second: SeqColour| {
        vec![
            grid_item(1, 1, 2, 8, 4, &[2, 3]).with_properties(grid_props),
            seq_coloured_item(2, first, vec![]).with_hidden(true),
            seq_coloured_item(3, second, vec![]).with_hidden(true),
        ]
    };
    assert_eq!(
        rgba_of(grid(vec![], SEQ_BT709_FULL, SEQ_UNSPECIFIED_LIMITED)),
        rgba_of(grid(
            vec![colr(1, true)],
            SEQ_UNSPECIFIED_LIMITED,
            SEQ_UNSPECIFIED_LIMITED
        )),
    );
}

#[test]
fn colr_less_iden_takes_its_colour_from_its_sources_header() {
    let iden = |iden_props: Vec<Property>, source: SeqColour| {
        vec![
            base_item(1, *b"iden")
                .with_references(vec![dimg(&[2])])
                .with_properties(iden_props),
            seq_coloured_item(2, source, vec![]).with_hidden(true),
        ]
    };
    assert_eq!(
        rgba_of(iden(vec![], SEQ_BT709_FULL)),
        rgba_of(iden(vec![colr(1, true)], SEQ_UNSPECIFIED_LIMITED)),
    );
}

#[test]
fn icc_only_colr_presents_with_the_sequence_headers_matrix_and_range() {
    // On a coded item, and on the source of an `iden` and the tile of a `grid`: the header's
    // colour, exactly as an `nclx` stating it over a header that does not.
    let coded = |id, seq, colr| seq_coloured_item(id, seq, vec![colr]);
    let below = |top: Item, source: Item| vec![top, source.with_hidden(true)];
    let iden = || base_item(1, *b"iden").with_references(vec![dimg(&[2])]);
    let grid = || grid_item(1, 1, 1, 4, 4, &[2]);
    let icc = |id| coded(id, SEQ_BT709_FULL, icc_colr(b"only"));
    let nclx = |id| coded(id, SEQ_UNSPECIFIED_LIMITED, colr(1, true));
    assert_eq!(rgba_of(vec![icc(1)]), rgba_of(vec![nclx(1)]));
    for top in [iden(), grid()] {
        assert_eq!(
            rgba_of(below(top.clone(), icc(2))),
            rgba_of(below(top, nclx(2)))
        );
    }
}

#[test]
fn colr_less_item_with_a_malformed_header_is_refused_on_rgba_only() {
    // A truncated sequence header (one byte) passes the still-payload peek but not the parse: the
    // RGBA surface refuses rather than guess a colour, and the planar surface still delivers.
    let mut payload = obu(1, &[0x18]);
    payload.extend_from_slice(&obu(6, &[15, 4, 4]));
    let item = coded_item(1, 1, 8, 15, 4, 4, vec![]).with_payload(payload);
    let bytes = file(1, vec![item]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert!(container.planar(1, &mut Mock::default()).is_ok());
    assert!(matches!(
        container.rgba8(1, &mut Mock::default()),
        Err(error) if error.kind() == ErrorKind::InvalidInput
    ));
}

#[test]
fn av1_sequence_header_reads_the_primary_and_alpha_items() {
    let bytes = file(
        1,
        vec![
            seq_coloured_item(1, SEQ_BT709_FULL, vec![]),
            alpha_aux(2, 1, 0, 4, 4),
        ],
    );
    let container = AvifContainer::parse(&bytes).unwrap();
    let image = container.image();

    let primary = container.av1_sequence_header(1).unwrap();
    assert_eq!(primary.seq_profile, 0);
    assert!(primary.still_picture);
    assert!(primary.reduced_still_picture_header);
    assert_eq!((primary.max_frame_width, primary.max_frame_height), (1, 1));
    assert_eq!(primary.color.bit_depth, gamut_color::BitDepth::Eight);
    assert_eq!(primary.color.subsampling, ChromaSubsampling::Cs420);
    assert_eq!(
        (
            primary.color.cicp.color_primaries,
            primary.color.cicp.transfer_characteristics,
            primary.color.cicp.matrix_coefficients,
        ),
        (1, 1, 1)
    );
    assert!(primary.color.cicp.full_range);

    let alpha_id = image.alpha_auxiliary_of(1).unwrap().id();
    let alpha = container.av1_sequence_header(alpha_id).unwrap();
    assert_eq!(alpha.color.subsampling, ChromaSubsampling::Cs400);
    assert_eq!(alpha.color.cicp.matrix_coefficients, 2);
    assert!(!alpha.color.cicp.full_range);
}

/// An item whose `av1C` carries `config_header` in its `configOBUs` and whose payload carries
/// `payload_header` (when `Some`) before the frame OBU.
fn config_obus_item(config_header: &[u8], payload_header: Option<&[u8]>) -> Item {
    let mut record = av1c_record(3, 8);
    record.extend_from_slice(&obu(1, config_header));
    let mut payload = payload_header.map(|h| obu(1, h)).unwrap_or_default();
    payload.extend_from_slice(&obu(6, &[1, 2, 2]));
    base_item(1, *b"av01")
        .with_properties(vec![prop_av1c(record)])
        .with_payload(payload)
}

#[test]
fn av1_sequence_header_falls_back_to_config_obus() {
    let header = seq_header(3, 8, SEQ_BT709_FULL);
    let bytes = file(1, vec![config_obus_item(&header, None)]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let parsed = container.av1_sequence_header(1).unwrap();
    assert_eq!(parsed.color.subsampling, ChromaSubsampling::Cs444);
    assert_eq!(parsed.color.cicp.matrix_coefficients, 1);
}

#[test]
fn av1_sequence_header_prefers_the_payload_over_config_obus() {
    let in_config = seq_header(3, 8, SEQ_BT709_FULL);
    let in_payload = seq_header(1, 8, SEQ_UNSPECIFIED_LIMITED);
    let bytes = file(1, vec![config_obus_item(&in_config, Some(&in_payload))]);
    let container = AvifContainer::parse(&bytes).unwrap();
    let parsed = container.av1_sequence_header(1).unwrap();
    assert_eq!(parsed.color.subsampling, ChromaSubsampling::Cs420);
    assert_eq!(parsed.color.cicp.matrix_coefficients, 2);
}

#[test]
fn av1_sequence_header_refuses_an_item_without_one() {
    let refused = |items: Vec<Item>, id: u32| {
        let bytes = file(1, items);
        let container = AvifContainer::parse(&bytes).unwrap();
        matches!(
            container.av1_sequence_header(id),
            Err(error) if error.kind() == ErrorKind::InvalidInput
        )
    };
    let coded = || coded_item(1, 1, 8, 15, 4, 4, vec![]);
    // No item with that id.
    assert!(refused(vec![coded()], 9));
    // An item with no av1C (a grid).
    assert!(refused(
        vec![
            grid_item(1, 1, 1, 4, 4, &[2]),
            coded_item(2, 1, 8, 15, 4, 4, vec![]).with_hidden(true)
        ],
        1
    ));
    // An AV1 item whose payload and configOBUs both lack a sequence header.
    let headerless = coded_item(1, 1, 8, 15, 4, 4, vec![]).with_payload(obu(6, &[15, 4, 4]));
    assert!(refused(vec![headerless], 1));
    // A malformed (truncated) sequence header.
    let mut truncated = obu(1, &[0x18]);
    truncated.extend_from_slice(&obu(6, &[15, 4, 4]));
    let malformed = coded_item(1, 1, 8, 15, 4, 4, vec![]).with_payload(truncated);
    assert!(refused(vec![malformed], 1));
}

// ---- decode resource limits (issue #653) -----------------------------------------------------

/// The `(kind, message)` of a refusal, for asserting which cap refused a decode.
fn limit_refusal<T>(result: Result<T>) -> (ErrorKind, Option<&'static str>) {
    match result {
        Ok(_) => panic!("expected a refusal"),
        Err(error) => (error.kind(), error.static_message()),
    }
}

/// Limits bounding each side at `side` and the pixel count at `pixels`.
fn limits(side: u32, pixels: u64) -> DecodeLimits {
    DecodeLimits::new()
        .with_max_width(side)
        .with_max_height(side)
        .with_max_pixels(pixels)
}

// The refusal messages are gamut-heif's; the origin stays this crate's.
const DIMENSION_REFUSAL: (ErrorKind, Option<&str>) =
    (ErrorKind::Unsupported, Some(gamut_heif::DIMENSION_LIMIT));
// The refusal messages are gamut-heif's; the origin stays this crate's.
const PIXEL_REFUSAL: (ErrorKind, Option<&str>) =
    (ErrorKind::Unsupported, Some(gamut_heif::PIXEL_LIMIT));

/// An `iovl` of the given canvas over one hidden 2x2 4:4:4 input.
fn overlay_file(ow: u32, oh: u32) -> Vec<u8> {
    let input = coded_item(2, 3, 8, 10, 2, 2, vec![]).with_hidden(true);
    let overlay = base_item(1, *b"iovl")
        .with_references(vec![dimg(&[2])])
        .with_payload(
            ImageOverlay {
                canvas_fill_value: [0; 4],
                output_width: ow,
                output_height: oh,
                offsets: vec![offset(0, 0)],
            }
            .to_bytes()
            .unwrap(),
        );
    file(1, vec![overlay, input])
}

#[test]
fn a_65535_squared_overlay_is_refused_by_the_default_limits_before_anything_is_decoded() {
    // 65535 x 65535 RGBA is 16 GiB at 8 bits and 32 GiB at 16. The canvas is refused from its
    // declaration: the input is never decoded (`NeverCalled`) and the canvas never allocated
    // (this test would otherwise exhaust memory rather than return).
    let bytes = overlay_file(65535, 65535);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert_eq!(
        limit_refusal(container.primary_rgba8(&mut NeverCalled)),
        DIMENSION_REFUSAL
    );
    assert_eq!(
        limit_refusal(container.primary_rgba16(&mut NeverCalled)),
        DIMENSION_REFUSAL
    );
}

#[test]
fn an_overlay_canvas_past_the_pixel_cap_is_refused_and_one_at_it_composites() {
    let bytes = overlay_file(4, 3);
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    assert_eq!(
        limit_refusal(image.rgba8_with_limits(1, &mut NeverCalled, limits(4, 11))),
        PIXEL_REFUSAL
    );
    let rgba = image
        .rgba16_with_limits(1, &mut Mock::default(), limits(4, 12))
        .unwrap();
    assert_eq!((rgba.width(), rgba.height()), (4, 3));
}

#[test]
fn a_grid_output_past_the_limits_is_refused_before_any_tile_is_decoded() {
    let bytes = file(
        1,
        vec![
            grid_item(1, 1, 2, 4, 2, &[2, 3]),
            mono_tile(2, 10),
            mono_tile(3, 40),
        ],
    );
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    assert_eq!(
        limit_refusal(image.planar_with_limits(1, &mut NeverCalled, limits(3, 100))),
        DIMENSION_REFUSAL
    );
    let frame = image
        .planar_with_limits(1, &mut Mock::default(), limits(4, 8))
        .unwrap();
    assert_eq!((frame.width(), frame.height()), (4, 2));
}

#[test]
fn a_grid_whose_tiles_overhang_past_the_limits_stops_after_its_first_tile() {
    // Two 2x2 tiles fill a 4x2 canvas cropped to 3x2: the output is within a 3-pixel dimension
    // cap, the canvas is not, and it is refused once the first tile fixes the tile size.
    let bytes = file(
        1,
        vec![
            grid_item(1, 1, 2, 3, 2, &[2, 3]),
            mono_tile(2, 10),
            mono_tile(3, 40),
        ],
    );
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    let mut mock = Mock::default();
    assert_eq!(
        limit_refusal(image.planar_with_limits(1, &mut mock, limits(3, 100))),
        DIMENSION_REFUSAL
    );
    assert_eq!(mock.calls.len(), 1);
}

#[test]
fn a_coded_item_whose_ispe_is_past_the_limits_never_reaches_the_decoder() {
    let ispe = Property::new(
        false,
        PropertyKind::ImageSpatialExtents {
            width: 4,
            height: 4,
        },
    );
    let bytes = file(1, vec![coded_item(1, 1, 8, 20, 4, 4, vec![ispe])]);
    let container = AvifContainer::parse(&bytes).unwrap();
    assert_eq!(
        limit_refusal(
            container
                .image()
                .planar_with_limits(1, &mut NeverCalled, limits(4, 15))
        ),
        PIXEL_REFUSAL
    );
}

#[test]
fn a_decoded_frame_past_the_limits_is_refused() {
    // No `ispe`: the 4x4 frame the decoder returns is the first size the pipeline sees.
    let bytes = file(1, vec![coded_item(1, 1, 8, 20, 4, 4, vec![])]);
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    assert_eq!(
        limit_refusal(image.primary_rgba8_with_limits(&mut Mock::default(), limits(3, 100))),
        DIMENSION_REFUSAL
    );
    assert_eq!(
        limit_refusal(image.primary_rgba16_with_limits(&mut Mock::default(), limits(4, 15))),
        PIXEL_REFUSAL
    );
    let rgba = image
        .primary_rgba8_with_limits(&mut Mock::default(), limits(4, 16))
        .unwrap();
    assert_eq!((rgba.width(), rgba.height()), (4, 4));
}

/// A backend that holds the frame size its codestream states to the limits it is handed, as
/// [`Av1CodestreamDecoder::decode_still`] asks, and counts the frames it goes on to allocate.
struct LimitKeeping {
    allocated: Arc<AtomicUsize>,
}

impl Av1CodestreamDecoder for LimitKeeping {
    fn supports(&mut self, _config: &Av1Config) -> bool {
        true
    }

    fn decode_still(
        &mut self,
        config: &Av1Config,
        payload: &[u8],
        limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        let header = config.sequence_header(payload)?;
        let (w, h) = (header.max_frame_width, header.max_frame_height);
        gamut_heif::check_dimensions(limits, w, h, env!("CARGO_PKG_NAME"))?;
        self.allocated.fetch_add(1, Ordering::SeqCst);
        build_frame(20, w, h, config.chroma_subsampling(), config.bit_depth())
    }
}

#[test]
fn avif_decoder_limits_refuse_a_codestream_before_the_backend_allocates_its_frame() {
    // #1312: no `ispe`, so only the sequence header states the frame size, and only the backend
    // can hold it to the decoder's limits before the frame exists.
    let bytes = AvifEncoder::new()
        .encode_to_vec(
            ImageRef::<Rgb8>::new(&[7; 4 * 2 * 3], Dimensions::new(4, 2).unwrap()).unwrap(),
        )
        .unwrap();
    let mut item = AvifContainer::parse(&bytes)
        .unwrap()
        .image()
        .primary_item()
        .as_isobmff_item()
        .clone();
    item.properties
        .retain(|p| !matches!(*p.kind, PropertyKind::ImageSpatialExtents { .. }));
    let bytes = file(1, vec![item]);

    let allocated = Arc::new(AtomicUsize::new(0));
    let decoder = AvifDecoder::new().with_backend(LimitKeeping {
        allocated: Arc::clone(&allocated),
    });
    let lowered = |limits| decoder.clone().with_limits(limits).decode_planar(&bytes);
    assert_eq!(limit_refusal(lowered(limits(3, 100))), DIMENSION_REFUSAL);
    assert_eq!(limit_refusal(lowered(limits(4, 7))), PIXEL_REFUSAL);
    assert_eq!(allocated.load(Ordering::SeqCst), 0);

    let frame = lowered(limits(4, 8)).unwrap();
    assert_eq!((frame.width(), frame.height()), (4, 2));
    assert_eq!(allocated.load(Ordering::SeqCst), 1);
}

// ---- decode work caps (#762) -----------------------------------------------------------------

// The refusal messages are gamut-heif's; the origin stays this crate's.
const DECODED_REFUSAL: (ErrorKind, Option<&str>) =
    (ErrorKind::Unsupported, Some(gamut_heif::DECODED_ITEM_LIMIT));
// The refusal messages are gamut-heif's; the origin stays this crate's.
const DERIVED_REFUSAL: (ErrorKind, Option<&str>) =
    (ErrorKind::Unsupported, Some(gamut_heif::DERIVED_ITEM_LIMIT));

/// Options whose size limits admit every fixture here, with the given work caps.
fn work_caps(decoded: u32, derived: u32) -> DecodeOptions {
    DecodeOptions::default().with_item_limits(decoded, derived)
}

/// A decoder that only counts its calls and returns a 1x1 monochrome frame: the nested-grid
/// fixture asks for more decodes than [`Mock`] should record.
#[derive(Default)]
struct Counting {
    calls: u32,
}

impl Av1CodestreamDecoder for Counting {
    fn supports(&mut self, _config: &Av1Config) -> bool {
        true
    }

    fn decode_still(
        &mut self,
        _c: &Av1Config,
        _p: &[u8],
        _limits: DecodeLimits,
    ) -> Result<DecodedFrame> {
        self.calls += 1;
        common::decoded_frame(1, 1, 8, ChromaSubsampling::Cs400, vec![0], vec![], vec![])
    }
}

#[test]
fn a_nested_grid_of_reused_references_is_refused_at_the_default_decode_cap() {
    // The issue's amplifier: an outer 255x255 grid whose every tile is one inner 255x255 grid,
    // whose every tile is one 1x1 coded item, cropped to 1x1 — 65025² leaf decodes from a file of
    // a few hundred kilobytes, every image within the default size caps. (255x255 rather than
    // 256x256: an `iref` entry holds at most 65535 references.) The default cap stops it after
    // exactly 131072 decodes, two full inner grids and part of a third.
    let refs = |id| vec![id; 255 * 255];
    let bytes = file(
        1,
        vec![
            grid_item(1, 255, 255, 1, 1, &refs(2)),
            grid_item(2, 255, 255, 1, 1, &refs(3)).with_hidden(true),
            coded_item(3, 0, 8, 0, 1, 1, vec![]).with_hidden(true),
        ],
    );
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    let mut decoder = Counting::default();
    assert_eq!(
        limit_refusal(image.planar(1, &mut decoder)),
        DECODED_REFUSAL
    );
    assert_eq!(decoder.calls, 2 * 256 * 256);
}

/// A 1x2 grid (id 1) over the given tile ids, with distinct 2x2 tiles 2 and 3.
fn two_tile_grid(tiles: &[u32]) -> HeifImage {
    let bytes = file(
        1,
        vec![
            grid_item(1, 1, 2, 4, 2, tiles),
            mono_tile(2, 10),
            mono_tile(3, 40),
        ],
    );
    AvifContainer::parse(&bytes).unwrap().image().clone()
}

#[test]
fn the_decode_cap_admits_exactly_its_count_of_decoder_calls() {
    let image = two_tile_grid(&[2, 3]);
    let frame = image
        .planar_with_options(1, &mut Mock::default(), work_caps(2, 1))
        .unwrap();
    assert_eq!((frame.width(), frame.height()), (4, 2));
    let mut mock = Mock::default();
    assert_eq!(
        limit_refusal(image.planar_with_options(1, &mut mock, work_caps(1, 1))),
        DECODED_REFUSAL
    );
    assert_eq!(mock.calls.len(), 1);
}

#[test]
fn a_repeated_tile_reference_is_charged_once_per_use() {
    // Tiles [2, 2]: one distinct coded item, two decodes.
    let image = two_tile_grid(&[2, 2]);
    assert_eq!(
        limit_refusal(image.planar_with_options(1, &mut Mock::default(), work_caps(1, 1))),
        DECODED_REFUSAL
    );
}

#[test]
fn an_alpha_auxiliary_draws_on_its_masters_decode_cap() {
    let master = coded_item(1, 3, 8, 33, 2, 2, vec![colr(0, true)]);
    let bytes = file(1, vec![master, alpha_aux(2, 1, 77, 2, 2)]);
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    let mut mock = Mock::default();
    assert_eq!(
        limit_refusal(image.rgba8_with_options(1, &mut mock, work_caps(1, 0))),
        DECODED_REFUSAL
    );
    assert_eq!(mock.calls.len(), 1);
    assert!(
        image
            .rgba8_with_options(1, &mut Mock::default(), work_caps(2, 0))
            .is_ok()
    );
}

#[test]
fn a_grid_evaluation_is_charged_to_the_derived_cap_before_any_tile_is_decoded() {
    let image = two_tile_grid(&[2, 3]);
    assert_eq!(
        limit_refusal(image.planar_with_options(1, &mut NeverCalled, work_caps(2, 0))),
        DERIVED_REFUSAL
    );
}

#[test]
fn an_iden_evaluation_is_charged_to_the_derived_cap_before_its_source_is_decoded() {
    let source = coded_item(2, 3, 8, 30, 4, 2, vec![]).with_hidden(true);
    let iden = base_item(1, *b"iden").with_references(vec![dimg(&[2])]);
    let bytes = file(1, vec![iden, source]);
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    assert_eq!(
        limit_refusal(image.planar_with_options(1, &mut NeverCalled, work_caps(1, 0))),
        DERIVED_REFUSAL
    );
    assert!(
        image
            .planar_with_options(1, &mut Mock::default(), work_caps(1, 1))
            .is_ok()
    );
}

#[test]
fn an_overlay_evaluation_is_charged_to_the_derived_cap_before_its_canvas_is_built() {
    let bytes = overlay_file(4, 3);
    let image = AvifContainer::parse(&bytes).unwrap().image().clone();
    assert_eq!(
        limit_refusal(image.rgba16_with_options(1, &mut NeverCalled, work_caps(1, 0))),
        DERIVED_REFUSAL
    );
    assert!(
        image
            .rgba16_with_options(1, &mut Mock::default(), work_caps(1, 1))
            .is_ok()
    );
}

// ---- presentation switches against libavif ----------------------------------------------------

/// A 21 × 13 RGBA source with every alpha from transparent to opaque and colour independent of it.
fn switch_source() -> (Vec<u8>, gamut_core::Dimensions) {
    let (w, h) = (21u32, 13u32);
    let px = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                ((x * 11 + y * 5) & 0xff) as u8,
                ((x * x + y * 3) & 0xff) as u8,
                ((x ^ (y * 7)) & 0xff) as u8,
                ((i * 37) % 256) as u8,
            ]
        })
        .collect();
    (px, gamut_core::Dimensions::new(w, h).unwrap())
}

/// The file `encoder` writes for [`switch_source`].
fn encode_switch_source(encoder: gamut_avif::AvifEncoder) -> Vec<u8> {
    use gamut_core::{EncodeImage, ImageRef};
    let (px, dims) = switch_source();
    encoder
        .encode_to_vec(ImageRef::<Rgba8>::new(&px, dims).unwrap())
        .unwrap()
}

/// The largest per-sample difference between `ours` and libavif's default RGBA8 presentation of
/// `avif` (`alphaPremultiplied = false`, `depth = 8`, bilinear chroma), checking the sizes agree.
fn max_diff_from_libavif(ours: &ImageBuf<Rgba8>, avif: &[u8]) -> u8 {
    let (w, h, oracle) = libavif_oracle::decode_rgba_default_upsampling(avif).unwrap();
    assert_eq!((ours.width(), ours.height()), (w, h));
    ours.as_samples()
        .iter()
        .zip(&oracle)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap()
}

#[test]
fn a_prem_file_decodes_to_libavifs_unpremultiplied_rgba() {
    // Lossless, so both readers un-premultiply the same coded colour and only the division's
    // rounding can differ: libavif's `f32` quotient against the exact integer one.
    let avif = encode_switch_source(
        gamut_avif::AvifEncoder::new().with_alpha_mode(gamut_avif::AlphaMode::PremultiplyOnEncode),
    );
    let decoder = AvifDecoder::new().with_backend(common::Dav1dDecoder);
    let ours: ImageBuf<Rgba8> = decoder.decode_image(&avif).unwrap();
    assert!(max_diff_from_libavif(&ours, &avif) <= 1);
    // Kept premultiplied, no colour exceeds its alpha, and the output is not libavif's.
    let kept: ImageBuf<Rgba8> = decoder
        .with_unpremultiply(false)
        .decode_image(&avif)
        .unwrap();
    assert!(
        kept.as_samples()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[..3].iter().all(|&c| c <= px[3]))
    );
    assert!(max_diff_from_libavif(&kept, &avif) > 1);
}

#[test]
fn a_10_bit_file_reaches_rgba8_only_when_narrowing_and_then_matches_libavif_depth_8() {
    let avif = encode_switch_source(
        gamut_avif::AvifEncoder::new().with_bit_depth(gamut_color::BitDepth::Ten),
    );
    let decoder = AvifDecoder::new().with_backend(common::Dav1dDecoder);
    let refused: Result<ImageBuf<Rgba8>> = decoder.decode_image(&avif);
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::Unsupported);
    let narrowed: ImageBuf<Rgba8> = decoder
        .with_narrow_to_8bit(true)
        .decode_image(&avif)
        .unwrap();
    // libavif scales through `f32` and gamut through the 10-bit integer result: one code value.
    assert!(max_diff_from_libavif(&narrowed, &avif) <= 1);
}

#[test]
fn ignoring_transformations_presents_the_coded_orientation() {
    // A 4 × 2 coded item rotated a quarter turn presents 2 × 4, and 4 × 2 when told to ignore it.
    let item = coded_item(1, 3, 8, 33, 4, 2, vec![colr(0, true)]);
    let mut properties = item.properties.clone();
    properties.push(Property::new(false, PropertyKind::Rotation(1)));
    let bytes = file(1, vec![item.with_properties(properties)]);
    let decoder = AvifDecoder::new().with_backend(Mock::default());
    let rotated: ImageBuf<Rgba8> = decoder.decode_image(&bytes).unwrap();
    assert_eq!((rotated.width(), rotated.height()), (2, 4));
    let ignoring = decoder.with_ignore_transformations(true);
    let as_coded: ImageBuf<Rgba8> = ignoring.decode_image(&bytes).unwrap();
    assert_eq!((as_coded.width(), as_coded.height()), (4, 2));
    let as_coded16: ImageBuf<Rgba16> = ignoring.decode_image(&bytes).unwrap();
    assert_eq!((as_coded16.width(), as_coded16.height()), (4, 2));
}

#[test]
fn the_decoders_derived_item_cap_refuses_a_grid() {
    let bytes = file(
        1,
        vec![
            grid_item(1, 1, 2, 4, 2, &[2, 3]),
            mono_tile(2, 10),
            mono_tile(3, 40),
        ],
    );
    let decoder = AvifDecoder::new().with_backend(Mock::default());
    let capped = |derived| {
        decoder
            .clone()
            .with_item_limits(2, derived)
            .decode_planar(&bytes)
    };
    assert!(capped(1).is_ok());
    assert_eq!(limit_refusal(capped(0)), DERIVED_REFUSAL);
}
