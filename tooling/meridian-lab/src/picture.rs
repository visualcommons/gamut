//! From a developed master to the samples an encoder is given.
//!
//! A master is a 16-bit RGB TIFF holding linear light in Rec. 2020. Everything after it is computed
//! here, in this order: averaged down in linear light, converted to the colour space, clipped to it,
//! put through its transfer function and rounded.

use std::path::Path;

use gamut_color::lab::xyz_to_lab;
use gamut_color::linalg::{mat_inv_3x3, mat_mul3, matvec3};
use gamut_color::matrix::{rgb_to_xyz_matrix, xy_to_xyz};
use gamut_color::{RgbGamut, delta_e_2000};
use gamut_core::Rgb16;
use gamut_tiff::TiffDecoder;
use sha2::{Digest, Sha256};

use crate::space::Space;

/// How far below 0 or above 1 a channel must be to count as outside a gamut. The master's own
/// rounding reaches a few 1/65535.
const TOLERANCE: f64 = 1e-4;

/// The CIEDE2000 difference from which clipping a pixel counts as visible.
const VISIBLE: f64 = 1.0;

/// Linear Rec. 2020 light, 1 being the display's white.
pub struct Light {
    pub width: usize,
    pub height: usize,
    samples: Vec<[f32; 3]>,
}

/// The samples of one image, interleaved RGB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Samples {
    Eight(Vec<u8>),
    Sixteen(Vec<u16>),
}

impl Samples {
    /// As 16 bits, where an 8-bit sample `v` is `257 v`.
    pub fn to_sixteen(&self) -> Vec<u16> {
        match self {
            Self::Eight(samples) => samples.iter().map(|&v| u16::from(v) * 257).collect(),
            Self::Sixteen(samples) => samples.clone(),
        }
    }

    /// The SHA-256 of the samples, 16-bit ones in little endian.
    pub fn digest(&self) -> String {
        let mut hash = Sha256::new();
        match self {
            Self::Eight(samples) => hash.update(samples),
            Self::Sixteen(samples) => hash.update(little_endian(samples)),
        }
        hex(&hash.finalize())
    }
}

/// `samples` as bytes, little endian.
pub fn little_endian(samples: &[u16]) -> Vec<u8> {
    samples.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The share of an image's pixels that a gamut does not hold, in percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outside {
    /// Pixels with a channel outside 0..=1.
    pub any: f64,
    /// Pixels that clipping changes by a CIEDE2000 difference of 1 or more.
    pub visible: f64,
}

/// A master as the file holds it.
pub struct Master {
    pub width: usize,
    pub height: usize,
    samples: Vec<u16>,
}

impl Master {
    pub fn load(path: &Path) -> Result<Self, String> {
        let explain = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let file = std::fs::read(path).map_err(|e| explain(&e))?;
        let image = TiffDecoder::new()
            .decode_page_as::<Rgb16>(&file, 0)
            .map_err(|e| explain(&e))?;
        let size = image.dimensions();
        Ok(Self {
            width: size.width() as usize,
            height: size.height() as usize,
            samples: image.into_samples(),
        })
    }

    /// The SHA-256 of the samples alone: the file around them holds the time it was written.
    pub fn digest(&self) -> String {
        hex(&Sha256::digest(little_endian(&self.samples)))
    }

    pub fn light(&self) -> Light {
        let (pixels, _) = self.samples.as_chunks::<3>();
        Light {
            width: self.width,
            height: self.height,
            samples: pixels
                .iter()
                .map(|p| p.map(|v| f32::from(v) / 65535.0))
                .collect(),
        }
    }
}

/// The weights that average `from` samples into `to`: for each output, the first input it covers and
/// how much of each input from there on.
fn coverage(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let step = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let (start, end) = (i as f64 * step, ((i + 1) as f64 * step).min(from as f64));
            let first = start as usize;
            let last = (end.ceil() as usize).min(from);
            let weights = (first..last)
                .map(|j| ((end.min((j + 1) as f64) - start.max(j as f64)) / (end - start)) as f32)
                .collect();
            (first, weights)
        })
        .collect()
}

/// The matrix from linear `gamut` to XYZ.
pub fn to_xyz(gamut: RgbGamut) -> [[f64; 3]; 3] {
    let c = gamut.chromaticities();
    rgb_to_xyz_matrix(&c.primaries, c.white).expect("primaries that span a plane")
}

/// From linear `gamut` to CIELAB against its white.
pub fn lab(gamut: RgbGamut) -> impl Fn([f64; 3]) -> [f64; 3] {
    let (matrix, [x, y]) = (to_xyz(gamut), gamut.chromaticities().white);
    move |rgb| xyz_to_lab(matvec3(&matrix, rgb), xy_to_xyz(x, y))
}

/// The matrix from linear Rec. 2020 to linear `gamut`.
pub fn from_rec2020(gamut: RgbGamut) -> [[f64; 3]; 3] {
    let from_xyz = mat_inv_3x3(&to_xyz(gamut)).expect("an invertible matrix");
    mat_mul3(&from_xyz, &to_xyz(RgbGamut::Bt2020))
}

impl Light {
    /// `samples` row by row, in linear Rec. 2020.
    #[cfg(test)]
    pub fn new(width: usize, height: usize, samples: Vec<[f32; 3]>) -> Self {
        Self {
            width,
            height,
            samples,
        }
    }

    pub fn samples(&self) -> &[[f32; 3]] {
        &self.samples
    }

    /// Averages the image down until its long edge is `edge`; one that is no longer than that stays
    /// as it is. Every output pixel is the mean of the area it covers, so nothing rings and no value
    /// leaves the range of its inputs.
    pub fn shrink(self, edge: usize) -> Self {
        let long = self.width.max(self.height);
        if long <= edge {
            return self;
        }
        let scaled = |side: usize| ((side * edge * 2 + long) / (long * 2)).max(1);
        let (width, height) = (scaled(self.width), scaled(self.height));
        let columns = coverage(self.width, width);
        let mut samples = Vec::with_capacity(width * height);
        for (top, rows) in coverage(self.height, height) {
            let mut line = vec![[0f32; 3]; self.width];
            for (y, weight) in (top..).zip(&rows) {
                let row = &self.samples[y * self.width..][..self.width];
                for (sum, pixel) in line.iter_mut().zip(row) {
                    for (sum, v) in sum.iter_mut().zip(pixel) {
                        *sum += weight * v;
                    }
                }
            }
            for (left, weights) in &columns {
                let mut sum = [0f32; 3];
                for (pixel, weight) in line[*left..].iter().zip(weights) {
                    for (sum, v) in sum.iter_mut().zip(pixel) {
                        *sum += weight * v;
                    }
                }
                samples.push(sum);
            }
        }
        Self {
            width,
            height,
            samples,
        }
    }

    /// The image in `space`, clipped to it, at 8 or 16 bits.
    pub fn convert(&self, space: Space, sixteen: bool) -> Samples {
        let matrix = from_rec2020(space.gamut());
        let top = if sixteen { 65535.0 } else { 255.0 };
        let signal = self.samples.iter().flat_map(|pixel| {
            matvec3(&matrix, pixel.map(f64::from))
                .map(|v| (space.encode(v.clamp(0.0, 1.0)) * top).round())
        });
        if sixteen {
            Samples::Sixteen(signal.map(|v| v as u16).collect())
        } else {
            Samples::Eight(signal.map(|v| v as u8).collect())
        }
    }

    /// How much of the image `space` does not hold.
    pub fn outside(&self, space: Space) -> Outside {
        let gamut = space.gamut();
        let matrix = from_rec2020(gamut);
        let lab = lab(gamut);
        let (mut any, mut visible) = (0u32, 0u32);
        for pixel in &self.samples {
            let rgb = matvec3(&matrix, pixel.map(f64::from));
            if rgb
                .iter()
                .all(|v| (-TOLERANCE..=1.0 + TOLERANCE).contains(v))
            {
                continue;
            }
            any += 1;
            let clipped = rgb.map(|v| v.clamp(0.0, 1.0));
            if delta_e_2000(lab(rgb), lab(clipped)) >= VISIBLE {
                visible += 1;
            }
        }
        let percent = |count: u32| 100.0 * f64::from(count) / self.samples.len() as f64;
        Outside {
            any: percent(any),
            visible: percent(visible),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(width: usize, height: usize, samples: Vec<[f32; 3]>) -> Light {
        assert_eq!(samples.len(), width * height);
        Light {
            width,
            height,
            samples,
        }
    }

    #[test]
    fn grey_is_the_same_signal_in_srgb_and_p3() {
        let grey = light(3, 1, vec![[0.0; 3], [0.18; 3], [1.0; 3]]);
        let expected = Samples::Eight(vec![0, 0, 0, 118, 118, 118, 255, 255, 255]);
        assert_eq!(grey.convert(Space::Srgb, false), expected);
        assert_eq!(grey.convert(Space::DisplayP3, false), expected);
        let Samples::Sixteen(adobe) = grey.convert(Space::AdobeRgb, true) else {
            panic!("16 bits were asked for")
        };
        // 65535 * 0.18^(256/563) is 30049.73.
        assert_eq!(adobe[3], 30050);
    }

    #[test]
    fn sixteen_bits_repeat_an_eight_bit_sample() {
        let samples = Samples::Eight(vec![0, 1, 255]);
        assert_eq!(samples.to_sixteen(), [0, 257, 65535]);
    }

    #[test]
    fn a_colour_only_the_wider_gamuts_hold_is_counted_where_it_is_lost() {
        // The green primary of Display P3, in linear Rec. 2020, beside a grey.
        let c = RgbGamut::DisplayP3.chromaticities();
        let to_xyz = rgb_to_xyz_matrix(&c.primaries, c.white).unwrap();
        let rec2020 = {
            let c = RgbGamut::Bt2020.chromaticities();
            mat_inv_3x3(&rgb_to_xyz_matrix(&c.primaries, c.white).unwrap()).unwrap()
        };
        let green = matvec3(&mat_mul3(&rec2020, &to_xyz), [0.0, 1.0, 0.0]).map(|v| v as f32);
        let image = light(2, 1, vec![green, [0.5; 3]]);
        let half = Outside {
            any: 50.0,
            visible: 50.0,
        };
        assert_eq!(image.outside(Space::Srgb), half);
        assert_eq!(image.outside(Space::DisplayP3).any, 0.0);
    }

    #[test]
    fn shrinking_averages_light_over_the_area() {
        // 3 columns into 2: each output takes one whole column and half of the middle one.
        let image = light(3, 1, vec![[0.0; 3], [0.3; 3], [0.9; 3]]).shrink(2);
        assert_eq!((image.width, image.height), (2, 1));
        assert!((image.samples[0][0] - 0.1).abs() < 1e-6);
        assert!((image.samples[1][0] - 0.7).abs() < 1e-6);
    }

    #[test]
    fn shrinking_keeps_the_aspect_and_never_enlarges() {
        let flat = |w, h| light(w, h, vec![[0.25; 3]; w * h]);
        let image = flat(60, 41).shrink(20);
        assert_eq!((image.width, image.height), (20, 14));
        assert!(image.samples.iter().all(|p| (p[1] - 0.25).abs() < 1e-6));
        let small = flat(7, 5).shrink(20);
        assert_eq!((small.width, small.height), (7, 5));
    }
}
