//! What is compared: the encoders, the colour variants and the distances.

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
enum Encoder {
    Libjxl { effort: i64 },
    Jixel(Speed),
}

const fn libjxl(name: &'static str, effort: i64) -> Arm {
    Arm {
        name,
        encoder: Encoder::Libjxl { effort },
    }
}

/// `libjxl-e7` is the bar. The others are context.
pub const ARMS: [Arm; 4] = [
    libjxl("libjxl-e7", 7),
    libjxl("libjxl-e5", 5),
    libjxl("libjxl-e9", 9),
    Arm {
        name: "jixel-slow",
        encoder: Encoder::Jixel(Speed::Slow),
    },
];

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
    fn a_larger_distance_makes_a_smaller_file() {
        for arm in ARMS {
            let source = image(false);
            let bytes = |distance| arm.encode(&source, SIZE, Space::Srgb, distance).len();
            assert!(bytes(2.0) < bytes(0.5), "{}", arm.name);
        }
    }
}
