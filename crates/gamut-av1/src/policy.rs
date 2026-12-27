//! The lossy encoder's tunable decisions, gathered into one plain value.
//!
//! [`EncodePolicy`] is the one place a lossy encode reads a decision the specification leaves to
//! the encoder and that tuning may want to vary: how a candidate's distortion is measured, which
//! quantizer step the rate–distortion multiplier `λ` is scaled from, whether blocks vary their
//! quantizer, the deblocking sharpness, the quantizer matrices and the screen-content tools. The
//! tile coder, the in-loop filter search and the frame header all read it from here rather than
//! fixing the decision where they use it, so a tuning experiment (#1213) adds a variant of a field
//! below and touches nothing else to try it.
//!
//! [`EncodePolicy::default`] is the policy every public entry point codes with. The policy is
//! `pub(crate)` on purpose: experiments drive it from in-crate harnesses, so no public item, cargo
//! feature or `Av1EncodeConfig` knob exists for it (#1214). It is nevertheless shaped as plain
//! data — a `Copy` struct of fieldless `repr(u8)` enums with append-only discriminants — so it can
//! go public later without a redesign.
//!
//! **A decision the format makes conformant only with machinery this crate lacks offers no value
//! beyond its default**, so that no policy signals a header the reconstruction does not follow.
//!
//! Lossless (`base_q_idx = 0`) reads none of this beyond the screen-content gate, which is off
//! there whatever the policy says.

use gamut_color::ChromaSubsampling;

use crate::tile::BlockVariation;

/// Every tunable decision of a lossy encode. See the [module docs](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct EncodePolicy {
    /// Whether blocks vary their quantizer and loop-filter level, and how.
    pub(crate) block_variation: BlockVariation,
    /// How a candidate's distortion against the source is measured.
    pub(crate) distortion: Distortion,
    /// Which quantizer step the rate–distortion multiplier `λ` is scaled from.
    pub(crate) lambda: Lambda,
    /// `loop_filter_sharpness` (§5.9.11).
    pub(crate) sharpness: Sharpness,
    /// `using_qmatrix` (§5.9.12).
    pub(crate) qmatrix: QuantMatrix,
    /// How the presets that select coefficient levels weigh their rate.
    pub(crate) level_selection: LevelSelection,
    /// `allow_screen_content_tools` (§5.9.2), which gates palette.
    pub(crate) screen_content: ScreenContent,
}

impl EncodePolicy {
    /// The default policy with the position-only block variation the crate's oracle tests use to
    /// keep the segmentation, `delta_q` and `delta_lf` syntax under test.
    #[cfg(test)]
    pub(crate) const SYNTAX_EXERCISE: Self = Self {
        block_variation: BlockVariation::SyntaxExercise,
        distortion: Distortion::Sse,
        lambda: Lambda::FrameAcStep,
        sharpness: Sharpness::Zero,
        qmatrix: QuantMatrix::Off,
        level_selection: LevelSelection::Nearest,
        screen_content: ScreenContent::Lossy,
    };
}

/// How the distortion of a reconstruction against the source is measured, for every
/// rate–distortion decision in the tiles and for the in-loop filter searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub(crate) enum Distortion {
    /// The unweighted sum of squared sample errors over the coded planes.
    #[default]
    Sse = 0,
}

impl Distortion {
    /// The distortion one sample contributes when its reconstruction is `d` away from the source.
    #[inline]
    pub(crate) fn sample(self, d: i64) -> u64 {
        match self {
            Self::Sse => (d * d) as u64,
        }
    }
}

/// Which quantizer step the rate–distortion multiplier `λ = q² / LAMBDA_DIV` is scaled from.
///
/// The one variant answers frame-wide, whatever quantizer the block being decided has, so that a
/// partition decision whose alternatives fall in different segments weighs them on one scale. A
/// `λ` from each superblock's own step was tried and cost more PSNR than it gained in SSIMULACRA 2
/// (`experiments/1217/RESULTS.md`); `experiments/1217/knobs.patch` holds that variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub(crate) enum Lambda {
    /// The frame's AC step (`base_q_idx`), whatever the block's own quantizer.
    #[default]
    FrameAcStep = 0,
}

impl Lambda {
    /// The step `λ` is scaled from, given the frame's AC step.
    #[inline]
    pub(crate) fn step(self, frame_ac: u64) -> u64 {
        match self {
            Self::FrameAcStep => frame_ac,
        }
    }
}

/// `loop_filter_sharpness` (§5.9.11): how far deblocking spares texture. Each step up lowers the
/// step across an edge that §7.14.4 still filters.
///
/// The discriminant is the coded value, which the frame header writes and the deblocking filter
/// reads as is: a method returning it would be a body of one literal, whose replacement by that
/// literal is an equivalent mutant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "one level is the default; experiments sweep the others"
    )
)]
pub(crate) enum Sharpness {
    /// `loop_filter_sharpness = 0`: an edge's level alone sets its thresholds.
    Zero = 0,
    /// `loop_filter_sharpness = 1`.
    One = 1,
    /// `loop_filter_sharpness = 2`.
    Two = 2,
    /// `loop_filter_sharpness = 3`.
    Three = 3,
    /// `loop_filter_sharpness = 4`.
    Four = 4,
    /// `loop_filter_sharpness = 5`.
    Five = 5,
    /// `loop_filter_sharpness = 6`. Chosen on photographs (`experiments/1036/RESULTS.md`).
    #[default]
    Six = 6,
    /// `loop_filter_sharpness = 7`.
    Seven = 7,
}

/// Which quantizer matrices (§9.5) a lossy frame weighs its coefficients' steps by (§5.9.12).
///
/// A matrix coarsens the step of the higher frequencies, which are where an error is least visible:
/// level 0 the most, 14 hardly at all, and 15 is flat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub(crate) enum QuantMatrix {
    /// `using_qmatrix = 0`: every coefficient at the flat step.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the baseline experiments compare against")
    )]
    Off = 0,
    /// A luma level by quantizer band, steeper the coarser the frame, and a chroma level by chroma
    /// format, steeper at 4:4:4, whose chroma has frequencies the other formats drop. Chosen on
    /// photographs (`experiments/1217/RESULTS.md`).
    #[default]
    Banded = 1,
}

impl QuantMatrix {
    /// `qm_y`, `qm_u` and `qm_v` (§5.9.12) of a lossy frame at `qindex`, or `None` for
    /// `using_qmatrix = 0`, which a lossless frame always codes.
    pub(crate) fn levels(self, qindex: u8, subsampling: ChromaSubsampling) -> Option<[u8; 3]> {
        let luma = match (self, qindex) {
            (Self::Off, _) | (_, 0) => return None,
            (Self::Banded, 1..=150) => 8,
            (Self::Banded, 151..=180) => 6,
            (Self::Banded, 181..) => 2,
        };
        let chroma = match subsampling {
            ChromaSubsampling::Cs444 => 5,
            _ => 8,
        };
        Some([luma, chroma, chroma])
    }
}

/// Which `λ` a luma block's coefficient levels are chosen at, against the rate they code at, by the
/// presets that weigh it at all ([`Effort::Balanced`](crate::Effort::Balanced) and up).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub(crate) enum LevelSelection {
    /// Every coefficient at its nearest level.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the baseline experiments compare against")
    )]
    Nearest = 0,
    /// The mode decisions' `λ`, scaled down in a block with fewer than a quarter of its coefficients
    /// non-zero, by how many fewer. SSIMULACRA 2 misses the few coefficients of a smooth block
    /// most: at one `λ` for every block, selection gained in PSNR and lost in it
    /// (`experiments/1217/RESULTS.md`).
    #[default]
    ByDensity = 1,
}

impl LevelSelection {
    /// The selection's `λ`, given the mode decisions', in a block whose nearest levels are `nonzero`
    /// of `coefficients` non-zero, or `None` where every coefficient keeps its nearest level.
    pub(crate) fn lambda(self, mode: u64, nonzero: usize, coefficients: usize) -> Option<u64> {
        match self {
            Self::Nearest => None,
            Self::ByDensity => {
                let area = coefficients as u64;
                Some(mode * area.min(4 * nonzero as u64) / area)
            }
        }
    }
}

/// When `allow_screen_content_tools` (§5.9.2) is set — and with it, when the tiles may code a
/// palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub(crate) enum ScreenContent {
    /// On for every lossy frame, off for a lossless one; palette is then chosen by colour count.
    #[default]
    Lossy = 0,
}

impl ScreenContent {
    /// Whether a frame codes `allow_screen_content_tools = 1`, given whether it is lossy.
    pub(crate) fn allowed(self, lossy: bool) -> bool {
        match self {
            Self::Lossy => lossy,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_screen_content_tools_follow_the_lossy_path() {
        assert!(ScreenContent::Lossy.allowed(true));
        assert!(!ScreenContent::Lossy.allowed(false));
    }

    #[test]
    fn a_coarser_frame_takes_a_steeper_luma_matrix() {
        let levels = |qindex| QuantMatrix::default().levels(qindex, ChromaSubsampling::Cs420);
        assert_eq!(levels(0), None, "a lossless frame codes no matrix");
        for (band, luma) in [([1, 150], 8), ([151, 180], 6), ([181, 255], 2)] {
            for qindex in band {
                assert_eq!(levels(qindex), Some([luma, 8, 8]), "{qindex}");
            }
        }
        let full = QuantMatrix::default().levels(100, ChromaSubsampling::Cs444);
        assert_eq!(full, Some([8, 5, 5]));
        assert_eq!(QuantMatrix::Off.levels(255, ChromaSubsampling::Cs420), None);
    }

    #[test]
    fn a_block_of_few_levels_selects_them_at_a_lower_lambda() {
        let lambda = |nonzero| LevelSelection::default().lambda(1000, nonzero, 64);
        assert_eq!([0, 1, 8, 15].map(lambda), [0, 62, 500, 937].map(Some));
        assert_eq!([16, 17, 64].map(lambda), [Some(1000); 3]);
        assert_eq!(LevelSelection::Nearest.lambda(1000, 64, 64), None);
    }

    #[test]
    fn the_default_distortion_is_the_squared_error() {
        for (d, sq) in [(-300, 90_000), (-1, 1), (0, 0), (7, 49), (4095, 16_769_025)] {
            assert_eq!(Distortion::Sse.sample(d), sq, "{d}");
        }
    }

    #[test]
    fn the_default_lambda_is_scaled_from_the_frames_step() {
        assert_eq!(Lambda::FrameAcStep.step(52), 52);
    }
}
