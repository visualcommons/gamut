//! Pins the composition the C seam (issue #280 → #242) depends on: one long-lived
//! [`ForeignDecoder`] — pushed once, `destroy` deferred to its drop — lent to an
//! [`AbiHevcDecoder`] via `gamut-codec-abi`'s `&mut D: Decoder` blanket impl. The adapter sizes
//! each picture from its own SPS (issue #1086), so one adapter serves pictures of any size.
//! It also pins that the colour a backend writes into the descriptor reaches the frame and the
//! RGBA presentation of an item without `colr` (issue #1248).

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};

use common::{clean_file, hvcc, hvcc_bytes, sps_nal};
use gamut_codec_abi::bridge::ForeignDecoder;
use gamut_codec_abi::{ABI_VERSION, Decoder, DecoderVTable, ImageDesc, Status, StreamConfig};
use gamut_core::{Cicp, DecodeImage, DecodeLimits, ImageBuf, Rgba8};
use gamut_heic::{AbiHevcDecoder, HEVC_CODEC_ID, HeifDecoder, HevcCodestreamDecoder, HevcConfig};
use gamut_isobmff::{ColourInformation, Item, Property, PropertyKind};

/// A monochrome 8-bit `hvcC` whose one SPS (NAL unit type 33) states a `width` × `height`
/// picture.
fn hvcc_mono_8bit(width: u32, height: u32) -> HevcConfig {
    HevcConfig::parse(&hvcc_bytes(&[(33, &sps_nal(0, (width, height), None))]))
        .expect("minimal hvcC parses")
}

unsafe extern "C" fn supports_shim(
    _ctx: *mut core::ffi::c_void,
    cfg: *const StreamConfig,
) -> Status {
    // SAFETY: the host passes a valid StreamConfig for the duration of the call.
    if unsafe { (*cfg).codec_id } == HEVC_CODEC_ID {
        Status::OK
    } else {
        Status::UNSUPPORTED
    }
}

/// Writes the stream's width into the first luma sample, proving the backend saw the picture's
/// own dimensions.
unsafe extern "C" fn decode_shim(
    _ctx: *mut core::ffi::c_void,
    cfg: *const StreamConfig,
    _codestream: *const u8,
    _codestream_len: usize,
    out: *mut ImageDesc,
) -> Status {
    // SAFETY: the adapter allocated plane 0 as `width * height` u16 samples and both
    // descriptors are valid for the duration of the call.
    unsafe {
        *(*out).planes[0].cast::<u16>() = (*cfg).width as u16;
    }
    Status::OK
}

unsafe extern "C" fn destroy_shim(ctx: *mut core::ffi::c_void) {
    // SAFETY: `ctx` is the test's AtomicUsize destroy counter, which outlives the backend.
    unsafe { &*ctx.cast_const().cast::<AtomicUsize>() }.fetch_add(1, Ordering::SeqCst);
}

const VTABLE: DecoderVTable = DecoderVTable {
    abi_version: ABI_VERSION,
    supports: Some(supports_shim),
    decode: Some(decode_shim),
    destroy: Some(destroy_shim),
};

#[test]
fn one_borrowing_adapter_sees_each_pictures_own_dimensions() {
    let destroyed = AtomicUsize::new(0);
    let ctx = std::ptr::from_ref(&destroyed).cast_mut().cast();

    // SAFETY: VTABLE is valid for the program lifetime and ctx outlives the backend.
    let mut foreign = unsafe { ForeignDecoder::new(&VTABLE, ctx) }.expect("current ABI_VERSION");
    let mut adapter = AbiHevcDecoder::new(&mut foreign);

    // Two pictures of different sizes go through the one adapter. Each must carry its own SPS
    // size through to the backend, or a file whose items differ in size would decode every item
    // at the first one's dimensions.
    for (width, height) in [(4u32, 2u32), (8, 3)] {
        let config = hvcc_mono_8bit(width, height);
        assert!(adapter.supports(&config));
        let frame = adapter
            .decode_still(&config, &[], DecodeLimits::default())
            .expect("stub decodes");
        assert_eq!((frame.width(), frame.height()), (width, height));
        assert_eq!(frame.y().len(), (width * height) as usize);
        assert_eq!(
            frame.y()[0],
            width as u16,
            "backend saw this picture's width"
        );
    }
}

#[test]
fn the_adapter_borrows_the_backend_rather_than_owning_it() {
    let destroyed = AtomicUsize::new(0);
    let ctx = std::ptr::from_ref(&destroyed).cast_mut().cast();

    // SAFETY: VTABLE is valid for the program lifetime and ctx outlives the backend.
    let mut foreign = unsafe { ForeignDecoder::new(&VTABLE, ctx) }.expect("current ABI_VERSION");

    for (width, height) in [(4u32, 2u32), (8, 3)] {
        let mut adapter = AbiHevcDecoder::new(&mut foreign);
        adapter
            .decode_still(&hvcc_mono_8bit(width, height), &[], DecodeLimits::default())
            .expect("stub decodes");
    }

    // An adapter that took ownership would tear the shared backend down when the first was
    // dropped, and the second would be decoding through a destroyed context.
    assert_eq!(
        destroyed.load(Ordering::SeqCst),
        0,
        "no adapter ran destroy"
    );

    drop(foreign);
    assert_eq!(
        destroyed.load(Ordering::SeqCst),
        1,
        "the owner destroys exactly once"
    );
}

/// BT.709 primaries, transfer and matrix at full range: the VUI a reporting backend decoded.
const BT709_FULL: Cicp = Cicp {
    color_primaries: 1,
    transfer_characteristics: 1,
    matrix_coefficients: 1,
    full_range: true,
};

/// A pure-Rust backend that leaves the adapter's zeroed planes as they are and, when `reports`
/// is set, writes that colour into the descriptor's CICP group — the VUI a real backend decoded.
struct Reporting {
    reports: Option<Cicp>,
}

impl Decoder for Reporting {
    fn supports(&mut self, cfg: &StreamConfig) -> bool {
        cfg.codec_id == HEVC_CODEC_ID
    }

    fn decode(&mut self, _cfg: &StreamConfig, _codestream: &[u8], out: &mut ImageDesc) -> Status {
        if let Some(c) = self.reports {
            *out = out.with_cicp(
                c.color_primaries,
                c.transfer_characteristics,
                c.matrix_coefficients,
                c.full_range,
            );
        }
        Status::OK
    }
}

/// A 4:2:0 8-bit `hvcC` whose one SPS states a 2 × 2 picture.
fn hvcc_420_2x2() -> Vec<u8> {
    let mut raw = hvcc_bytes(&[(33, &sps_nal(1, (2, 2), None))]);
    raw[16] = 0xFD; // chroma_format_idc 1 (4:2:0)
    raw
}

/// A one-item HEIC file whose `hvc1` item carries `colour` as its `colr`, if any.
fn heic_file(colour: Option<Cicp>) -> Vec<u8> {
    let mut properties = vec![hvcc(hvcc_420_2x2())];
    if let Some(cicp) = colour {
        properties.push(Property::new(
            false,
            PropertyKind::Colour(ColourInformation::Nclx(cicp)),
        ));
    }
    // One IDR_W_RADL NAL unit behind a four-byte length prefix.
    let item = Item::new(1, *b"hvc1")
        .with_properties(properties)
        .with_payload(vec![0, 0, 0, 3, 0x26, 0x01, 0xDD]);
    clean_file(1, vec![item])
}

/// The primary of `file` on the RGBA8 surface through an adapter over a backend reporting
/// `reports`.
fn present(file: &[u8], reports: Option<Cicp>) -> Vec<u8> {
    let decoder = HeifDecoder::new().with_backend(AbiHevcDecoder::new(Reporting { reports }));
    let image: ImageBuf<Rgba8> = decoder.decode_image(file).expect("stub decodes");
    image.as_samples().to_vec()
}

#[test]
fn the_adapter_carries_the_colour_the_backend_wrote_into_the_frame() {
    let config = HevcConfig::parse(&hvcc_420_2x2()).expect("hvcC parses");
    let payload = [0, 0, 0, 3, 0x26, 0x01, 0xDD];
    let reported = AbiHevcDecoder::new(Reporting {
        reports: Some(BT709_FULL),
    })
    .decode_still(&config, &payload, DecodeLimits::default())
    .expect("stub decodes");
    assert_eq!(reported.colour(), Some(BT709_FULL));
    // A backend that writes nothing leaves the seed: the HEVC VUI defaults.
    let silent = AbiHevcDecoder::new(Reporting { reports: None })
        .decode_still(&config, &payload, DecodeLimits::default())
        .expect("stub decodes");
    let (primaries, transfer, matrix, full_range) = ImageDesc::UNSIGNALLED;
    assert_eq!(
        silent.colour(),
        Some(Cicp {
            color_primaries: primaries,
            transfer_characteristics: transfer,
            matrix_coefficients: matrix,
            full_range,
        })
    );
}

#[test]
fn an_item_without_colr_presents_with_the_colour_the_backend_reported() {
    // The reported BT.709 full range presents exactly as an `nclx` colr declaring it would ...
    let reported = present(&heic_file(None), Some(BT709_FULL));
    assert_eq!(reported, present(&heic_file(Some(BT709_FULL)), None));
    // ... and not as the BT.601-limited default an unreporting backend's item presents with.
    assert_ne!(reported, present(&heic_file(None), None));
}
