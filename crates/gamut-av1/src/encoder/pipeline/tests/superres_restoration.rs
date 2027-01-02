//! How many luma units the encoder restores on the superres stills that the oracle test
//! `decoded_planes_equal_libaom_and_dav1d_on_gamut_encoded_superres_wiener_stills`
//! (`tests/decode_profile0/restoration.rs`) decodes. The frame header that test reads says only
//! that some unit is restored; the units themselves are visible from here alone.

use super::*;

#[test]
fn superres_wiener_stills_restore_at_least_two_units() {
    // The same field, size, quantizer, denominators and search as the oracle test. One restored
    // unit would leave it blind to a second unit's `use_wiener` read at the wrong superres-scaled
    // superblock column (§5.11.57).
    //
    // The units are counted on the upscaled frame — three here, where the coded width alone would
    // count two — and a superblock's columns are scaled up onto that grid: 640 upscaled from 427
    // (SuperresDenom 12) and from 320 (SuperresDenom 16). Both decoders read the unit signalling
    // at the scaled positions.
    let p = planes(640, 64, smooth_field);
    for coded_denom in [3u8, 7] {
        let config = Av1EncodeConfig::new(220).with_superres(coded_denom);
        let (coded, units) = encode_with_units(&p, &config, EncodePolicy::default()).unwrap();
        assert_eq!((units.cols, units.rows), (3, 1), "denom {coded_denom}");
        let restored = units.wiener.iter().filter(|&&on| on).count();
        assert!(restored >= 2, "denom {coded_denom}: {units:?}");
        assert_both_oracles_reconstruct(&coded, &format!("denom {coded_denom}"));
    }
}
