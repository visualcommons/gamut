//! How many luma units the encoder restores on the superres stills that the oracle test
//! `decoded_planes_equal_libaom_and_dav1d_on_gamut_encoded_superres_wiener_stills`
//! (`tests/decode_profile0/restoration.rs`) decodes. The frame header that test reads says only
//! that some unit is restored; the units themselves are visible from here alone.

use super::*;

/// `p` coded under the superres request of `config`, as `encode_with` codes it.
pub(super) fn coded_superres_frame(p: &Planar8, config: &Av1EncodeConfig) -> CodedFrame {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let coded_denom = config.superres.unwrap();
    let denom = usize::from(coded_denom) + 9;
    let coded_w = crate::filter::superres_downscaled_width(w, denom);
    let coded = p
        .planes()
        .map(|plane| crate::filter::superres_downscale_plane(plane, w, coded_w, h));
    let coded = Planar8::from_planes(dims(coded_w as u32, p.height()), coded).unwrap();
    let still = still_config(
        p.width(),
        p.height(),
        false,
        BitDepth::Eight,
        p.subsampling(),
        config.color,
    )
    .unwrap();
    let layout = TileLayout::resolve(
        config.tiling,
        coded_w,
        h,
        still.seq_level_idx_0,
        Some(coded_denom),
    );
    CodedFrame::lossy(
        || FrameEncoder::new(&coded, config.qindex).with_search(Search::for_effort(config.effort)),
        &layout,
        config.threads,
        p.planes()[0],
        Some((denom, coded_w)),
        (w, h),
        Distortion::default(),
    )
}

#[test]
fn superres_wiener_stills_restore_at_least_two_units() {
    // The same field, size, quantizer and denominators as the oracle test. One restored unit
    // would leave it blind to a second unit's `use_wiener` read at the wrong superres-scaled
    // superblock column (§5.11.57).
    let p = planes(640, 64, smooth_field);
    for coded_denom in [3u8, 7] {
        let config = Av1EncodeConfig::new(220).with_superres(coded_denom);
        let frame = coded_superres_frame(&p, &config);
        // The tile group ends the stream, so this ties the frame examined to the public encode.
        let obus = encode_with(&p, &config, EncodePolicy::default())
            .unwrap()
            .still
            .obus;
        assert_eq!(frame.tile_bytes.len(), 1, "denom {coded_denom}");
        assert!(
            obus.ends_with(&frame.tile_bytes[0]),
            "denom {coded_denom}: not the frame `encode_with` codes"
        );
        let restored = frame.lr.wiener.iter().filter(|&&on| on).count();
        assert!(restored >= 2, "denom {coded_denom}: {:?}", frame.lr);
    }
}
