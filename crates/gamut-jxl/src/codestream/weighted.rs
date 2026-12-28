//! The weighted predictor of Modular sub-streams (ISO/IEC 18181-1, H.5), with its default parameters.
//!
//! Every constant and the order of every operation are the format's: a decoder predicts the same
//! numbers. They are taken from libjxl v0.13.0, `lib/jxl/modular/encoding/context_predict.h`, under its
//! BSD 3-clause licence (`LICENSE-libjxl`).

/// The share each prediction has in the mean where all do equally well.
const SHARES: [u32; 4] = [13, 12, 12, 12];
/// How much of the errors of its neighbours each prediction but the first takes back, in 1/32.
const FROM_NORTH: i64 = 16;
const FROM_WEST: i64 = 10;
const FROM_ALL: i64 = 7;
/// What rounds eighths to whole numbers.
const HALF: i64 = 3;

/// 2^24 over a number from 1 to 64.
const fn divided(by: u32) -> u32 {
    (1 << 24) / by
}

/// How much weight `share` has after errors that add up to `errors`.
const fn weight(errors: u32, share: u32) -> u32 {
    let shift = errors.saturating_add(1).ilog2().saturating_sub(5);
    4 + ((share * divided((errors >> shift) + 1)) >> shift)
}

/// The state of the predictor for one plane.
#[derive(Debug, Clone)]
pub struct Weighted {
    width: usize,
    /// How far each of the four was off in the row above and in this one. The error of a sample also
    /// counts for the one north-east of the next, so there is one more than the width. Sums of these wrap
    /// at 32 bits, as in the format.
    misses_above: Vec<[u32; 4]>,
    misses: Vec<[u32; 4]>,
    /// How much too high the mean was in the row above and in this one, in eighths. These wrap at 32 bits
    /// too, as in the decoders.
    errors_above: Vec<i32>,
    errors: Vec<i32>,
    /// The last four predictions and their mean, in eighths.
    predictions: [i64; 4],
    mean: i64,
}

impl Weighted {
    /// The state before the first sample of a plane of rows of `width`.
    pub fn new(width: usize) -> Self {
        Self {
            width,
            misses_above: vec![[0; 4]; width + 1],
            misses: vec![[0; 4]; width + 1],
            errors_above: vec![0; width],
            errors: vec![0; width],
            predictions: [0; 4],
            mean: 0,
        }
    }

    /// The prediction for column `x` from the neighbours north, west and north-east, and the largest
    /// error among the neighbours, in eighths.
    pub fn predict(&mut self, x: usize, neighbours: [i32; 3]) -> (i32, i32) {
        let [north, west, north_east] = neighbours.map(|v| i64::from(v) * 8);
        let (left, right) = (x.saturating_sub(1), (x + 1).min(self.width - 1));
        let error_west = if x == 0 {
            0
        } else {
            i64::from(self.errors[left])
        };
        let error_north = i64::from(self.errors_above[x]);
        let error_north_west = i64::from(self.errors_above[left]);
        let error_north_east = i64::from(self.errors_above[right]);
        let mut largest = error_west;
        for error in [error_north, error_north_west, error_north_east] {
            if error.abs() > largest.abs() {
                largest = error;
            }
        }

        let both = error_north + error_west;
        let around = error_north_west + error_north + error_north_east;
        self.predictions = [
            west + north_east - north,
            north - (((both + error_north_east) * FROM_NORTH) >> 5),
            west - (((both + error_north_west) * FROM_WEST) >> 5),
            north - ((around * FROM_ALL) >> 5),
        ];

        let weights: [u32; 4] = core::array::from_fn(|i| {
            let misses = [x, right, left].map(|at| self.misses_above[at][i]);
            weight(misses.into_iter().fold(0, u32::wrapping_add), SHARES[i])
        });
        // Four bits are enough of the largest weights.
        let shift = weights.iter().sum::<u32>().ilog2() - 4;
        let weights = weights.map(|weight| weight >> shift);
        let sum: u32 = weights.iter().sum();
        let pairs = self.predictions.iter().zip(weights);
        let total: i64 = pairs.map(|(v, weight)| v * i64::from(weight)).sum();
        self.mean = ((total + i64::from(sum / 2) - 1) * i64::from(divided(sum))) >> 24;

        // Where the errors around point the same way the mean may leave the range of the neighbours.
        if ((error_north ^ error_west) | (error_north ^ error_north_west)) <= 0 {
            let least = west.min(north).min(north_east);
            let most = west.max(north).max(north_east);
            self.mean = self.mean.clamp(least, most);
        }
        (((self.mean + HALF) >> 3) as i32, largest as i32)
    }

    /// Takes in the sample that was last predicted, in column `x`.
    pub fn learn(&mut self, x: usize, sample: i32) {
        let sample = i64::from(sample) * 8;
        self.errors[x] = (self.mean - sample) as i32;
        let misses = self
            .predictions
            .map(|prediction| (((prediction - sample).abs() + HALF) >> 3) as u32);
        self.misses[x] = misses;
        // For the samples after this one, which see it as part of their north-east.
        for (sum, miss) in self.misses_above[x + 1].iter_mut().zip(misses) {
            *sum = sum.wrapping_add(miss);
        }
    }

    /// Ends a row.
    pub fn end_row(&mut self) {
        core::mem::swap(&mut self.misses, &mut self.misses_above);
        core::mem::swap(&mut self.errors, &mut self.errors_above);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_fall_with_the_errors_in_whole_shifts() {
        // 4 more than the share of 2^24, over 1, 64 and, halved, 32 and 33.
        assert_eq!(weight(0, 12), 4 + (12 << 24));
        assert_eq!(weight(62, 12), 4 + 12 * ((1 << 24) / 63));
        assert_eq!(weight(63, 12), 4 + ((12 * ((1 << 24) / 32)) >> 1));
        assert_eq!(weight(65, 12), 4 + ((12 * ((1 << 24) / 33)) >> 1));
        // The most there can be does not overflow, and leaves nothing of the share.
        assert_eq!(weight(u32::MAX, 13), 4);
    }

    /// The largest samples a channel may hold, with a sign each way in turn.
    #[test]
    fn the_largest_samples_do_not_overflow() {
        let most = (1 << 29) - 1;
        let mut state = Weighted::new(3);
        for y in 0..8 {
            for x in 0..3 {
                let sign = |odd: bool| if odd { -most } else { most };
                let around = [sign(y % 2 == 0), sign(x % 2 == 0), sign(x % 2 == 1)];
                state.predict(x, around);
                state.learn(x, sign((x + y) % 2 == 1));
            }
            state.end_row();
        }
    }

    /// Errors too large for 32 bits wrap, as they do in decoders. The expected predictions are from a
    /// transcription of `State` in libjxl v0.13.0's `context_predict.h`; without wrapping, north_east of them
    /// differ.
    #[test]
    fn errors_wrap_at_32_bits() {
        const WIDTH: usize = 3;
        let samples =
            [1, 1, -1, 1, 1, 1, 1, 1, 1, -1, -1, 1].map(|sign: i32| sign * ((1 << 29) - 1));
        let mut state = Weighted::new(WIDTH);
        let mut predictions = Vec::new();
        for (at, sample) in samples.into_iter().enumerate() {
            let (x, above) = (at % WIDTH, at.checked_sub(WIDTH));
            let north = above.map(|above| samples[above]);
            let west = if x > 0 {
                samples[at - 1]
            } else {
                north.unwrap_or(0)
            };
            let north = north.unwrap_or(west);
            let north_east = match above {
                Some(above) if x + 1 < WIDTH => samples[above + 1],
                _ => north,
            };
            predictions.push(state.predict(x, [north, west, north_east]).0);
            state.learn(x, sample);
            if x + 1 == WIDTH {
                state.end_row();
            }
        }
        let expected = [
            0,
            536_870_911,
            536_870_911,
            536_870_911,
            268_435_456,
            54_525_953,
            536_870_911,
            536_870_911,
            536_870_911,
            536_870_911,
            0,
            0,
        ];
        assert_eq!(predictions, expected);
    }
}
