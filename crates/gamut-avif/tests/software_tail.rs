//! [`AvifDecoder`] with **no pushed backend**: `gamut-av1`'s decoder as the registry's implicit
//! tail, checked against libavif (dav1d-backed) over the libavif-encoded files of its own
//! conformance corpus, `third_party/libavif/tests/data`.
//!
//! The planes must be equal, since AV1 decoding is normative; the RGBA may differ by the one code
//! value `tests/conformance.rs` allows the conversion itself. What the decoder does not
//! reconstruct must be refused with its own error, never approximated.

use std::path::PathBuf;

use gamut_avif::AvifDecoder;
use gamut_color::ChromaSubsampling;
use gamut_core::{DecodeImage, ErrorKind, ImageBuf, Rgba8};

fn corpus(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/libavif/tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read corpus fixture {}: {e}", path.display()))
}

#[test]
fn planes_equal_libavifs_at_every_coded_depth_and_layout_of_the_corpus() {
    use ChromaSubsampling::{Cs420, Cs422, Cs444};
    for (name, depth, chroma) in [
        ("io/kodim03_yuv420_8bpc.avif", 8, Cs420),
        ("io/kodim23_yuv420_8bpc.avif", 8, Cs420),
        ("paris_icc_exif_xmp.avif", 8, Cs444),
        ("io/cosmos1650_yuv444_10bpc_p3pq.avif", 10, Cs444),
        ("seine_hdr_rec2020.avif", 10, Cs444),
        // The still an image sequence carries beside its track.
        ("colors-animated-12bpc-keyframes-0-2-3.avif", 12, Cs422),
        ("weld_sato_12B_8B_q0.avif", 12, Cs444),
        // Coded with quantizer matrices.
        ("seine_sdr_gainmap_srgb_icc.avif", 8, Cs444),
        // A five-tile `grid`, so the tail runs once per tile.
        ("sofa_grid1x5_420.avif", 8, Cs420),
        // `grid`s whose tiles all name one extent, so the items' payloads sum to more than the
        // file (#1431).
        ("color_grid_alpha_grid_gainmap_nogrid.avif", 10, Cs444),
        ("color_grid_gainmap_different_grid.avif", 10, Cs444),
    ] {
        let data = corpus(name);
        let oracle = libavif_oracle::decode_primary_item(&data)
            .unwrap_or_else(|e| panic!("{name}: libavif: {e}"));
        let ours = AvifDecoder::new()
            .decode_planar(&data)
            .unwrap_or_else(|e| panic!("{name}: gamut: {e}"));
        assert_eq!((ours.bit_depth(), ours.chroma()), (depth, chroma), "{name}");
        assert_eq!(
            (ours.width(), ours.height(), ours.bit_depth()),
            (oracle.width, oracle.height, oracle.bit_depth),
            "{name}"
        );
        // `assert!`, not `assert_eq!`: a failure would print whole planes.
        assert!(ours.y() == oracle.planes[0], "{name}: Y differs");
        assert!(ours.cb() == oracle.planes[1], "{name}: Cb differs");
        assert!(ours.cr() == oracle.planes[2], "{name}: Cr differs");
    }
}

#[test]
fn rgba8_matches_libavifs_default_conversion() {
    for (name, has_alpha) in [
        ("io/kodim03_yuv420_8bpc.avif", false),
        ("io/kodim23_yuv420_8bpc.avif", false),
        ("sofa_grid1x5_420.avif", false),
        ("colors_sdr_srgb.avif", false),
        ("white_1x1.avif", false),
        // Its alpha auxiliary is a second coded item, decoded by the tail too.
        ("draw_points_idat.avif", true),
        // A `grid` whose alpha auxiliaries are linked to its tiles, not to the grid.
        ("color_grid_alpha_nogrid.avif", true),
    ] {
        let data = corpus(name);
        let (width, height, oracle) = libavif_oracle::decode_rgba_default_upsampling(&data)
            .unwrap_or_else(|e| panic!("{name}: libavif: {e}"));
        let ours: ImageBuf<Rgba8> = AvifDecoder::new()
            .decode_image(&data)
            .unwrap_or_else(|e| panic!("{name}: gamut: {e}"));
        assert_eq!((ours.width(), ours.height()), (width, height), "{name}");
        let ours = ours.as_samples().as_chunks::<4>().0;
        let theirs = oracle.as_chunks::<4>().0;
        assert_eq!(ours.len(), theirs.len(), "{name}");
        assert_eq!(ours.iter().any(|px| px[3] != 255), has_alpha, "{name}");
        for (i, (a, b)) in ours.iter().zip(theirs).enumerate() {
            let close = (0..3).all(|c| a[c].abs_diff(b[c]) <= 1);
            assert!(
                close && a[3] == b[3],
                "{name}: pixel {i}: {a:?}, libavif {b:?}"
            );
        }
    }
}

#[test]
fn an_alpha_grid_whose_tiles_share_one_extent_matches_libavif() {
    // #1431: the alpha grid's tiles name one extent, as the colour grid's do.
    for name in [
        "color_grid_alpha_grid_gainmap_nogrid.avif",
        "color_grid_gainmap_different_grid.avif",
    ] {
        let data = corpus(name);
        let (width, height, oracle) =
            libavif_oracle::decode_rgba(&data).unwrap_or_else(|e| panic!("{name}: libavif: {e}"));
        let ours: ImageBuf<Rgba8> = AvifDecoder::new()
            .with_narrow_to_8bit(true)
            .decode_image(&data)
            .unwrap_or_else(|e| panic!("{name}: gamut: {e}"));
        assert_eq!((ours.width(), ours.height()), (width, height), "{name}");
        let alpha = |rgba: &[u8]| rgba.iter().skip(3).step_by(4).copied().collect::<Vec<_>>();
        // `assert!`, not `assert_eq!`: a failure would print whole planes.
        assert!(alpha(ours.as_samples()) == alpha(&oracle), "{name}");
    }
}

#[test]
fn a_tool_the_tail_does_not_reconstruct_is_refused_with_its_own_error() {
    let data = corpus("draw_points_idat_progressive.avif");
    let error = AvifDecoder::new().decode_planar(&data).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(error.origin(), Some("gamut-av1"));
    assert_eq!(
        error.static_message(),
        Some("AV1 decode: a still image must carry exactly one frame")
    );
}
