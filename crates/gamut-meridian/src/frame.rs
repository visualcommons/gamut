//! One VarDCT frame, from its header to its last section (ISO/IEC 18181-1, F and G).

use gamut_bitstream::jxl::{BitWriter, EntropyCode, Histogram, Prices};
use gamut_core::Result;
use gamut_jxl::codestream::{Channel, ContextTree, TreeProperty, table_of_contents};

use crate::chroma::TILE;
use crate::coded::{Area, Coded, Divided};
use crate::contexts::BlockContexts;
use crate::orders;
use crate::quant::Quantizer;
use crate::search::Search;
use crate::sharpen::sharpen;
use crate::tokens::{Model, Orders};
use crate::tuning::Tuning;
use crate::xyb::{BLOCK, Xyb};

/// The side of a group, in blocks.
const GROUP: usize = 32;
/// The side of an LF group, in blocks.
const LF_GROUP: usize = 256;

/// The differences the LF image's contexts are split at. They are those of the lossless encoder of
/// `gamut-jxl`; nothing here has been tuned.
const LF_THRESHOLDS: [i32; 7] = [-25, -9, -2, 0, 2, 8, 24];

/// Codes `image` for a Butteraugli distance: the frame's header, its table of contents and its
/// sections.
pub fn encode(mut image: Xyb, distance: f32, tuning: &Tuning) -> Result<Vec<u8>> {
    let finer: &[f32] = if tuning.uneven {
        &[1.0, 2.0, 3.0, 4.0]
    } else {
        &[1.0]
    };
    let blocks = image.columns * image.rows;
    let field: Vec<f32> = finer.iter().copied().cycle().take(blocks).collect();
    let (quantizer, multiples) = Quantizer::new(distance, &field, tuning.balance);
    if tuning.smoothing {
        let stride = image.columns * BLOCK;
        image.planes = image.planes.map(|plane| sharpen(&plane, stride));
    }
    let mut divided = Divided::new(&image, &quantizer, &multiples, tuning, None);
    let mut blocks = divided.quantized(&quantizer, None);
    let groups: Vec<Area> = blocks.areas(GROUP).collect();
    let model_of = |blocks: &Coded| {
        let mut model = Model::default_model();
        if tuning.orders {
            model.orders = orders::choose(&blocks.transforms, &model.contexts);
        }
        if tuning.contexts > 0 {
            model.contexts =
                BlockContexts::choose(&blocks.transforms, &model.orders, tuning.contexts);
        }
        let mut histograms = vec![Histogram::new(); model.contexts.contexts()];
        for group in &groups {
            blocks.symbols(group, &model, |s| histograms[s.context].add(s.value));
        }
        (model, histograms)
    };
    let (mut model, mut histograms) = model_of(&blocks);
    for _ in 0..tuning.searches {
        let prices = Prices::new(&histograms);
        let search = |bit_price| Search {
            prices: &prices,
            model: &model,
            bit_price,
        };
        if tuning.divide_again {
            let first = (&search(tuning.bit_price), &blocks.lf[..]);
            divided = Divided::new(&image, &quantizer, &multiples, tuning, Some(first));
        }
        blocks = divided.quantized(&quantizer, Some(&search(tuning.coefficient_price)));
        (model, histograms) = model_of(&blocks);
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
    write_global(&mut sections[0], &quantizer, &model.contexts);
    for area in blocks.areas(LF_GROUP) {
        let at = next(&mut sections);
        write_lf_group(&mut sections[at], &blocks, &area, tuning.edge_strength)?;
    }
    let at = next(&mut sections);
    let code = write_hf_global(&mut sections[at], groups.len(), &model.orders, &histograms);
    for group in &groups {
        let mut symbols = Vec::new();
        blocks.symbols(group, &model, |symbol| symbols.push(symbol));
        let at = next(&mut sections);
        // The one set of histograms takes no bits to choose.
        code.write_symbols(&mut sections[at], &symbols);
    }

    let sections: Vec<Vec<u8>> = sections.into_iter().map(BitWriter::finish).collect();
    let mut out = BitWriter::default();
    write_header(&mut out, tuning);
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
fn write_header(w: &mut BitWriter, tuning: &Tuning) {
    // Each field as its value and its size in bits.
    for (value, bits) in [
        (0, 1), // Not all default.
        (0, 2), // A regular frame.
        (0, 1), // VarDCT.
        (0, 2), // No flags.
        (0, 2), // No upsampling.
        (tuning.balance.x, 3),
        (tuning.balance.b, 3),
        (0, 2),                           // One pass.
        (0, 1),                           // The full image.
        (0, 2),                           // It replaces what is below it.
        (1, 1),                           // The last frame.
        (0, 2),                           // Unnamed.
        (0, 1),                           // The restoration filters are not all default:
        (u32::from(tuning.smoothing), 1), // smoothing,
    ] {
        w.put(value, bits);
    }
    if tuning.smoothing {
        // With the default kernel.
        w.put(0, 1);
    }
    w.put(tuning.edge_passes, 2);
    if tuning.edge_passes > 0 {
        // The default strengths, channel weights and noise levels.
        w.put(0, 3);
    }
    // No extensions of the filters.
    w.put(0, 2);
    // No extensions of this header.
    w.put(0, 2);
}

/// The section of what the whole frame shares.
fn write_global(w: &mut BitWriter, quantizer: &Quantizer, contexts: &BlockContexts) {
    // The default LF steps.
    w.put(1, 1);
    quantizer.write(w);
    contexts.write(w);
    // The default chroma from luma, and no tree for the Modular sub-streams.
    w.put(0b01, 2);
}

/// The section of one LF group: its LF image, and the transforms and quantisation of its blocks.
fn write_lf_group(
    w: &mut BitWriter,
    blocks: &Coded,
    area: &Area,
    edge_strength: i32,
) -> Result<()> {
    let (width, height) = (area.xs.len(), area.ys.len());
    // No finer steps than the global ones.
    w.put(0, 2);
    let lf = [1, 0, 2].map(|c| {
        area.ys
            .clone()
            .flat_map(|y| &blocks.lf[y * blocks.columns..][area.xs.clone()])
            .map(|samples| samples[c])
            .collect::<Vec<_>>()
    });
    write_channels(
        w,
        &[(width, &lf[0]), (width, &lf[1]), (width, &lf[2])],
        &LF_THRESHOLDS,
    )?;

    // The number of transforms, of at most one to each block, less 1.
    let count = blocks.within(area).count();
    w.put(
        count as u32 - 1,
        (width * height).next_power_of_two().ilog2(),
    );
    let tiles = width.div_ceil(TILE);
    let shares = blocks.shares_within(area);
    let [in_x, in_b] = [0, 1].map(|c| shares.iter().map(|s| s[c]).collect::<Vec<_>>());
    let transforms = blocks.kinds_and_quantisers(area);
    let sharpness = vec![edge_strength; width * height];
    write_channels(
        w,
        &[
            (tiles, &in_x),
            (tiles, &in_b),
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
fn write_hf_global(
    w: &mut BitWriter,
    groups: usize,
    orders: &Orders,
    histograms: &[Histogram],
) -> EntropyCode {
    // The default tables and one set of histograms.
    w.put(1, 1);
    w.put(0, groups.next_power_of_two().ilog2());
    orders::write(w, orders);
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
        write_header(&mut w, &Tuning::PLAIN);
        w.put(1, 1);
        let expected = 3u32 << 8 | 2 << 11 | 1 << 19 | 1 << 30;
        assert_eq!(w.finish(), expected.to_le_bytes());
    }
}
