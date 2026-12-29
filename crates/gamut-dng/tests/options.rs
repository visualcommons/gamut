//! Options whose effect no other suite reads back from the written file.

mod common;

use gamut_dng::{
    CfaLayout, DecodedDng, DngDecoder, DngEncoder, ProfileEmbedPolicy, RawImage, RawPhotometry,
    cfa_color,
};

fn round_trip(raw: &RawImage, profile: &gamut_dng::CameraProfile) -> DecodedDng {
    let mut dng = Vec::new();
    DngEncoder::new()
        .encode(raw, profile, &mut dng)
        .expect("encode");
    DngDecoder::new().decode(&dng).expect("decode")
}

#[test]
fn the_cfa_plane_colours_and_layout_are_written() {
    let colors = vec![cfa_color::BLUE, cfa_color::GREEN, cfa_color::RED];
    let raw = common::sample_raw(16, 12, 16)
        .with_cfa_plane_color(colors.clone())
        .with_cfa_layout(CfaLayout::StaggeredA);
    let decoded = round_trip(&raw, &common::sample_profile());
    let RawPhotometry::Cfa {
        plane_color,
        layout,
        ..
    } = decoded.raw.photometry()
    else {
        panic!("a CFA image stays one")
    };
    assert_eq!(plane_color, &colors);
    assert_eq!(*layout, CfaLayout::StaggeredA);
}

#[test]
fn a_white_level_below_the_full_range_is_written() {
    let raw = common::sample_raw(16, 12, 12)
        .with_white_level(4000.0)
        .unwrap();
    let decoded = round_trip(&raw, &common::sample_profile());
    assert_eq!(decoded.raw.levels().white(), [4000.0]);
}

#[test]
fn the_embed_policy_and_the_second_matrices_are_written() {
    // Exact as the tags' rationals, and unlike the first matrices.
    let calibration = [1.25, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.75];
    let forward = [0.5, 0.25, 0.25, 0.25, 0.75, 0.0, 0.0, 0.25, 0.5];
    let profile = common::sample_profile_full();
    let (calibration1, forward1) = (
        *profile.camera_calibration().0.unwrap(),
        *profile.forward_matrices().0.unwrap(),
    );
    let profile = profile
        .with_camera_calibration(calibration1, Some(calibration))
        .with_forward_matrices(forward1, Some(forward))
        .with_profile_embed_policy(ProfileEmbedPolicy::EmbedNever);
    let decoded = round_trip(&common::sample_raw(16, 12, 16), &profile)
        .profile
        .expect("the profile decodes back");
    assert_eq!(decoded.camera_calibration().1, Some(&calibration));
    assert_eq!(decoded.forward_matrices().1, Some(&forward));
    assert_eq!(
        decoded.profile_embed_policy(),
        Some(ProfileEmbedPolicy::EmbedNever)
    );
}
