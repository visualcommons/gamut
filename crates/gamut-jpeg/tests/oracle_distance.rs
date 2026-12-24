//! jpegli's distance quality control (issues #1243 and #1252), against its two oracles: the DQT
//! tables `JpegEncoder::with_jpegli` writes equal the tables `jpegli_set_distance` builds at the
//! same distance — under jpegli's standard-table mode and each input transfer function too
//! (`tooling/jpegli-oracle`) — and libjpeg-turbo decodes every such stream exactly as gamut's own
//! decoder does (`tooling/libjpeg-oracle`). Under jpegli's adaptive quantization (issue #1307) the
//! quantized coefficients themselves equal the ones jpegli codes for the same frame.

use gamut_core::{DecodeImage, Dimensions, EncodeImage, Gray8, ImageBuf, ImageRef, Rgb8};
use gamut_jpeg::{
    ChromaSubsampling, JpegColorMode, JpegDecoder, JpegEncoder, JpegliConfig, Process,
    ProgressiveScript, TransferCharacteristics, jpegli_quality_to_distance,
};
use jpegli_oracle::{TableOptions, TableSpace};

/// A smooth RGB gradient with a little texture (so every table entry is exercised by real AC).
fn rgb_source(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            out.push(((x * 255) / w.max(1)) as u8);
            out.push(((y * 255) / h.max(1)) as u8);
            out.push(((x * 7 + y * 13) % 256) as u8);
        }
    }
    out
}

/// The frame a gamut encode builds, with the jpegli oracle query that describes the same frame.
#[derive(Debug, Clone, Copy)]
enum Frame {
    Gray,
    Ycbcr(ChromaSubsampling),
    Xyb(ChromaSubsampling),
}

/// Every frame layout `with_jpegli` serves.
const FRAMES: [Frame; 7] = [
    Frame::Gray,
    Frame::Ycbcr(ChromaSubsampling::Cs444),
    Frame::Ycbcr(ChromaSubsampling::Cs422),
    Frame::Ycbcr(ChromaSubsampling::Cs420),
    Frame::Ycbcr(ChromaSubsampling::Cs440),
    Frame::Xyb(ChromaSubsampling::Cs420),
    Frame::Xyb(ChromaSubsampling::Cs444),
];

/// Y's (XYB: X's and Y's) sampling factors for `s`.
fn factors(s: ChromaSubsampling) -> (u8, u8) {
    match s {
        ChromaSubsampling::Cs444 => (1, 1),
        ChromaSubsampling::Cs422 => (2, 1),
        ChromaSubsampling::Cs420 => (2, 2),
        ChromaSubsampling::Cs440 => (1, 2),
        other => panic!("not a JPEG layout: {other:?}"),
    }
}

/// jpegli's quality control at `distance`, every setting at its default.
fn at(distance: f32) -> JpegliConfig {
    JpegliConfig::new(distance).unwrap()
}

/// gamut's encode of a `w × h` source as `frame` at `distance` under `process`.
fn encode(frame: Frame, distance: f32, process: Process, w: u32, h: u32) -> Vec<u8> {
    let enc = JpegEncoder::new()
        .with_jpegli(at(distance))
        .with_process(process);
    encode_with(enc, frame, w, h)
}

/// `enc`'s encode of a `w × h` source as `frame`.
fn encode_with(enc: JpegEncoder, frame: Frame, w: u32, h: u32) -> Vec<u8> {
    let dims = Dimensions::new(w, h).unwrap();
    let mut out = Vec::new();
    match frame {
        Frame::Gray => {
            let rgb = rgb_source(w, h);
            let gray: Vec<u8> = rgb
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[0] / 2 + p[2] / 2)
                .collect();
            enc.encode_image(ImageRef::<Gray8>::new(&gray, dims).unwrap(), &mut out)
        }
        Frame::Ycbcr(s) | Frame::Xyb(s) => {
            let mode = if matches!(frame, Frame::Xyb(_)) {
                JpegColorMode::Xyb
            } else {
                JpegColorMode::Ycbcr
            };
            let rgb = rgb_source(w, h);
            enc.with_subsampling(s)
                .with_color_mode(mode)
                .encode_image(ImageRef::<Rgb8>::new(&rgb, dims).unwrap(), &mut out)
        }
    }
    .expect("gamut encode");
    out
}

/// Each frame component's `(Tq, natural-order table)`, read from the stream's DQT and SOF
/// segments. Every table must be 8-bit (`Pq = 0`), as jpegli's `force_baseline` tables are.
fn component_tables(jpeg: &[u8]) -> Vec<(u8, [u16; 64])> {
    // T.81 Figure A.6: zig-zag index → natural index.
    const ZIGZAG: [usize; 64] = [
        0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27,
        20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51,
        58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ];
    let mut tables = [None; 4];
    let mut tqs = Vec::new();
    let mut pos = 2; // past SOI
    while jpeg[pos + 1] != 0xDA {
        let len = usize::from(u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]));
        let payload = &jpeg[pos + 4..pos + 2 + len];
        match jpeg[pos + 1] {
            0xDB => {
                for t in payload.as_chunks::<65>().0 {
                    assert_eq!(t[0] >> 4, 0, "an 8-bit table");
                    let mut table = [0u16; 64];
                    for (i, &v) in t[1..].iter().enumerate() {
                        table[ZIGZAG[i]] = u16::from(v);
                    }
                    tables[usize::from(t[0] & 0x0F)] = Some(table);
                }
            }
            // SOF0, SOF1, SOF2.
            0xC0..=0xC2 => {
                tqs = (0..usize::from(payload[5]))
                    .map(|i| payload[8 + i * 3])
                    .collect();
            }
            _ => {}
        }
        pos += 2 + len;
    }
    tqs.iter()
        .map(|&tq| (tq, tables[usize::from(tq)].expect("table defined")))
        .collect()
}

/// jpegli's `(Tq, table)` per component for `frame` at `distance`.
fn jpegli_tables(frame: Frame, distance: f32) -> Vec<(u8, [u16; 64])> {
    jpegli_tables_with(frame, distance, TableOptions::default())
}

/// jpegli's `(Tq, table)` per component for `frame` at `distance` under `options`.
fn jpegli_tables_with(frame: Frame, distance: f32, options: TableOptions) -> Vec<(u8, [u16; 64])> {
    let (space, sampling) = match frame {
        Frame::Gray => (TableSpace::Gray, (1, 1)),
        Frame::Ycbcr(s) => (TableSpace::Ycbcr, factors(s)),
        Frame::Xyb(s) => (TableSpace::Xyb, factors(s)),
    };
    jpegli_oracle::distance_tables_with(space, sampling, distance, options)
        .expect("jpegli table query")
        .into_iter()
        .map(|c| (c.tq, c.table))
        .collect()
}

#[test]
fn quality_to_distance_is_jpeglis_for_every_quality() {
    for q in 0..=u8::MAX {
        assert_eq!(
            jpegli_quality_to_distance(q).to_bits(),
            jpegli_oracle::quality_to_distance(i32::from(q)).to_bits(),
            "quality {q}"
        );
    }
}

#[test]
fn distance_dqt_tables_equal_jpeglis() {
    // Both sides of every branch of jpegli's scaling: the linear range below 1.5, the knee, the
    // power law, the standard-table branch's piecewise breakpoints (0.1, 4.6, 6.4, 25), and every
    // distance `cjpegli -q` reaches.
    let mut distances = vec![
        0.0, 0.01, 0.05, 0.1, 0.11, 0.3, 0.5, 0.75, 1.0, 1.2, 1.49, 1.5, 1.51, 2.0, 2.5, 3.0, 4.0,
        4.6, 4.61, 5.0, 6.0, 6.4, 6.41, 8.0, 10.0, 12.5, 16.0, 20.0, 24.9, 25.0, 30.0, 60.0,
    ];
    distances.extend((1..=100).map(jpegli_quality_to_distance));
    for frame in FRAMES {
        for &d in &distances {
            let jpeg = encode(frame, d, Process::Baseline, 16, 16);
            assert_eq!(
                component_tables(&jpeg),
                jpegli_tables(frame, d),
                "{frame:?} at distance {d}"
            );
        }
    }
}

/// The distances the option sweeps cover: both sides of the knee and of each piecewise
/// breakpoint of the standard-table scaling, plus a coarse distance that saturates entries.
const OPTION_DISTANCES: [f32; 14] = [
    0.0, 0.1, 0.11, 0.5, 1.0, 1.49, 1.5, 2.0, 4.6, 4.61, 6.4, 6.41, 10.0, 25.0,
];

/// The input transfer functions the option sweeps cover: the two jpegli scales, its default and
/// one other code point it leaves alone.
const TRANSFERS: [TransferCharacteristics; 4] = [
    TransferCharacteristics::Unspecified,
    TransferCharacteristics::Srgb,
    TransferCharacteristics::Pq,
    TransferCharacteristics::Hlg,
];

#[test]
fn standard_table_and_transfer_dqt_tables_equal_jpeglis() {
    // jpegli_use_standard_quant_tables × jpegli_set_cicp_transfer_function, for every frame
    // layout: YCbCr is where both act, and grayscale and XYB must stay on their own tables.
    for frame in FRAMES {
        for standard_tables in [false, true] {
            for transfer in TRANSFERS {
                let options = TableOptions {
                    standard_tables,
                    cicp_transfer: transfer.code_point() as u8,
                };
                for d in OPTION_DISTANCES {
                    let enc = JpegEncoder::new().with_jpegli(
                        at(d)
                            .with_standard_tables(standard_tables)
                            .with_input_transfer(transfer),
                    );
                    assert_eq!(
                        component_tables(&encode_with(enc, frame, 16, 16)),
                        jpegli_tables_with(frame, d, options),
                        "{frame:?} at distance {d}, std {standard_tables}, {transfer:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn libjpeg_turbo_decodes_every_distance_encode_as_gamut_does() {
    let (w, h) = (37u32, 29u32);
    let processes = [
        Process::Baseline,
        Process::Optimized,
        Process::Progressive(ProgressiveScript::Libjpeg),
        Process::Progressive(ProgressiveScript::Mozjpeg),
    ];
    let decoder = JpegDecoder::new();
    for frame in FRAMES {
        for d in [0.0, 1.0, 3.0, 25.0] {
            for process in processes {
                let jpeg = encode(frame, d, process, w, h);
                let theirs = libjpeg_oracle::decode(&jpeg).unwrap_or_else(|e| {
                    panic!("libjpeg-turbo rejected {frame:?} d={d} {process:?}: {e}")
                });
                assert_eq!((theirs.width, theirs.height), (w, h));
                let ours = if let Frame::Gray = frame {
                    let img: ImageBuf<Gray8> = decoder.decode_image(&jpeg).unwrap();
                    img.as_samples().to_vec()
                } else {
                    let img: ImageBuf<Rgb8> = decoder.decode_image(&jpeg).unwrap();
                    img.as_samples().to_vec()
                };
                assert_eq!(
                    theirs.pixels, ours,
                    "{frame:?} d={d} {process:?}: libjpeg-turbo and gamut decode differently"
                );
            }
        }
    }
}

#[test]
fn libjpeg_turbo_decodes_every_standard_table_and_hdr_encode_as_gamut_does() {
    // The options only reach YCbCr tables, so the YCbCr layouts carry the decode check: the
    // two-table standard pair under every process, and PQ's finest tables.
    let (w, h) = (37u32, 29u32);
    let processes = [
        Process::Baseline,
        Process::Optimized,
        Process::Progressive(ProgressiveScript::Libjpeg),
    ];
    let decoder = JpegDecoder::new();
    for frame in &FRAMES[1..5] {
        for (standard_tables, transfer) in [
            (true, TransferCharacteristics::Unspecified),
            (false, TransferCharacteristics::Pq),
            (false, TransferCharacteristics::Hlg),
        ] {
            for d in [0.5, 3.0, 25.0] {
                for process in processes {
                    let enc = JpegEncoder::new()
                        .with_jpegli(
                            at(d)
                                .with_standard_tables(standard_tables)
                                .with_input_transfer(transfer),
                        )
                        .with_process(process);
                    let jpeg = encode_with(enc, *frame, w, h);
                    let theirs = libjpeg_oracle::decode(&jpeg).unwrap_or_else(|e| {
                        panic!("libjpeg-turbo rejected {frame:?} d={d} {process:?}: {e}")
                    });
                    let ours: ImageBuf<Rgb8> = decoder.decode_image(&jpeg).unwrap();
                    assert_eq!(
                        theirs.pixels,
                        ours.as_samples(),
                        "{frame:?} d={d} std {standard_tables} {transfer:?} {process:?}"
                    );
                }
            }
        }
    }
}

/// A textured `w × h` RGB source for the adaptive-quantization checks: smooth gradients beside
/// busy noise, so jpegli's quant field varies from block to block.
fn textured_rgb(w: u32, h: u32) -> Vec<u8> {
    let mut state = 0x2545_f491_u32;
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = if (x / 8 + y / 8) % 2 == 0 {
                state % 64
            } else {
                0
            };
            out.push(((x * 255 / w.max(1) + noise) % 256) as u8);
            out.push(((y * 255 / h.max(1) + noise / 2) % 256) as u8);
            out.push(((x * 3 + y * 5 + noise) % 256) as u8);
        }
    }
    out
}

/// The frames adaptive quantization serves: grayscale and every YCbCr layout (not XYB).
const AQ_FRAMES: [Frame; 5] = [
    Frame::Gray,
    Frame::Ycbcr(ChromaSubsampling::Cs444),
    Frame::Ycbcr(ChromaSubsampling::Cs422),
    Frame::Ycbcr(ChromaSubsampling::Cs420),
    Frame::Ycbcr(ChromaSubsampling::Cs440),
];

/// The fixture sizes: one with partial blocks and partial MCUs in both directions, one whole.
const AQ_SIZES: [(u32, u32); 2] = [(37, 29), (64, 48)];

/// One adaptive-quantization encode by gamut and the same frame by jpegli, as their quantized
/// coefficients: gamut codes the textured fixture as `frame` under `jpegli` (which sets the distance
/// and table options), and jpegli codes it at `distance` under `options`, both with adaptive
/// quantization on.
fn aq_coefficients(
    jpegli: JpegliConfig,
    frame: Frame,
    (distance, options): (f32, TableOptions),
    (w, h): (u32, u32),
) -> [Vec<jpegli_oracle::ComponentCoefficients>; 2] {
    let dims = Dimensions::new(w, h).unwrap();
    let rgb = textured_rgb(w, h);
    let gray: Vec<u8> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p[0] / 2 + p[1] / 2)
        .collect();
    let enc = JpegEncoder::new().with_jpegli(jpegli.with_adaptive_quantization(true));
    let mut ours = Vec::new();
    let (source, sampling) = match frame {
        Frame::Gray => {
            enc.encode_image(ImageRef::<Gray8>::new(&gray, dims).unwrap(), &mut ours)
                .unwrap();
            (jpegli_oracle::DistanceSource::Gray(&gray), (1, 1))
        }
        Frame::Ycbcr(s) => {
            enc.with_subsampling(s)
                .encode_image(ImageRef::<Rgb8>::new(&rgb, dims).unwrap(), &mut ours)
                .unwrap();
            (jpegli_oracle::DistanceSource::Rgb(&rgb), factors(s))
        }
        Frame::Xyb(_) => panic!("XYB has no adaptive quantization"),
    };
    let theirs =
        jpegli_oracle::encode_distance(source, (w, h), sampling, distance, true, options).unwrap();
    [
        jpegli_oracle::read_coefficients(&ours).unwrap(),
        jpegli_oracle::read_coefficients(&theirs).unwrap(),
    ]
}

#[test]
fn adaptive_quantization_coefficients_equal_jpeglis() {
    // Distances on both sides of the zero-bias mix (HQ at 1 and below, LQ from 3) and of the
    // quant field's dampening (the luma table's entry 1 reaching 9, then 65).
    for frame in AQ_FRAMES {
        for d in [0.3, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 12.0, 25.0] {
            for size in AQ_SIZES {
                let [ours, theirs] =
                    aq_coefficients(at(d), frame, (d, TableOptions::default()), size);
                assert_eq!(ours, theirs, "{frame:?} at distance {d}, {size:?}");
            }
        }
    }
}

#[test]
fn adaptive_quantization_coefficients_equal_jpeglis_under_table_options() {
    // The standard tables and the PQ/HLG scale change the tables the zero-bias distance is
    // inferred from (`QuantValsToDistance` applies the transfer scale, not the 4:2:0 one).
    for frame in &AQ_FRAMES[1..] {
        for (standard_tables, transfer) in [
            (true, TransferCharacteristics::Unspecified),
            (false, TransferCharacteristics::Pq),
            (false, TransferCharacteristics::Hlg),
        ] {
            let options = TableOptions {
                standard_tables,
                cicp_transfer: transfer.code_point() as u8,
            };
            for d in [1.0, 2.0, 4.0] {
                let jpegli = at(d)
                    .with_standard_tables(standard_tables)
                    .with_input_transfer(transfer);
                let [ours, theirs] = aq_coefficients(jpegli, *frame, (d, options), AQ_SIZES[0]);
                assert_eq!(
                    ours, theirs,
                    "{frame:?} d={d} std {standard_tables} {transfer:?}"
                );
            }
        }
    }
}

#[test]
fn libjpeg_turbo_decodes_every_adaptive_quantization_encode_as_gamut_does() {
    let (w, h) = AQ_SIZES[0];
    let dims = Dimensions::new(w, h).unwrap();
    let rgb = textured_rgb(w, h);
    let decoder = JpegDecoder::new();
    for frame in &AQ_FRAMES[1..] {
        let Frame::Ycbcr(s) = *frame else {
            unreachable!()
        };
        for process in [
            Process::Baseline,
            Process::Optimized,
            Process::Progressive(ProgressiveScript::Libjpeg),
            Process::Progressive(ProgressiveScript::Mozjpeg),
        ] {
            let mut jpeg = Vec::new();
            JpegEncoder::new()
                .with_jpegli(at(2.0).with_adaptive_quantization(true))
                .with_subsampling(s)
                .with_process(process)
                .encode_image(ImageRef::<Rgb8>::new(&rgb, dims).unwrap(), &mut jpeg)
                .unwrap();
            let theirs = libjpeg_oracle::decode(&jpeg)
                .unwrap_or_else(|e| panic!("libjpeg-turbo rejected {frame:?} {process:?}: {e}"));
            let ours: ImageBuf<Rgb8> = decoder.decode_image(&jpeg).unwrap();
            assert_eq!(theirs.pixels, ours.as_samples(), "{frame:?} {process:?}");
        }
    }
    let gray: Vec<u8> = rgb.as_chunks::<3>().0.iter().map(|p| p[1]).collect();
    let mut jpeg = Vec::new();
    JpegEncoder::new()
        .with_jpegli(at(2.0).with_adaptive_quantization(true))
        .encode_image(ImageRef::<Gray8>::new(&gray, dims).unwrap(), &mut jpeg)
        .unwrap();
    let ours: ImageBuf<Gray8> = decoder.decode_image(&jpeg).unwrap();
    assert_eq!(
        libjpeg_oracle::decode(&jpeg).unwrap().pixels,
        ours.as_samples()
    );
}

#[test]
fn adaptive_quantization_changes_bytes_only_where_it_applies() {
    let (w, h) = AQ_SIZES[0];
    let rgb = textured_rgb(w, h);
    let image = ImageRef::<Rgb8>::new(&rgb, Dimensions::new(w, h).unwrap()).unwrap();
    let bytes = |enc: JpegEncoder| {
        let mut out = Vec::new();
        enc.encode_image(image, &mut out).unwrap();
        out
    };
    // With caller tables governing, the stream is byte for byte the one its absence writes.
    let adaptive = at(1.0).with_adaptive_quantization(true);
    let tables = JpegEncoder::new().with_quant_tables(gamut_jpeg::QuantTables::annex_k());
    assert_eq!(
        bytes(tables.clone().with_jpegli(adaptive)),
        bytes(tables.with_jpegli(at(1.0)))
    );
    // Where jpegli's tables govern it changes the coefficients, and turning it back off restores
    // the bytes.
    let plain = bytes(JpegEncoder::new().with_jpegli(at(1.0)));
    assert_ne!(bytes(JpegEncoder::new().with_jpegli(adaptive)), plain);
    let off = adaptive.with_adaptive_quantization(false);
    assert_eq!(bytes(JpegEncoder::new().with_jpegli(off)), plain);
}
