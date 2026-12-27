//! The Modular coding of one group of samples (ISO/IEC 18181-1, H): the reversible colour
//! transform, the gradient predictor, and the fixed decision tree that picks each residual's
//! context.

use core::ops::Range;

use super::entropy::Symbol;
use crate::backend::{JxlImageRef, JxlSamples};

/// Contexts of the tree's own stream (H.4.2).
const TREE_SPLIT_VALUE: usize = 0;
const TREE_PROPERTY: usize = 1;
const TREE_PREDICTOR: usize = 2;
const TREE_OFFSET: usize = 3;
const TREE_MULTIPLIER_LOG: usize = 4;
const TREE_MULTIPLIER_BITS: usize = 5;
/// How many contexts the tree's own stream has.
pub(super) const TREE_CONTEXTS: usize = 6;

/// The predictor every leaf uses: west plus north less north-west, clamped between the first two.
const GRADIENT_PREDICTOR: u32 = 5;

/// The properties the tree splits on: the channel, then west less north-west, then north-west less
/// north.
const PROPERTIES: [u32; 3] = [0, 10, 11];

/// The size of a group's side: the frame header's `group_size_shift` of 1.
pub(super) const GROUP_DIM: usize = 256;

/// Maps signed to unsigned so that small magnitudes stay small: 0, -1, 1, -2, 2, …
fn zigzag(value: i32) -> u32 {
    ((value << 1) ^ (value >> 31)) as u32
}

/// The forward YCoCg-R transform (reversible colour transform type 6) of one pixel.
fn ycocg([r, g, b]: [i32; 3]) -> [i32; 3] {
    let co = r - b;
    let mid = b + (co >> 1);
    let cg = g - mid;
    [mid + (cg >> 1), co, cg]
}

/// The samples of one group, one plane per channel, colour already transformed.
pub(super) struct Group {
    /// The group's width.
    width: usize,
    /// Each channel's samples, row-major.
    planes: Vec<Vec<i32>>,
}

impl Group {
    /// Reads the pixels of `image` in columns `xs` of rows `ys`.
    pub(super) fn read(image: &JxlImageRef<'_>, xs: Range<usize>, ys: Range<usize>) -> Self {
        let channels = image.channels() as usize;
        let stride = image.dimensions().width() as usize * channels;
        let mut planes = vec![Vec::with_capacity(xs.len() * ys.len()); channels];
        let mut pixel = vec![0; channels];
        for y in ys {
            let row = y * stride + xs.start * channels..y * stride + xs.end * channels;
            for start in row.step_by(channels) {
                let samples = start..start + channels;
                match image.samples() {
                    JxlSamples::U8(all) => {
                        for (to, &from) in pixel.iter_mut().zip(&all[samples]) {
                            *to = i32::from(from);
                        }
                    }
                    JxlSamples::U16(all) => {
                        for (to, &from) in pixel.iter_mut().zip(&all[samples]) {
                            *to = i32::from(from);
                        }
                    }
                }
                if let Some(rgb) = pixel.first_chunk_mut::<3>() {
                    *rgb = ycocg(*rgb);
                }
                for (plane, &sample) in planes.iter_mut().zip(&pixel) {
                    plane.push(sample);
                }
            }
        }
        Self {
            width: xs.len(),
            planes,
        }
    }

    /// Hands every residual of the group to `code` in coded order, with its context in `tree`.
    pub(super) fn residuals(&self, tree: &Tree, mut code: impl FnMut(Symbol)) {
        for (channel, plane) in self.planes.iter().enumerate() {
            let mut above: Option<&[i32]> = None;
            for row in plane.chunks_exact(self.width) {
                // Outside the group a neighbour takes the value of the nearest one inside it.
                let mut west = above.map_or(0, |above| above[0]);
                let mut north_west = west;
                for (x, &sample) in row.iter().enumerate() {
                    let north = above.map_or(west, |above| above[x]);
                    let gradient =
                        (west + north - north_west).clamp(west.min(north), west.max(north));
                    code(Symbol {
                        context: tree.context(channel, west - north_west, north_west - north),
                        value: zigzag(sample - gradient),
                    });
                    west = sample;
                    north_west = above.map_or(west, |above| above[x]);
                }
                above = Some(row);
            }
        }
    }
}

/// The fixed decision tree: contexts split by channel, then by how much the west and north
/// neighbours differ from the north-west one.
#[derive(Debug, Clone)]
pub(super) struct Tree {
    /// The ascending values each property splits at: a property's bucket is how many of them it
    /// exceeds.
    thresholds: [Vec<i32>; 3],
    /// Each bucket triple's context, the last property's bucket varying fastest.
    contexts: Vec<usize>,
    /// The tree in its coded form.
    symbols: Vec<Symbol>,
}

impl Tree {
    /// Builds the tree for `channels` channels that splits both differences at `thresholds`.
    pub(super) fn new(channels: usize, thresholds: &[i32]) -> Self {
        let channel_thresholds = (0i32..).take(channels - 1).collect();
        let thresholds = [channel_thresholds, thresholds.to_vec(), thresholds.to_vec()];
        let mut tree = Self {
            contexts: vec![0; thresholds.iter().map(|t| t.len() + 1).product()],
            thresholds,
            symbols: Vec::new(),
        };
        tree.build();
        tree
    }

    /// Fills in the contexts and the coded form, breadth first: a decision splits the widest
    /// remaining range of buckets of the first property that has more than one left, and a leaf
    /// takes the next context.
    fn build(&mut self) {
        let root = [0, 1, 2].map(|property| 0..self.thresholds[property].len() + 1);
        let mut nodes = vec![root];
        let mut leaves = 0;
        // Every node is visited once, in the order it was found.
        let mut next = 0;
        while let Some(node) = nodes.get(next).cloned() {
            next += 1;
            match (0..3).find(|&property: &usize| node[property].len() > 1) {
                Some(property) => {
                    let Range { start, end } = node[property];
                    let middle = start.midpoint(end);
                    // Values above the threshold go to the first child.
                    let threshold = self.thresholds[property][middle - 1];
                    self.put(TREE_PROPERTY, PROPERTIES[property] + 1);
                    self.put(TREE_SPLIT_VALUE, zigzag(threshold));
                    for half in [middle..end, start..middle] {
                        let mut child = node.clone();
                        child[property] = half;
                        nodes.push(child);
                    }
                }
                None => {
                    let leaf = self.index(node.map(|range| range.start));
                    self.contexts[leaf] = leaves;
                    leaves += 1;
                    self.put(TREE_PROPERTY, 0);
                    self.put(TREE_PREDICTOR, GRADIENT_PREDICTOR);
                    self.put(TREE_OFFSET, 0);
                    self.put(TREE_MULTIPLIER_LOG, 0);
                    self.put(TREE_MULTIPLIER_BITS, 0);
                }
            }
        }
    }

    /// Appends one integer of the coded form.
    fn put(&mut self, context: usize, value: u32) {
        self.symbols.push(Symbol { context, value });
    }

    /// Where a bucket triple's context is kept.
    fn index(&self, [channel, first, second]: [usize; 3]) -> usize {
        let buckets = self.thresholds[1].len() + 1;
        (channel * buckets + first) * buckets + second
    }

    /// The context of a sample of `channel` with the two differences given.
    fn context(&self, channel: usize, first: i32, second: i32) -> usize {
        let bucket = |value| {
            self.thresholds[1]
                .iter()
                .filter(|&&threshold| value > threshold)
                .count()
        };
        self.contexts[self.index([channel, bucket(first), bucket(second)])]
    }

    /// How many contexts there are.
    pub(super) fn contexts(&self) -> usize {
        self.contexts.len()
    }

    /// The tree in its coded form, over [`TREE_CONTEXTS`] contexts.
    pub(super) fn symbols(&self) -> &[Symbol] {
        &self.symbols
    }
}

#[cfg(test)]
mod tests {
    use super::{Symbol, TREE_PROPERTY, TREE_SPLIT_VALUE, Tree};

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
        let tree = Tree::new(4, &[-9, -1, 0, 8]);
        let differences = [-200, -9, -8, -1, 0, 1, 8, 9, 200];
        let mut seen = vec![false; tree.contexts()];
        for channel in 0..4 {
            for first in differences {
                for second in differences {
                    let context = tree.context(channel, first, second);
                    let leaf = decoded_leaf(tree.symbols(), channel as i32, first, second);
                    assert_eq!(context, leaf, "{channel} {first} {second}");
                    seen[context] = true;
                }
            }
        }
        assert_eq!(seen, [true; 4 * 5 * 5]);
    }
}
