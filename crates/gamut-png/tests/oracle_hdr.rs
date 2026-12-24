//! Differential cross-check of the HDR static-metadata chunks (`cICP`, `mDCV`, `cLLI`) against a
//! vendored **libpng**: the encoder's chunks reach the reference reader, which parses them into
//! the values written, in the position the PNG specification requires.

use gamut_core::{Dimensions, ImageRef, Indexed8};
use gamut_png::{Palette, PngEncoder};
use libpng_oracle::OracleMasteringDisplay;

/// The chunk types of `png`, in file order.
fn chunk_types(png: &[u8]) -> Vec<[u8; 4]> {
    let mut types = Vec::new();
    let mut at = 8usize;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]) as usize;
        types.push([png[at + 4], png[at + 5], png[at + 6], png[at + 7]]);
        at += 12 + len;
    }
    types
}

/// The HDR static metadata reaches the reference reader in the chunks §11.3.2.7 and §11.3.2.8
/// define, before `PLTE` as §5.6 Table 5 requires, and libpng's own `mDCV` and `cLLI` readers
/// (`png_get_mDCV_fixed` / `png_get_cLLI_fixed`) parse them into the values written. libpng
/// reports the chromaticities × 100 000 in white, red, green, blue order, so each 0.00002 code
/// point written reads back doubled, white point first (`libpng_oracle::OracleMasteringDisplay`);
/// the luminances share the chunks' 0.0001 cd/m² units. libpng does not read `cICP` through this
/// oracle, which still sees it verbatim.
///
/// A palette image, so the position claim has a `PLTE` to be measured against — libpng drops
/// either chunk after `PLTE` as "out of place", which `warnings` would count. The level is set
/// from the ISOBMFF-shaped whole-cd/m² type, which converts exactly.
#[test]
fn hdr_chunks_reach_libpng_as_values_before_plte() {
    let (w, h) = (6u32, 4u32);
    let palette = Palette::new(&[[0, 0, 0], [255, 0, 0], [0, 0, 255]]).unwrap();
    let indices: Vec<u8> = (0..(w * h) as usize).map(|i| (i % 3) as u8).collect();
    let mut png = Vec::new();
    PngEncoder::new()
        .with_cicp(gamut_png::Cicp::new(9, 16, true))
        .with_mastering_display(gamut_png::MasteringDisplay::new(
            [[35_400, 14_600], [8_500, 39_850], [6_550, 2_300]],
            [15_635, 16_450],
            40_000_000,
            5,
        ))
        .with_content_light_level(
            gamut_png::ContentLightLevel {
                max_content_light_level: 1000,
                max_pic_average_light_level: 250,
            }
            .into(),
        )
        .encode_indexed8(
            ImageRef::<Indexed8>::new(&indices, Dimensions::new(w, h).unwrap()).unwrap(),
            &palette,
            &mut png,
        )
        .expect("encode");

    let dec = libpng_oracle::decode(&png);
    assert_eq!(dec.warnings, 0, "libpng dropped nothing");
    assert_eq!(dec.pixels, indices);
    assert_eq!(
        dec.mastering_display,
        Some(OracleMasteringDisplay {
            chromaticities: [
                31_270, 32_900, // D65
                70_800, 29_200, 17_000, 79_700, 13_100, 4_600, // BT.2020 RGB
            ],
            max_luminance: 40_000_000, // 4000 cd/m²
            min_luminance: 5,          // 0.0005 cd/m²
        })
    );
    assert_eq!(dec.content_light_level, Some([10_000_000, 2_500_000]));
    assert_eq!(dec.unknown_chunks, [(*b"cICP", vec![9, 16, 0, 1])]);

    let types = chunk_types(&png);
    let at = |ty: &[u8; 4]| types.iter().position(|t| t == ty).expect("chunk present");
    assert!(at(b"mDCV") < at(b"PLTE") && at(b"cLLI") < at(b"PLTE"));
}
