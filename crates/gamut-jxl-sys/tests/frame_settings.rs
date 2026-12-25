//! Drift guard for the declared `JxlEncoderFrameSettingId` values.
//!
//! The ids are hand-transcribed from libjxl 0.13.0's `jxl/encode.h`, and a wrong one would not fail
//! to link: it would silently set a different option. libjxl validates each option's value range
//! per id inside `JxlEncoderFrameSettingsSetOption`, so the accepted range narrows down which
//! option an id names: it singles out `DECODING_SPEED`, `BROTLI_EFFORT`, `MODULAR_COLOR_SPACE` and
//! `MODULAR_PREDICTOR`, and `PHOTON_NOISE` as the one float option accepting ISO-scale values, but
//! only places the others in a class they share: the tri-states, the `-1..=2` options, the
//! resampling factors, the `-1..=3` options, the group-order centre coordinates, the `-1..=11`
//! options and the percentages. The members of a class that gamut-jxl sends (all but
//! `JPEG_RECON_LFS`, which nothing sends yet) are told apart by gamut-jxl's `tests/`, whose direct
//! libjxl encodes name each option by its literal `encode.h` id.
//!
//! The two frame-free entry points beside the options, `JxlEncoderSetExtraChannelDistance` and
//! `JxlEncoderDistanceFromQuality`, are pinned here by the values libjxl documents for them, so a
//! mistyped signature (an argument order or width libjxl does not have) fails here first.

use core::mem::MaybeUninit;

use gamut_jxl_sys::encode::{
    JxlEncoder, JxlEncoderCreate, JxlEncoderDestroy, JxlEncoderDistanceFromQuality,
    JxlEncoderFrameSettingId, JxlEncoderFrameSettings, JxlEncoderFrameSettingsCreate,
    JxlEncoderFrameSettingsSetFloatOption, JxlEncoderFrameSettingsSetOption,
    JxlEncoderInitBasicInfo, JxlEncoderSetBasicInfo, JxlEncoderSetExtraChannelDistance,
    JxlEncoderStatus,
};
use gamut_jxl_sys::types::JxlBasicInfo;

/// Runs `call` on the default frame settings of a fresh encoder whose basic info declares
/// `extra_channels` extra channels (none set at all when `None`), and reports whether it succeeded.
fn with_settings(
    extra_channels: Option<u32>,
    call: impl FnOnce(*mut JxlEncoderFrameSettings) -> JxlEncoderStatus,
) -> bool {
    // SAFETY: a null memory manager selects the default allocator. `info` is zeroed (a valid value
    // for this POD struct) before libjxl fills in its defaults. The frame settings are owned by the
    // encoder, which is destroyed exactly once after its last use.
    unsafe {
        let enc: *mut JxlEncoder = JxlEncoderCreate(core::ptr::null());
        assert!(!enc.is_null(), "JxlEncoderCreate returned null");
        if let Some(extra) = extra_channels {
            let mut info = MaybeUninit::<JxlBasicInfo>::zeroed();
            JxlEncoderInitBasicInfo(info.as_mut_ptr());
            let mut info = info.assume_init();
            info.xsize = 8;
            info.ysize = 8;
            info.num_extra_channels = extra;
            info.alpha_bits = if extra > 0 { 8 } else { 0 };
            assert_eq!(
                JxlEncoderSetBasicInfo(enc, &info),
                JxlEncoderStatus::SUCCESS,
                "JxlEncoderSetBasicInfo failed"
            );
        }
        let settings: *mut JxlEncoderFrameSettings =
            JxlEncoderFrameSettingsCreate(enc, core::ptr::null());
        assert!(
            !settings.is_null(),
            "JxlEncoderFrameSettingsCreate returned null"
        );
        let status = call(settings);
        JxlEncoderDestroy(enc);
        status == JxlEncoderStatus::SUCCESS
    }
}

/// Whether libjxl accepts `value` for `id` on a fresh encoder's default frame settings.
fn accepts(id: JxlEncoderFrameSettingId, value: i64) -> bool {
    // SAFETY: `settings` is the live frame-settings pointer `with_settings` hands over.
    with_settings(None, |settings| unsafe {
        JxlEncoderFrameSettingsSetOption(settings, id, value)
    })
}

/// Whether libjxl accepts float `value` for `id` on a fresh encoder's default frame settings.
fn accepts_float(id: JxlEncoderFrameSettingId, value: f32) -> bool {
    // SAFETY: as in `accepts`.
    with_settings(None, |settings| unsafe {
        JxlEncoderFrameSettingsSetFloatOption(settings, id, value)
    })
}

/// Whether libjxl accepts distance `distance` for extra channel `index` of an image declaring
/// `extra_channels` extra channels.
fn accepts_extra_channel_distance(extra_channels: u32, index: usize, distance: f32) -> bool {
    // SAFETY: as in `accepts`.
    with_settings(Some(extra_channels), |settings| unsafe {
        JxlEncoderSetExtraChannelDistance(settings, index, distance)
    })
}

#[test]
fn decoding_speed_is_the_zero_to_four_tier_option() {
    let id = JxlEncoderFrameSettingId::DECODING_SPEED;
    assert!(accepts(id, 0));
    assert!(accepts(id, 4));
    // Unlike the tri-state options there is no `-1` "encoder default" value.
    assert!(!accepts(id, -1));
    assert!(!accepts(id, 5));
}

#[test]
fn progressive_dc_and_strip_alpha_are_the_minus_one_to_two_options() {
    for id in [
        JxlEncoderFrameSettingId::PROGRESSIVE_DC,
        JxlEncoderFrameSettingId::STRIP_ALPHA,
    ] {
        assert!(accepts(id, -1), "{id:?} must accept the encoder default");
        assert!(accepts(id, 2), "{id:?} must accept 2");
        assert!(!accepts(id, -2), "{id:?} must refuse -2");
        assert!(!accepts(id, 3), "{id:?} must refuse 3");
    }
}

#[test]
fn on_off_settings_and_group_order_are_tri_state_options() {
    for id in [
        JxlEncoderFrameSettingId::RESPONSIVE,
        JxlEncoderFrameSettingId::PROGRESSIVE_AC,
        JxlEncoderFrameSettingId::QPROGRESSIVE_AC,
        JxlEncoderFrameSettingId::KEEP_INVISIBLE,
        JxlEncoderFrameSettingId::NOISE,
        JxlEncoderFrameSettingId::DOTS,
        JxlEncoderFrameSettingId::PATCHES,
        JxlEncoderFrameSettingId::GABORISH,
        JxlEncoderFrameSettingId::GROUP_ORDER,
        JxlEncoderFrameSettingId::JPEG_RECON_LFS,
    ] {
        assert!(accepts(id, -1), "{id:?} must accept the encoder default");
        assert!(accepts(id, 1), "{id:?} must accept on");
        assert!(!accepts(id, -2), "{id:?} must refuse -2");
        assert!(!accepts(id, 2), "{id:?} must refuse 2");
    }
}

#[test]
fn ranged_options_accept_exactly_minus_one_to_their_maximum() {
    for (id, max) in [
        (JxlEncoderFrameSettingId::EPF, 3),
        (JxlEncoderFrameSettingId::MODULAR_GROUP_SIZE, 3),
        (JxlEncoderFrameSettingId::BROTLI_EFFORT, 11),
        (JxlEncoderFrameSettingId::MODULAR_NB_PREV_CHANNELS, 11),
        (JxlEncoderFrameSettingId::MODULAR_PREDICTOR, 15),
        (JxlEncoderFrameSettingId::MODULAR_COLOR_SPACE, 41),
    ] {
        for value in -1..=max {
            assert!(accepts(id, value), "{id:?} must accept {value}");
        }
        assert!(!accepts(id, -2), "{id:?} must refuse -2");
        assert!(!accepts(id, max + 1), "{id:?} must refuse {}", max + 1);
    }
}

#[test]
fn resampling_accepts_only_the_encoder_default_and_the_four_factors() {
    let accepted: Vec<i64> = (-2..=17)
        .filter(|&value| accepts(JxlEncoderFrameSettingId::RESAMPLING, value))
        .collect();
    assert_eq!(accepted, [-1, 1, 2, 4, 8]);
}

#[test]
fn group_order_centres_accept_any_non_negative_coordinate() {
    // The setter knows no image size; a coordinate outside the frame fails the encode instead.
    for id in [
        JxlEncoderFrameSettingId::GROUP_ORDER_CENTER_X,
        JxlEncoderFrameSettingId::GROUP_ORDER_CENTER_Y,
    ] {
        assert!(accepts(id, -1));
        assert!(accepts(id, 0));
        assert!(accepts(id, i64::from(u32::MAX)));
        assert!(!accepts(id, -2));
    }
}

#[test]
fn ma_tree_learning_percent_is_the_zero_to_one_hundred_float_option() {
    let id = JxlEncoderFrameSettingId::MODULAR_MA_TREE_LEARNING_PERCENT;
    assert!(accepts_float(id, -1.0));
    assert!(accepts_float(id, 0.0));
    assert!(accepts_float(id, 100.0));
    assert!(!accepts_float(id, -1.5));
    // `encode.h` says values above 100 are permitted; the setter disagrees.
    assert!(!accepts_float(id, 100.5));
    assert!(!accepts(id, 50));
}

#[test]
fn photon_noise_is_the_non_negative_float_option() {
    let id = JxlEncoderFrameSettingId::PHOTON_NOISE;
    // An ISO far above the 0..=100 percent range of libjxl's other float options.
    assert!(accepts_float(id, 0.0));
    assert!(accepts_float(id, 3200.0));
    assert!(!accepts_float(id, -1.0));
    // A float option: the integer setter refuses it outright.
    assert!(!accepts(id, 0));
    assert!(!accepts(id, 3200));
}

#[test]
fn extra_channel_distance_takes_an_index_below_the_extra_channel_count() {
    assert!(accepts_extra_channel_distance(1, 0, 0.0));
    assert!(accepts_extra_channel_distance(1, 0, 25.0));
    assert!(accepts_extra_channel_distance(1, 0, -1.0));
    assert!(!accepts_extra_channel_distance(1, 1, 1.0));
    assert!(!accepts_extra_channel_distance(0, 0, 1.0));
    assert!(!accepts_extra_channel_distance(1, 0, 25.5));
    assert!(!accepts_extra_channel_distance(1, 0, -0.5));
}

#[test]
fn distance_from_quality_hits_libjxl_s_documented_anchors() {
    // SAFETY: a pure function of its argument.
    let distance = |quality: f32| unsafe { JxlEncoderDistanceFromQuality(quality) };
    assert_eq!(distance(100.0), 0.0);
    assert_eq!(distance(250.0), 0.0);
    assert_eq!(distance(90.0), 1.0);
    assert_eq!(distance(0.0), 25.0);
}
