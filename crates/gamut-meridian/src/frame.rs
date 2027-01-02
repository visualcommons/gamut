//! One VarDCT frame, from its header to its last section (ISO/IEC 18181-1, F and G).

use gamut_bitstream::jxl::{BitWriter, EntropyCode, Histogram, Prices};
use gamut_core::Result;
use gamut_jxl::codestream::{Channel, ContextTree, Predictor, TreeProperty, table_of_contents};

use crate::chroma::{Shares, TILE};
use crate::coded::{Area, Coded, Divided};
use crate::orders;
use crate::quant::{Quantizer, to_half};
use crate::search::Search;
use crate::shape::SIZES;
use crate::sharpen::sharpen;
use crate::tokens::{self, CONTEXTS, Orders};
use crate::tuning::Tuning;
use crate::xyb::{BLOCK, TRAITS, Xyb};

/// The side of a group, in blocks.
const GROUP: usize = 32;
/// The side of an LF group, in blocks.
const LF_GROUP: usize = 256;

/// The differences the LF image's contexts are split at. They are those of the lossless encoder of
/// `gamut-jxl`; nothing here has been tuned.
const LF_THRESHOLDS: [i32; 7] = [-25, -9, -2, 0, 2, 8, 24];
/// The errors of the weighted predictor that they are split at instead, in eighths. They are libjxl's
/// (`lib/jxl/modular/encoding/enc_encoding.cc`, the fixed tree for LF images).
const LF_ERRORS: [i32; 33] = [
    -500, -392, -255, -191, -127, -95, -63, -47, -31, -23, -15, -11, -7, -4, -3, -1, 0, 1, 3, 5, 7,
    11, 15, 23, 31, 47, 63, 95, 127, 191, 255, 392, 500,
];
/// Codes `image` for a Butteraugli distance: the frame's header, its table of contents and its
/// sections.
pub fn encode(mut image: Xyb, distance: f32, tuning: &Tuning) -> Result<Vec<u8>> {
    let finer: &[f32] = if tuning.uneven {
        &[1.0, 2.0, 3.0, 4.0]
    } else {
        &[1.0]
    };
    let blocks = image.columns * image.rows;
    let traits = image.traits();
    // 2 to the sum of a block's traits, each times its factor.
    let power = |traits: &[f32; TRAITS], factors: [f32; TRAITS]| {
        let terms = traits.iter().zip(factors).map(|(t, factor)| t * factor);
        terms.sum::<f32>().exp2()
    };
    let field = finer.iter().copied().cycle().take(blocks).zip(&traits);
    let field: Vec<f32> = field
        .map(|(finer, traits)| finer / power(traits, tuning.trait_steps))
        .collect();
    let block_prices: Vec<f32> = traits
        .iter()
        .map(|traits| power(traits, tuning.trait_prices))
        .collect();
    let (quantizer, multiples) = Quantizer::new(distance, &field, tuning.balance);
    if tuning.smoothing {
        let stride = image.columns * BLOCK;
        image.planes = image.planes.map(|plane| sharpen(&plane, stride));
    }
    let mut divided = Divided::new(&image, &quantizer, &multiples, &block_prices, tuning, None);
    let mut blocks = divided.quantized(&quantizer, None, 0, tuning.fit_lf, 0.0);
    let groups: Vec<Area> = blocks.areas(GROUP).collect();
    let statistics = |blocks: &Coded| {
        let orders = if tuning.orders {
            orders::choose(&blocks.transforms)
        } else {
            tokens::default_orders()
        };
        let mut histograms = vec![Histogram::new(); CONTEXTS];
        for group in &groups {
            blocks.symbols(group, &orders, |s| histograms[s.context].add(s.value));
        }
        (orders, histograms)
    };
    let (mut orders, mut histograms) = statistics(&blocks);
    for _ in 0..tuning.searches {
        let prices = Prices::new(&histograms);
        let search = |bit_price| Search {
            prices: &prices,
            orders: &orders,
            bit_price,
            loss: tuning.loss.into(),
            thresholds: tuning.thresholds,
        };
        if tuning.divide_again {
            let first = search(tuning.bit_price);
            divided = Divided::new(
                &image,
                &quantizer,
                &multiples,
                &block_prices,
                tuning,
                Some(&first),
            );
        }
        blocks = divided.quantized(
            &quantizer,
            Some(&search(tuning.coefficient_price)),
            tuning.trials,
            tuning.fit_lf,
            tuning.lf_price,
        );
        (orders, histograms) = statistics(&blocks);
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
    write_global(&mut sections[0], &quantizer, blocks.lf_shares);
    for area in blocks.areas(LF_GROUP) {
        let at = next(&mut sections);
        write_lf_group(&mut sections[at], &blocks, &area, tuning)?;
    }
    let at = next(&mut sections);
    let mut used = [false; SIZES];
    for transform in &blocks.transforms {
        used[transform.shape.size()] = true;
    }
    quantizer.write_tables(&mut sections[at], used);
    let code = write_hf_global(&mut sections[at], groups.len(), &orders, &histograms);
    for group in &groups {
        let mut symbols = Vec::new();
        blocks.symbols(group, &orders, |symbol| symbols.push(symbol));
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
        if tuning.rough_lf {
            // The LF image is not smoothed: a number of 8 bits, 17 and on.
            ((128 - 17) << 2 | 2, 10)
        } else {
            (0, 2) // No flags.
        },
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
        // The default strengths and channel weights.
        w.put(0, 2);
        let reaches = tuning.edge_reach != 1.0;
        w.put(u32::from(reaches), 1);
        if reaches {
            // The noise levels: what a step is taken for, and the rest as it is by default.
            for level in [0.46 * tuning.edge_reach, 0.9, 6.5, 2.0 / 3.0] {
                w.put(u32::from(to_half(level)), 16);
            }
        }
    }
    // No extensions of the filters.
    w.put(0, 2);
    // No extensions of this header.
    w.put(0, 2);
}

/// The section of what the whole frame shares.
fn write_global(w: &mut BitWriter, quantizer: &Quantizer, lf_shares: Shares) {
    quantizer.write(w);
    // The default map of block contexts.
    w.put(1, 1);
    // Chroma from luma: the default, or the default in all but the LF image.
    let default = lf_shares == Shares::default();
    w.put(u32::from(default), 1);
    if !default {
        // The unit 1/84, and then shares of 0 in X and 1 in B, as 16-bit floats.
        w.put(0, 2);
        w.put(0, 16);
        w.put(0x3C00, 16);
        for share in lf_shares {
            w.put((share + 128) as u32, 8);
        }
    }
    // No tree for the Modular sub-streams.
    w.put(0, 1);
}

/// The section of one LF group: its LF image, and the transforms and quantisation of its blocks.
fn write_lf_group(w: &mut BitWriter, blocks: &Coded, area: &Area, tuning: &Tuning) -> Result<()> {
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
    let tree = if tuning.weighted {
        split_by(
            TreeProperty::WeightedError,
            &LF_ERRORS,
            leaf(Predictor::Weighted),
        )
    } else {
        let tree = split_by(
            TreeProperty::NorthWestLessNorth,
            &LF_THRESHOLDS,
            leaf(Predictor::Gradient),
        );
        split_by(TreeProperty::WestLessNorthWest, &LF_THRESHOLDS, tree)
    };
    write_channels(
        w,
        tuning.learned,
        lf.iter().map(|samples| (width, samples, tree.clone())),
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
    let sharpness = vec![tuning.edge_strength; width * height];
    // A kind is a name, and not an amount: it goes by the one before it.
    let mut seen = transforms[..count].to_vec();
    seen.sort_unstable();
    seen.dedup();
    // One threshold fewer than there are kinds.
    seen.pop();
    let kinds = if tuning.weighted {
        ContextTree::split(
            TreeProperty::Row,
            0,
            leaf(Predictor::Zero),
            split_by(TreeProperty::West, &seen, leaf(Predictor::Zero)),
        )
    } else {
        leaf(Predictor::Gradient)
    };
    let gradient = || leaf(Predictor::Gradient);
    write_channels(
        w,
        tuning.learned,
        [
            (tiles, &in_x, gradient()),
            (tiles, &in_b, gradient()),
            (count, &transforms, kinds),
            (width, &sharpness, gradient()),
        ],
    )
}

/// One context.
const fn leaf(predictor: Predictor) -> ContextTree {
    ContextTree::Leaf(predictor)
}

/// The tree that divides `property` at each of `thresholds`, from the least up, and goes on to `below`
/// in every part.
fn split_by(property: TreeProperty, thresholds: &[i32], below: ContextTree) -> ContextTree {
    // What is not above one threshold was not above any before it.
    thresholds.iter().rev().fold(below.clone(), |above, &at| {
        ContextTree::split(property, at, above, below.clone())
    })
}

/// Writes planes, each given by its width, its samples and the tree for its contexts, as a Modular
/// sub-stream.
fn write_channels<'a>(
    w: &mut BitWriter,
    learned: bool,
    planes: impl IntoIterator<Item = (usize, &'a Vec<i32>, ContextTree)>,
) -> Result<()> {
    let mut channels = Vec::new();
    let mut trees = Vec::new();
    for (width, samples, tree) in planes {
        channels.push(Channel::new(width, samples)?);
        trees.push(tree);
    }
    let last = trees.pop().unwrap_or(leaf(Predictor::Zero));
    let numbered: Vec<_> = (0i32..).zip(trees).collect();
    let tree = numbered.into_iter().rfold(last, |above, (channel, own)| {
        ContextTree::split(TreeProperty::Channel, channel, above, own)
    });
    let tree = if learned {
        ContextTree::learned(&channels)
    } else {
        tree
    };
    let stream = tree.encode(&channels);
    w.put_bits(stream.bytes(), stream.bit_len());
    Ok(())
}

/// What the high frequencies share after their steps: the orders and distributions.
fn write_hf_global(
    w: &mut BitWriter,
    groups: usize,
    orders: &Orders,
    histograms: &[Histogram],
) -> EntropyCode {
    // One set of histograms.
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

    /// Four numbers of 16 bits more, of which the first is the reach times 0.46, and the format's default is
    /// not stated.
    #[test]
    fn a_filter_that_reaches_further_states_its_noise_levels() {
        let header = |edge_reach: f32| {
            let mut w = BitWriter::default();
            let tuning = Tuning {
                edge_passes: 1,
                edge_reach,
                ..Tuning::PLAIN
            };
            write_header(&mut w, &tuning);
            (w.bit_len(), w.finish())
        };
        let (usual, _) = header(1.0);
        let (bits, bytes) = header(2.0);
        assert_eq!(bits, usual + 4 * 16);
        let all = bytes
            .iter()
            .rev()
            .fold(0u128, |all, byte| all << 8 | u128::from(*byte));
        // Only the 4 bits for no extensions come after them.
        let level = |i: usize| (all >> (bits - 4 - 64 + 16 * i)) as u16;
        // 0.92, 0.9, 6.5 and 2 / 3 as 16-bit floats.
        assert_eq!([0, 1, 2, 3].map(level), [0x3B5C, 0x3B33, 0x4680, 0x3955]);
    }
}
