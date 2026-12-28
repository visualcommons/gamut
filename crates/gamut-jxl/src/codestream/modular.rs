//! Modular sub-streams (ISO/IEC 18181-1, H): planes of integers, each predicted from its neighbours,
//! and a decision tree that picks the context each residual is coded in.

use gamut_bitstream::jxl::{BitWriter, Histogram, Symbol, write_stream};
use gamut_core::{Error, Result};

use super::BitString;
use super::weighted::Weighted;

/// Contexts of the tree's own stream (H.4.2).
const TREE_SPLIT_VALUE: usize = 0;
const TREE_PROPERTY: usize = 1;
const TREE_PREDICTOR: usize = 2;
const TREE_OFFSET: usize = 3;
const TREE_MULTIPLIER_LOG: usize = 4;
const TREE_MULTIPLIER_BITS: usize = 5;
/// How many contexts the tree's own stream has.
const TREE_CONTEXTS: usize = 6;

/// The magnitude every sample stays below, so that no prediction or residual leaves 32 bits.
const SAMPLE_LIMIT: u32 = 1 << 29;

/// Maps signed to unsigned so that small magnitudes stay small: 0, -1, 1, -2, 2, …
const fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

/// One plane of a Modular sub-stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel<'a> {
    /// The samples in a row: at least one.
    width: usize,
    /// Whole rows of samples, first to last.
    samples: &'a [i32],
}

impl<'a> Channel<'a> {
    /// A plane of rows of `width` samples.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error unless `samples` is
    /// one or more whole rows, each sample below 2^29 in magnitude.
    pub fn new(width: usize, samples: &'a [i32]) -> Result<Self> {
        let error = |message| Err(Error::invalid_input(env!("CARGO_PKG_NAME"), message));
        // `None` for a width of 0.
        if samples.is_empty() || samples.len().checked_rem(width) != Some(0) {
            return error("JXL: a channel is not one or more whole rows");
        }
        if samples.iter().any(|s| s.unsigned_abs() >= SAMPLE_LIMIT) {
            return error("JXL: a channel's sample is not below 2^29 in magnitude");
        }
        Ok(Self::rows(width, samples))
    }

    /// [`new`](Self::new) for samples known to pass.
    pub(crate) const fn rows(width: usize, samples: &'a [i32]) -> Self {
        Self { width, samples }
    }
}

/// How a sample is predicted from the ones before it. The values are the format's own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[repr(u8)]
pub enum Predictor {
    /// As zero, for numbers that stand for things rather than amounts.
    Zero = 0,
    /// West plus north less north-west, clamped between the first two.
    Gradient = 5,
    /// The mean of four predictions, each weighted by how well it did nearby. It suits smooth planes.
    Weighted = 6,
}

/// What a [`ContextTree`] compares with a threshold: a property of a sample's place or of its
/// neighbours. The values are the format's own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[repr(u8)]
pub enum TreeProperty {
    /// The index of the sample's channel in its sub-stream.
    Channel = 0,
    /// The sample's row.
    Row = 2,
    /// The west neighbour.
    West = 7,
    /// The west neighbour less the north-west one.
    WestLessNorthWest = 10,
    /// The north-west neighbour less the north one.
    NorthWestLessNorth = 11,
    /// The largest error of [`Predictor::Weighted`] among the west, north, north-west and north-east
    /// neighbours, in eighths, less than zero where the prediction was too low.
    WeightedError = 15,
}

/// The properties that change from sample to sample.
const LOCAL: [TreeProperty; 5] = [
    TreeProperty::Row,
    TreeProperty::West,
    TreeProperty::WestLessNorthWest,
    TreeProperty::NorthWestLessNorth,
    TreeProperty::WeightedError,
];

/// The decision tree that picks the context a residual is coded in. Each leaf is a context of its
/// own; contexts whose statistics are alike then share a distribution.
///
/// ```
/// use gamut_jxl::codestream::{Channel, ContextTree, Predictor, TreeProperty};
///
/// // One context for the first channel, another for those after it.
/// let leaf = ContextTree::Leaf(Predictor::Gradient);
/// let tree = ContextTree::split(TreeProperty::Channel, 0, leaf.clone(), leaf);
/// let (luma, chroma) = ([10, 11, 12, 13], [0, 0]);
/// let stream = tree.encode(&[Channel::new(2, &luma)?, Channel::new(1, &chroma)?]);
/// assert!(stream.bit_len() <= 8 * stream.bytes().len());
/// # Ok::<(), gamut_core::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContextTree {
    /// A context, and how the samples in it are predicted.
    Leaf(Predictor),
    /// A decision.
    Split {
        /// What is compared.
        property: TreeProperty,
        /// What it is compared with.
        threshold: i32,
        /// Where a property greater than the threshold leads.
        above: Box<Self>,
        /// Where any other leads.
        below: Box<Self>,
    },
}

impl ContextTree {
    /// The tree that goes to `above` where `property` is greater than `threshold`, and to `below`
    /// elsewhere.
    #[must_use]
    pub fn split(property: TreeProperty, threshold: i32, above: Self, below: Self) -> Self {
        Self::Split {
            property,
            threshold,
            above: Box::new(above),
            below: Box::new(below),
        }
    }

    /// Codes `channels` losslessly as a Modular sub-stream that carries this tree and its own
    /// distributions.
    ///
    /// No transform is applied. The sizes of the channels are not in the stream: they are the ones a decoder expects
    /// at that place of the frame. A decoder may refuse a tree of more nodes than about a sixteenth
    /// of the samples plus 1024.
    ///
    /// Time grows with the number of distinct thresholds of a property, and memory with the product of
    /// the numbers of all properties but the channel.
    #[must_use]
    pub fn encode(&self, channels: &[Channel<'_>]) -> BitString {
        let mut w = BitWriter::default();
        // Its own tree rather than the frame's, the default parameters of the weighted predictor,
        // and no transforms.
        w.put(0b10, 2);
        w.put(0, 2);
        // A sub-stream of no channels ends here.
        if !channels.is_empty() {
            let tree = FlatTree::new(self);
            tree.write(&mut w);
            let mut symbols = Vec::new();
            residuals(channels, &tree, |symbol| symbols.push(symbol));
            write_stream(&mut w, &symbols, tree.contexts());
        }
        BitString {
            len: w.bit_len(),
            bytes: w.finish(),
        }
    }
}

/// One node of a [`FlatTree`].
#[derive(Debug, Clone, Copy)]
enum Node {
    /// A context, by its number, and its predictor.
    Leaf(usize, Predictor),
    /// A decision. After it and `skipped` other nodes come the node that a property above the
    /// threshold leads to, and then the one for the rest.
    Split {
        property: TreeProperty,
        threshold: i32,
        skipped: usize,
    },
}

/// A [`ContextTree`] breadth first, as the stream has it and as coding a sample walks it. Contexts are
/// numbered in that order.
#[derive(Debug, Clone)]
pub(crate) struct FlatTree {
    /// The nodes, the root first.
    nodes: Vec<Node>,
    /// How many of them are leaves.
    contexts: usize,
}

impl FlatTree {
    /// Flattens `tree`.
    pub(crate) fn new(tree: &ContextTree) -> Self {
        let mut found = vec![tree];
        let mut flat = Self {
            nodes: Vec::new(),
            contexts: 0,
        };
        // Every node is visited once, in the order it was found.
        while let Some(&node) = found.get(flat.nodes.len()) {
            flat.nodes.push(match node {
                ContextTree::Leaf(predictor) => {
                    flat.contexts += 1;
                    Node::Leaf(flat.contexts - 1, *predictor)
                }
                ContextTree::Split {
                    property,
                    threshold,
                    above,
                    below,
                } => {
                    let skipped = found.len() - flat.nodes.len() - 1;
                    found.extend([&**above, &**below]);
                    Node::Split {
                        property: *property,
                        threshold: *threshold,
                        skipped,
                    }
                }
            });
        }
        flat
    }

    /// How many contexts there are.
    pub(crate) const fn contexts(&self) -> usize {
        self.contexts
    }

    /// The context of a sample of `channel` with the [`LOCAL`] properties given, and its predictor.
    fn leaf(&self, channel: usize, local: &[i32]) -> (usize, Predictor) {
        // What is left of the nodes shrinks with every one visited, and the last is a leaf.
        let mut nodes = self.nodes.as_slice();
        while let [node, later @ ..] = nodes {
            match *node {
                Node::Leaf(context, predictor) => return (context, predictor),
                Node::Split {
                    property,
                    threshold,
                    skipped,
                } => {
                    let mut values = LOCAL.iter().zip(local);
                    let value = values
                        .find_map(|(&of, &value)| (of == property).then_some(value))
                        .unwrap_or(channel as i32);
                    nodes = &later[skipped + usize::from(value <= threshold)..];
                }
            }
        }
        (0, Predictor::Zero)
    }

    /// The ascending thresholds of `wanted`, each once.
    fn thresholds(&self, wanted: TreeProperty) -> Vec<i32> {
        let mut thresholds: Vec<i32> = self
            .nodes
            .iter()
            .filter_map(|node| match *node {
                Node::Split {
                    property,
                    threshold,
                    ..
                } if property == wanted => Some(threshold),
                _ => None,
            })
            .collect();
        thresholds.sort_unstable();
        thresholds.dedup();
        thresholds
    }

    /// The integers of the tree's coded form.
    fn symbols(&self) -> Vec<Symbol> {
        let symbol = |(context, value)| Symbol { context, value };
        let mut symbols = Vec::new();
        for node in &self.nodes {
            match *node {
                Node::Leaf(_, predictor) => symbols.extend(
                    [
                        (TREE_PROPERTY, 0),
                        (TREE_PREDICTOR, predictor as u32),
                        (TREE_OFFSET, 0),
                        (TREE_MULTIPLIER_LOG, 0),
                        (TREE_MULTIPLIER_BITS, 0),
                    ]
                    .map(symbol),
                ),
                Node::Split {
                    property,
                    threshold,
                    ..
                } => symbols.extend(
                    [
                        (TREE_PROPERTY, property as u32 + 1),
                        (TREE_SPLIT_VALUE, zigzag(threshold)),
                    ]
                    .map(symbol),
                ),
            }
        }
        symbols
    }

    /// Writes the tree as a stream of its own.
    pub(crate) fn write(&self, w: &mut BitWriter) {
        write_stream(w, &self.symbols(), TREE_CONTEXTS);
    }

    /// One empty histogram per context.
    pub(crate) fn histograms(&self) -> Vec<Histogram> {
        vec![Histogram::new(); self.contexts]
    }
}

/// The contexts of one channel in a table, which a sample reaches without walking the tree.
#[derive(Debug, Clone)]
struct ContextTable {
    /// The thresholds of each of the [`LOCAL`] properties. How many of them a value exceeds is its
    /// bucket.
    thresholds: [Vec<i32>; 5],
    /// The context and the predictor of each set of buckets, the last property's varying fastest.
    leaves: Vec<(usize, Predictor)>,
}

impl ContextTable {
    /// The table of `tree` for `channel`.
    fn new(tree: &FlatTree, channel: usize) -> Self {
        let thresholds = LOCAL.map(|property| tree.thresholds(property));
        // The largest value in each bucket stands for all of it.
        let mut sets: Vec<Vec<i32>> = vec![Vec::new()];
        for thresholds in &thresholds {
            let buckets = [thresholds, &[i32::MAX][..]].concat();
            sets = sets
                .iter()
                .flat_map(|set| {
                    buckets
                        .iter()
                        .map(move |&value| [set, &[value][..]].concat())
                })
                .collect();
        }
        Self {
            thresholds,
            leaves: sets.iter().map(|set| tree.leaf(channel, set)).collect(),
        }
    }

    /// The context and the predictor of a sample with the [`LOCAL`] properties given.
    fn leaf(&self, local: [i32; 5]) -> (usize, Predictor) {
        let at = self
            .thresholds
            .iter()
            .zip(local)
            .fold(0, |at, (thresholds, value)| {
                let bucket = thresholds.iter().filter(|&&t| value > t).count();
                at * (thresholds.len() + 1) + bucket
            });
        self.leaves[at]
    }

    /// Whether the weighted predictor is needed, as one or for its errors.
    fn is_weighted(&self) -> bool {
        let [.., errors] = &self.thresholds;
        !errors.is_empty()
            || self
                .leaves
                .iter()
                .any(|(_, predictor)| *predictor == Predictor::Weighted)
    }
}

/// Hands every residual of `channels` to `code` in coded order, with its context in `tree`.
pub(crate) fn residuals(channels: &[Channel<'_>], tree: &FlatTree, mut code: impl FnMut(Symbol)) {
    for (index, channel) in channels.iter().enumerate() {
        let table = ContextTable::new(tree, index);
        let mut weighted = table.is_weighted().then(|| Weighted::new(channel.width));
        let mut above: Option<&[i32]> = None;
        for (y, row) in (0i32..).zip(channel.samples.chunks_exact(channel.width)) {
            // Outside the plane a neighbour takes the value of the nearest one inside it.
            let mut west = above.map_or(0, |above| above[0]);
            let mut north_west = west;
            for (x, &sample) in row.iter().enumerate() {
                let north = above.map_or(west, |above| above[x]);
                let (mut error, mut mean) = (0, 0);
                if let Some(weighted) = &mut weighted {
                    let north_east = above.and_then(|above| above.get(x + 1)).copied();
                    (mean, error) = weighted.predict(x, [north, west, north_east.unwrap_or(north)]);
                    weighted.learn(x, sample);
                }
                let (context, predictor) =
                    table.leaf([y, west, west - north_west, north_west - north, error]);
                let predicted = match predictor {
                    Predictor::Zero => 0,
                    Predictor::Gradient => {
                        (west + north - north_west).clamp(west.min(north), west.max(north))
                    }
                    Predictor::Weighted => mean,
                };
                code(Symbol {
                    context,
                    // A weighted mean may be so far out that this wraps, and a decoder's sum wraps back.
                    value: zigzag(sample.wrapping_sub(predicted)),
                });
                west = sample;
                north_west = above.map_or(west, |above| above[x]);
            }
            if let Some(weighted) = &mut weighted {
                weighted.end_row();
            }
            above = Some(row);
        }
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::{
        Channel, ContextTable, ContextTree, FlatTree, Predictor, Symbol, TREE_PROPERTY,
        TREE_SPLIT_VALUE, TreeProperty,
    };

    const LEAF: ContextTree = ContextTree::Leaf(Predictor::Gradient);

    /// The leaf a decoder reaches (H.4.2), reading only the tree's coded form: nodes come breadth
    /// first, and leaves are numbered in that order.
    fn decoded_leaf(symbols: &[Symbol], channel: i32, first: i32, second: i32) -> usize {
        let value = |at: usize, context| {
            assert_eq!(symbols[at].context, context);
            symbols[at].value
        };
        // The node looked for, among those read and those known to follow.
        let (mut wanted, mut node, mut known, mut leaves, mut at) = (0, 0, 1, 0, 0);
        loop {
            let property = value(at, TREE_PROPERTY);
            if property == 0 {
                if node == wanted {
                    return leaves;
                }
                leaves += 1;
                at += 5;
            } else {
                if node == wanted {
                    let packed = value(at + 1, TREE_SPLIT_VALUE) as i32;
                    let threshold = if packed % 2 == 0 {
                        packed / 2
                    } else {
                        -(packed + 1) / 2
                    };
                    let tested = match property - 1 {
                        0 => channel,
                        10 => first,
                        11 => second,
                        other => panic!("property {other}"),
                    };
                    wanted = known + usize::from(tested <= threshold);
                }
                known += 2;
                at += 2;
            }
            node += 1;
        }
    }

    /// Were the two to disagree by coding everything in one context, the stream would still
    /// decode, only larger, so no decoder shows it.
    #[test]
    fn a_context_is_the_leaf_a_decoder_reaches() {
        // Each property twice, at different depths on the two sides.
        let split = ContextTree::split;
        let by_second = || {
            split(
                TreeProperty::NorthWestLessNorth,
                8,
                LEAF,
                split(TreeProperty::NorthWestLessNorth, -9, LEAF, LEAF),
            )
        };
        let tree = split(
            TreeProperty::Channel,
            0,
            split(
                TreeProperty::WestLessNorthWest,
                -1,
                split(TreeProperty::Channel, 1, by_second(), LEAF),
                by_second(),
            ),
            split(TreeProperty::WestLessNorthWest, 0, LEAF, by_second()),
        );
        let tree = FlatTree::new(&tree);
        assert_eq!(tree.thresholds(TreeProperty::Channel), [0, 1]);
        assert_eq!(tree.thresholds(TreeProperty::WestLessNorthWest), [-1, 0]);
        assert_eq!(tree.thresholds(TreeProperty::NorthWestLessNorth), [-9, 8]);
        let symbols = tree.symbols();
        let differences = [-200, -9, -8, -1, 0, 1, 8, 9, 200];
        let mut seen = vec![false; tree.contexts()];
        for channel in 0..4 {
            let table = ContextTable::new(&tree, channel);
            for first in differences {
                for second in differences {
                    let (context, _) = table.leaf([0, 0, first, second, 0]);
                    let leaf = decoded_leaf(&symbols, channel as i32, first, second);
                    assert_eq!(context, leaf, "{channel} {first} {second}");
                    seen[context] = true;
                }
            }
        }
        assert_eq!(seen, [true; 3 + 1 + 3 + 1 + 3]);
    }

    /// It takes several times as long as the gradient, and no decoder shows whether it ran.
    #[test]
    fn the_weighted_predictor_runs_only_where_it_is_used() {
        let is_weighted =
            |tree: &ContextTree| ContextTable::new(&FlatTree::new(tree), 0).is_weighted();
        assert!(!is_weighted(&LEAF));
        assert!(is_weighted(&ContextTree::Leaf(Predictor::Weighted)));
        let by_error = ContextTree::split(TreeProperty::WeightedError, 0, LEAF, LEAF);
        assert!(is_weighted(&by_error));
    }

    #[test]
    fn a_channel_is_whole_rows_of_samples_in_range() {
        const LIMIT: i32 = 1 << 29;
        assert!(Channel::new(2, &[0, 1, 2, 3]).is_ok());
        assert!(Channel::new(1, &[LIMIT - 1, 1 - LIMIT]).is_ok());
        for (width, samples) in [
            (0, &[][..]),
            (0, &[1]),
            (2, &[]),
            (2, &[1, 2, 3]),
            (1, &[LIMIT]),
            (1, &[-LIMIT]),
            (1, &[i32::MIN]),
        ] {
            let error = Channel::new(width, samples).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
        }
    }

    /// Without channels there is no tree and no code: the 4 bits of the header are the sub-stream.
    #[test]
    fn a_sub_stream_of_no_channels_is_its_header() {
        let stream = LEAF.encode(&[]);
        assert_eq!((stream.bytes(), stream.bit_len()), (&[0b0010][..], 4));
    }
}
