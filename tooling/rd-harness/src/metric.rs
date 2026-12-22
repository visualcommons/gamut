//! Metric adapters: PSNR over sample planes, and SSIMULACRA 2 through `perceptual-oracle`.

/// Why two images could not be compared sample for sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    /// The two images have different plane counts, or a plane differs in length from its twin.
    Mismatch,
    /// There are no samples to compare.
    Empty,
    /// The bit depth is outside `1..=16`.
    BitDepth,
}

impl std::fmt::Display for GeometryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Mismatch => "the two images' planes differ in count or length",
            Self::Empty => "there are no samples to compare",
            Self::BitDepth => "the bit depth is outside 1..=16",
        })
    }
}

impl std::error::Error for GeometryError {}

/// PSNR in dB of a sum of squared errors `sse` over `samples` samples of an 8-bit signal (peak
/// 255): `10 log10(255² / (sse / samples))`, and `+inf` where `sse` is zero.
///
/// `sse` is real so that a derived signal (an unrounded luma, say) can be scored too.
#[must_use]
pub fn psnr_from_sse(sse: f64, samples: usize) -> f64 {
    psnr_at_peak(sse, samples, 255.0)
}

fn psnr_at_peak(sse: f64, samples: usize, peak: f64) -> f64 {
    let mse = sse / samples as f64;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (peak * peak / mse).log10()
    }
}

/// PSNR in dB over every sample of every plane of `recon` against `src`, at `bit_depth` bits per
/// sample (peak `2^bit_depth - 1`): one squared error per sample pair, pooled over all planes —
/// so a subsampled chroma plane weighs by its sample count, not as a third. `+inf` where the two
/// are identical. Samples are any unsigned type up to 16 bits, and the two sides may differ (an
/// 8-bit source against a reconstruction widened to `u16`).
///
/// # Errors
///
/// [`GeometryError::Mismatch`] where the plane counts or a pair of plane lengths differ,
/// [`GeometryError::Empty`] where there is no sample, and [`GeometryError::BitDepth`] outside
/// `1..=16`.
pub fn psnr_planes<A, B>(src: &[&[A]], recon: &[&[B]], bit_depth: u32) -> Result<f64, GeometryError>
where
    A: Copy + Into<u16>,
    B: Copy + Into<u16>,
{
    if !(1..=16).contains(&bit_depth) {
        return Err(GeometryError::BitDepth);
    }
    if src.len() != recon.len() || src.iter().zip(recon).any(|(s, r)| s.len() != r.len()) {
        return Err(GeometryError::Mismatch);
    }
    let mut sse = 0u64;
    let mut n = 0usize;
    for (s, r) in src.iter().zip(recon) {
        for (&a, &b) in s.iter().zip(r.iter()) {
            let d = u64::from(a.into().abs_diff(b.into()));
            sse += d * d;
        }
        n += s.len();
    }
    if n == 0 {
        return Err(GeometryError::Empty);
    }
    let peak = f64::from((1u32 << bit_depth) - 1);
    Ok(psnr_at_peak(sse as f64, n, peak))
}

/// SSIMULACRA 2 score of `distorted` against `reference`, both interleaved 8-bit sRGB of
/// `width` x `height` pixels, through `tooling/perceptual-oracle`. 100 means identical; higher is
/// better. The oracle labels the samples sRGB transfer with BT.709 primaries, so an encode coded in
/// another space (an AV1 encode's YCbCr planes) is converted to sRGB before it is scored.
///
/// # Errors
///
/// The oracle's [`crate::Ssimulacra2Error`]: a buffer that is not `width * height * 3` bytes, an
/// image smaller than 8x8, or a pair the metric refuses.
pub fn ssimulacra2_srgb8(
    reference: &[u8],
    distorted: &[u8],
    width: u32,
    height: u32,
) -> Result<f64, perceptual_oracle::Error> {
    perceptual_oracle::ssimulacra2_srgb8(reference, distorted, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psnr_from_sse_is_the_textbook_formula() {
        // MSE 1 at peak 255 is 20 log10 255.
        let p = psnr_from_sse(400.0, 400);
        assert!((p - 20.0 * 255f64.log10()).abs() < 1e-12, "{p}");
        // MSE 100 is 20 dB lower.
        let p = psnr_from_sse(40_000.0, 400);
        assert!((p - (20.0 * 255f64.log10() - 20.0)).abs() < 1e-12, "{p}");
        assert_eq!(psnr_from_sse(0.0, 400), f64::INFINITY);
    }

    #[test]
    fn psnr_planes_pools_every_sample_of_every_plane() {
        // Four squared errors of 4 over 8 samples: MSE 2.
        let src: [&[u8]; 2] = [&[10, 10, 10, 10], &[20, 20, 20, 20]];
        let recon: [&[u16]; 2] = [&[12, 10, 8, 10], &[20, 22, 20, 18]];
        let p = psnr_planes(&src, &recon, 8).unwrap();
        assert!(
            (p - 10.0 * (255.0 * 255.0 / 2.0f64).log10()).abs() < 1e-12,
            "{p}"
        );
        // Pooled, not averaged per plane: a 1-sample plane weighs 1/5 here, not 1/2.
        let src: [&[u8]; 2] = [&[0, 0, 0, 0], &[0]];
        let recon: [&[u8]; 2] = [&[0, 0, 0, 0], &[5]];
        let p = psnr_planes(&src, &recon, 8).unwrap();
        assert!(
            (p - 10.0 * (255.0 * 255.0 / 5.0f64).log10()).abs() < 1e-12,
            "{p}"
        );
    }

    #[test]
    fn psnr_planes_peaks_at_the_bit_depth() {
        let src: [&[u16]; 1] = [&[0, 0]];
        let recon: [&[u16]; 1] = [&[1, 1]];
        let p = psnr_planes(&src, &recon, 10).unwrap();
        assert!((p - 20.0 * 1023f64.log10()).abs() < 1e-12, "{p}");
        let p = psnr_planes(&src, &recon, 16).unwrap();
        assert!((p - 20.0 * 65535f64.log10()).abs() < 1e-12, "{p}");
        let p = psnr_planes(&src, &recon, 1).unwrap();
        assert!(p.abs() < 1e-12, "{p}");
        assert_eq!(psnr_planes(&src, &src, 8), Ok(f64::INFINITY));
    }

    #[test]
    fn psnr_planes_refuses_what_it_cannot_pair() {
        let one: [&[u8]; 1] = [&[1, 2]];
        let two: [&[u8]; 2] = [&[1, 2], &[3, 4]];
        let short: [&[u8]; 1] = [&[1]];
        let empty: [&[u8]; 1] = [&[]];
        assert_eq!(psnr_planes(&one, &two, 8), Err(GeometryError::Mismatch));
        assert_eq!(psnr_planes(&one, &short, 8), Err(GeometryError::Mismatch));
        assert_eq!(psnr_planes(&empty, &empty, 8), Err(GeometryError::Empty));
        assert_eq!(
            psnr_planes::<u8, u8>(&[], &[], 8),
            Err(GeometryError::Empty)
        );
        assert_eq!(psnr_planes(&one, &one, 0), Err(GeometryError::BitDepth));
        assert_eq!(psnr_planes(&one, &one, 17), Err(GeometryError::BitDepth));
    }

    #[test]
    fn ssimulacra2_scores_identical_images_at_one_hundred() {
        let img: Vec<u8> = (0..16 * 16 * 3).map(|i| (i * 7 % 256) as u8).collect();
        let s = ssimulacra2_srgb8(&img, &img, 16, 16).unwrap();
        assert!((s - 100.0).abs() < 1e-6, "{s}");
        assert_eq!(
            ssimulacra2_srgb8(&img, &img[3..], 16, 16),
            Err(perceptual_oracle::Error::Geometry)
        );
    }
}
