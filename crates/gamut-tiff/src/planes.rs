//! `PlanarConfiguration = 2` (TIFF 6.0 §8): each component stored as its own single-sample image,
//! all the strips or tiles of one plane before those of the next.
//!
//! The codec paths see one plane at a time as a one-sample page, so nothing past the split and the
//! merge here knows how many components the pixels have.

/// Splits interleaved pixels of `planes` samples, `sample_bytes` bytes each, into one packed plane
/// per component.
pub(crate) fn split(interleaved: &[u8], planes: usize, sample_bytes: usize) -> Vec<Vec<u8>> {
    (0..planes)
        .map(|plane| {
            interleaved
                .chunks_exact(sample_bytes)
                .skip(plane)
                .step_by(planes)
                .flatten()
                .copied()
                .collect()
        })
        .collect()
}

/// Interleaves equally long planes of `sample_bytes`-byte samples: [`split`]'s inverse.
pub(crate) fn merge(planes: &[Vec<u8>], sample_bytes: usize) -> Vec<u8> {
    let mut samples: Vec<_> = planes
        .iter()
        .map(|plane| plane.chunks_exact(sample_bytes))
        .collect();
    let mut out = Vec::with_capacity(planes.iter().map(Vec::len).sum());
    for _ in 0..planes.first().map_or(0, |plane| plane.len() / sample_bytes) {
        for sample in samples.iter_mut().filter_map(Iterator::next) {
            out.extend_from_slice(sample);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_merge_move_whole_samples() {
        let chunky = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let bytes = [vec![1, 4, 7, 10], vec![2, 5, 8, 11], vec![3, 6, 9, 12]];
        assert_eq!(split(&chunky, 3, 1), bytes);
        assert_eq!(merge(&bytes, 1), chunky);
        let words = [vec![1, 2, 7, 8], vec![3, 4, 9, 10], vec![5, 6, 11, 12]];
        assert_eq!(split(&chunky, 3, 2), words);
        assert_eq!(merge(&words, 2), chunky);
    }
}
