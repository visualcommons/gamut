//! Differential oracle (libwebp) for the `ALPH` storage choices (issue #1241): every
//! [`AlphaFilter`] setting under both [`AlphaCompression`] methods is a different payload for the
//! same plane, so libwebp must decode each to the same, exact alpha.

use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgba8};
use gamut_webp::{AlphaCompression, AlphaFilter, Effort, WebpEncoder};

/// Every [`AlphaFilter`] setting under both [`AlphaCompression`]s decodes in libwebp to the same,
/// exact alpha (issue #1241): the filter and the storage choose only how the `ALPH` payload is
/// coded. Two planes — the wrapping ramp, where a pre-filter wins, and a grainy one, where the
/// unfiltered `VP8L` candidate does — at `Slowest`, so `ByEffort` searches all four filters, and
/// at the default effort, where it tries none.
#[test]
fn libwebp_decodes_every_alpha_filter_and_compression_to_the_same_alpha() {
    use libwebp_oracle::libwebp_decode_rgba;

    let (w, h) = (37u32, 23u32);
    let ramp = |x: u32, y: u32| (x * 7 + y * 13) as u8;
    let grain = |x: u32, y: u32| (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) as u8;
    for (label, alpha) in [
        ("ramp", &ramp as &dyn Fn(u32, u32) -> u8),
        ("grain", &grain),
    ] {
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                [(x * 5) as u8, (y * 9) as u8, 0x60, alpha(x, y)]
            })
            .collect();
        let src_alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        for effort in [Effort::Default, Effort::Slowest] {
            for filter in [
                AlphaFilter::ByEffort,
                AlphaFilter::None,
                AlphaFilter::Fast,
                AlphaFilter::Best,
            ] {
                for compression in [AlphaCompression::Lossless, AlphaCompression::Raw] {
                    let mut file = Vec::new();
                    WebpEncoder::lossy(70)
                        .with_effort(effort)
                        .with_alpha_filter(filter)
                        .with_alpha_compression(compression)
                        .encode_image(
                            ImageRef::<Rgba8>::new(&rgba, Dimensions::new(w, h).unwrap()).unwrap(),
                            &mut file,
                        )
                        .expect("gamut rgba encode");
                    let lib_alpha: Vec<u8> = libwebp_decode_rgba(&file)
                        .rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|p| p[3])
                        .collect();
                    assert_eq!(
                        lib_alpha, src_alpha,
                        "{label} at {effort:?}, {filter:?}, {compression:?}"
                    );
                }
            }
        }
    }
}
