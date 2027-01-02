//! The block-variation cross-checks that each take several seconds: a pull request leaves them to the
//! `coverage` run (`docs/testing.md`, "Slow tests").

use super::*;

#[test]
fn every_deblocking_sharpness_filters_as_both_decoders_do() {
    // Oracle: every `shift` and `limit` of §7.14.4, over the per-superblock levels the block
    // variation gives. A sharpness coded but not filtered with would leave the reconstruction
    // equal to level 0's.
    use crate::policy::Sharpness;
    let edged = |x: u32, y: u32| {
        let step = if (x / 9 + y / 7).is_multiple_of(2) {
            96
        } else {
            124
        };
        [step + (x % 5) as u8, step + (y % 6) as u8, 220 - step]
    };
    let p = planes(160, 96, edged);
    let coded = [
        Sharpness::Zero,
        Sharpness::One,
        Sharpness::Two,
        Sharpness::Three,
        Sharpness::Four,
        Sharpness::Five,
        Sharpness::Six,
        Sharpness::Seven,
    ]
    .map(|sharpness| {
        let policy = EncodePolicy {
            sharpness,
            ..EncodePolicy::SYNTAX_EXERCISE
        };
        let coded = encode_with(&p, &Av1EncodeConfig::new(220), policy).unwrap();
        assert_both_oracles_reconstruct(&coded, &format!("{sharpness:?}"));
        coded
    });
    let [zero, rest @ ..] = &coded;
    for (level, sharp) in rest.iter().enumerate() {
        assert_ne!(sharp.recon.planes, zero.recon.planes, "{}", level + 1);
    }
}

#[cfg(feature = "decode")]
#[test]
fn the_block_variation_exercise_codes_delta_lf_both_decoders_follow() {
    // Oracle: each superblock's first block signals a per-SB delta_lf, so the deblocking level
    // varies across superblocks (loop_filter_level + accumulated DeltaLF, §7.14.4). Structured
    // content gives the deblock real work; multi-superblock sizes exercise several levels,
    // which `Av1Decoder` must reconstruct too.
    let decodes_to = crate::decode::testutil::decodes_to;
    let edged = |x: u32, y: u32| {
        let bar = if (x / 3).is_multiple_of(2) { 70 } else { 190 } as u8;
        let ramp = ((x.wrapping_add(y).wrapping_mul(11)) % 256) as u8;
        let band = if (y / 4).is_multiple_of(2) { 60 } else { 200 } as u8;
        [bar, ramp, band]
    };
    let mut levels = Vec::new();
    for q in [24u8, 64, 128, 220] {
        for (w, h) in [(96u32, 96u32), (160, 96), (128, 128)] {
            let p = planes(w, h, edged);
            let coded = exercised(&p, &Av1EncodeConfig::new(q));
            let frame = crate::Av1Decoder::new()
                .inspect(&coded.still.obus)
                .unwrap()
                .frame;
            assert!(frame.delta_lf_present, "{w}x{h} q{q} codes delta_lf");
            levels.push(frame.loop_filter.level[0]);
            let case = format!("{w}x{h} q{q}");
            assert_both_oracles_reconstruct(&coded, &case);
            decodes_to(&coded.still.obus, &coded.recon.planes, &case);
        }
    }
    // A frame level of 0 switches the loop filter off whatever DeltaLF says (§7.4), so the
    // accumulation is only under test where the encoder chose to deblock.
    assert!(
        levels.iter().any(|&l| l > 0),
        "no case deblocks: {levels:?}"
    );
}

#[cfg(feature = "decode")]
#[test]
fn the_block_variation_exercise_survives_the_restoration_pass_and_threaded_tiles() {
    // Oracle: a frame that restores a unit is coded twice (`CodedFrame::lossy`'s second pass),
    // and with tiles on several threads each worker's per-MI maps — the `delta_lf` one among
    // them — are merged back before the in-loop filters. Both must carry the variation, or the
    // second pass codes a different stream from the reconstruction the first one produced.
    let p = planes(640, 64, smooth_field);
    let config = Av1EncodeConfig::new(0)
        .with_tiling(Tiling::new(1, 0))
        .with_threads(NonZeroUsize::new(3).unwrap());
    let mut restored = Vec::new();
    for q in [110u8, 160, 200, 240] {
        let coded = exercised(&p, &config.with_qindex(q));
        let frame = crate::Av1Decoder::new()
            .inspect(&coded.still.obus)
            .unwrap()
            .frame;
        assert!(frame.delta_lf_present && frame.segmentation.enabled);
        assert!(
            frame.tile_info.tile_cols > 1,
            "tiles to spread over threads"
        );
        let lr = frame.lr.frame_restoration_type[0] == crate::RestorationType::Wiener;
        restored.push((q, lr, frame.loop_filter.level[0]));
        assert_both_oracles_reconstruct(&coded, &format!("640x64 q{q}, three threads"));
    }
    // A frame that restores no unit is coded once, and one deblocked at level 0 ignores
    // DeltaLF, so the claim needs a case that does both.
    assert!(
        restored.iter().any(|&(_, lr, level)| lr && level > 0),
        "no case is both restored and deblocked: {restored:?}"
    );
}
