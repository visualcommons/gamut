//! The inverse of the smoothing a decoder does after the transforms, "Gaborish" (ISO/IEC 18181-1, J.2).
//!
//! The decoder's 3 × 3 filter has no exact inverse of finite size. The kernel is libjxl v0.13.0's
//! approximation, `lib/jxl/enc_gaborish.cc`.

/// The weights at (1, 0), (1, 1), (2, 0), (2, 1) and (2, 2) from the centre, whose weight is 1 before
/// all are divided by their sum.
const KERNEL: [f32; 5] = [
    -0.094_958_16,
    -0.041_031_725,
    0.013_710_005,
    0.006_510_206,
    -0.001_478_906_3,
];

/// The weight at each distance of 0 to 2 columns and rows from the centre, all 25 summing to 1.
fn weights() -> [[f32; 3]; 3] {
    let [side, corner, far, knight, far_corner] = KERNEL;
    let sum = 1.0 + 4.0 * (side + corner + far + far_corner + 2.0 * knight);
    [
        [1.0, side, far],
        [side, corner, knight],
        [far, knight, far_corner],
    ]
    .map(|row| row.map(|w| w / sum))
}

/// `at` of 0 to `len` less 1, mirrored about the edges when it is up to 2 beyond them, as the decoder
/// does.
fn mirror(at: usize, step: usize, back: bool, len: usize) -> usize {
    if back {
        // Before the first: -1 is 0 and -2 is 1.
        if at >= step { at - step } else { step - at - 1 }
    } else {
        let to = at + step;
        if to < len { to } else { 2 * len - 1 - to }
    }
}

/// Sharpens a plane of rows of `stride` samples, at least 8 by 8.
pub fn sharpen(plane: &[f32], stride: usize) -> Vec<f32> {
    let weights = weights();
    let height = plane.len() / stride;
    let mut out = Vec::with_capacity(plane.len());
    for y in 0..height {
        let row = |step, back| &plane[mirror(y, step, back, height) * stride..][..stride];
        // The row itself, and the sums of the two rows at each distance.
        let near: Vec<f32> = row(1, true)
            .iter()
            .zip(row(1, false))
            .map(|(a, b)| a + b)
            .collect();
        let far: Vec<f32> = row(2, true)
            .iter()
            .zip(row(2, false))
            .map(|(a, b)| a + b)
            .collect();
        let lines = [row(0, false), &near, &far];
        out.extend((0..stride).map(|x| {
            let mut sum = 0.0;
            for (line, [centre, one, two]) in lines.iter().zip(weights) {
                let pair = |step| {
                    line[mirror(x, step, true, stride)] + line[mirror(x, step, false, stride)]
                };
                sum += centre * line[x] + one * pair(1) + two * pair(2);
            }
            sum
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use core::cmp::Ordering::{Equal, Greater, Less};

    use super::*;

    /// One bright sample takes from its neighbours, and gives back a little two away, but for the corner.
    #[test]
    fn a_dot_shows_the_kernel() {
        let mut plane = vec![0.0; 16 * 16];
        plane[5 * 16 + 5] = 1.0;
        let out = sharpen(&plane, 16);
        let near = [(0, 0), (0, 1), (1, 1), (0, 2), (1, 2), (2, 2), (0, 3)];
        let signs = near.map(|(x, y)| out[(5 + y) * 16 + 5 + x].partial_cmp(&0.0));
        let [less, equal, more] = [Less, Equal, Greater].map(Some);
        assert_eq!(signs, [more, less, less, more, more, less, equal]);
    }

    #[test]
    fn a_flat_plane_stays_flat() {
        for v in sharpen(&[0.5; 24 * 8], 24) {
            assert!((v - 0.5).abs() < 1e-6, "{v}");
        }
    }

    /// The decoder's filter: 1 at the centre, 0.1152 at the sides and 0.0612 at the corners, over
    /// their sum.
    #[test]
    fn it_undoes_the_decoders_smoothing() {
        const SIDE: f32 = 1.1 * 0.104_699_57;
        const CORNER: f32 = 1.1 * 0.055_680_54;
        let n = 16usize;
        let at =
            |x: usize, y: usize| ((x as f32) * 0.9).sin() * 0.1 + ((y as f32) * 0.5).cos() * 0.1;
        let plane: Vec<f32> = (0..n * n).map(|i| at(i % n, i / n)).collect();
        let sharp = sharpen(&plane, n);
        for y in 1..n - 1 {
            for x in 1..n - 1 {
                let s = |dx: usize, dy: usize| sharp[(y + dy - 1) * n + x + dx - 1];
                let sides = s(0, 1) + s(2, 1) + s(1, 0) + s(1, 2);
                let corners = s(0, 0) + s(2, 0) + s(0, 2) + s(2, 2);
                let smooth =
                    (s(1, 1) + SIDE * sides + CORNER * corners) / (1.0 + 4.0 * (SIDE + CORNER));
                let error = (smooth - at(x, y)).abs();
                assert!(error < 0.004, "{x} {y}: {error}");
            }
        }
    }

    /// One bright sample in the corner: the mirrored copies of the kernel fall on it too.
    #[test]
    fn the_edges_are_mirrored() {
        let mut plane = [0.0; 64];
        plane[0] = 1.0;
        let w = weights();
        let out = sharpen(&plane, 8);
        assert!((out[0] - (w[0][0] + 2.0 * w[0][1] + w[1][1])).abs() < 1e-6);
        assert!((out[1] - (w[0][1] + w[0][2] + w[1][1] + w[1][2])).abs() < 1e-6);
        plane = [0.0; 64];
        plane[63] = 1.0;
        let out = sharpen(&plane, 8);
        assert!((out[63] - (w[0][0] + 2.0 * w[0][1] + w[1][1])).abs() < 1e-6);
        assert!((out[61] - (w[0][2] + w[1][2])).abs() < 1e-6);
    }
}
