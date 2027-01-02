//! [`AbiAv1Decoder`]: what the adapter hands a `gamut-codec-abi` decoder, what it makes of the
//! planes and status that come back, and which outcomes the decoder's registry falls through on.
//!
//! Here rather than beside the adapter because a backend reads and writes through the
//! descriptors' raw pointers, and the crate forbids `unsafe`. dav1d (the `dav1d-oracle`
//! dev-dependency) stands in for the C decoder the adapter exists to host.

use gamut_avif::{
    AV1_CODEC_ID, AbiAv1Decoder, Av1CodestreamDecoder, Av1Config, AvifContainer, AvifDecoder,
    AvifEncoder, ChromaSubsampling, DecodeLimits,
};
use gamut_codec_abi::pixel_format::{I420, I422, I444, Y800};
use gamut_codec_abi::{Decoder, ImageDesc, Status, StreamConfig};
use gamut_color::BitDepth;
use gamut_core::{
    DecodeImage, Dimensions, EncodeImage, ErrorKind, Gray8, ImageBuf, ImageRef, Rgb8, Rgba8,
};

/// An odd size, so the chroma planes' ceiling division is observable.
const W: u32 = 5;
const H: u32 = 3;

fn dims() -> Dimensions {
    Dimensions::new(W, H).unwrap()
}

fn rgb() -> Vec<u8> {
    (0..W * H * 3).map(|i| (i * 17 + 5) as u8).collect()
}

fn encode_rgb(encoder: &AvifEncoder) -> Vec<u8> {
    encoder
        .encode_to_vec(ImageRef::<Rgb8>::new(&rgb(), dims()).unwrap())
        .unwrap()
}

fn encode_gray(encoder: &AvifEncoder) -> Vec<u8> {
    let gray: Vec<u8> = (0..W * H).map(|i| (i * 13 + 3) as u8).collect();
    encoder
        .encode_to_vec(ImageRef::<Gray8>::new(&gray, dims()).unwrap())
        .unwrap()
}

/// The primary item's `av1C` and payload.
fn coded(avif: &[u8]) -> (Av1Config, Vec<u8>) {
    let container = AvifContainer::parse(avif).unwrap();
    let primary = container.image().primary_item();
    let config = container.av1_config(primary.id()).unwrap();
    (config, primary.as_isobmff_item().payload.to_vec())
}

/// How [`Probe`] finishes a decode it accepted.
#[derive(Clone, Copy)]
enum Outcome {
    /// Decodes the codestream it was handed with dav1d, into the planes it was handed.
    Dav1d,
    /// Reports this status without touching a plane.
    Status(Status),
}

/// The fields of a [`StreamConfig`]: codec id, width, height, bit depth and the `extradata` bytes.
type Stream = (u32, u32, u32, u32, Vec<u8>);
/// The fields of an [`ImageDesc`]: pixel format, width, height, bit depth, plane count, strides.
type Image = (u32, u32, u32, u32, u32, [usize; 4]);

/// A `gamut-codec-abi` decoder that records the descriptors it is handed.
struct Probe {
    supports: bool,
    outcome: Outcome,
    supported: Vec<Stream>,
    decoded: Vec<(Stream, Image, Vec<u8>)>,
    /// `(primaries, transfer, matrix, full_range)` of the last descriptor.
    cicp: Option<(u16, u16, u16, bool)>,
}

impl Probe {
    fn new(outcome: Outcome) -> Self {
        Self {
            supports: true,
            outcome,
            supported: Vec::new(),
            decoded: Vec::new(),
            cicp: None,
        }
    }

    fn declining() -> Self {
        Self {
            supports: false,
            ..Self::new(Outcome::Status(Status(7)))
        }
    }

    fn stream(cfg: &StreamConfig) -> Stream {
        assert!(cfg.is_abi_current());
        // SAFETY: the adapter keeps `extradata` alive for the call.
        let extradata = unsafe { cfg.extradata() }.to_vec();
        (
            cfg.codec_id,
            cfg.width,
            cfg.height,
            cfg.bit_depth,
            extradata,
        )
    }
}

impl Decoder for Probe {
    fn supports(&mut self, cfg: &StreamConfig) -> bool {
        self.supported.push(Self::stream(cfg));
        self.supports
    }

    fn decode(&mut self, cfg: &StreamConfig, codestream: &[u8], out: &mut ImageDesc) -> Status {
        assert!(out.is_abi_current() && out.has_cicp());
        self.cicp = Some((
            out.color_primaries,
            out.transfer_characteristics,
            out.matrix_coefficients,
            out.is_full_range(),
        ));
        let image = (
            out.pixel_format,
            out.width,
            out.height,
            out.bit_depth,
            out.plane_count,
            out.strides,
        );
        self.decoded
            .push((Self::stream(cfg), image, codestream.to_vec()));
        match self.outcome {
            Outcome::Status(status) => status,
            Outcome::Dav1d => {
                let picture = dav1d_oracle::decode_obu(codestream).expect("dav1d decodes");
                for (plane, samples) in picture.planes[..out.plane_count as usize]
                    .iter()
                    .enumerate()
                {
                    let rows = match (plane, out.pixel_format) {
                        (1.., I420) => out.height.div_ceil(2),
                        _ => out.height,
                    };
                    assert_eq!(samples.len() * 2, out.strides[plane] * rows as usize);
                    // SAFETY: the adapter allocated `rows` contiguous rows of `strides[plane]`
                    // bytes at this pointer, and the copy is exactly that long.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            samples.as_ptr(),
                            out.planes[plane].cast::<u16>(),
                            samples.len(),
                        );
                    }
                }
                Status::OK
            }
        }
    }
}

#[test]
fn an_accepted_job_is_described_by_its_sequence_header_and_decodes_to_the_codecs_planes() {
    let lossy = || AvifEncoder::lossy(80);
    for (label, avif, format, depth, planes, strides) in [
        ("4:2:0", encode_rgb(&lossy()), I420, 8, 3, [10, 6, 6, 0]),
        (
            "4:2:2 at 12 bits",
            encode_rgb(
                &lossy()
                    .with_chroma(ChromaSubsampling::Cs422)
                    .with_bit_depth(BitDepth::Twelve),
            ),
            I422,
            12,
            3,
            [10, 6, 6, 0],
        ),
        (
            "4:4:4 at 10 bits",
            encode_rgb(&AvifEncoder::lossless().with_bit_depth(BitDepth::Ten)),
            I444,
            10,
            3,
            [10, 10, 10, 0],
        ),
        (
            "monochrome",
            encode_gray(&lossy()),
            Y800,
            8,
            1,
            [10, 0, 0, 0],
        ),
    ] {
        let (config, payload) = coded(&avif);
        let mut adapter = AbiAv1Decoder::new(Probe::new(Outcome::Dav1d));
        let frame = adapter
            .decode_still(&config, &payload, DecodeLimits::default())
            .unwrap_or_else(|e| panic!("{label}: {e}"));

        let [(stream, image, codestream)] = &adapter.get_ref().decoded[..] else {
            panic!("{label}: one decode");
        };
        assert_eq!(
            (stream.0, stream.1, stream.2, stream.3),
            (AV1_CODEC_ID, W, H, depth),
            "{label}"
        );
        assert_eq!(
            Av1Config::parse(&stream.4).unwrap(),
            config,
            "{label}: the extradata is the av1C record"
        );
        assert_eq!(*image, (format, W, H, depth, planes, strides), "{label}");
        let mut unit = Vec::new();
        config.full_stream(&payload, &mut unit).unwrap();
        assert_eq!(*codestream, unit, "{label}");

        let software = AvifDecoder::new().decode_planar(&avif).unwrap();
        assert_eq!(
            (frame.width(), frame.height(), frame.bit_depth()),
            (W, H, depth as u8),
            "{label}"
        );
        assert_eq!(frame.chroma(), software.chroma(), "{label}");
        assert_eq!(
            (frame.y(), frame.cb(), frame.cr()),
            (software.y(), software.cb(), software.cr()),
            "{label}"
        );
    }
}

#[test]
fn the_descriptor_carries_the_sequence_headers_colour() {
    for (avif, cicp) in [
        // BT.709 primaries, sRGB transfer, BT.709 matrix, full range.
        (encode_rgb(&AvifEncoder::lossy(80)), (1, 13, 1, true)),
        (encode_rgb(&AvifEncoder::lossless()), (1, 13, 0, true)),
    ] {
        let (config, payload) = coded(&avif);
        let mut adapter = AbiAv1Decoder::new(Probe::new(Outcome::Dav1d));
        adapter
            .decode_still(&config, &payload, DecodeLimits::default())
            .unwrap();
        assert_eq!(adapter.get_ref().cicp, Some(cicp));
    }
}

#[test]
fn a_record_that_contradicts_its_payload_does_not_shape_the_planes() {
    let (_, payload) = coded(&encode_rgb(&AvifEncoder::lossless()));
    // Main profile, 10-bit, 4:2:0, over an 8-bit 4:4:4 stream.
    let lying = Av1Config::parse(&[0x81, 0x00, 0x4C, 0x00]).unwrap();
    let mut adapter = AbiAv1Decoder::new(Probe::new(Outcome::Dav1d));
    let frame = adapter
        .decode_still(&lying, &payload, DecodeLimits::default())
        .unwrap();
    assert_eq!(
        (frame.bit_depth(), frame.chroma()),
        (8, ChromaSubsampling::Cs444)
    );
    assert_eq!(frame.cb().len(), (W * H) as usize);
    assert_eq!(adapter.get_ref().decoded[0].1.0, I444);
}

#[test]
fn supports_is_asked_with_what_the_record_says() {
    let (bare, payload) = coded(&encode_rgb(&AvifEncoder::lossless()));
    let mut record = vec![0x81, 0x20, 0x40, 0x13];
    let mut adapter = AbiAv1Decoder::new(Probe::new(Outcome::Dav1d));

    // No sequence header in the record, so no size to state.
    assert!(adapter.supports(&bare));
    // A record with one, and an initial_presentation_delay, which come back byte for byte. The
    // payload opens with a temporal delimiter (2 bytes) and then the sized sequence header.
    let first = payload
        .windows(1)
        .position(|b| b[0] == 0x0A)
        .expect("a sequence header");
    let length = usize::from(payload[first + 1]);
    record.extend_from_slice(&payload[first..first + 2 + length]);
    assert!(adapter.supports(&Av1Config::parse(&record).unwrap()));

    let [without, with] = &adapter.get_ref().supported[..] else {
        panic!("asked twice");
    };
    assert_eq!(
        (without.0, without.1, without.2, without.3),
        (AV1_CODEC_ID, 0, 0, 8)
    );
    assert_eq!(*with, (AV1_CODEC_ID, W, H, 10, record));

    assert!(!AbiAv1Decoder::new(Probe::declining()).supports(&bare));
}

#[test]
fn a_pushed_backend_decodes_the_file_through_the_avif_decoder() {
    let avif = encode_rgb(&AvifEncoder::lossless());
    // Every plane is dav1d's, and lossless, so the pixels are the source's.
    let decoder = AvifDecoder::new().with_backend(AbiAv1Decoder::new(Probe::new(Outcome::Dav1d)));
    let decoded: ImageBuf<Rgb8> = decoder.decode_image(&avif).unwrap();
    assert_eq!(decoded.as_samples(), rgb());
}

#[test]
fn a_backend_that_declines_falls_through_to_the_next_and_then_the_built_in_decoder() {
    let avif = encode_rgb(&AvifEncoder::lossless());
    let decoder = AvifDecoder::new().with_backend(AbiAv1Decoder::new(Probe::declining()));
    let decoded: ImageBuf<Rgba8> = decoder.decode_image(&avif).unwrap();
    assert_eq!(decoded.as_samples()[..3], rgb()[..3]);

    // A later backend is consulted before the built-in one: its failure is what comes back.
    let decoder = decoder.with_backend(AbiAv1Decoder::new(Probe::new(Outcome::Status(Status(7)))));
    assert_eq!(
        decoder.decode_planar(&avif).unwrap_err().detail(),
        Some("codec-abi status 7")
    );
}

#[test]
fn a_status_after_accepting_the_job_is_terminal() {
    let avif = encode_rgb(&AvifEncoder::lossless());
    for (status, kind, message, detail) in [
        (
            Status::UNSUPPORTED,
            ErrorKind::Unsupported,
            "AVIF: AV1 decode backend declined the codestream after accepting it",
            "codec-abi status -1",
        ),
        (
            Status(7),
            ErrorKind::InvalidInput,
            "AVIF: AV1 decode backend failed",
            "codec-abi status 7",
        ),
    ] {
        // A working backend behind it, and the built-in decoder behind that, are not consulted.
        let error = AvifDecoder::new()
            .with_backend(AbiAv1Decoder::new(Probe::new(Outcome::Status(status))))
            .with_backend(AbiAv1Decoder::new(Probe::new(Outcome::Dav1d)))
            .decode_planar(&avif)
            .unwrap_err();
        assert_eq!(error.kind(), kind);
        assert_eq!(error.static_message(), Some(message));
        assert_eq!(error.detail(), Some(detail));
    }
}

#[test]
fn a_picture_past_the_calls_limits_or_the_adapters_own_never_reaches_the_backend() {
    let (config, payload) = coded(&encode_rgb(&AvifEncoder::lossy(80)));
    let open = DecodeLimits::default();
    // 15 luma and 2 x 6 chroma samples at two bytes each: 54 bytes.
    for (exact, tight) in [
        (open.with_max_width(W), open.with_max_width(W - 1)),
        (open.with_max_image_bytes(54), open.with_max_image_bytes(53)),
    ] {
        for (own, call) in [(tight, exact), (exact, tight)] {
            let mut adapter = AbiAv1Decoder::new(Probe::new(Outcome::Dav1d)).with_limits(own);
            let error = adapter.decode_still(&config, &payload, call).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            assert!(adapter.get_ref().decoded.is_empty());
        }
        AbiAv1Decoder::new(Probe::new(Outcome::Dav1d))
            .with_limits(exact)
            .decode_still(&config, &payload, exact)
            .expect("exactly at the limits");
    }
}

#[test]
fn the_wrapped_decoder_stays_reachable() {
    let mut adapter = AbiAv1Decoder::new(Probe::declining());
    adapter.get_mut().supports = true;
    assert!(adapter.get_ref().supports);
    assert!(adapter.into_inner().supports);
}
