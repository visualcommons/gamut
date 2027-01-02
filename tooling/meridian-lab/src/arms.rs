//! What is compared: the encoders, the colour variants and the distances.

use gamut_core::{Dimensions, EncodeImage, ImageRef, Rgb8, Rgb16};
use gamut_jxl::{ColorSpec, Distance, JxlEncoder};
use gamut_meridian::MeridianEncoder;
use gamut_meridian::tuning::{Balance, Thresholds, Tuning};
use jixel::{
    ColorEncoding, EncodeConfig, Primaries, RenderingIntent, Speed, TransferFunction, WhitePoint,
};

use crate::libjxl;
use crate::picture::Samples;
use crate::space::Space;

/// The distances every curve is sampled at. Encoders are never compared at one distance, only at
/// equal score between these points.
pub const DISTANCES: [f32; 5] = [0.5, 0.75, 1.0, 1.4, 2.0];

/// The long edges, in pixels, an image is measured at. `usize::MAX` leaves it whole. The sizes are
/// reported apart and never averaged.
pub const SIZES: [(&str, usize); 2] = [("full", usize::MAX), ("2048", 2048)];

/// A colour space and depth of the source samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    pub name: &'static str,
    pub space: Space,
    pub sixteen: bool,
}

const fn variant(name: &'static str, space: Space, sixteen: bool) -> Variant {
    Variant {
        name,
        space,
        sixteen,
    }
}

pub const VARIANTS: [Variant; 5] = [
    variant("srgb-8", Space::Srgb, false),
    variant("p3-8", Space::DisplayP3, false),
    variant("p3-16", Space::DisplayP3, true),
    variant("adobe-8", Space::AdobeRgb, false),
    variant("adobe-16", Space::AdobeRgb, true),
];

/// An encoder with its settings.
#[derive(Debug, Clone, Copy)]
pub struct Arm {
    pub name: &'static str,
    encoder: Encoder,
}

#[derive(Debug, Clone, Copy)]
#[expect(
    clippy::large_enum_variant,
    reason = "there are few, and a box would not be `Copy`"
)]
enum Encoder {
    Libjxl {
        effort: i64,
    },
    Jixel(Speed),
    /// With the choices given, or the ones it makes itself.
    Meridian(Option<Tuning>),
}

const fn libjxl(name: &'static str, effort: i64) -> Arm {
    Arm {
        name,
        encoder: Encoder::Libjxl { effort },
    }
}

/// `libjxl-e7` is the bar and `meridian` what is measured against it. The others are context.
pub const ARMS: [Arm; 5] = [
    Arm {
        name: "meridian",
        encoder: Encoder::Meridian(None),
    },
    libjxl("libjxl-e7", 7),
    libjxl("libjxl-e5", 5),
    libjxl("libjxl-e9", 9),
    Arm {
        name: "jixel-slow",
        encoder: Encoder::Jixel(Speed::Slow),
    },
];

/// The gains under which every table is the format's own, but for two that are coarser: that of 32 × 8, and that
/// of the halves of a block, whose default was made for 4 × 4. Both are about what jixel 0.6.0 writes.
fn format_steps() -> [[[f32; 8]; 3]; 9] {
    let mut steps = Balance::USUAL.steps;
    steps[4] = [
        [-0.669, 0.151, 0.89, 1.548, 2.21, 2.75, 3.405, 4.065],
        [
            -1.313, -1.414, -1.478, -1.598, -1.274, -0.914, -0.555, -0.102,
        ],
        [
            -2.245, -2.925, -2.866, -2.507, -2.082, -1.794, -2.053, -2.819,
        ],
    ];
    steps[8][2] = Balance::FITTED.steps[8][2];
    steps
}

/// The gain of Meridian's [`Balance`](gamut_meridian::tuning::Balance) called `key`, from the digits of its
/// indices: `s213` is `steps[2][1][3]`, `w13` is `weights[1][3]`, `z2` is `sizes[2]` and `l0` is
/// `lf_steps[0]`.
fn gain<'a>(tuning: &'a mut Tuning, key: &str) -> Option<&'a mut f32> {
    let mut digits = key.chars();
    let table = digits.next()?;
    let at: Option<Vec<usize>> = digits.map(|c| Some(c.to_digit(10)? as usize)).collect();
    let balance = &mut tuning.balance;
    match (table, &at?[..]) {
        ('s', &[size, c, band]) => balance.steps.get_mut(size)?.get_mut(c)?.get_mut(band),
        ('w', &[c, band]) => balance.weights.get_mut(c)?.get_mut(band),
        ('z', &[size]) => balance.sizes.get_mut(size),
        ('p', &[t]) => tuning.trait_prices.get_mut(t),
        ('q', &[t]) => tuning.trait_steps.get_mut(t),
        ('l', &[c]) => balance.lf_steps.get_mut(c),
        _ => None,
    }
}

/// The arm called `name`: one of [`ARMS`], or `meridian:` and the choices of Meridian's that are not
/// off, separated by `+`; or `meridian:best` and those that differ from the shipped ones. As in `meridian:smoothing+edge=2/4+longest=4+chroma=search`.
pub fn arm(name: &str) -> Option<Arm> {
    if let Some(arm) = ARMS.into_iter().find(|arm| arm.name == name) {
        return Some(arm);
    }
    let mut tuning = if name.starts_with("meridian:best") {
        Tuning::default()
    } else if name.starts_with("meridian:gate2") {
        // What it was before all constants were fitted together, but for the free division.
        Tuning {
            edge_passes: 3,
            edge_strength: 4,
            chroma: true,
            longest: 4,
            orders: true,
            weighted: true,
            balance: Balance {
                lf: 1.4,
                ..Balance::USUAL
            },
            searches: 1,
            divide_again: true,
            ..Tuning::PLAIN
        }
    } else {
        Tuning::PLAIN
    };
    for choice in name
        .strip_prefix("meridian:")?
        .split('+')
        .filter(|c| !matches!(*c, "plain" | "best" | "gate2"))
    {
        let (key, value) = choice.split_once('=').unwrap_or((choice, ""));
        match key {
            "smoothing" => tuning.smoothing = true,
            "edge" => {
                let (passes, strength) = value.split_once('/')?;
                tuning.edge_passes = passes.parse().ok()?;
                tuning.edge_strength = strength.parse().ok()?;
            }
            "reach" => tuning.edge_reach = value.parse().ok()?,
            "weighted" => tuning.weighted = true,
            // What `meridian:best` has on, off.
            "no-chroma" => tuning.chroma = false,
            "no-orders" => tuning.orders = false,
            "no-search" => tuning.searches = 0,
            "no-again" => tuning.divide_again = false,
            "no-weighted" => tuning.weighted = false,
            "all" => tuning.balance.all = value.parse().ok()?,
            "lf" => tuning.balance.lf = value.parse().ok()?,
            "x" => tuning.balance.x = value.parse().ok()?,
            "b" => tuning.balance.b = value.parse().ok()?,
            "orders" => tuning.orders = true,
            // The format's own tables, and its 8 × 8 table alone as the measure of what is visible.
            "format" => tuning.balance.steps = format_steps(),
            "even" => {
                tuning.balance.weights = Balance::USUAL.weights;
                tuning.balance.sizes = Balance::USUAL.sizes;
            }
            // Thresholds: for 1 at the lowest and the highest frequency, more in X and B, and for larger ones.
            "rounding" => {
                let mut values = value.split('/').map(str::parse);
                let mut next = || values.next()?.ok();
                tuning.thresholds = Some(Thresholds {
                    low: next()?,
                    high: next()?,
                    chroma: next()?,
                    larger: next()?,
                });
                if values.next().is_some() {
                    return None;
                }
            }
            "longest" => tuning.longest = value.parse().ok()?,
            "search" => {
                tuning.searches = 1;
                tuning.coefficient_price = value.parse().ok()?;
            }
            "again" => tuning.divide_again = true,
            "small" => tuning.small = true,
            "shrunk" => tuning.loss.shrunk = value.parse().ok()?,
            "zeroed" => tuning.loss.zeroed = value.parse().ok()?,
            "lf-price" => tuning.lf_price = value.parse().ok()?,
            "thorough" => tuning.thorough = true,
            "rough-lf" => tuning.rough_lf = true,
            "learned" => tuning.learned = true,
            "fit-lf" => tuning.fit_lf = true,
            "searches" => tuning.searches = value.parse().ok()?,
            "trials" => tuning.trials = value.parse().ok()?,
            "price" => tuning.bit_price = value.parse().ok()?,
            "chroma" if value == "search" => tuning.chroma = true,
            _ => *gain(&mut tuning, key)? = value.parse().ok()?,
        }
    }
    Some(Arm {
        // Once for each arm of a run.
        name: name.to_owned().leak(),
        encoder: Encoder::Meridian(Some(tuning)),
    })
}

/// Codes the image with `gamut-meridian`, through the public seam it is made for.
fn meridian(
    tuning: Option<Tuning>,
    samples: &Samples,
    (width, height): (usize, usize),
    space: Space,
    distance: f32,
) -> Vec<u8> {
    let encoder = JxlEncoder::lossy(Distance::new(distance).expect("a distance in range"))
        .with_color(match space {
            Space::Srgb => ColorSpec::Srgb,
            Space::DisplayP3 => ColorSpec::DisplayP3,
            Space::AdobeRgb => ColorSpec::AdobeRgb,
        })
        .with_backend(tuning.map_or_else(MeridianEncoder::new, MeridianEncoder::with_tuning));
    let size = Dimensions::new(width as u32, height as u32).expect("an image of some size");
    match samples {
        Samples::Eight(v) => ImageRef::<Rgb8>::new(v, size).map(|i| encoder.encode_to_vec(i)),
        Samples::Sixteen(v) => ImageRef::<Rgb16>::new(v, size).map(|i| encoder.encode_to_vec(i)),
    }
    .expect("samples of that size")
    .expect("Meridian codes the image")
}

impl Arm {
    /// Whether the encoder can be told its samples are in `space`.
    ///
    /// jixel 0.6.0 cannot for Adobe RGB: it embeds the profile but reads the samples as sRGB, so its
    /// colours come out wrong and its scores would say nothing about how it codes.
    pub fn codes(&self, space: Space) -> bool {
        !matches!((self.encoder, space), (Encoder::Jixel(_), Space::AdobeRgb))
    }

    /// A bare codestream of the image, coded on the calling thread alone.
    pub fn encode(
        &self,
        samples: &Samples,
        size: (usize, usize),
        space: Space,
        distance: f32,
    ) -> Vec<u8> {
        match self.encoder {
            Encoder::Libjxl { effort } => libjxl::encode(samples, size, space, effort, distance),
            Encoder::Jixel(speed) => {
                let config = EncodeConfig::default()
                    .with_distance(distance)
                    .with_speed(speed)
                    .with_num_threads(1);
                let config = match space {
                    Space::Srgb => config,
                    Space::DisplayP3 => config.with_color_encoding(ColorEncoding {
                        white_point: WhitePoint::D65,
                        // JPEG XL's own number for the P3 primaries, whatever the white.
                        primaries: Primaries::Smpte431,
                        transfer: TransferFunction::Srgb,
                        rendering_intent: RenderingIntent::Relative,
                    }),
                    Space::AdobeRgb => unreachable!("`codes` leaves it out"),
                };
                let (width, height) = size;
                match samples {
                    Samples::Eight(v) => jixel::encode_image(v, width, height, &config),
                    Samples::Sixteen(v) => jixel::encode_image_16bit(v, width, height, &config),
                }
                .expect("jixel codes the image")
            }
            Encoder::Meridian(tuning) => meridian(tuning, samples, size, space, distance),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (usize, usize) = (96, 64);

    /// Smooth, saturated and inside every space.
    fn image(sixteen: bool) -> Samples {
        let signal = (0..SIZE.0 * SIZE.1).flat_map(|i| {
            let (x, y) = ((i % SIZE.0) as f64 / 95.0, (i / SIZE.0) as f64 / 63.0);
            [0.2 + 0.7 * x, 0.3 + 0.4 * y, 0.85 - 0.6 * x * y]
        });
        if sixteen {
            Samples::Sixteen(signal.map(|v| (v * 65535.0) as u16).collect())
        } else {
            Samples::Eight(signal.map(|v| (v * 255.0) as u8).collect())
        }
    }

    /// Decoding in the source's own space gives the source back, so every arm tagged its stream as
    /// the space it was given, and the decoder converted to that same space.
    #[test]
    fn every_arm_is_shown_in_the_colours_it_was_given() {
        for arm in ARMS {
            for variant in VARIANTS.into_iter().filter(|v| arm.codes(v.space)) {
                let source = image(variant.sixteen);
                let stream = arm.encode(&source, SIZE, variant.space, 0.5);
                let shown = libjxl::decode(&stream, SIZE, variant.space);
                let errors = source.to_sixteen().into_iter().zip(shown);
                let mean = errors.map(|(a, b)| f64::from(a.abs_diff(b))).sum::<f64>()
                    / (SIZE.0 * SIZE.1 * 3) as f64
                    / 65535.0;
                assert!(mean < 0.006, "{} {}: {mean}", arm.name, variant.name);
            }
        }
    }

    #[test]
    fn a_name_sets_the_choices_it_lists() {
        let arm = arm("meridian:best+small+reach=1.5+b=3").unwrap();
        let Encoder::Meridian(Some(tuning)) = arm.encoder else {
            panic!("not Meridian with choices")
        };
        let mut expected = Tuning {
            small: true,
            edge_reach: 1.5,
            ..Tuning::default()
        };
        expected.balance.b = 3;
        assert_eq!(tuning, expected);
        assert!(super::arm("meridian:best+none-such=1").is_none());
    }

    #[test]
    fn a_name_sets_the_tables_and_the_rounding() {
        let arm = arm("meridian:best+format+even+rounding=0.5/0.7/0.1/0.4").unwrap();
        let Encoder::Meridian(Some(tuning)) = arm.encoder else {
            panic!("not Meridian with choices")
        };
        let mut expected = Tuning {
            thresholds: Some(Thresholds {
                low: 0.5,
                high: 0.7,
                chroma: 0.1,
                larger: 0.4,
            }),
            ..Tuning::default()
        };
        expected.balance.steps = format_steps();
        expected.balance.weights = Balance::USUAL.weights;
        expected.balance.sizes = Balance::USUAL.sizes;
        assert_eq!(tuning, expected);
        assert!(super::arm("meridian:best+rounding=0.5/0.7/0.1").is_none());
        assert!(super::arm("meridian:best+rounding=0.5/0.7/0.1/0.4/9").is_none());
    }

    #[test]
    fn a_larger_distance_makes_a_smaller_file() {
        for arm in ARMS {
            let source = image(false);
            let bytes = |distance| arm.encode(&source, SIZE, Space::Srgb, distance).len();
            assert!(bytes(2.0) < bytes(0.5), "{}", arm.name);
        }
    }
}
