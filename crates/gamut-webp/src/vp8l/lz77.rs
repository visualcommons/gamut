//! VP8L LZ77 backward references (RFC 9649 §3.6.2).
//!
//! Beyond literal ARGB pixels, VP8L codes `(length, distance)` backward references into the pixels
//! already produced. Both length and distance are stored with **prefix coding**: a Huffman-coded
//! prefix code selects a value range, and the low bits within that range are stored raw (see
//! [`read_lz77_value`]). Distances are additionally remapped — the smallest codes (1..=120) name a
//! pixel in a fixed 2-D neighborhood ([`DISTANCE_MAP`]); larger codes are a plain scan-line distance
//! offset by 120 (see [`distance_code_to_pixel_distance`]).

use gamut_core::{Error, Result};

use crate::vp8l::bit_io::BitReader;
use crate::vp8l::cluster::{COST_BITS, log2};
use crate::vp8l::prefix::{NUM_LENGTH_CODES, NUM_LITERAL_CODES};
use crate::vp8l::transform::{alpha, blue, green, red};

/// Maximum LZ77 copy length (RFC 9649 §5.2.2): only the first 24 length prefix codes are meaningful.
pub const MAX_COPY_LENGTH: u32 = 4096;

/// The neighborhood for the 120 smallest distance codes: `(xi, yi)` offsets in scan order
/// (RFC 9649 §3.6.2). Distance code `c` (1-based) maps to `DISTANCE_MAP[c - 1]`.
pub const DISTANCE_MAP: [(i8, i8); 120] = [
    (0, 1),
    (1, 0),
    (1, 1),
    (-1, 1),
    (0, 2),
    (2, 0),
    (1, 2),
    (-1, 2),
    (2, 1),
    (-2, 1),
    (2, 2),
    (-2, 2),
    (0, 3),
    (3, 0),
    (1, 3),
    (-1, 3),
    (3, 1),
    (-3, 1),
    (2, 3),
    (-2, 3),
    (3, 2),
    (-3, 2),
    (0, 4),
    (4, 0),
    (1, 4),
    (-1, 4),
    (4, 1),
    (-4, 1),
    (3, 3),
    (-3, 3),
    (2, 4),
    (-2, 4),
    (4, 2),
    (-4, 2),
    (0, 5),
    (3, 4),
    (-3, 4),
    (4, 3),
    (-4, 3),
    (5, 0),
    (1, 5),
    (-1, 5),
    (5, 1),
    (-5, 1),
    (2, 5),
    (-2, 5),
    (5, 2),
    (-5, 2),
    (4, 4),
    (-4, 4),
    (3, 5),
    (-3, 5),
    (5, 3),
    (-5, 3),
    (0, 6),
    (6, 0),
    (1, 6),
    (-1, 6),
    (6, 1),
    (-6, 1),
    (2, 6),
    (-2, 6),
    (6, 2),
    (-6, 2),
    (4, 5),
    (-4, 5),
    (5, 4),
    (-5, 4),
    (3, 6),
    (-3, 6),
    (6, 3),
    (-6, 3),
    (0, 7),
    (7, 0),
    (1, 7),
    (-1, 7),
    (5, 5),
    (-5, 5),
    (7, 1),
    (-7, 1),
    (4, 6),
    (-4, 6),
    (6, 4),
    (-6, 4),
    (2, 7),
    (-2, 7),
    (7, 2),
    (-7, 2),
    (3, 7),
    (-3, 7),
    (7, 3),
    (-7, 3),
    (5, 6),
    (-5, 6),
    (6, 5),
    (-6, 5),
    (8, 0),
    (4, 7),
    (-4, 7),
    (7, 4),
    (-7, 4),
    (8, 1),
    (8, 2),
    (6, 6),
    (-6, 6),
    (8, 3),
    (5, 7),
    (-5, 7),
    (7, 5),
    (-7, 5),
    (8, 4),
    (6, 7),
    (-6, 7),
    (7, 6),
    (-7, 6),
    (8, 5),
    (7, 7),
    (-7, 7),
    (8, 6),
    (8, 7),
];

/// The threshold below which a distance code names a [`DISTANCE_MAP`] neighbor rather than a plain
/// scan-line distance.
pub const DISTANCE_MAP_LEN: u32 = 120;

/// Decodes a length-or-distance value from its `prefix_code` plus any raw extra bits (RFC 9649
/// §5.2.2).
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the prefix
/// code implies an absurd number of extra bits or the stream is truncated.
pub fn read_lz77_value(r: &mut BitReader<'_>, prefix_code: u32) -> Result<u32> {
    if prefix_code < 4 {
        return Ok(prefix_code + 1);
    }
    let extra_bits = (prefix_code - 2) >> 1;
    if extra_bits > 24 {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "VP8L: LZ77 prefix code out of range",
        ));
    }
    let offset = (2 + (prefix_code & 1)) << extra_bits;
    Ok(offset + r.read_bits(extra_bits)? + 1)
}

/// Converts a 1-based `distance_code` to a backward pixel distance for an image of `width` pixels
/// (RFC 9649 §3.6.2). Codes `> 120` are `distance_code - 120`; smaller codes index [`DISTANCE_MAP`].
/// The result is clamped to at least 1.
#[must_use]
pub fn distance_code_to_pixel_distance(distance_code: u32, width: u32) -> u32 {
    if distance_code > DISTANCE_MAP_LEN {
        return distance_code - DISTANCE_MAP_LEN;
    }
    if distance_code == 0 {
        return 1; // defensive: the value formula never yields 0
    }
    let (xi, yi) = DISTANCE_MAP
        .get((distance_code - 1) as usize)
        .copied()
        .unwrap_or((0, 1));
    let dist = i32::from(xi) + i32::from(yi) * width as i32;
    if dist < 1 { 1 } else { dist as u32 }
}

// --- Encoder side ---------------------------------------------------------------------------------

/// Minimum backward-reference length the matcher will emit; shorter runs are cheaper as literals or
/// cache codes.
pub const MIN_MATCH: usize = 3;
/// Hash-table width (number of chain heads is `1 << HASH_BITS`).
const HASH_BITS: u32 = 18;

/// Splits a length-or-distance `value` into `(prefix_code, num_extra_bits, extra_value)` — the exact
/// inverse of [`read_lz77_value`] (RFC 9649 §5.2.2).
#[must_use]
pub fn value_to_prefix(value: u32) -> (u16, u8, u32) {
    if value <= 4 {
        return ((value - 1) as u16, 0, 0);
    }
    let v = value - 1;
    let log = 31 - v.leading_zeros(); // floor(log2(v))
    let extra_bits = log - 1;
    let prefix_code = if v < (3u32 << extra_bits) {
        2 * extra_bits + 2
    } else {
        2 * extra_bits + 3
    };
    // The extra value is just the low `extra_bits` bits of `v`, so it is masked rather than
    // computed as `v - offset`. The two offsets this used to subtract -- `2^(extra_bits+1)` and
    // `3 * 2^extra_bits` -- are both multiples of `2^extra_bits`, and `v - offset` is always less
    // than that, so the subtraction only ever cleared bits the mask clears anyway.
    //
    // Which is also why the old form could not be tested: any offset congruent to 0 modulo
    // `2^extra_bits` gives identical output, so mutating one of the shifts changed nothing
    // observable (#110). Masking says what is meant and has no such slack.
    (
        prefix_code as u16,
        extra_bits as u8,
        v & ((1u32 << extra_bits) - 1),
    )
}

/// Maps a backward pixel `distance` to the smallest distance *code* for an image of `width` pixels:
/// a [`DISTANCE_MAP`] neighbor code when one matches exactly (post-clamp), else `distance + 120`
/// (RFC 9649 §3.6.2). It is the inverse of [`distance_code_to_pixel_distance`].
///
/// Retained as the straight-from-the-spec reference that [`DistanceCodes`] is checked against; the
/// encoder itself uses the table.
#[cfg(test)]
#[must_use]
pub fn pixel_distance_to_code(distance: u32, width: u32) -> u32 {
    for (i, &(xi, yi)) in DISTANCE_MAP.iter().enumerate() {
        let mapped = i32::from(xi) + i32::from(yi) * width as i32;
        let mapped = if mapped < 1 { 1 } else { mapped as u32 };
        if mapped == distance {
            return (i + 1) as u32;
        }
    }
    distance + DISTANCE_MAP_LEN
}

/// A distance-to-code lookup for one image width, replacing [`pixel_distance_to_code`]'s scan over
/// all 120 neighbourhood entries.
///
/// Every mapped neighbourhood distance is at most `8 * width + 8` (the map's largest `yi` is 8), so
/// a table that size resolves the neighbour codes in O(1) and anything beyond it falls through to
/// the plain `distance + DISTANCE_MAP_LEN` form. The scan happened **twice per emitted copy** —
/// once to histogram it and once to write it — and once more per candidate the parse considers, so
/// it dominated the encoder's inner loop.
pub struct DistanceCodes {
    /// `table[d]` is the code for distance `d` (index 0 unused), or 0 when no neighbour maps there.
    table: Vec<u16>,
}

impl DistanceCodes {
    /// Builds the lookup for an image `width` pixels wide.
    #[must_use]
    pub fn new(width: u32) -> Self {
        // `+ 9` covers the largest mapped distance (yi = 8, xi = 8) plus the 1-based slot.
        let len = (8usize.saturating_mul(width.max(1) as usize)).saturating_add(9);
        let mut table = vec![0u16; len];
        // Filled in reverse so the *smallest* code wins each distance, matching the forward scan's
        // first-match semantics in `pixel_distance_to_code`.
        for (i, &(xi, yi)) in DISTANCE_MAP.iter().enumerate().rev() {
            let mapped = i32::from(xi) + i32::from(yi) * width as i32;
            let mapped = if mapped < 1 { 1 } else { mapped as usize };
            if let Some(slot) = table.get_mut(mapped) {
                *slot = (i + 1) as u16;
            }
        }
        Self { table }
    }

    /// The smallest distance *code* for a backward `distance` (RFC 9649 §3.6.2).
    #[must_use]
    pub fn code(&self, distance: u32) -> u32 {
        match self.table.get(distance as usize) {
            Some(&code) if code != 0 => u32::from(code),
            _ => distance + DISTANCE_MAP_LEN,
        }
    }
}

/// The farthest backward distance a stream can carry. A distance with no neighbourhood code is coded
/// as `distance + 120`, and `2^20` is the largest value the 40 distance prefix codes reach (RFC 9649
/// §3.6.2).
const MAX_DISTANCE: usize = (1 << 20) - DISTANCE_MAP_LEN as usize;

/// A copy of `len` pixels from `dist` pixels back; `len` 0 stands for none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Match {
    /// How many pixels are copied, at most [`MAX_COPY_LENGTH`].
    pub len: u32,
    /// How far back the source starts, at most `2^20 - 120`.
    pub dist: u32,
}

/// The longest backward reference found at every pixel of an image.
///
/// Candidates come from hash chains over [`MIN_MATCH`] pixels, after the pixel to the left and the
/// one above. Every position inside a flat run would share one bucket, and a bounded walk would end
/// inside the nearest run, so there the key is the colour and how much of the run is left: the walk
/// then visits runs that end alike, as in libwebp's `VP8LHashChainFill`. It holds 8 bytes per pixel.
pub struct Matches(Vec<Match>);

impl Matches {
    /// Finds the matches of an image `width` pixels wide, trying at most `max_chain` chained
    /// candidates per position.
    #[must_use]
    pub fn new(pixels: &[u32], width: u32, max_chain: usize) -> Self {
        let mut found = vec![Match::default(); pixels.len()];
        let previous = chain(pixels);
        let mut best = Match::default();
        for pos in (0..pixels.len()).rev() {
            // The copy found one pixel to the right often extends to this one, which then needs no
            // search of its own.
            let dist = best.dist as usize;
            if best.len > 0 && pos >= dist && pixels[pos] == pixels[pos - dist] {
                best.len = (best.len + 1).min(MAX_COPY_LENGTH);
            } else {
                best = longest(pixels, width as usize, &previous, max_chain, pos);
            }
            found[pos] = best;
        }
        Self(found)
    }

    /// The longest match found at `pos`, of length 0 if there is none.
    #[must_use]
    pub fn at(&self, pos: usize) -> Match {
        self.0.get(pos).copied().unwrap_or_default()
    }
}

/// The end of a chain.
const NO_POSITION: u32 = u32::MAX;

/// For each position, the last one before it whose window has the same hash key.
fn chain(pixels: &[u32]) -> Vec<u32> {
    let mut head = vec![NO_POSITION; 1 << HASH_BITS];
    let mut previous = vec![NO_POSITION; pixels.len()];
    // How many pixels from the current one on have its colour, found by looking ahead once per run.
    let mut run = 0usize;
    for (pos, window) in pixels.windows(MIN_MATCH).enumerate() {
        if run <= 1 {
            run = pixels[pos..]
                .iter()
                .take_while(|&&p| p == window[0])
                .count();
        } else {
            run -= 1;
        }
        let bucket = if run >= MIN_MATCH {
            // The complement keeps a run's key apart from a window's, whose top bits are alpha.
            hash([window[0], !(run as u32), 0])
        } else {
            hash([window[0], window[1], window[2]])
        };
        previous[pos] = core::mem::replace(&mut head[bucket], pos as u32);
    }
    previous
}

/// Hashes a window to [`HASH_BITS`] bits.
fn hash([a, b, c]: [u32; 3]) -> usize {
    let mixed = (u64::from(a) | u64::from(b) << 32).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mixed = (mixed ^ mixed >> 32 ^ u64::from(c)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    (mixed >> (64 - HASH_BITS)) as usize
}

/// The longest match at `pos` among the pixel above, the pixel to the left and `max_chain` chained
/// candidates, the first of equals, if it reaches [`MIN_MATCH`].
fn longest(pixels: &[u32], width: usize, previous: &[u32], max_chain: usize, pos: usize) -> Match {
    let target = &pixels[pos..];
    let target = &target[..target.len().min(MAX_COPY_LENGTH as usize)];
    let mut best = Match::default();
    let mut consider = |dist: usize| {
        let source = &pixels[pos - dist..];
        let end = best.len as usize;
        // A candidate that differs where the best one ends is no longer than it.
        if end < target.len() && source[end] == target[end] {
            let len = source
                .iter()
                .zip(target)
                .take_while(|(a, b)| a == b)
                .count();
            if len > end {
                best = Match {
                    len: len as u32,
                    dist: dist as u32,
                };
            }
        }
    };
    for dist in [width, 1] {
        if (1..=pos).contains(&dist) {
            consider(dist);
        }
    }
    let mut candidate = previous[pos];
    for _ in 0..max_chain {
        // The chain runs from newest to oldest, so every later candidate is farther still.
        if candidate == NO_POSITION || pos - candidate as usize > MAX_DISTANCE {
            break;
        }
        consider(pos - candidate as usize);
        candidate = previous[candidate as usize];
    }
    if best.len as usize >= MIN_MATCH {
        best
    } else {
        Match::default()
    }
}

/// The estimated bits of each symbol in one prefix-code group, in [`COST_BITS`] fixed point. The
/// costs of lengths and distances, by prefix code, include their extra bits.
pub struct SymbolCosts([Vec<u32>; 5]);

impl SymbolCosts {
    /// Costs from how often the group's five channels, in bitstream order, used each symbol.
    #[must_use]
    pub fn new(channels: [&[u32]; 5]) -> Self {
        let mut costs = channels.map(|counts| {
            let total: u32 = counts.iter().sum();
            let used = counts.iter().filter(|&&count| count > 0).count();
            let whole = log2(total);
            let cost = |&count: &u32| {
                if used <= 1 && count > 0 || total == 0 {
                    0
                } else {
                    whole - log2(count)
                }
            };
            counts.iter().map(cost).collect::<Vec<u32>>()
        });
        for (code, cost) in costs[0][NUM_LITERAL_CODES..][..NUM_LENGTH_CODES]
            .iter_mut()
            .enumerate()
        {
            *cost += extra_bits(code as u32) << COST_BITS;
        }
        for (code, cost) in costs[4].iter_mut().enumerate() {
            *cost += extra_bits(code as u32) << COST_BITS;
        }
        Self(costs)
    }

    /// The bits of a literal.
    fn literal(&self, pixel: u32) -> u64 {
        [green(pixel), red(pixel), blue(pixel), alpha(pixel)]
            .iter()
            .zip(&self.0)
            .map(|(&sample, costs)| u64::from(costs[sample as usize]))
            .sum()
    }

    /// The bits of a colour-cache hit.
    fn cached(&self, slot: u16) -> u64 {
        u64::from(self.0[0][NUM_LITERAL_CODES + NUM_LENGTH_CODES + slot as usize])
    }

    /// The bits of a copy's length.
    fn length(&self, prefix: usize) -> u64 {
        u64::from(self.0[0][NUM_LITERAL_CODES + prefix])
    }

    /// The bits of a copy's distance code.
    fn distance(&self, code: u32) -> u64 {
        u64::from(self.0[4][value_to_prefix(code).0 as usize])
    }
}

/// How many of the nearest neighbours [`cheapest_copies`] offers at every pixel: the ones above and
/// to the left, and the two diagonals above. Their codes are the cheapest a distance has.
const NEIGHBOURS: usize = 4;

/// How many raw bits follow a length or distance prefix code.
fn extra_bits(prefix_code: u32) -> u32 {
    prefix_code.saturating_sub(2) / 2
}

/// The copies of the cheapest parse of an image `width` pixels wide under `costs_at`, the symbol
/// costs in force at each position: the copy to start at each position, of length 0 where a literal
/// or a colour-cache hit is cheaper. `slots` holds the cache slot that hits at each position, if any.
///
/// The cost of the rest of the image is found from the last pixel back, trying at each position its
/// longest match and [`NEIGHBOURS`]. Every length one prefix code covers costs the same, so only the
/// longest of each is tried, as leaving fewer pixels is hardly ever dearer. This stands for libwebp's
/// `VP8LBackwardReferencesTraceBackwards`.
pub fn cheapest_copies<'a>(
    pixels: &[u32],
    width: u32,
    matches: &Matches,
    distances: &DistanceCodes,
    slots: &[Option<u16>],
    costs_at: impl Fn(usize) -> &'a SymbolCosts,
) -> Vec<Match> {
    const RING: usize = 2 * MAX_COPY_LENGTH as usize;
    let mut chosen = vec![Match::default(); pixels.len()];
    // The cost from each of the next `MAX_COPY_LENGTH` positions to the end.
    let mut rest = vec![0u64; RING];
    let near: [usize; NEIGHBOURS] = core::array::from_fn(|code| {
        distance_code_to_pixel_distance(code as u32 + 1, width) as usize
    });
    // How long a copy from each neighbour's distance would be at the current position.
    let mut near_len = [0u32; NEIGHBOURS];
    for pos in (0..pixels.len()).rev() {
        let costs = costs_at(pos);
        let single = match slots[pos] {
            Some(slot) => costs.cached(slot),
            None => costs.literal(pixels[pos]),
        };
        let mut best = rest[(pos + 1) % RING] + single;
        let mut choice = Match::default();
        let mut candidates = [(u64::MAX, Match::default()); NEIGHBOURS + 1];
        let mut offered = 0;
        let mut offer = |found: Match| {
            candidates[offered] = (costs.distance(distances.code(found.dist)), found);
            offered += 1;
        };
        for (&dist, len) in near.iter().zip(&mut near_len) {
            if pos >= dist && pixels[pos] == pixels[pos - dist] {
                *len = (*len + 1).min(MAX_COPY_LENGTH);
                offer(Match {
                    len: *len,
                    dist: dist as u32,
                });
            } else {
                *len = 0;
            }
        }
        let longest = matches.at(pos);
        if longest.len > 0 {
            offer(longest);
        }
        // With the cheapest distance first, a candidate only has to try the lengths past the ones
        // before it.
        let candidates = &mut candidates[..offered];
        candidates.sort_unstable_by_key(|&(cost, _)| cost);
        let mut covered = 0;
        for &(cost, found) in candidates.iter() {
            while covered < found.len {
                let prefix = value_to_prefix(covered + 1).0 as usize;
                let len = LONGEST[prefix].min(found.len);
                let total = cost + costs.length(prefix) + rest[(pos + len as usize) % RING];
                if total < best {
                    best = total;
                    choice = Match { len, ..found };
                }
                covered = len;
            }
        }
        rest[pos % RING] = best;
        chosen[pos] = choice;
    }
    chosen
}

/// The longest length each length prefix code covers.
const LONGEST: [u32; NUM_LENGTH_CODES] = {
    let mut longest = [0; NUM_LENGTH_CODES];
    let mut code = 0;
    while code < NUM_LENGTH_CODES as u32 {
        longest[code as usize] = if code < 4 {
            code + 1
        } else {
            (3 + (code & 1)) << ((code - 2) / 2)
        };
        code += 1;
    }
    longest
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vp8l::bit_io::{BitReader, BitWriter};

    #[test]
    fn distance_code_table_matches_spec() {
        // The 2D distance-offset table (RFC 9649 §4.4) is a fixed spec constant shared by encode and
        // decode, so a corrupted entry round-trips internally — only an absolute check (this, plus the
        // libwebp oracle where exercised) catches it. A position-weighted checksum over every code's
        // pixel distance pins all 120 (xoffset, yoffset) entries at once.
        let sum: i64 = (1..=130u32)
            .map(|c| i64::from(c) * i64::from(distance_code_to_pixel_distance(c, 256)))
            .sum();
        assert_eq!(sum, 8_327_819);
    }

    #[test]
    fn lz77_value_prefix_round_trips_and_bounds() {
        // value_to_prefix is the exact inverse of read_lz77_value (§5.2.2). Splitting a value, writing
        // its extra bits, then reading it back must recover it across small and large magnitudes — any
        // asymmetric mutation of the offset/shift math in either function breaks the identity.
        for v in [
            1u32,
            2,
            4,
            5,
            6,
            7,
            8,
            15,
            16,
            17,
            31,
            100,
            1000,
            65_535,
            1 << 20,
        ] {
            let (prefix, extra_bits, extra) = value_to_prefix(v);
            let mut w = BitWriter::new();
            w.write_bits(extra, u32::from(extra_bits));
            let bytes = w.finish();
            let mut r = BitReader::new(&bytes);
            assert_eq!(
                read_lz77_value(&mut r, u32::from(prefix)).unwrap(),
                v,
                "value {v}"
            );
        }
        // The extra-bits bound: prefix 50 implies exactly 24 extra bits (accepted); 52 implies 25
        // (rejected). Pins `extra_bits > 24` against `>=` / `==`.
        assert!(read_lz77_value(&mut BitReader::new(&[0u8; 4]), 50).is_ok());
        assert!(read_lz77_value(&mut BitReader::new(&[0u8; 4]), 52).is_err());
    }

    #[test]
    fn distance_map_has_120_entries() {
        assert_eq!(DISTANCE_MAP.len(), 120);
    }

    #[test]
    fn distance_code_examples_from_spec() {
        // Code 1 -> (0, 1) -> the pixel directly above (distance = width).
        assert_eq!(distance_code_to_pixel_distance(1, 16), 16);
        // Code 3 -> (1, 1) -> top-left pixel (distance = 1 + width).
        assert_eq!(distance_code_to_pixel_distance(3, 16), 17);
        // Code 2 -> (1, 0) -> the pixel to the left (distance 1).
        assert_eq!(distance_code_to_pixel_distance(2, 16), 1);
        // Codes above 120 are plain scan-line distances offset by 120.
        assert_eq!(distance_code_to_pixel_distance(121, 16), 1);
        assert_eq!(distance_code_to_pixel_distance(500, 16), 380);
    }

    #[test]
    fn distance_clamps_to_one() {
        // Code 4 -> (-1, 1): at width 1 the raw distance is 0, clamped up to 1.
        assert_eq!(distance_code_to_pixel_distance(4, 1), 1);
    }

    #[test]
    fn lz77_value_small_codes_have_no_extra_bits() {
        let mut r = BitReader::new(&[]);
        assert_eq!(read_lz77_value(&mut r, 0).unwrap(), 1);
        assert_eq!(read_lz77_value(&mut r, 1).unwrap(), 2);
        assert_eq!(read_lz77_value(&mut r, 2).unwrap(), 3);
        assert_eq!(read_lz77_value(&mut r, 3).unwrap(), 4);
    }

    #[test]
    fn lz77_value_uses_extra_bits() {
        // prefix_code 4: extra_bits = 1, offset = 2<<1 = 4, value = 4 + extra + 1.
        for (extra, expected) in [(0u32, 5u32), (1, 6)] {
            let mut w = BitWriter::new();
            w.write_bits(extra, 1);
            let bytes = w.finish();
            let mut r = BitReader::new(&bytes);
            assert_eq!(read_lz77_value(&mut r, 4).unwrap(), expected);
        }
        // prefix_code 7: extra_bits = 2, offset = (2 + 1) << 2 = 12, value = 12 + extra + 1.
        let mut w = BitWriter::new();
        w.write_bits(3, 2); // extra = 3
        let bytes = w.finish();
        let mut r = BitReader::new(&bytes);
        assert_eq!(read_lz77_value(&mut r, 7).unwrap(), 12 + 3 + 1);
    }

    #[test]
    fn value_to_prefix_inverts_read_lz77_value() {
        let check = |v: u32| {
            let (prefix_code, num_extra, extra) = value_to_prefix(v);
            let mut w = BitWriter::new();
            w.write_bits(extra, u32::from(num_extra));
            let bytes = w.finish();
            let mut r = BitReader::new(&bytes);
            assert_eq!(
                read_lz77_value(&mut r, u32::from(prefix_code)).unwrap(),
                v,
                "value {v} did not round-trip"
            );
        };
        for v in 1..=MAX_COPY_LENGTH {
            check(v);
        }
        for v in [4097, 10_000, 65_536, 100_000, 524_288, 786_432, 1_048_576] {
            check(v);
        }
    }

    #[test]
    fn pixel_distance_to_code_inverts_mapping() {
        for width in [1u32, 16, 100] {
            for dist in 1..=300u32 {
                let code = pixel_distance_to_code(dist, width);
                assert_eq!(
                    distance_code_to_pixel_distance(code, width),
                    dist,
                    "dist {dist}"
                );
            }
        }
    }

    #[test]
    fn distance_table_matches_the_reference_scan() {
        // `DistanceCodes` is a lookup rewrite of `pixel_distance_to_code`, so the two must agree on
        // every distance the neighbourhood can reach — including the ties the spec's forward scan
        // resolves to the *smallest* code, which a naive table fill would get backwards.
        for width in [1u32, 2, 3, 7, 16, 64, 257] {
            let table = DistanceCodes::new(width);
            let limit = 8 * width + 32;
            for distance in 1..=limit {
                assert_eq!(
                    table.code(distance),
                    pixel_distance_to_code(distance, width),
                    "distance {distance} at width {width}"
                );
            }
        }
    }

    /// The match at `pos` of `pixels` as one row, under a chain of 4.
    fn match_at(pixels: &[u32], pos: usize) -> (u32, u32) {
        let found = Matches::new(pixels, pixels.len() as u32, 4).at(pos);
        (found.len, found.dist)
    }

    #[test]
    fn a_repeated_block_matches_from_every_pixel_that_leaves_enough_of_it() {
        let block = [1u32, 2, 3, 4, 5, 6, 7, 8];
        let pixels = [block, block].concat();
        assert_eq!(match_at(&pixels, 7), (0, 0));
        assert_eq!(match_at(&pixels, 8), (8, 8));
        assert_eq!(match_at(&pixels, 13), (3, 8));
        // Two pixels are under the shortest match.
        assert_eq!(match_at(&pixels, 14), (0, 0));
        assert_eq!(match_at(&pixels, 16), (0, 0), "past the end");
    }

    #[test]
    fn matches_stop_at_the_longest_copy_and_the_farthest_codable_distance() {
        // 2^20 - 120 is the last distance the 40 distance prefix codes (0..=39) reach (issue #1365).
        const LIMIT: usize = 1_048_456;
        assert_eq!(value_to_prefix(LIMIT as u32 + DISTANCE_MAP_LEN).0, 39);
        assert_eq!(value_to_prefix(LIMIT as u32 + 1 + DISTANCE_MAP_LEN).0, 40);

        let distinct = |gap: usize| {
            let filler = (0..gap as u32 - 3).map(|i| 1000 + i);
            let pixels: Vec<u32> = [1, 2, 3]
                .into_iter()
                .chain(filler)
                .chain([1, 2, 3])
                .collect();
            // The buckets hold other windows too, so the chain has to be walked to its end.
            let found = Matches::new(&pixels, 1, usize::MAX).at(gap);
            (found.len, found.dist)
        };
        assert_eq!(distinct(LIMIT), (3, LIMIT as u32));
        assert_eq!(distinct(LIMIT + 1), (0, 0));

        let flat = vec![5u32; 6000];
        assert_eq!(match_at(&flat, 1), (4096, 1));
        assert_eq!(match_at(&flat, 1905), (4095, 1));
    }

    #[test]
    fn the_pixel_above_is_a_candidate_past_the_chain() {
        // Every row starts like the first, and only the row above goes on alike.
        let row = |tail: u32| [1, 2, 3, tail, tail];
        let mut pixels = row(50).to_vec();
        pixels.extend(row(60));
        pixels.extend(row(60));
        let found = Matches::new(&pixels, 5, 0).at(10);
        assert_eq!((found.len, found.dist), (5, 5));
    }

    #[test]
    fn a_short_chain_reaches_past_flat_runs() {
        // A glyph on a flat ground, then many longer runs of the ground, then the glyph again after
        // as much of the ground as the first time.
        let glyph = [[0; 20].as_slice(), &[7, 8, 9, 10]].concat();
        let mut pixels = vec![99];
        pixels.extend(&glyph);
        for i in 0..50 {
            pixels.push(100 + i);
            pixels.extend([0; 40]);
        }
        pixels.push(98);
        let pos = pixels.len();
        pixels.extend(&glyph);
        assert_eq!(match_at(&pixels, pos), (24, pos as u32 - 1));
    }

    #[test]
    fn longest_lengths_end_their_prefix_codes() {
        for (code, &longest) in LONGEST.iter().enumerate() {
            assert_eq!(value_to_prefix(longest).0 as usize, code);
            assert_eq!(value_to_prefix(longest + 1).0 as usize, code + 1);
            assert_eq!(value_to_prefix(longest).1 as u32, extra_bits(code as u32));
        }
        assert_eq!(LONGEST[NUM_LENGTH_CODES - 1], MAX_COPY_LENGTH);
    }

    #[test]
    fn symbol_costs_are_the_entropy_and_the_extra_bits() {
        let one = 1u32 << COST_BITS;
        let mut green = vec![0; NUM_LITERAL_CODES + NUM_LENGTH_CODES + 2];
        green[3] = 4;
        green[NUM_LITERAL_CODES + 6] = 2;
        green[NUM_LITERAL_CODES + NUM_LENGTH_CODES + 1] = 2;
        let (mut red, mut distance) = ([0; 256], [0; 40]);
        red[9] = 4;
        distance[0] = 1;
        distance[10] = 1;
        let costs = SymbolCosts::new([&green, &red, &[0; 256], &[0; 256], &distance]);
        let bits = |cost: u64| cost / u64::from(one);
        // One bit for green; a channel with one symbol or none is free.
        assert_eq!(costs.literal(0x0009_0300), u64::from(one));
        assert_eq!(bits(costs.literal(0x0009_0400)), 3, "an unseen green");
        assert_eq!(bits(costs.literal(0x0008_0300)), 1 + 2, "an unseen red");
        assert_eq!(bits(costs.cached(1)), 2);
        assert_eq!(bits(costs.length(6)), 2 + 2);
        assert_eq!(bits(costs.distance(1)), 1);
        assert_eq!(bits(costs.distance(33)), 1 + 4);
    }

    /// Costs of `[literal, copy length code, distance code]` bits, the same for every symbol.
    fn flat_costs([literal, length, distance]: [u32; 3]) -> SymbolCosts {
        let one = 1 << COST_BITS;
        let mut green = vec![literal * one; NUM_LITERAL_CODES];
        green.extend([length * one; NUM_LENGTH_CODES]);
        let other = || vec![0; NUM_LITERAL_CODES];
        SymbolCosts([green, other(), other(), other(), vec![distance * one; 40]])
    }

    /// The copies `cheapest_copies` chooses under `costs`, as `(position, length, distance)`.
    fn copies(pixels: &[u32], width: u32, costs: &SymbolCosts) -> Vec<(usize, u32, u32)> {
        let matches = Matches::new(pixels, width, 32);
        let distances = DistanceCodes::new(width);
        let slots = vec![None; pixels.len()];
        let chosen = cheapest_copies(pixels, width, &matches, &distances, &slots, |_| costs);
        let mut out = Vec::new();
        let mut pos = 0;
        while pos < pixels.len() {
            let Match { len, dist } = chosen[pos];
            if len > 0 {
                out.push((pos, len, dist));
            }
            pos += len.max(1) as usize;
        }
        out
    }

    #[test]
    fn the_cheapest_parse_copies_only_where_that_saves_bits() {
        let pixels = [1, 2, 3, 4, 90, 1, 2, 3, 4];
        // Four literals cost 4 bits, and a copy 3 or 5.
        let copy = vec![(5, 4, 5)];
        assert_eq!(copies(&pixels, 9, &flat_costs([1, 1, 2])), copy);
        assert_eq!(copies(&pixels, 9, &flat_costs([1, 2, 3])), []);
    }

    #[test]
    fn the_cheapest_parse_ends_a_copy_where_the_next_one_starts() {
        // Pixel 11 starts the longest match, 1..=6 from the start, but its length needs extra bits
        // that a copy of 4 and the longer copy after it do not both pay.
        let mut costs = flat_costs([20, 1, 1]);
        costs.0[0][NUM_LITERAL_CODES + 4] = 60 << COST_BITS;
        let pixels = [1, 2, 3, 4, 5, 6, 90, 5, 6, 7, 91, 1, 2, 3, 4, 5, 6, 7];
        let found = copies(&pixels, 18, &costs);
        assert_eq!(found, [(11, 4, 11), (15, 3, 8)]);
    }

    #[test]
    fn the_cheapest_parse_tries_every_near_neighbour() {
        // Two pixels are too short for a search, and only a neighbour offers them.
        let costs = flat_costs([9, 1, 1]);
        for (dx, dist) in [(0, 8), (1, 9), (-1, 7)] {
            let mut pixels: Vec<u32> = (0..16).collect();
            for x in 3..5 {
                pixels[8 + x] = pixels[(x as i32 - dx) as usize];
            }
            assert_eq!(copies(&pixels, 8, &costs), [(11, 2, dist)]);
        }
        let mut pixels: Vec<u32> = (0..16).collect();
        pixels[12] = 11;
        pixels[13] = 11;
        assert_eq!(copies(&pixels, 8, &costs), [(12, 2, 1)]);
    }
}
