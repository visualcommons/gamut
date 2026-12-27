//! How far a photograph reaches across the band between sRGB and a wider gamut.
//!
//! A share of pixels outside sRGB does not say whether they lie just past its edge or near the edge
//! of the wider gamut. Here each pixel is placed on the ray that leaves the grey of its own luminance
//! through it: 0 is where the ray leaves sRGB, 1 where it leaves the wider gamut.

use gamut_color::delta_e_2000;
use gamut_color::linalg::{mat_mul3, matvec3};

use crate::picture::{Light, from_rec2020, lab};
use crate::space::Space;

/// The hues a colour is put under, the nearest one of these.
pub const HUES: [&str; 6] = ["red", "yellow", "green", "cyan", "blue", "magenta"];

/// The CIEDE2000 width a ray's band must have to be counted: where the gamuts all but touch, a
/// position between them means nothing.
const BAND: f64 = 2.0;

/// One pixel in this many must get as far as a reach that is reported.
const ONE_IN: usize = 1000;

/// Where an image lies in the band between sRGB and a wider gamut.
#[derive(Debug, Clone, PartialEq)]
pub struct Reach {
    /// The share of all pixels at least halfway across, in percent.
    pub halfway: f64,
    /// Per hue of [`HUES`], the position that 0.1% of all the image's pixels reach or pass.
    pub hues: [f64; 6],
}

/// How many times `away` fits between `grey` and the edge of the unit cube.
fn room(grey: f64, away: [f64; 3]) -> f64 {
    away.iter()
        .map(|&d| match d {
            d if d > 0.0 => (1.0 - grey) / d,
            d if d < 0.0 => -grey / d,
            _ => f64::INFINITY,
        })
        .fold(f64::INFINITY, f64::min)
}

/// The number in [`HUES`] of a colour's difference from grey.
fn hue([r, g, b]: [f64; 3]) -> usize {
    let angle = (3f64.sqrt() * (g - b)).atan2(2.0 * r - g - b).to_degrees();
    (angle.rem_euclid(360.0) / 60.0).round() as usize % 6
}

impl Reach {
    pub fn of(image: &Light, space: Space) -> Self {
        let to_srgb = from_rec2020(Space::Srgb.gamut());
        let to_wide = from_rec2020(space.gamut());
        let to_xyz = mat_mul3(&crate::picture::to_xyz(space.gamut()), &to_wide);
        let lab = lab(space.gamut());
        let mut positions: [Vec<f64>; 6] = Default::default();
        for pixel in image.samples() {
            let pixel = pixel.map(f64::from);
            let grey = matvec3(&to_xyz, pixel)[1];
            let away = |matrix| matvec3(matrix, pixel).map(|v| v - grey);
            let (narrow, wide) = (away(&to_srgb), away(&to_wide));
            let (inner, outer) = (room(grey, narrow), room(grey, wide));
            if !(0.0..1.0).contains(&grey) || inner >= 1.0 || outer <= inner {
                continue;
            }
            let at = |times: f64| lab(wide.map(|d| grey + times * d));
            if delta_e_2000(at(inner), at(outer)) < BAND {
                continue;
            }
            let position = ((1.0 - inner) / (outer - inner)).min(1.0);
            positions[hue(wide)].push(position);
        }
        let pixels = image.width * image.height;
        let halfway = positions.iter().flatten().filter(|p| **p >= 0.5).count();
        let hues = positions.map(|mut hue| {
            hue.sort_by(|a, b| b.total_cmp(a));
            hue.get(pixels.div_ceil(ONE_IN) - 1).copied().unwrap_or(0.0)
        });
        Self {
            halfway: 100.0 * halfway as f64 / pixels as f64,
            hues,
        }
    }
}

#[cfg(test)]
mod tests {
    use gamut_color::linalg::mat_inv_3x3;

    use super::*;

    /// A row of pixels given in linear `space`.
    fn row(space: Space, pixels: &[[f64; 3]]) -> Light {
        let back = mat_inv_3x3(&from_rec2020(space.gamut())).unwrap();
        let samples = pixels.iter().map(|p| matvec3(&back, *p).map(|v| v as f32));
        Light::new(pixels.len(), 1, samples.collect())
    }

    #[test]
    fn a_colour_on_the_edge_of_the_wider_gamut_is_all_the_way_across() {
        for space in [Space::DisplayP3, Space::AdobeRgb] {
            let reach = Reach::of(&row(space, &[[0.0, 0.6, 0.0]]), space);
            assert!(reach.hues[2] > 0.999, "{space:?} {reach:?}");
            assert_eq!(reach.halfway, 100.0);
        }
    }

    #[test]
    fn a_colour_srgb_holds_has_not_entered_the_band() {
        let inside = row(
            Space::Srgb,
            &[[0.02, 0.6, 0.02], [0.5; 3], [0.0; 3], [1.0; 3]],
        );
        let none = Reach {
            halfway: 0.0,
            hues: [0.0; 6],
        };
        assert_eq!(Reach::of(&inside, Space::DisplayP3), none);
    }

    #[test]
    fn a_primary_is_put_under_its_own_hue() {
        let primaries = [
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 1.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
        ];
        assert_eq!(primaries.map(hue), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn fewer_than_one_pixel_in_a_thousand_reach_nothing() {
        let mut pixels = vec![[0.5; 3]; 2000];
        pixels[0] = [0.0, 0.6, 0.0];
        let one = Reach::of(&row(Space::DisplayP3, &pixels), Space::DisplayP3);
        assert_eq!(one.hues[2], 0.0);
        pixels[1] = pixels[0];
        let two = Reach::of(&row(Space::DisplayP3, &pixels), Space::DisplayP3);
        assert!(two.hues[2] > 0.999);
    }
}
