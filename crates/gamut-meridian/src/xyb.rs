//! From the source's samples to XYB, the colour space a lossy JPEG XL frame is coded in.

use gamut_color::RgbGamut;
use gamut_color::linalg::{mat_inv_3x3, mat_mul3};
use gamut_color::matrix::rgb_to_xyz_matrix;
use gamut_color::transfer::{adobe_rgb_eotf_standard, srgb_eotf};
use gamut_core::{Error, Result};
use gamut_jxl::{ColorSpec, JxlImageRef, JxlSamples};

/// The side of a block, in pixels.
pub const BLOCK: usize = 8;

/// From linear sRGB, 1 being 255 nits, to the three cone-like responses (ISO/IEC 18181-1, L.2;
/// libjxl v0.13.0, `lib/jxl/cms/opsin_params.h`).
const ABSORBANCE: [[f64; 3]; 3] = [
    [0.30, 0.622, 0.078],
    [0.23, 0.692, 0.078],
    [
        0.243_422_689_245_478_2,
        0.204_767_444_244_968_2,
        0.551_809_866_509_553_6,
    ],
];
/// What is added to each response before its cube root.
const BIAS: f32 = 0.003_793_073_3;

/// An image in XYB, padded to whole blocks by repeating its last column and row.
#[derive(Debug, Clone, PartialEq)]
pub struct Xyb {
    /// The width in blocks.
    pub columns: usize,
    /// The height in blocks.
    pub rows: usize,
    /// X, Y and B, row by row.
    pub planes: [Vec<f32>; 3],
}

/// A curve from a sample in 0..=1 to light in 0..=1.
type Eotf = fn(f64) -> f64;

/// The curve that turns a sample into light, and the primaries of that light, or `None` for a colour
/// encoding this encoder does not take.
pub fn source(color: ColorSpec) -> Option<(Eotf, RgbGamut)> {
    match color {
        ColorSpec::Srgb => Some((srgb_eotf, RgbGamut::Srgb)),
        ColorSpec::DisplayP3 => Some((srgb_eotf, RgbGamut::DisplayP3)),
        ColorSpec::AdobeRgb => Some((adobe_rgb_eotf_standard, RgbGamut::AdobeRgb)),
        _ => None,
    }
}

/// The matrix from linear light in `gamut` to the cone-like responses. All three gamuts have the D65
/// white, so none is adapted.
fn absorbance(gamut: RgbGamut) -> Option<[[f32; 3]; 3]> {
    let to_xyz = |gamut: RgbGamut| {
        let c = gamut.chromaticities();
        rgb_to_xyz_matrix(&c.primaries, c.white)
    };
    let to_srgb = mat_mul3(&mat_inv_3x3(&to_xyz(RgbGamut::Srgb)?)?, &to_xyz(gamut)?);
    Some(mat_mul3(&ABSORBANCE, &to_srgb).map(|row| row.map(|v| v as f32)))
}

/// XYB of one pixel of linear light.
fn to_xyb(matrix: &[[f32; 3]; 3], light: [f32; 3]) -> [f32; 3] {
    let [l, m, s] = matrix.map(|row| {
        let response = row[0] * light[0] + row[1] * light[1] + row[2] * light[2];
        // A colour outside sRGB can have a response a little below zero.
        (response + BIAS).max(0.0).cbrt() - BIAS.cbrt()
    });
    [(l - m) / 2.0, f32::midpoint(l, m), s]
}

impl Xyb {
    /// Converts an RGB image whose samples have `bit_depth` bits.
    pub fn new(image: &JxlImageRef<'_>, encoding: ColorSpec, bit_depth: u32) -> Result<Self> {
        let unsupported = |what| Error::unsupported(env!("CARGO_PKG_NAME"), what);
        let color = || unsupported("Meridian: colour encoding");
        let (eotf, gamut) = source(encoding).ok_or_else(color)?;
        let matrix = absorbance(gamut).ok_or_else(color)?;
        let top = (1u32 << bit_depth) - 1;
        let light: Vec<f32> = (0..=top)
            .map(|v| eotf(f64::from(v) / f64::from(top)) as f32)
            .collect();
        let light = |sample: usize| {
            light.get(sample).copied().ok_or_else(|| {
                Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "Meridian: a sample exceeds the coded bit depth",
                )
            })
        };
        let size = image.dimensions();
        let (width, height) = (size.width() as usize, size.height() as usize);
        let (columns, rows) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
        let stride = columns * BLOCK;
        let mut planes = [(); 3].map(|()| Vec::with_capacity(stride * rows * BLOCK));
        let mut line = Vec::with_capacity(width * 3);
        for y in 0..height {
            let row = y * width * 3..(y + 1) * width * 3;
            line.clear();
            match image.samples() {
                JxlSamples::U8(all) => line.extend(all[row].iter().map(|&v| usize::from(v))),
                JxlSamples::U16(all) => line.extend(all[row].iter().map(|&v| usize::from(v))),
                _ => return Err(unsupported("Meridian: sample type")),
            }
            for &[r, g, b] in line.as_chunks::<3>().0 {
                let xyb = to_xyb(&matrix, [light(r)?, light(g)?, light(b)?]);
                for (plane, value) in planes.iter_mut().zip(xyb) {
                    plane.push(value);
                }
            }
            for plane in &mut planes {
                let last = plane[plane.len() - 1];
                plane.resize((y + 1) * stride, last);
            }
        }
        for plane in &mut planes {
            let last = plane.len() - stride;
            for _ in height..rows * BLOCK {
                plane.extend_from_within(last..last + stride);
            }
        }
        Ok(Self {
            columns,
            rows,
            planes,
        })
    }
}

/// The contrast, in units of Y, below which a block counts as plain.
const PLAIN: f32 = 1.0 / 400.0;
/// What a block is described by: see [`Xyb::traits`].
pub const TRAITS: usize = 4;

impl Xyb {
    /// Numbers that say how visible errors are in each block, each less its mean over the image: the
    /// base-2 logarithm of the contrast of Y, that of the least contrast among the block and its
    /// neighbours, the mean of Y, and the logarithm of the contrast of B less Y.
    pub fn traits(&self) -> Vec<[f32; TRAITS]> {
        let stride = self.columns * BLOCK;
        // The mean and the contrast of the samples that `value` gives.
        let measure = |x: usize, y: usize, value: &dyn Fn(usize) -> f32| {
            let at = |i: usize| value((y * BLOCK + i / BLOCK) * stride + x * BLOCK + i % BLOCK);
            let area = (BLOCK * BLOCK) as f32;
            let mean = (0..BLOCK * BLOCK).map(at).sum::<f32>() / area;
            let squares = (0..BLOCK * BLOCK).map(|i| (at(i) - mean) * (at(i) - mean));
            (mean, ((squares.sum::<f32>() / area).sqrt() + PLAIN).log2())
        };
        let [_, luma, blue] = &self.planes;
        let places = (0..self.rows).flat_map(|y| (0..self.columns).map(move |x| (x, y)));
        let mut traits: Vec<[f32; TRAITS]> = places
            .clone()
            .map(|(x, y)| {
                let (mean, contrast) = measure(x, y, &|i| luma[i]);
                let (_, chroma) = measure(x, y, &|i| blue[i] - luma[i]);
                [contrast, contrast, mean, chroma]
            })
            .collect();
        let least: Vec<f32> = places
            .map(|(x, y)| {
                let rows = y.saturating_sub(1)..(y + 2).min(self.rows);
                let columns = x.saturating_sub(1)..(x + 2).min(self.columns);
                rows.flat_map(|y| columns.clone().map(move |x| y * self.columns + x))
                    .map(|i| traits[i][0])
                    .fold(f32::INFINITY, f32::min)
            })
            .collect();
        for (traits, least) in traits.iter_mut().zip(least) {
            traits[1] = least;
        }
        for t in 0..TRAITS {
            let mean = traits.iter().map(|traits| traits[t]).sum::<f32>() / traits.len() as f32;
            for traits in &mut traits {
                traits[t] -= mean;
            }
        }
        traits
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{Dimensions, PixelFormat};

    use super::*;

    fn converted(width: u32, height: u32, samples: &[u8], color: ColorSpec) -> Xyb {
        let size = Dimensions::new(width, height).unwrap();
        let samples = JxlSamples::U8(samples);
        let image = JxlImageRef::new(PixelFormat::Rgb8, size, samples).unwrap();
        Xyb::new(&image, color, 8).unwrap()
    }

    /// White is (0, cbrt(1 + bias) - cbrt(bias)) in X and Y, and B equals Y.
    #[test]
    fn greys_have_no_x_and_equal_y_and_b() {
        for color in [ColorSpec::Srgb, ColorSpec::DisplayP3, ColorSpec::AdobeRgb] {
            let xyb = converted(2, 1, &[0, 0, 0, 255, 255, 255], color);
            let [x, y, b] = &xyb.planes;
            assert_eq!((x[0], y[0], b[0]), (0.0, 0.0, 0.0));
            assert!(x[1].abs() < 1e-6, "{color:?} {}", x[1]);
            assert!((y[1] - 0.845_308).abs() < 1e-5, "{color:?} {}", y[1]);
            assert!((b[1] - y[1]).abs() < 1e-6, "{color:?} {}", b[1]);
        }
    }

    /// By hand for linear red: responses 0.3, 0.23 and 0.243423.
    #[test]
    fn red_is_what_the_matrix_says() {
        let xyb = converted(1, 1, &[255, 0, 0], ColorSpec::Srgb);
        let root = |v: f32| (v + BIAS).cbrt() - BIAS.cbrt();
        let expected = [
            (root(0.3) - root(0.23)) / 2.0,
            (root(0.3) + root(0.23)) / 2.0,
            root(0.243_422_69),
        ];
        for (plane, expected) in xyb.planes.iter().zip(expected) {
            assert!((plane[0] - expected).abs() < 1e-6);
        }
    }

    /// The same colour, given in sRGB and in the wider spaces' own samples, is the same XYB.
    #[test]
    fn a_wider_space_moves_the_same_sample_away_from_grey() {
        let x = |color| converted(1, 1, &[255, 0, 0], color).planes[0][0];
        assert!(x(ColorSpec::DisplayP3) > x(ColorSpec::Srgb));
        assert!(x(ColorSpec::AdobeRgb) > x(ColorSpec::Srgb));
    }

    /// Four by two blocks, each a chessboard of single pixels in Y and a weaker one in B less Y, but for a
    /// plain first block.
    #[test]
    fn a_block_is_told_by_its_contrasts_and_its_mean() {
        let (columns, rows) = (4, 2);
        let at = |i: usize| (i % 32 / BLOCK, i / 32 / BLOCK, (i % 32 + i / 32) % 2);
        let mean = |x: usize, y: usize| 0.1 * x as f32 + 0.3 * y as f32;
        let wave = |i: usize, strength: f32| match at(i) {
            (0, 0, _) => 0.0,
            (_, _, 0) => strength,
            _ => -strength,
        };
        let luma: Vec<f32> = (0..32 * 16)
            .map(|i| mean(at(i).0, at(i).1) + wave(i, 0.1))
            .collect();
        let blue = luma.iter().enumerate();
        let blue = blue.map(|(i, y)| y + 0.2 + wave(i, 0.05)).collect();
        let xyb = Xyb {
            columns,
            rows,
            planes: [vec![0.0; 32 * 16], luma, blue],
        };
        let level = |strength: f32| (strength + 1.0 / 400.0).log2();
        let mut expected: Vec<[f32; TRAITS]> = Vec::new();
        for y in 0..rows {
            for x in 0..columns {
                let of = |strength: f32, plain: bool| level(if plain { 0.0 } else { strength });
                let plain = (x, y) == (0, 0);
                // The plain block is a neighbour of those next to it, slantwise too.
                expected.push([of(0.1, plain), of(0.1, x < 2), mean(x, y), of(0.05, plain)]);
            }
        }
        for (t, name) in ["contrast", "least", "mean", "chroma"].iter().enumerate() {
            let all = expected.iter().map(|traits| traits[t]).sum::<f32>() / 8.0;
            for (i, (found, expected)) in xyb.traits().iter().zip(&expected).enumerate() {
                let expected = expected[t] - all;
                assert!(
                    (found[t] - expected).abs() < 1e-3,
                    "{name} of {i}: {} {expected}",
                    found[t]
                );
            }
        }
    }

    #[test]
    fn the_last_column_and_row_fill_the_blocks() {
        let samples: Vec<u8> = (0..9 * 2 * 3).map(|v| v * 4).collect();
        let xyb = converted(9, 2, &samples, ColorSpec::Srgb);
        assert_eq!((xyb.columns, xyb.rows), (2, 1));
        for plane in &xyb.planes {
            assert_eq!(plane.len(), 16 * 8);
            assert_eq!(plane[9..16], [plane[8]; 7]);
            assert_ne!(plane[8], plane[7]);
            assert_eq!(plane[2 * 16..3 * 16], plane[16..2 * 16]);
            assert_eq!(plane[7 * 16..], plane[16..2 * 16]);
        }
    }

    #[test]
    fn a_sample_above_the_coded_depth_is_refused() {
        let size = Dimensions::new(1, 1).unwrap();
        for (sample, fits) in [(1023, true), (1024, false)] {
            let samples = [sample; 3];
            let samples = JxlSamples::U16(&samples);
            let image = JxlImageRef::new(PixelFormat::Rgb16, size, samples).unwrap();
            assert_eq!(Xyb::new(&image, ColorSpec::Srgb, 10).is_ok(), fits);
        }
    }

    #[test]
    fn other_colour_encodings_are_refused() {
        for color in [ColorSpec::LinearSrgb, ColorSpec::Pq, ColorSpec::Hlg] {
            assert!(source(color).is_none());
        }
    }
}
