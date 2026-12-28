//! From an image in XYB to the numbers a frame codes.

use core::ops::Range;

use gamut_bitstream::jxl::Symbol;

use crate::choose::{Judge, Placed, SQUARE};
use crate::chroma::{self, Shares, Spectrum, TILE};
use crate::dct::Dct;
use crate::quant::{Quantizer, nearest};
use crate::search::{Search, cheapest};
use crate::shape::Shape;
use crate::tokens::{self, Orders, Transform};
use crate::tuning::Tuning;
use crate::xyb::{BLOCK, Xyb};

/// The estimated bits of a multiple of the global scale that is not the usual one.
const BITS_FOR_MULTIPLE: f32 = 3.0;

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

/// The image divided into transforms, before their coefficients are quantised.
#[derive(Debug, Clone)]
pub struct Divided {
    /// The size in blocks.
    columns: usize,
    rows: usize,
    /// The transforms, in the order of their first blocks, row by row, each with the share of Y in its X
    /// and in its B.
    placed: Vec<(Placed, [f32; 2])>,
    /// What each tile takes from Y, row by row.
    shares: Vec<Shares>,
}

/// The quantised image.
#[derive(Debug, Clone)]
pub struct Coded {
    /// The size in blocks.
    pub columns: usize,
    pub rows: usize,
    /// The LF image: X, Y and B of each block, row by row.
    pub lf: Vec<[i32; 3]>,
    /// What X and B of the LF image take from Y.
    pub lf_shares: Shares,
    /// The transforms, in the order of their first blocks, row by row.
    pub transforms: Vec<Transform>,
    /// What each tile takes from Y, row by row.
    pub shares: Vec<Shares>,
}

impl Divided {
    /// Divides `image`, with each block's multiple of the global scale, by an estimate of the bits or at
    /// the prices of a search.
    pub fn new(
        image: &Xyb,
        quantizer: &Quantizer,
        multiples: &[u32],
        prices: &[f32],
        tuning: &Tuning,
        search: Option<&Search<'_>>,
    ) -> Self {
        let dct = Dct::new();
        let judge = Judge::new(quantizer, tuning, search);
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
                price: (y..y + shape.rows())
                    .flat_map(|y| &prices[y * columns + x..][..shape.columns()])
                    .sum::<f32>()
                    / shape.blocks() as f32,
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
        let mut all = Vec::new();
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
            all.extend(
                places
                    .into_iter()
                    .zip(spectra)
                    .map(|((x, y), spectrum)| (Placed { x, y, spectrum }, chroma::factors(shares))),
            );
        }
        all.sort_unstable_by_key(|(placed, _)| (placed.y, placed.x));
        Self {
            columns,
            rows,
            placed: all,
            shares: all_shares,
        }
    }

    /// Quantises the coefficients: to the nearest step, or as `search` finds best.
    pub fn quantized(
        &self,
        quantizer: &Quantizer,
        search: Option<&Search<'_>>,
        trials: u32,
        fit_lf: bool,
    ) -> Coded {
        let dct = Dct::new();
        let visible = quantizer.visibilities();
        let mut lf_means = vec![[0.0; 3]; self.columns * self.rows];
        let mut transforms = Vec::new();
        for (Placed { x, y, spectrum }, shares) in &self.placed {
            let Spectrum {
                shape,
                hf,
                price,
                coefficients,
            } = spectrum;
            let (shape, hf) = (*shape, *hf);
            let means = [0, 1, 2].map(|c| dct.means(shape, &coefficients[c]));
            let [in_x, in_y, in_b] = &means;
            for (i, ((x_mean, y_mean), b_mean)) in in_x.iter().zip(in_y).zip(in_b).enumerate() {
                let (dx, dy) = (i % shape.columns(), i / shape.columns());
                lf_means[(y + dy) * self.columns + x + dx] = [*x_mean, *y_mean, *b_mean];
            }
            // The cost and the steps of the three channels at a multiple of the global scale.
            let code = |tried: u32| {
                let round = |c: usize, exact: Vec<f32>| match search {
                    Some(search) => {
                        // An error in steps of `tried` weighs less if they are finer.
                        let finer = hf as f32 / tried as f32;
                        let visible = visible[shape.size()][c].iter().map(|v| v * finer);
                        let visible: Vec<f32> = visible.collect();
                        search.at_price(*price).round(shape, c, &exact, &visible)
                    }
                    None => (0.0, exact.into_iter().map(nearest).collect()),
                };
                let luma = round(1, quantizer.in_steps(shape, 1, tried, &coefficients[1]));
                let taken = quantizer.taken(shape, tried, &luma.1);
                let chroma = |c: usize, share: f32| {
                    let rest: Vec<f32> = coefficients[c]
                        .iter()
                        .zip(&taken)
                        .map(|(v, y)| v - share * y)
                        .collect();
                    round(c, quantizer.in_steps(shape, c, tried, &rest))
                };
                let (x, b) = (chroma(0, shares[0]), chroma(2, shares[1]));
                (luma.0 + x.0 + b.0, (tried, [x.1, luma.1, b.1]))
            };
            let trials = if search.is_some() { trials } else { 0 };
            let tried = hf.saturating_sub(trials).max(1)..=(hf + trials).min(256);
            // Another than the usual multiple takes bits to name, each time.
            let named = |multiple: u32| {
                let price = search.map_or(0.0, |search| search.bit_price * price);
                price * BITS_FOR_MULTIPLE * f32::from(u8::from(multiple != hf))
            };
            let all = tried
                .map(code)
                .map(|(cost, coded)| (cost + named(coded.0), coded));
            let Some((hf, coefficients)) = cheapest(all) else {
                continue;
            };
            transforms.push(Transform {
                x: *x,
                y: *y,
                shape,
                hf,
                coefficients,
            });
        }
        let lf_shares = if fit_lf {
            chroma::fit_lf(quantizer, &lf_means, self.columns)
        } else {
            Shares::default()
        };
        let factors = chroma::factors(lf_shares);
        let lf = lf_means
            .into_iter()
            .map(|means| quantizer.lf(means, factors));
        Coded {
            columns: self.columns,
            rows: self.rows,
            lf: lf.collect(),
            lf_shares,
            transforms,
            shares: self.shares.clone(),
        }
    }
}

impl Coded {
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

    /// What each tile of `area` takes from Y, row by row. The area starts at a tile.
    pub fn shares_within(&self, area: &Area) -> Vec<Shares> {
        let tiles = |blocks: &Range<usize>| blocks.start / TILE..blocks.end.div_ceil(TILE);
        self.shares
            .chunks(self.columns.div_ceil(TILE))
            .take(tiles(&area.ys).end)
            .skip(tiles(&area.ys).start)
            .flat_map(|row| &row[tiles(&area.xs)])
            .copied()
            .collect()
    }

    /// The format's number for the kind of each transform of `area`, and then the multiple of each less
    /// 1.
    pub fn kinds_and_quantisers(&self, area: &Area) -> Vec<i32> {
        let kinds = self.within(area).map(|t| t.shape.code());
        kinds
            .chain(self.within(area).map(|t| t.hf as i32 - 1))
            .collect()
    }

    /// The symbols of the coefficients of `area`.
    pub fn symbols(&self, area: &Area, orders: &Orders, emit: impl FnMut(Symbol)) {
        let first = (area.xs.start, area.ys.start);
        tokens::group(self.within(area), first, area.xs.len(), orders, emit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_has_its_own_transforms_and_tiles() {
        // 20 by 18 blocks are 3 tiles by 3. Each transform is one block, with a multiple of its own.
        let (columns, rows) = (20, 18);
        let transform = |i: usize| Transform {
            x: i % columns,
            y: i / columns,
            shape: Shape::ONE,
            hf: i as u32 + 1,
            coefficients: Default::default(),
        };
        let coded = Coded {
            columns,
            rows,
            lf_shares: Shares::default(),
            lf: Vec::new(),
            transforms: (0..columns * rows).map(transform).collect(),
            shares: (0..9).map(|i| [i, -i]).collect(),
        };
        let areas: Vec<Area> = coded.areas(8).collect();
        assert_eq!(areas.len(), 9);
        // The last is 4 blocks wide and 2 high, from (16, 16).
        let firsts = [336, 337, 338, 339, 356, 357, 358, 359];
        assert_eq!(
            coded.kinds_and_quantisers(&areas[8]),
            [[0; 8], firsts].concat()
        );
        // The four tiles at the bottom right.
        let right = Area {
            xs: 8..20,
            ys: 8..18,
        };
        assert_eq!(
            coded.shares_within(&right),
            [[4, -4], [5, -5], [7, -7], [8, -8]]
        );
        assert_eq!(coded.shares_within(&areas[3]), [[3, -3]]);
    }
}
