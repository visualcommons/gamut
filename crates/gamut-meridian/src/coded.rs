//! From an image in XYB to the numbers a frame codes.

use core::ops::Range;

use gamut_bitstream::jxl::Symbol;

use crate::choose::{Judge, Placed, SQUARE};
use crate::chroma::{self, Shares, Spectrum, TILE};
use crate::dct::Dct;
use crate::quant::Quantizer;
use crate::shape::Shape;
use crate::tokens::{self, Orders, Transform};
use crate::tuning::Tuning;
use crate::xyb::{BLOCK, Xyb};

/// A part of the image, in blocks.
#[derive(Debug, Clone)]
pub struct Area {
    pub xs: Range<usize>,
    pub ys: Range<usize>,
}

/// The parts of `side` blocks a side of an image of `columns` by `rows` blocks, row by row; those at the
/// right and bottom may be smaller.
pub fn areas(columns: usize, rows: usize, side: usize) -> impl Iterator<Item = Area> {
    let span = move |start: usize, end: usize| start..(start + side).min(end);
    (0..rows).step_by(side).flat_map(move |y| {
        (0..columns).step_by(side).map(move |x| Area {
            xs: span(x, columns),
            ys: span(y, rows),
        })
    })
}

/// The quantised image.
#[derive(Debug, Clone)]
pub struct Coded {
    /// The size in blocks.
    pub columns: usize,
    pub rows: usize,
    /// The LF image: X, Y and B of each block, row by row.
    pub lf: Vec<[i32; 3]>,
    /// The transforms, in the order of their first blocks, row by row.
    pub transforms: Vec<Transform>,
    /// What each tile takes from Y, row by row.
    pub shares: Vec<Shares>,
}

impl Coded {
    /// Transforms and quantises `image`, with each block's multiple of the global scale.
    pub fn new(image: &Xyb, quantizer: &Quantizer, multiples: &[u32], tuning: &Tuning) -> Self {
        let dct = Dct::new();
        let judge = Judge::new(quantizer, tuning);
        let (columns, rows) = (image.columns, image.rows);
        let spectrum = |shape: Shape, x: usize, y: usize| {
            let stride = columns * BLOCK;
            let start = (y * stride + x) * BLOCK;
            // The finest that any of its blocks asks for.
            let blocks = (y..y + shape.rows())
                .flat_map(|y| &multiples[y * columns + x..][..shape.columns()]);
            Spectrum {
                shape,
                hf: blocks.copied().max().unwrap_or(1),
                coefficients: [0, 1, 2]
                    .map(|c| dct.forward(shape, &image.planes[c], start, stride)),
            }
        };
        let fit = |spectra: &[Spectrum]| {
            if tuning.chroma {
                chroma::fit(quantizer, spectra)
            } else {
                Shares::default()
            }
        };
        let mut lf = vec![[0; 3]; columns * rows];
        let mut transforms = Vec::new();
        let mut all_shares = Vec::new();
        for tile in areas(columns, rows, TILE) {
            let (left, top) = (tile.xs.start, tile.ys.start);
            let places = tile
                .ys
                .clone()
                .flat_map(|y| tile.xs.clone().map(move |x| (x, y)));
            let smallest: Vec<Placed> = places
                .map(|(x, y)| Placed {
                    x,
                    y,
                    spectrum: spectrum(Shape::ONE, x, y),
                })
                .collect();
            let mut placed = smallest;
            if tuning.longest > 1 {
                let spectra: Vec<Spectrum> = placed.into_iter().map(|p| p.spectrum).collect();
                let shares = fit(&spectra);
                placed = Vec::new();
                for square in areas(tile.xs.len(), tile.ys.len(), SQUARE) {
                    let (x, y) = (left + square.xs.start, top + square.ys.start);
                    let (_, divided) = judge.divide(
                        (0, 0),
                        (square.xs.len(), square.ys.len()),
                        SQUARE,
                        shares,
                        &|shape, dx, dy| spectrum(shape, x + dx, y + dy),
                    );
                    placed.extend(divided.into_iter().map(|p| Placed {
                        x: x + p.x,
                        y: y + p.y,
                        spectrum: p.spectrum,
                    }));
                }
            }
            let (places, spectra): (Vec<_>, Vec<_>) =
                placed.into_iter().map(|p| ((p.x, p.y), p.spectrum)).unzip();
            let shares = fit(&spectra);
            all_shares.push(shares);
            let [share_x, share_b] = chroma::factors(shares);
            for ((x, y), spectrum) in places.into_iter().zip(spectra) {
                let Spectrum {
                    shape,
                    hf,
                    coefficients,
                } = spectrum;
                let means = [0, 1, 2].map(|c| dct.means(shape, &coefficients[c]));
                let [in_x, in_y, in_b] = &means;
                for (i, ((x_mean, y_mean), b_mean)) in in_x.iter().zip(in_y).zip(in_b).enumerate() {
                    let (dx, dy) = (i % shape.columns(), i / shape.columns());
                    lf[(y + dy) * columns + x + dx] = quantizer.lf([*x_mean, *y_mean, *b_mean]);
                }
                let (luma, decoded) = quantizer.luma(shape, hf, &coefficients[1]);
                let chroma = |c: usize, share| {
                    quantizer.chroma(shape, c, hf, &coefficients[c], &decoded, share)
                };
                transforms.push(Transform {
                    x,
                    y,
                    shape,
                    hf,
                    coefficients: [chroma(0, share_x), luma, chroma(2, share_b)],
                });
            }
        }
        transforms.sort_unstable_by_key(|t| (t.y, t.x));
        Self {
            columns,
            rows,
            lf,
            transforms,
            shares: all_shares,
        }
    }

    /// The parts of `side` blocks a side, row by row.
    pub fn areas(&self, side: usize) -> impl Iterator<Item = Area> + use<> {
        areas(self.columns, self.rows, side)
    }

    /// The transforms of `area`, which none crosses the edge of.
    pub fn within<'a>(&'a self, area: &'a Area) -> impl Iterator<Item = &'a Transform> {
        let from = self.transforms.partition_point(|t| t.y < area.ys.start);
        self.transforms[from..]
            .iter()
            .take_while(|t| t.y < area.ys.end)
            .filter(|t| area.xs.contains(&t.x))
    }

    /// The symbols of the coefficients of `area`.
    pub fn symbols(&self, area: &Area, orders: &Orders, emit: impl FnMut(Symbol)) {
        let first = (area.xs.start, area.ys.start);
        tokens::group(self.within(area), first, area.xs.len(), orders, emit);
    }
}
