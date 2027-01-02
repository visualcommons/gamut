//! [`AvifDecoder::info`] against libavif, over its conformance corpus.

use std::path::Path;

use gamut_avif::AvifDecoder;

/// [`AvifDecoder::info`] reports what libavif does. The gain map is not among it: which files have
/// one is what libavif's own names for them say.
#[test]
fn info_agrees_with_libavif() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/libavif/tests/data");
    for (name, gain_map) in [
        ("io/kodim03_yuv420_8bpc.avif", false),
        ("paris_icc_exif_xmp.avif", false),
        ("sofa_grid1x5_420.avif", false),
        ("abc_color_irot_alpha_irot.avif", false),
        ("white_1x1.avif", false),
        ("color_grid_alpha_nogrid.avif", false),
        ("color_grid_alpha_grid_gainmap_nogrid.avif", true),
        ("seine_hdr_gainmap_srgb.avif", true),
        ("seine_sdr_gainmap_srgb_icc.avif", true),
    ] {
        let data = std::fs::read(corpus.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let oracle = libavif_oracle::introspect(&data).unwrap();
        let info = AvifDecoder::new()
            .info(&data)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(info.bit_depth.bits(), oracle.depth, "{name}");
        assert_eq!(info.monochrome, oracle.yuv_format == 4, "{name}");
        assert_eq!(
            info.alpha_bit_depth.is_some(),
            oracle.alpha_present,
            "{name}"
        );
        assert_eq!(info.premultiplied, oracle.premultiplied_alpha, "{name}");
        assert_eq!(
            (
                info.cicp.color_primaries,
                info.cicp.transfer_characteristics,
                info.cicp.matrix_coefficients,
                info.cicp.full_range,
            ),
            (
                oracle.color_primaries,
                oracle.transfer_characteristics,
                oracle.matrix_coefficients,
                oracle.full_range,
            ),
            "{name}"
        );
        assert_eq!(info.icc_profile.unwrap_or_default(), oracle.icc, "{name}");
        assert_eq!(info.has_gain_map, gain_map, "{name}");
    }
}
