//! The per-mode side information `intra_frame_mode_info` (§5.11.7) reads after the modes
//! themselves: the angle deltas (§5.11.42/43), the chroma-from-luma alphas (§5.11.45) and
//! `filter_intra_mode_info` (§5.11.24).

use super::super::block::{BLOCK_8X8, h4, w4};
use super::super::predict::{DC_PRED, is_directional};
use super::{Block, TileDecoder};

/// `MAX_ANGLE_DELTA` (§3).
const MAX_ANGLE_DELTA: i32 = 3;

impl TileDecoder<'_, '_> {
    /// `filter_intra_mode_info` (§5.11.24): DC_PRED blocks with no luma palette and no side over
    /// 32 samples code `use_filter_intra` under their block size's CDF.
    pub(super) fn filter_intra_mode_info(&mut self, b: &mut Block) {
        if self.f.enable_filter_intra
            && b.y_mode == DC_PRED
            && b.palette_size[0] == 0
            && w4(b.size).max(h4(b.size)) <= 8
            && self.read(|c| c.filter_intra[b.size].slot()) == 1
        {
            b.filter_intra = Some(self.read(|c| c.filter_intra_mode.slot()) as u8);
        }
    }

    /// `intra_angle_info_y` / `intra_angle_info_uv` (§5.11.42/43).
    pub(super) fn read_angle_delta(&mut self, size: usize, mode: u8) -> i32 {
        if size >= BLOCK_8X8 && is_directional(mode) {
            let dir = usize::from(mode) - 1;
            self.read(|c| c.angle_delta[dir].slot()) as i32 - MAX_ANGLE_DELTA
        } else {
            0
        }
    }

    /// `read_cfl_alphas` (§5.11.45): `[CflAlphaU, CflAlphaV]`.
    pub(super) fn read_cfl_alphas(&mut self) -> [i32; 2] {
        // One of 8 symbols, so `signs` is in `1..=8`, each sign in `0..=2` and `ctx` in `0..=5`.
        let signs = self.read(|c| c.cfl_sign.slot()) + 1;
        let (sign_u, sign_v) = (signs / 3, signs % 3);
        let mut alpha = [0; 2];
        for (k, (sign, other)) in [(sign_u, sign_v), (sign_v, sign_u)].into_iter().enumerate() {
            // CFL_SIGN_ZERO = 0, CFL_SIGN_NEG = 1, CFL_SIGN_POS = 2; the context pairs this
            // component's sign with the other's.
            if sign != 0 {
                let ctx = (sign - 1) * 3 + other;
                let magnitude = self.read(|c| c.cfl_alpha[ctx].slot()) as i32 + 1;
                alpha[k] = if sign == 1 { -magnitude } else { magnitude };
            }
        }
        alpha
    }
}
