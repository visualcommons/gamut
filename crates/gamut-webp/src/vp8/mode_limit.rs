//! Fitting the macroblock modes into the control partition.
//!
//! The frame tag gives the control partition 19 bits of size (RFC 6386 §9.1), and what fills it is
//! the per-macroblock mode records: up to 215 bits of submodes for a `B_PRED` macroblock against
//! three to eight bits for a whole-block one. A large, detailed frame can outgrow the field, so the
//! encoder codes such a frame again under a [`ModeLimit`], tightened until the modes fit. libwebp
//! does the same by halving a cap on each macroblock's submode bits (`VP8EncTokenLoop`,
//! `max_i4_header_bits_`); here the cap is read off the modes that overflowed, so one repeat
//! usually suffices and `B_PRED` survives wherever its modes are cheap.

use super::cost::tree_cost;
use super::encoder::MbRecord;
use super::frame::{bmode_context, bmode_propagation};
use super::prediction::{self, B_DC_PRED, B_PRED, H_PRED, TM_PRED, V_PRED};

/// The prediction modes a frame's macroblocks may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModeLimit {
    /// Every whole-block mode, and `B_PRED` where its sixteen submodes cost at most this many
    /// 1/256 bits ([`bmodes_cost`]).
    Bpred(u32),
    /// Every whole-block mode, but no `B_PRED`.
    WholeBlock,
    /// `DC_PRED` alone, luma and chroma: 3.4 bits per macroblock, and with neither a segment id nor
    /// a skip flag beside it the largest canvas (16383×16383, 2^20 macroblocks) fits.
    DcOnly,
}

impl ModeLimit {
    /// Every mode at any cost.
    pub(super) const NONE: Self = Self::Bpred(u32::MAX);

    /// The most the sixteen submodes of a `B_PRED` macroblock may cost, in 1/256 bits, or `None`
    /// where `B_PRED` is ruled out and searching for submodes would be wasted.
    pub(super) fn bpred_cap(self) -> Option<u32> {
        match self {
            Self::Bpred(cap) => Some(cap),
            Self::WholeBlock | Self::DcOnly => None,
        }
    }

    /// The whole-block modes, luma or chroma, that may replace `DC_PRED`.
    pub(super) fn dc_rivals(self) -> &'static [usize] {
        match self {
            Self::Bpred(_) | Self::WholeBlock => &[TM_PRED, V_PRED, H_PRED],
            Self::DcOnly => &[],
        }
    }
}

/// The cost of signalling a macroblock's submodes after the given neighbours, in 1/256 bits.
pub(super) fn bmodes_cost(
    sub_modes: &[usize; 16],
    above_col: &[usize; 4],
    left_col: &[usize; 4],
) -> u32 {
    (0..16)
        .map(|i| {
            let (a, l) = bmode_context(sub_modes, above_col, left_col, i);
            let probs = &prediction::KF_BMODE_PROB[a][l];
            tree_cost(prediction::BMODE_TREE, probs, sub_modes[i])
        })
        .sum()
}

/// The control partition sizes that successive repeats of a frame aim for, given the most it may
/// take.
///
/// Dropping `B_PRED` from one macroblock changes what its neighbours choose and pay, so a repeat
/// can miss its aim. The first aims 1/32 under the maximum and each later one doubles that margin,
/// so the last asks for next to nothing. The list is what bounds the repeats: a frame that misses
/// every aim is coded under [`ModeLimit::DcOnly`].
pub(super) fn repeat_aims(max_modes: u32) -> [usize; 6] {
    [1, 2, 4, 8, 16, 32].map(|margin| (max_modes - max_modes / 32 * margin) as usize)
}

/// The limit to code a frame under again, after `records` (raster order, `mb_cols` to a row) came
/// out `excess` bytes too large.
///
/// Drops `B_PRED` from the macroblocks with the dearest submodes, as many as cover the excess, and
/// from all of them where even that does not. A frame that overflows with no `B_PRED` left is down
/// to [`ModeLimit::DcOnly`]. A cap always comes out below the dearest macroblock in `records`.
pub(super) fn tighten(records: &[MbRecord], mb_cols: usize, excess: usize) -> ModeLimit {
    let ymode_cost = |mode| tree_cost(prediction::KF_YMODE_TREE, &prediction::KF_YMODE_PROB, mode);
    // `(submode cost, what a whole-block mode would save)` per `B_PRED` macroblock.
    let mut bpred = Vec::new();
    let mut above = vec![[B_DC_PRED; 4]; mb_cols];
    for row in records.chunks(mb_cols) {
        let mut left = [B_DC_PRED; 4];
        for (above, record) in above.iter_mut().zip(row) {
            let use_bpred = record.y_mode == B_PRED;
            if use_bpred {
                let cost = bmodes_cost(&record.sub_modes, above, &left);
                let saved = (ymode_cost(B_PRED) + cost).saturating_sub(ymode_cost(record.wb_mode));
                bpred.push((cost, saved));
            }
            (*above, left) = bmode_propagation(use_bpred, record.wb_mode, &record.sub_modes);
        }
    }
    if bpred.is_empty() {
        return ModeLimit::DcOnly;
    }
    bpred.sort_unstable_by(|a, b| b.cmp(a));
    let excess = excess as u64 * 8 * 256;
    let mut saved = 0;
    for (cost, saving) in bpred {
        saved += u64::from(saving);
        if saved >= excess {
            return ModeLimit::Bpred(cost - 1);
        }
    }
    ModeLimit::WholeBlock
}

#[cfg(test)]
mod tests {
    use gamut_riff::write_simple_lossy;
    use libwebp_oracle::libwebp_decode_yuv;

    use super::*;
    use crate::Effort;
    use crate::backend::Vp8Planes;
    use crate::vp8::bool_coder::{BoolDecoder, BoolEncoder};
    use crate::vp8::decoder::decode_frame;
    use crate::vp8::encoder::{EncodeOptions, FrameQuant, Sns, encode_within};
    use crate::vp8::frame::MbLevels;
    use crate::vp8::frame::fixtures::{detailed, photo_like};
    use crate::vp8::header::{
        self, LoopFilterDeltas, LoopFilterParams, MAX_FIRST_PARTITION_SIZE, QuantIndices,
        Segmentation, UNCOMPRESSED_CHUNK_LEN, Vp8FrameHeader,
    };
    use crate::vp8::prediction::{B_TM_PRED, B_VE_PRED, DC_PRED};
    use crate::vp8::tokens::DEFAULT_COEFF_PROBS;

    const SHAPED: FrameQuant = FrameQuant::Shaped(Sns {
        quality: 95,
        strength: 50,
    });

    /// `yuv` coded with a control partition of at most `max_modes` bytes, after checking that
    /// gamut and libwebp both decode it to the encoder's own reconstruction.
    fn encode(yuv: &Vp8Planes, opts: EncodeOptions, max_modes: u32) -> Vec<u8> {
        let (bits, recon) = encode_within(yuv, SHAPED, opts, max_modes).expect("encode");
        let recon = recon.to_yuv420().expect("crop");
        let gamut = decode_frame(&bits)
            .expect("decode")
            .to_yuv420()
            .expect("crop");
        assert_eq!(gamut.planes(), recon.planes(), "gamut at {max_modes}");
        let lib = libwebp_decode_yuv(&write_simple_lossy(&bits).expect("riff"));
        let lib = [&lib.y[..], &lib.u[..], &lib.v[..]];
        assert_eq!(lib, recon.planes(), "libwebp at {max_modes}");
        bits
    }

    fn control_partition_size(bits: &[u8]) -> u32 {
        header::read_uncompressed_chunk(bits)
            .expect("chunk")
            .first_partition_size
    }

    /// At every effort, a frame that just fits is left alone, one over by a byte is brought under
    /// without giving up most of its modes, and one no mode choice can fit ends on the last limit:
    /// `DC_PRED` alone, no segments, no skip flags. Every stream decodes to the encoder's reconstruction.
    #[test]
    fn an_overflowing_control_partition_is_coded_again_until_it_fits() {
        for (name, yuv) in [
            ("detailed", detailed(192, 160)),
            ("photo", photo_like(192, 160, 7)),
        ] {
            for effort in (0..=6).map(|l| Effort::from_level(l).expect("0..=6")) {
                let label = format!("{name} {effort:?}");
                let opts = EncodeOptions {
                    effort,
                    ..EncodeOptions::default()
                };
                let free = encode(&yuv, opts, MAX_FIRST_PARTITION_SIZE);
                let size = control_partition_size(&free);
                assert_eq!(encode(&yuv, opts, size), free, "{label}: it fits");

                if effort != Effort::Fastest {
                    let limited = control_partition_size(&encode(&yuv, opts, size - 1));
                    assert!(limited < size, "{label}: {limited} of {size}");
                    assert!(limited > size / 2, "{label}: {limited} of {size}");
                }

                let last = encode(&yuv, opts, 1);
                let chunk = header::read_uncompressed_chunk(&last).expect("chunk");
                let mut modes = BoolDecoder::new(&last[UNCOMPRESSED_CHUNK_LEN..]);
                let (head, _) = header::read_frame_header(&chunk, &mut modes);
                assert!(!head.segmentation.enabled, "{label}");
                assert!(!head.mb_no_skip_coeff, "{label}");
                for _ in 0..12 * 10 {
                    let luma =
                        modes.get_tree(prediction::KF_YMODE_TREE, &prediction::KF_YMODE_PROB);
                    let chroma =
                        modes.get_tree(prediction::KF_UV_MODE_TREE, &prediction::KF_UV_MODE_PROB);
                    assert_eq!((luma, chroma), (DC_PRED, DC_PRED), "{label}");
                }
            }
        }
    }

    /// The last limit fits every canvas: the largest one's worth of `DC_PRED` modes after the
    /// longest header the writer can produce.
    #[test]
    fn the_last_limit_fits_the_largest_canvas() {
        // No probability stays at its default, so every update is written.
        let probs = DEFAULT_COEFF_PROBS.map(|p| p.map(|b| b.map(|c| c.map(|v| v ^ 1))));
        let header = Vp8FrameHeader {
            width: 16383,
            height: 16383,
            horizontal_scale: 0,
            vertical_scale: 0,
            version: 0,
            color_space: 0,
            clamp_required: true,
            segmentation: Segmentation {
                enabled: true,
                update_map: false,
                abs_delta: false,
                quantizer: [-1; 4],
                filter_strength: [-1; 4],
                tree_probs: [255; 3],
            },
            loop_filter: LoopFilterParams {
                simple: false,
                level: 63,
                sharpness: 7,
                deltas: LoopFilterDeltas {
                    ref_frame: [-1; 4],
                    mode: [-1; 4],
                },
            },
            token_partitions: 8,
            quant: QuantIndices {
                y_ac: 127,
                y_dc_delta: -1,
                y2_dc_delta: -1,
                y2_ac_delta: -1,
                uv_dc_delta: -1,
                uv_ac_delta: -1,
            },
            refresh_entropy_probs: true,
            mb_no_skip_coeff: false,
            prob_skip_false: 1,
        };
        let mut modes = BoolEncoder::new();
        header::write_frame_header(&mut modes, &header, &probs);
        for _ in 0..16383usize.div_ceil(16).pow(2) {
            modes.put_tree(
                prediction::KF_YMODE_TREE,
                &prediction::KF_YMODE_PROB,
                DC_PRED,
            );
            modes.put_tree(
                prediction::KF_UV_MODE_TREE,
                &prediction::KF_UV_MODE_PROB,
                DC_PRED,
            );
        }
        let size = modes.finish().len();
        assert!(size <= MAX_FIRST_PARTITION_SIZE as usize, "{size}");
    }

    /// The margin under the maximum starts at 1/32 and doubles until it is all but the remainder.
    #[test]
    fn each_repeat_doubles_the_margin() {
        assert_eq!(repeat_aims(3205), [3105, 3005, 2805, 2405, 1605, 5]);
        assert_eq!(repeat_aims(1), [1; 6]);
    }

    /// `B_PRED` leaves the macroblocks with the dearest submodes first, and no more of them than
    /// the excess takes.
    #[test]
    fn the_dearest_submodes_go_first() {
        let record = |y_mode, sub_mode| MbRecord {
            levels: MbLevels::default(),
            sub_modes: [sub_mode; 16],
            y_mode,
            wb_mode: DC_PRED,
            uv_mode: DC_PRED,
            segment: 0,
            skip: false,
        };
        let cheap = record(B_PRED, B_DC_PRED);
        let middling = record(B_PRED, B_TM_PRED);
        let dear = record(B_PRED, B_VE_PRED);
        let whole = record(DC_PRED, B_DC_PRED);
        let edge = [B_DC_PRED; 4];
        let cost = |record: &MbRecord| bmodes_cost(&record.sub_modes, &edge, &edge);
        assert!(cost(&cheap) < cost(&middling) && cost(&middling) < cost(&dear));

        // One macroblock to a row; the whole-block ones hide the submodes above them.
        let records = [
            cheap,
            whole.clone(),
            dear.clone(),
            whole.clone(),
            middling.clone(),
        ];
        let without_dear = ModeLimit::Bpred(cost(&dear) - 1);
        assert_eq!(tighten(&records, 1, 1), without_dear);
        // The most whole bytes the dearest macroblock saves by itself, then one more.
        let ymode_cost =
            |mode| tree_cost(prediction::KF_YMODE_TREE, &prediction::KF_YMODE_PROB, mode);
        let saved = cost(&dear) + ymode_cost(B_PRED) - ymode_cost(DC_PRED);
        let dear_bytes = (saved / (8 * 256)) as usize;
        assert_eq!(tighten(&records, 1, dear_bytes), without_dear);
        assert_eq!(
            tighten(&records, 1, dear_bytes + 1),
            ModeLimit::Bpred(cost(&middling) - 1)
        );
        // More than all three can save.
        assert_eq!(tighten(&records, 1, 1000), ModeLimit::WholeBlock);
        // No `B_PRED` to give up.
        assert_eq!(tighten(&[whole], 1, 1), ModeLimit::DcOnly);
    }
}
