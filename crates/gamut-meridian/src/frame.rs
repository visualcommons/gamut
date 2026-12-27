//! One VarDCT frame, from its header to its last section (ISO/IEC 18181-1, F and G).

use core::ops::Range;

use gamut_bitstream::jxl::{BitWriter, EntropyCode, Histogram, Symbol};
use gamut_core::Result;
use gamut_jxl::codestream::{Channel, ContextTree, TreeProperty, table_of_contents};

use crate::dct::Dct;
use crate::quant::{B_SCALE, Quantizer, X_SCALE};
use crate::tokens::{self, Block, CONTEXTS};
use crate::xyb::Xyb;

/// The side of a group, in blocks.
const GROUP: usize = 32;
/// The side of an LF group, in blocks.
const LF_GROUP: usize = 256;
/// The side of a chroma-from-luma tile, in blocks.
const TILE: usize = 8;

/// The differences the LF image's contexts are split at. They are those of the lossless encoder of
/// `gamut-jxl`; nothing here has been tuned.
const LF_THRESHOLDS: [i32; 7] = [-25, -9, -2, 0, 2, 8, 24];

/// The quantised blocks of the image, row by row.
struct Blocks {
    columns: usize,
    rows: usize,
    blocks: Vec<Block>,
}

/// A part of the image, in blocks.
struct Area {
    xs: Range<usize>,
    ys: Range<usize>,
}

impl Blocks {
    /// Transforms and quantises `image`.
    fn new(image: &Xyb, quantizer: &Quantizer) -> Self {
        let dct = Dct::new();
        let blocks = (0..image.rows)
            .flat_map(|y| (0..image.columns).map(move |x| (x, y)))
            .map(|(x, y)| quantizer.block(&[0, 1, 2].map(|c| dct.forward(&image.block(c, x, y)))))
            .collect();
        Self {
            columns: image.columns,
            rows: image.rows,
            blocks,
        }
    }

    /// The parts of `side` blocks a side, row by row; those at the right and bottom may be smaller.
    fn areas(&self, side: usize) -> impl Iterator<Item = Area> {
        let (columns, rows) = (self.columns, self.rows);
        let span = move |start: usize, end: usize| start..(start + side).min(end);
        (0..rows).step_by(side).flat_map(move |y| {
            (0..columns).step_by(side).map(move |x| Area {
                xs: span(x, columns),
                ys: span(y, rows),
            })
        })
    }

    /// The blocks of `area`, row by row.
    fn within(&self, area: &Area) -> impl Iterator<Item = &Block> {
        let xs = area.xs.clone();
        area.ys
            .clone()
            .flat_map(move |y| &self.blocks[y * self.columns..][xs.clone()])
    }

    /// The symbols of the coefficients of `area`.
    fn symbols(&self, area: &Area, emit: impl FnMut(Symbol)) {
        let blocks: Vec<Block> = self.within(area).copied().collect();
        tokens::group(&blocks, area.xs.len(), emit);
    }
}

/// Codes `image` for a Butteraugli distance: the frame's header, its table of contents and its
/// sections.
pub fn encode(image: &Xyb, distance: f32) -> Result<Vec<u8>> {
    let quantizer = Quantizer::new(distance);
    let blocks = Blocks::new(image, &quantizer);
    let groups: Vec<Area> = blocks.areas(GROUP).collect();
    let mut histograms = vec![Histogram::new(); CONTEXTS];
    for group in &groups {
        blocks.symbols(group, |s| histograms[s.context].add(s.value));
    }

    let mut sections = vec![BitWriter::default()];
    // An image of one group is one section, with no padding inside.
    let split = groups.len() > 1;
    let next = |sections: &mut Vec<BitWriter>| {
        if split {
            sections.push(BitWriter::default());
        }
        sections.len() - 1
    };
    write_global(&mut sections[0], &quantizer);
    for area in blocks.areas(LF_GROUP) {
        let at = next(&mut sections);
        write_lf_group(&mut sections[at], &blocks, &area, &quantizer)?;
    }
    let at = next(&mut sections);
    let code = write_hf_global(&mut sections[at], groups.len(), &histograms);
    for group in &groups {
        let mut symbols = Vec::new();
        blocks.symbols(group, |symbol| symbols.push(symbol));
        let at = next(&mut sections);
        // The one set of histograms takes no bits to choose.
        code.write_symbols(&mut sections[at], &symbols);
    }

    let sections: Vec<Vec<u8>> = sections.into_iter().map(BitWriter::finish).collect();
    let mut out = BitWriter::default();
    write_header(&mut out);
    // The sections are not permuted.
    out.put(0, 1);
    out.align();
    out.put_bytes(&table_of_contents(sections.iter().map(Vec::len))?);
    for section in &sections {
        out.put_bytes(section);
    }
    Ok(out.finish())
}

/// The header of the only frame: VarDCT, the full image, replacing what is below it.
fn write_header(w: &mut BitWriter) {
    // Each field as its value and its size in bits.
    for (value, bits) in [
        (0, 1), // Not all default.
        (0, 2), // A regular frame.
        (0, 1), // VarDCT.
        (0, 2), // No flags.
        (0, 2), // No upsampling.
        (X_SCALE, 3),
        (B_SCALE, 3),
        (0, 2), // One pass.
        (0, 1), // The full image.
        (0, 2), // It replaces what is below it.
        (1, 1), // The last frame.
        (0, 2), // Unnamed.
        (0, 1), // The restoration filters are not all default:
        (0, 1), // no smoothing,
        (0, 2), // no edge-preserving filter
        (0, 2), // and no extensions.
        (0, 2), // No extensions of this header either.
    ] {
        w.put(value, bits);
    }
}

/// The section of what the whole frame shares.
fn write_global(w: &mut BitWriter, quantizer: &Quantizer) {
    // The default LF steps.
    w.put(1, 1);
    quantizer.write(w);
    // The default block contexts and chroma from luma, and no tree for the Modular sub-streams.
    w.put(0b011, 3);
}

/// The section of one LF group: its LF image, and the transforms and quantisation of its blocks.
fn write_lf_group(
    w: &mut BitWriter,
    blocks: &Blocks,
    area: &Area,
    quantizer: &Quantizer,
) -> Result<()> {
    let (width, height) = (area.xs.len(), area.ys.len());
    let count = width * height;
    // No finer steps than the global ones.
    w.put(0, 2);
    let lf = [1, 0, 2].map(|c| blocks.within(area).map(|b| b[c][0]).collect::<Vec<_>>());
    write_channels(
        w,
        &[(width, &lf[0]), (width, &lf[1]), (width, &lf[2])],
        &LF_THRESHOLDS,
    )?;

    // The number of transforms, one to each block here, less 1.
    w.put(count as u32 - 1, count.next_power_of_two().ilog2());
    let tiles = width.div_ceil(TILE);
    // No change from the default chroma from luma, in X and in B.
    let factors = vec![0; tiles * height.div_ceil(TILE)];
    // The kind of each transform, 0 for 8 x 8, and then its quantiser less 1.
    let mut transforms = vec![0; count];
    transforms.resize(2 * count, quantizer.hf as i32 - 1);
    let sharpness = vec![0; count];
    write_channels(
        w,
        &[
            (tiles, &factors),
            (tiles, &factors),
            (count, &transforms),
            (width, &sharpness),
        ],
        &[],
    )
}

/// Writes planes, each given by its width and samples, as a Modular sub-stream, in contexts split by
/// channel and then by the two neighbour differences at `thresholds`.
fn write_channels(
    w: &mut BitWriter,
    planes: &[(usize, &Vec<i32>)],
    thresholds: &[i32],
) -> Result<()> {
    let channels = planes
        .iter()
        .map(|(width, samples)| Channel::new(*width, samples))
        .collect::<Result<Vec<_>>>()?;
    let by = |property, thresholds: &[i32], below: ContextTree| {
        // From the least threshold up: what is not above one was not above any before it.
        thresholds.iter().rev().fold(below.clone(), |above, &at| {
            ContextTree::split(property, at, above, below.clone())
        })
    };
    let tree = by(
        TreeProperty::NorthWestLessNorth,
        thresholds,
        ContextTree::Leaf,
    );
    let tree = by(TreeProperty::WestLessNorthWest, thresholds, tree);
    // One threshold fewer than there are channels.
    let last: Vec<i32> = (0i32..).zip(&channels[1..]).map(|(i, _)| i).collect();
    let tree = by(TreeProperty::Channel, &last, tree);
    let stream = tree.encode(&channels);
    w.put_bits(stream.bytes(), stream.bit_len());
    Ok(())
}

/// The section of what the high frequencies share: their steps, orders and distributions.
fn write_hf_global(w: &mut BitWriter, groups: usize, histograms: &[Histogram]) -> EntropyCode {
    // The default tables, one set of histograms, and the natural order for every transform.
    w.put(1, 1);
    w.put(0, groups.next_power_of_two().ilog2());
    w.put(2, 2);
    EntropyCode::write(w, histograms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 30 bits, from the lowest: 8 zeros, the scales 3 and 2, 5 zeros, the last-frame flag and
    /// 10 zeros.
    #[test]
    fn the_header_is_30_bits() {
        let mut w = BitWriter::default();
        write_header(&mut w);
        w.put(1, 1);
        let expected = 3u32 << 8 | 2 << 11 | 1 << 19 | 1 << 30;
        assert_eq!(w.finish(), expected.to_le_bytes());
    }
}
