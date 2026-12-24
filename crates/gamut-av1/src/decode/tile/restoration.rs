//! `read_lr` (§5.11.57) and `read_lr_unit` (§5.11.58): each superblock's restoration units, with
//! their Wiener taps and self-guided parameters subexp-coded against the tile's running reference
//! values.

use super::super::header::RestorationType;
use super::super::restoration::LrUnit;
use super::TileDecoder;
use crate::filter::WIENER_DEFAULT;
use crate::filter::restoration::{SGR_PARAMS, SGRPROJ_PRJ_BITS};

/// `Wiener_Taps_Min`, `Wiener_Taps_Max` and `Wiener_Taps_K` (§5.11.58).
const WIENER_TAPS_MIN: [i32; 3] = [-5, -23, -17];
const WIENER_TAPS_MAX: [i32; 3] = [10, 8, 46];
const WIENER_TAPS_K: [u32; 3] = [1, 2, 3];
/// `Sgrproj_Xqd_Min`, `Sgrproj_Xqd_Max` (§5.11.58) and `Sgrproj_Xqd_Mid` (§5.11.2).
const SGRPROJ_XQD_MIN: [i32; 2] = [-96, -32];
const SGRPROJ_XQD_MAX: [i32; 2] = [31, 95];
const SGRPROJ_XQD_MID: [i32; 2] = [-32, 31];
/// `SGRPROJ_PARAMS_BITS` and `SGRPROJ_PRJ_SUBEXP_K` (§3).
const SGRPROJ_PARAMS_BITS: u32 = 4;
const SGRPROJ_PRJ_SUBEXP_K: u32 = 4;

/// `RefLrWiener` and `RefSgrXqd`, per plane: what the next unit's coefficients are coded against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LrRefs {
    wiener: [[[i32; 3]; 2]; 3],
    sgr: [[i32; 2]; 3],
}

impl LrRefs {
    /// The values `decode_tile` (§5.11.2) resets them to at the start of every tile.
    pub(super) const fn new() -> Self {
        Self {
            wiener: [[WIENER_DEFAULT; 2]; 3],
            sgr: [SGRPROJ_XQD_MID; 3],
        }
    }
}

/// `inverse_recenter` (§5.9.28).
fn inverse_recenter(r: u32, v: u32) -> u32 {
    if v > 2 * r {
        v
    } else if v & 1 == 1 {
        r - ((v + 1) >> 1)
    } else {
        r + (v >> 1)
    }
}

impl TileDecoder<'_, '_> {
    /// `read_lr` (§5.11.57) for the superblock at MI `(r, c)`.
    pub(super) fn read_lr(&mut self, r: usize, c: usize) {
        // `Num_4x4_Blocks_Wide` and `_High` of the superblock size.
        let n = self.f.sb_mi;
        for plane in 0..self.f.num_planes {
            let kind = self.f.lr.params.frame_restoration_type[plane];
            if kind == RestorationType::None {
                continue;
            }
            let (sx, sy) = self.sub(plane);
            let unit = self.f.lr.params.loop_restoration_size[plane] as usize;
            let (rows, cols) = self.f.lr.units(plane);
            // MiRows and MiCols are below 2¹⁵ and `numerator` at most 64, so none of these wraps.
            let row_start = (r * (4 >> sy)).div_ceil(unit);
            let row_end = rows.min(((r + n) * (4 >> sy)).div_ceil(unit));
            let (numerator, denominator) = match self.f.lr.superres_denom {
                Some(denom) => ((4 >> sx) * denom, unit * 8),
                None => (4 >> sx, unit),
            };
            let col_start = (c * numerator).div_ceil(denominator);
            let col_end = cols.min(((c + n) * numerator).div_ceil(denominator));
            for row in row_start..row_end {
                for col in col_start..col_end {
                    let unit = self.read_lr_unit(plane, kind);
                    self.f.lr.set(plane, (row, col), unit);
                }
            }
        }
    }

    /// `read_lr_unit` (§5.11.58) for a unit of `plane`, whose `FrameRestorationType` is `kind`.
    fn read_lr_unit(&mut self, plane: usize, kind: RestorationType) -> LrUnit {
        let wiener = match kind {
            RestorationType::Wiener => {
                if self.read(|c| c.restore_wiener.slot()) == 0 {
                    return LrUnit::None;
                }
                true
            }
            RestorationType::SgrProj => {
                if self.read(|c| c.use_sgrproj.slot()) == 0 {
                    return LrUnit::None;
                }
                false
            }
            // RESTORE_SWITCHABLE: `restoration_type` is NONE, WIENER or SGRPROJ.
            _ => match self.read(|c| c.restoration_type.slot()) {
                0 => return LrUnit::None,
                1 => true,
                _ => false,
            },
        };
        if wiener {
            LrUnit::Wiener(self.read_wiener(plane))
        } else {
            self.read_sgrproj(plane)
        }
    }

    /// The `RESTORE_WIENER` half of `read_lr_unit`: `LrWiener[..][pass]` for both passes. Chroma
    /// codes no outermost tap, which stays 0.
    fn read_wiener(&mut self, plane: usize) -> [[i32; 3]; 2] {
        let mut coeffs = [[0; 3]; 2];
        for (pass, pass_coeffs) in coeffs.iter_mut().enumerate() {
            for j in usize::from(plane > 0)..3 {
                let reference = self.lr_refs.wiener[plane][pass][j];
                let v = self.signed_subexp(
                    WIENER_TAPS_MIN[j],
                    WIENER_TAPS_MAX[j] + 1,
                    WIENER_TAPS_K[j],
                    reference,
                );
                pass_coeffs[j] = v;
                self.lr_refs.wiener[plane][pass][j] = v;
            }
        }
        coeffs
    }

    /// The `RESTORE_SGRPROJ` half of `read_lr_unit`: `LrSgrSet` and `LrSgrXqd`.
    fn read_sgrproj(&mut self, plane: usize) -> LrUnit {
        let set = self.literal(SGRPROJ_PARAMS_BITS) as usize;
        let mut xqd = [0; 2];
        for i in 0..2 {
            let (min, max) = (SGRPROJ_XQD_MIN[i], SGRPROJ_XQD_MAX[i]);
            xqd[i] = if SGR_PARAMS[set][i * 2] != 0 {
                let reference = self.lr_refs.sgr[plane][i];
                self.signed_subexp(min, max + 1, SGRPROJ_PRJ_SUBEXP_K, reference)
            } else if i == 1 {
                ((1 << SGRPROJ_PRJ_BITS) - self.lr_refs.sgr[plane][0]).clamp(min, max)
            } else {
                0
            };
            self.lr_refs.sgr[plane][i] = xqd[i];
        }
        LrUnit::SgrProj { set, xqd }
    }

    /// `decode_signed_subexp_with_ref_bool` (§5.11.58): a value in `low..high` coded against the
    /// reference `r`, itself in that range.
    fn signed_subexp(&mut self, low: i32, high: i32, k: u32, r: i32) -> i32 {
        let mx = (high - low) as u32;
        let r = (r - low) as u32;
        let v = self.subexp(mx, k);
        let x = if r << 1 <= mx {
            inverse_recenter(r, v)
        } else {
            mx - 1 - inverse_recenter(mx - 1 - r, v)
        };
        x as i32 + low
    }

    /// `decode_subexp_bool` (§5.11.58): a value in `0..num_syms`.
    fn subexp(&mut self, num_syms: u32, k: u32) -> u32 {
        let (mut i, mut mk) = (0, 0);
        // `mk < num_syms` holds on entry and after every escape (the test just failed), so the
        // subtraction cannot wrap and each value returned is under `num_syms`.
        // Terminates: `a` doubles with every escape after the first, so `mk + 3·a` soon passes
        // `num_syms`, which is at most 128 here.
        loop {
            let b2 = if i > 0 { k + i - 1 } else { k };
            let a = 1 << b2;
            if num_syms <= mk + 3 * a {
                return self.sym.decode_ns(num_syms - mk) + mk;
            }
            if self.literal(1) == 0 {
                return self.literal(b2) + mk;
            }
            i += 1;
            mk += a;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::FrameDecoder;
    use super::*;
    use crate::decode::Av1Decoder;
    use crate::decode::testutil::StillBuilder;

    #[test]
    fn a_coefficient_stays_in_its_range_for_every_reference_and_any_bytes() {
        // `signed_subexp` subtracts in `u32` (`r - low`, `mx - 1 - ..`), and what it returns is
        // the next unit's reference: one value outside `low..high` would wrap there. 64 arbitrary
        // tiles against every reference, over the five ranges `read_lr_unit` codes.
        let still = StillBuilder::default().temporal_unit();
        let (seq, fh, _) = Av1Decoder::new().parse_frame(&still, 1).unwrap();
        let mut f = FrameDecoder::new(&seq, &fh).unwrap();
        let taps = (0..3).map(|j| (WIENER_TAPS_MIN[j], WIENER_TAPS_MAX[j] + 1, WIENER_TAPS_K[j]));
        let weights = (0..2).map(|i| {
            let (min, max) = (SGRPROJ_XQD_MIN[i], SGRPROJ_XQD_MAX[i]);
            (min, max + 1, SGRPROJ_PRJ_SUBEXP_K)
        });
        for (low, high, k) in taps.chain(weights) {
            for n in 0..64u32 {
                let data: Vec<u8> = (1..=256u32)
                    .map(|i| (i.wrapping_mul(0x9E37_79B9).rotate_left(n) >> 24) as u8)
                    .collect();
                let mut t = TileDecoder::new(&mut f, &data, (0, 16), (0, 16));
                for r in low..high {
                    let v = t.signed_subexp(low, high, k, r);
                    assert!((low..high).contains(&v), "{v} from {r} in {low}..{high}");
                }
            }
        }
    }

    #[test]
    fn inverse_recenter_folds_around_the_reference() {
        // Past twice the reference, the value is itself; below it, odd values step down from
        // the reference and even values up.
        assert_eq!(inverse_recenter(3, 7), 7);
        assert_eq!(inverse_recenter(3, 6), 6);
        assert_eq!(inverse_recenter(3, 5), 0);
        assert_eq!(inverse_recenter(3, 1), 2);
        assert_eq!(inverse_recenter(3, 0), 3);
        assert_eq!(inverse_recenter(3, 2), 4);
        assert_eq!(inverse_recenter(3, 4), 5);
    }

    #[test]
    fn the_tile_references_start_at_the_spec_midpoints() {
        let refs = LrRefs::new();
        assert_eq!(refs.wiener, [[[3, -7, 15]; 2]; 3]);
        assert_eq!(refs.sgr, [[-32, 31]; 3]);
    }
}
