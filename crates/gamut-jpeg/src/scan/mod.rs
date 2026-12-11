//! Entropy-scan decoding (T.81 Annex F §F.2 and Annex G §G.2): the byte-destuffing bit reader
//! (§F.2.2.5), the canonical `DECODE`/`RECEIVE`/`EXTEND` procedures (Figures F.16, F.17, F.12), the
//! sequential MCU walk that reconstructs each component's sample plane (§A.2), and the progressive
//! DCT decoder (§G.2) that accumulates DCT coefficients across scans. Restart processing follows
//! §E.2.5.
//!
//! Decoding is deliberately generous: every read is bounds-checked and every table lookup is
//! fallible, so malformed input yields a typed [`Error`] and never a panic. The decoder can also
//! supply an MCU-row ceiling for a DNL-deferred sequential frame, preventing an unbounded sample
//! plane from growing before the height marker arrives.
//!
//! # Progressive coefficient model (§G.1.1)
//!
//! A progressive (SOF2) frame is coded as many scans, each carrying one *band* of the zig-zag
//! sequence at one *successive-approximation* precision. The decoder therefore cannot reconstruct a
//! block from a single scan; instead each frame component owns a full `i32` DCT-coefficient buffer
//! ([`ProgComp`]) at block granularity that the scans fill incrementally. Only after **all** scans
//! (at EOI) is each component dequantized (§A.3.4), inverse-transformed (§A.3.3) and level-shifted
//! (§A.3.1) — once — through the same [`write_block`] tail the sequential path uses.
//!
//! # Module layout
//!
//! One submodule per scan type over a shared reader: `reader` is the destuffing bit reader and the
//! `DECODE`/`RECEIVE`/`EXTEND` procedures both scan types decode with, `sequential` the
//! sequential-process scan (Annex F), and `progressive` the progressive-process scans (Annex G).
//! This module holds the sample [`Plane`] and the reconstruction tail ([`write_block`]) the two
//! share.

mod progressive;
mod reader;
mod sequential;

use gamut_core::{Error, Result};
use gamut_dsp::jpeg::inverse_dct8x8_int;

pub use self::progressive::{ProgComp, decode_progressive_scan};
pub use self::sequential::{McuRowLimit, decode_scan};

/// One decoded component's reconstructed sample plane, stored at block-padded resolution: `stride`
/// is `blocks_per_line · 8` and rows grow in units of a block as the scan proceeds. The valid image
/// region (`comp_w × comp_h`) is cropped from this during upsampling.
pub struct Plane {
    /// Reconstructed clamped samples, row-major, `stride` wide.
    pub data: Vec<u8>,
    /// Row length in samples (`blocks_per_line · 8`).
    pub stride: usize,
    /// Horizontal sampling factor of the component (for later upsampling).
    pub h: u8,
    /// Vertical sampling factor of the component (for later upsampling).
    pub v: u8,
}

impl Plane {
    /// Grows the backing store so at least `rows` pixel rows exist (zero-filled). Written as a
    /// resize to `max(len, want)` — never a shrink — so there is no "already big enough" comparison
    /// whose boundary would be unobservable (a same-length resize is a no-op).
    ///
    /// The length is [`buffer_len`]'s checked product, so every index the block writers then form
    /// below `want` is in range by construction.
    fn ensure_rows(&mut self, rows: usize) -> Result<()> {
        let want = buffer_len::<u8>(&[rows, self.stride])?;
        self.data.resize(self.data.len().max(want), 0);
        Ok(())
    }
}

/// The element count of a buffer of `T` sized as the product of `factors` — a block grid's
/// width, height and cells per block — or an [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported)
/// error when that product overflows `usize` or its bytes exceed `isize::MAX`, the most a `Vec`
/// can hold (asking it for more panics).
///
/// Neither happens on a 64-bit target: a frame's sides are 16-bit (T.81 Table B.2) and its
/// sampling factors at most 4, so the largest grid, a progressive component's `i32`
/// coefficients, is about 2^34 bytes. On a 32-bit target it is
/// reachable by a frame the caller's [`DecodeLimits`](gamut_core::DecodeLimits) were widened to
/// admit: the frame-level check bounds `X · Y · Nf`, which a 65535 × 65535 grey frame passes, but
/// its block-padded plane is 65536² = 2^32 samples, and the unchecked product wrapped to `0`, so
/// the plane never grew and the first block write indexed past it. (The default limits keep every
/// grid under 2^31 bytes.)
pub(crate) fn buffer_len<T>(factors: &[usize]) -> Result<usize> {
    factors
        .iter()
        .try_fold(1usize, |len, &factor| len.checked_mul(factor))
        .filter(|&len| {
            len.checked_mul(size_of::<T>())
                .is_some_and(|bytes| bytes <= isize::MAX.unsigned_abs())
        })
        .ok_or_else(|| {
            Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JPEG: image exceeds the memory this target can address",
            )
        })
}

/// Level-shifts (+128) and clamps one reconstructed sample to `0..=255` (§A.3.1). The saturating
/// add keeps the shift in range for any `i32` the kernel can return.
///
/// Written as shift-then-clamp, not `(s.clamp(-128, 127) + 128) as u8`: in that form the cast
/// wraps `s - 128` onto the same byte as `s + 128`, so the `+`→`-` mutant had an equivalent twin
/// no input could kill (#896's mutation survey). This form leaves no operator to mutate here; the
/// function stays covered by its whole-body mutants.
fn level_shift(s: i32) -> u8 {
    s.saturating_add(128).clamp(0, 255) as u8
}

/// Inverse-transforms a dequantized natural-order block `zz`, level-shifts (+128) and clamps each
/// sample to `0..=255`, and writes the 8×8 result into `plane` at block position `(bx, by)`
/// (§A.3.1). The single reconstruction tail shared by the sequential (`Ctx::decode_block`) and
/// progressive ([`ProgComp::into_plane`]) paths, so both produce byte-identical samples.
fn write_block(zz: &mut [i32; 64], plane: &mut Plane, bx: usize, by: usize) -> Result<()> {
    inverse_dct8x8_int(zz);
    plane.ensure_rows((by + 1) * 8)?;
    let stride = plane.stride;
    for (row, samples) in zz.as_chunks::<8>().0.iter().enumerate() {
        let dst = (by * 8 + row) * stride + bx * 8;
        for (out, &s) in plane.data[dst..dst + 8].iter_mut().zip(samples) {
            *out = level_shift(s);
        }
    }
    Ok(())
}

/// Writes the flat 8×8 block whose every level-shifted sample is `s` into `plane` at block
/// position `(bx, by)` — what [`write_block`] writes for a DC-only block, without the transform.
fn write_flat(s: i32, plane: &mut Plane, bx: usize, by: usize) -> Result<()> {
    plane.ensure_rows((by + 1) * 8)?;
    let stride = plane.stride;
    let value = level_shift(s);
    for row in 0..8 {
        let dst = (by * 8 + row) * stride + bx * 8;
        plane.data[dst..dst + 8].fill(value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;

    #[test]
    fn buffer_len_is_the_product_of_its_factors() {
        assert_eq!(buffer_len::<u8>(&[3, 5, 64]).unwrap(), 960);
        assert_eq!(buffer_len::<i32>(&[3, 5, 64]).unwrap(), 960);
        assert_eq!(buffer_len::<u8>(&[]).unwrap(), 1);
    }

    #[test]
    fn buffer_len_admits_exactly_isize_max_bytes() {
        // The edge a `Vec` itself draws: `isize::MAX` bytes is allowed, one more is not.
        let max = isize::MAX.unsigned_abs();
        assert_eq!(buffer_len::<u8>(&[max]).unwrap(), max);
        let err = buffer_len::<u8>(&[max + 1]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported, "{err:?}");
        // Counted in bytes, not elements: a quarter of the range of `i32`s is already too many.
        assert!(buffer_len::<i32>(&[max / 4]).is_ok());
        assert!(buffer_len::<i32>(&[max / 4 + 1]).is_err());
    }

    #[test]
    fn buffer_len_refuses_a_product_that_overflows_usize() {
        // The wrap this guards against: on a 32-bit target 2^16 · 2^16 is `0`; here the product
        // of the two factors wraps to `usize::MAX - 1`, which the byte bound alone would refuse,
        // so the factors are chosen to wrap to a small value instead.
        let half = (usize::MAX >> 1) + 1;
        let err = buffer_len::<u8>(&[half, 2]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported, "{err:?}");
    }

    #[test]
    fn ensure_rows_refuses_a_plane_whose_size_overflows() {
        let mut plane = Plane {
            data: Vec::new(),
            stride: usize::MAX / 2,
            h: 1,
            v: 1,
        };
        assert!(plane.ensure_rows(3).is_err());
        assert!(plane.data.is_empty());
    }
}
