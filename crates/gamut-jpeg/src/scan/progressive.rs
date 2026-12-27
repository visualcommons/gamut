//! Progressive-process scans (Annex G, §G.2): per-component coefficient accumulators, the
//! scan-order validation of spectral selection and successive approximation (§G.1.1.1), and the
//! DC/AC first and refinement passes, reconstructed once through the shared tail at EOI. See the
//! parent module's [progressive coefficient model](super#progressive-coefficient-model-g11).

use gamut_core::{Error, Result};
use gamut_dsp::jpeg::inverse_dct8x8_int_dc;

use super::reader::{BitReader, decode_coded, decode_symbol, entropy_len};
use super::{Plane, buffer_len, write_block, write_flat};
use crate::huffman::DecTable;
use crate::syntax::{Frame, ScanHeader, Tables};
use crate::zigzag::ZIGZAG;

/// One frame component's progressive DCT-coefficient accumulator (§G.1.1). It owns the component's
/// entire block grid of natural-order coefficients, filled incrementally by the progressive scans
/// and dequantized + inverse-transformed only once, at frame completion, by [`Self::into_plane`].
pub struct ProgComp {
    /// Horizontal sampling factor `Hi` (carried through to the reconstructed [`Plane`]).
    h: u8,
    /// Vertical sampling factor `Vi`.
    v: u8,
    /// Width of the component's block grid in blocks, `ceil(comp_w / 8)` (§A.2.2).
    bw: usize,
    /// Height of the component's block grid in blocks, `ceil(comp_h / 8)`.
    bh: usize,
    /// `bw · bh · 64`, the coefficient count of the whole grid, checked by [`buffer_len`].
    len: usize,
    /// `bw · bh` contiguous 64-coefficient blocks in natural (raster) order, zero-initialised.
    /// Empty until [`Self::reserve`], which the component's first admitted scan calls. Position 0
    /// of a block is unused: its DC coefficient is in [`Self::dc`].
    coeffs: Vec<i32>,
    /// One DC coefficient per block, apart from [`Self::coeffs`] so that a DC scan, and the
    /// reconstruction of a block with no AC coefficient, stays off that much larger grid (issue
    /// #1396). Reserved with the grid.
    dc: Vec<i32>,
    /// One word per block, bit `k` set when the coefficient at zig-zag position `k ≥ 1` is
    /// non-zero: the history a refinement scan walks (§G.1.2.3), so that a block with nothing to
    /// refine costs one load rather than a pass over its band (issue #1396). The AC passes keep it
    /// in step with [`Self::coeffs`]; bit 0 (DC) is unused. Reserved with the grid.
    nonzero: Vec<u64>,
    /// The dequantization table, bound at the component's **first** scan (§B.2.4.1) and thereafter
    /// immune to DQT redefinition, mirroring the reference decoder's latch.
    quant: [u16; 64],
    /// Whether [`Self::quant`] has been bound yet.
    quant_bound: bool,
    /// Per zig-zag position, the successive-approximation bit position `Al` of the most recent scan
    /// that coded it, or `None` if never coded — the band bookkeeping (§G.1.1.1) that rejects
    /// out-of-order and overlapping scans.
    coded_al: [Option<u8>; 64],
}

impl ProgComp {
    /// An accumulator for a component with the given sampling factors and block-grid dimensions.
    /// It holds no coefficients yet: the header declares the grid, and [`Self::reserve`] allocates
    /// it once a scan's entropy data has been shown able to code it.
    ///
    /// # Errors
    ///
    /// An [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error when the grid's
    /// coefficients do not fit this target's address space ([`buffer_len`]); every block offset
    /// [`Self::ac_block_mut`] and [`Self::into_plane`] form afterwards is below that checked length.
    pub fn new(h: u8, v: u8, bw: usize, bh: usize) -> Result<Self> {
        Ok(Self {
            h,
            v,
            bw,
            bh,
            len: buffer_len::<i32>(&[bw, bh, 64])?,
            coeffs: Vec::new(),
            dc: Vec::new(),
            nonzero: Vec::new(),
            quant: [0u16; 64],
            quant_bound: false,
            coded_al: [None; 64],
        })
    }

    /// Allocates the all-zero coefficient grid, on the component's first scan only; later scans
    /// accumulate into it. `vec!` rather than a `resize`, so the zeroed pages stay uncommitted
    /// until a block is written.
    fn reserve(&mut self) {
        if self.coeffs.is_empty() {
            self.coeffs = vec![0i32; self.len];
            self.dc = vec![0i32; self.len / 64];
            self.nonzero = vec![0u64; self.len / 64];
        }
    }

    /// Whether the component's DC first pass has been delivered (§G.1.1.1.1 requires it before any
    /// AC scan, and the partial-render policy requires it before reconstruction).
    #[must_use]
    pub fn has_dc(&self) -> bool {
        self.coded_al[0].is_some()
    }

    /// The DC coefficient of block `(bx, by)`.
    fn dc_mut(&mut self, bx: usize, by: usize) -> &mut i32 {
        &mut self.dc[by * self.bw + bx]
    }

    /// Block `(bx, by)` as the AC passes read and write it: its coefficients and its history word.
    fn ac_block_mut(&mut self, bx: usize, by: usize) -> AcBlock<'_> {
        let index = by * self.bw + bx;
        AcBlock {
            coeffs: &mut self.coeffs[index * 64..index * 64 + 64],
            nonzero: &mut self.nonzero[index],
        }
    }

    /// Dequantizes (§A.3.4), inverse-transforms (§A.3.3) and level-shifts (§A.3.1) every block into
    /// a reconstructed sample [`Plane`] — the once-only progressive reconstruction at EOI.
    ///
    /// The plane holds one sample per coefficient (`bw · 8` wide, `bh · 8` tall), so it is sized
    /// by the coefficient count [`Self::new`] already checked rather than by a second product.
    ///
    /// # Errors
    ///
    /// None in practice: the plane is allocated whole, so the block writer never has to grow it.
    /// The [`Result`] is the shared block writer's.
    pub fn into_plane(self) -> Result<Plane> {
        let mut plane = Plane {
            data: vec![0u8; self.coeffs.len()],
            stride: self.bw * 8,
            h: self.h,
            v: self.v,
        };
        for by in 0..self.bh {
            for bx in 0..self.bw {
                let index = by * self.bw + bx;
                let dc = self.dc[index].wrapping_mul(i32::from(self.quant[0]));
                if self.nonzero[index] == 0 {
                    // DC only: every sample is the same.
                    write_flat(inverse_dct8x8_int_dc(dc), &mut plane, bx, by)?;
                    continue;
                }
                let mut zz = [0i32; 64];
                // Zipped over the block rather than indexed, so the products vectorise.
                let coeffs = &self.coeffs[index * 64..index * 64 + 64];
                for ((cell, &coeff), &q) in zz.iter_mut().zip(coeffs).zip(&self.quant) {
                    *cell = coeff.wrapping_mul(i32::from(q));
                }
                zz[0] = dc;
                write_block(&mut zz, &mut plane, bx, by)?;
            }
        }
        Ok(plane)
    }
}

/// One block of a [`ProgComp`] under an AC pass.
struct AcBlock<'a> {
    /// The 64 natural-order coefficients, position 0 unused.
    coeffs: &'a mut [i32],
    /// Bit `k` set when the coefficient at zig-zag position `k ≥ 1` is non-zero.
    nonzero: &'a mut u64,
}

impl AcBlock<'_> {
    /// Stores the non-zero `value` at zig-zag position `k` and records it in the history.
    fn insert(&mut self, k: usize, value: i32) {
        self.coeffs[ZIGZAG[k]] = value;
        *self.nonzero |= 1 << k;
    }
}

/// Verifies the scan's band ordering against each component's history and updates it (§G.1.1.1).
/// A first pass (`Ah = 0`) requires every band position to be previously uncoded; a refinement
/// (`Ah ≠ 0`) requires every position to have been coded at exactly `Al = Ah` in a prior scan; an AC
/// scan additionally requires the component's DC first pass to have already happened (§G.1.1.1.1).
fn validate_progression(scan: &ScanHeader, comps: &mut [ProgComp]) -> Result<()> {
    let (ss, se) = (usize::from(scan.ss), usize::from(scan.se));
    for sc in &scan.components {
        let c = &mut comps[sc.frame_index];
        let (lo, hi) = if ss == 0 { (0, 0) } else { (ss, se) };
        if ss != 0 && !c.has_dc() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: progressive AC scan before the component's DC scan",
            ));
        }
        for &coded in &c.coded_al[lo..=hi] {
            match (scan.ah, coded) {
                // First pass of a band: the position must not have been coded yet (no overlap).
                (0, None) => {}
                (0, Some(_)) => {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: progressive band coded twice at the first pass (overlap)",
                    ));
                }
                // Refinement: the position's history must be exactly Ah (its previous Al).
                (ah, Some(prev)) if prev == ah => {}
                (_, _) => {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: progressive refinement without a matching first pass",
                    ));
                }
            }
        }
        for slot in c.coded_al[lo..=hi].iter_mut() {
            *slot = Some(scan.al);
        }
    }
    Ok(())
}

/// A resolved scan component for the progressive entropy loop: its frame index, sampling factors,
/// and the one entropy table the scan's band codes with — its DC table for a DC band (`Ss = 0`),
/// its AC table otherwise (§G.1.2). A band never needs both, so the table is resolved once, when
/// the scan is set up, and the loop has no absent table to handle.
struct ProgSc<'a> {
    frame_index: usize,
    h: usize,
    v: usize,
    table: &'a DecTable,
}

/// Decodes one progressive scan's entropy data starting at byte `start`, accumulating coefficients
/// into `comps` (§G.2). Returns the byte offset of the marker that terminates the entropy data.
///
/// The scan carries one band `[Ss..=Se]` at successive-approximation precision `(Ah, Al)` (validated
/// by [`crate::syntax::parse_sos`] for progressive). DC scans (`Ss = 0`) may interleave up to four
/// components; AC scans (`Ss ≥ 1`) are single-component (§B.2.3). First passes (`Ah = 0`) Huffman-code
/// the band scaled by the point transform `2^Al` (§A.4); refinements (`Ah ≠ 0`) append correction /
/// newly-nonzero bits (§G.1.2.3). At each restart boundary the DC predictors and the EOB run counter
/// are reset (§E.2.5, §G.1.2.2).
///
/// # Errors
///
/// An [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for an undefined
/// referenced table, an out-of-order or overlapping scan, a scan whose block grid outnumbers what
/// its entropy data could code (see `check_scan_work`), a corrupt Huffman code, an out-of-band
/// coefficient index, a bad restart sequence, or a truncated stream.
pub fn decode_progressive_scan(
    data: &[u8],
    start: usize,
    frame: &Frame,
    scan: &ScanHeader,
    tables: &Tables,
    comps: &mut [ProgComp],
) -> Result<usize> {
    let (ss, se) = (usize::from(scan.ss), usize::from(scan.se));
    let (ah, al) = (scan.ah, scan.al);
    let interleaved = scan.interleaved();

    // Bind each scan component's quantization table at its first reference (§B.2.4.1), then check
    // and update the band-progression bookkeeping.
    for sc in &scan.components {
        let c = &mut comps[sc.frame_index];
        if !c.quant_bound {
            let fc = &frame.components[sc.frame_index];
            c.quant = tables.quant[usize::from(fc.tq)].ok_or_else(|| {
                Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "JPEG: scan uses undefined quant table",
                )
            })?;
            c.quant_bound = true;
        }
    }
    validate_progression(scan, comps)?;

    // Resolve the entropy table each scan component needs for this band.
    let mut scs: Vec<ProgSc> = Vec::with_capacity(scan.components.len());
    for sc in &scan.components {
        let fc = &frame.components[sc.frame_index];
        let table = if ss == 0 {
            tables.dc[usize::from(sc.td)].as_ref().ok_or_else(|| {
                Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: scan uses undefined DC table")
            })?
        } else {
            tables.ac[usize::from(sc.ta)].as_ref().ok_or_else(|| {
                Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: scan uses undefined AC table")
            })?
        };
        scs.push(ProgSc {
            frame_index: sc.frame_index,
            h: usize::from(fc.h),
            v: usize::from(fc.v),
            table,
        });
    }

    // MCU grid: interleaved (DC) scans use the padded whole-image MCU grid; a non-interleaved scan
    // (AC, or a single-component DC scan) walks the component's own block grid, one block per MCU
    // (§A.2.2).
    let (mcus_x, mcus_y) = if interleaved {
        let hmax = usize::from(frame.hmax());
        let vmax = usize::from(frame.vmax());
        (
            usize::from(frame.x).div_ceil(8 * hmax),
            usize::from(frame.y).div_ceil(8 * vmax),
        )
    } else {
        (comps[scs[0].frame_index].bw, comps[scs[0].frame_index].bh)
    };
    // Each MCU codes `Hi × Vi` blocks of every interleaved component, one block otherwise -- the
    // block walk below, padding blocks included.
    let blocks_per_mcu: usize = if interleaved {
        scs.iter().map(|sc| sc.h * sc.v).sum()
    } else {
        1
    };
    check_scan_work(mcus_x * mcus_y * blocks_per_mcu, entropy_len(data, start))?;
    // Only now is a grid worth its memory: the walk covers every block of each scan component, so
    // the check above holds what is reserved here to the scan's own bytes, not to the header.
    for sc in &scs {
        comps[sc.frame_index].reserve();
    }

    let mut reader = BitReader::new(data, start);
    let restart = usize::from(tables.restart_interval);
    let mut preds = vec![0i32; scs.len()];
    let mut eobrun = 0u32;
    let mut mcus_done = 0usize;
    let mut expected_rst = 0u8;

    for my in 0..mcus_y {
        for mx in 0..mcus_x {
            if restart != 0 && mcus_done != 0 && mcus_done.is_multiple_of(restart) {
                reader.take_restart(expected_rst)?;
                expected_rst = (expected_rst + 1) & 7;
                preds.fill(0);
                eobrun = 0; // the EOB run does not cross a restart boundary (§G.1.2.2)
            }
            for (si, sc) in scs.iter().enumerate() {
                if ss == 0 {
                    // DC band: one block per (Hi, Vi) sub-position in an interleaved MCU, else one.
                    let (nh, nv) = if interleaved { (sc.h, sc.v) } else { (1, 1) };
                    for by in 0..nv {
                        for bx in 0..nh {
                            let (bcol, brow) = if interleaved {
                                (mx * sc.h + bx, my * sc.v + by)
                            } else {
                                (mx, my)
                            };
                            let c = &mut comps[sc.frame_index];
                            // Padding blocks in a partial rightmost/bottom MCU are decoded (to keep
                            // the entropy stream and DC predictor in sync) but not stored (§A.2.2).
                            let real = bcol < c.bw && brow < c.bh;
                            if ah == 0 {
                                let (t, diff) = decode_coded(sc.table, &mut reader)?;
                                if t > 11 {
                                    return Err(Error::invalid_input(
                                        env!("CARGO_PKG_NAME"),
                                        "JPEG: DC magnitude category > 11",
                                    ));
                                }
                                reader.consume(u32::from(t))?;
                                preds[si] = preds[si].wrapping_add(diff);
                                if real {
                                    // First pass: scale by the point transform 2^Al (§A.4, §G.1.2.1).
                                    *c.dc_mut(bcol, brow) = preds[si] << al;
                                }
                            } else {
                                // Refinement: append the next lower bit of the DC coefficient (§G.1.2.3).
                                let bit = reader.read_bit()?;
                                if real && bit != 0 {
                                    *c.dc_mut(bcol, brow) |= 1i32 << al;
                                }
                            }
                        }
                    }
                } else {
                    // AC band: single component, one block per MCU (non-interleaved).
                    let c = &mut comps[sc.frame_index];
                    let block = &mut c.ac_block_mut(mx, my);
                    if ah == 0 {
                        decode_ac_first(&mut reader, block, ss, se, al, sc.table, &mut eobrun)?;
                    } else {
                        decode_ac_refine(&mut reader, block, ss, se, al, sc.table, &mut eobrun)?;
                    }
                }
            }
            mcus_done += 1;
        }
    }

    let (_marker, marker_offset) = reader.end_marker()?;
    Ok(marker_offset)
}

/// The longest EOB run one EOBn symbol codes, in blocks: EOB14's `16 384..32 767` (T.81 §G.1.2.2,
/// Table G.1).
const EOB_RUN_MAX_BLOCKS: u128 = 0x7FFF;

/// The fewest bits that run costs: a Huffman code is at least one bit long (the DHT's code counts
/// `L1..L16` start at length 1, §B.2.4.2), and EOB14 appends 14 bits.
const EOB_RUN_MIN_BITS: u128 = 1 + 14;

/// Refuses a progressive scan that would visit more blocks than `entropy_bytes` of entropy data
/// can code (issue #1322). Every scan visits each block of its grid, whatever its data holds, so a
/// scan of a few bytes whose blocks decode from the `1`-padding past its marker would otherwise
/// cost a whole-grid pass for nothing.
///
/// The bound is the format's own capacity. A DC scan spends at least one bit per block (a
/// first-pass Huffman code, or a refinement's one raw bit, §G.1.2.1/§G.1.2.3); an AC block is
/// coded by at least one symbol of a code at least one bit long unless an EOB run covers it, and
/// the cheapest coverage is EOB14: 32 767 blocks for 15 bits (§G.1.2.2, Table G.1). Refinement
/// scans code their EOB runs the same way and only add correction bits; restart intervals
/// (§E.2.5) only end runs early and add bytes. So a conformant scan visits at most
/// `8 · entropy_bytes · 32 767 / 15` (about 17 476 per byte) blocks, and this refuses no
/// conformant scan. Over a frame, whose scans' entropy data are disjoint, it holds decode work to
/// that many block visits per input byte.
///
/// **What it stops accepting:** a scan whose entropy data ends at a marker so far short of its
/// blocks that they could not all be coded -- a corrupt or spliced progressive file, decoded until
/// now from the `1`-padding the reader supplies past a marker. libjpeg-turbo decodes such a scan
/// with a "premature end of data segment" warning (`JWRN_HIT_MARKER`) and leaves its remaining
/// blocks as earlier scans left them; gamut refuses the file.
///
/// The products are taken in `u128`, where no `usize` operand can overflow them.
fn check_scan_work(visits: usize, entropy_bytes: usize) -> Result<()> {
    if visits as u128 * EOB_RUN_MIN_BITS > entropy_bytes as u128 * 8 * EOB_RUN_MAX_BLOCKS {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: progressive scan visits more blocks than its entropy data can code",
        ));
    }
    Ok(())
}

/// Decodes one block's AC band in a first-pass progressive scan (`Ah = 0`, §G.1.2.2, Figure G.3
/// mirrored for decode). Coefficients are Huffman run/size coded within `[Ss..=Se]` and scaled by
/// the point transform `2^Al` (§A.4); `EOBRUN` counts whole all-zero-band blocks and persists across
/// blocks within the restart interval.
fn decode_ac_first(
    r: &mut BitReader,
    block: &mut AcBlock,
    ss: usize,
    se: usize,
    al: u8,
    ac: &DecTable,
    eobrun: &mut u32,
) -> Result<()> {
    // This block is inside a still-running EOB run: it is entirely zero in this band.
    if *eobrun > 0 {
        *eobrun -= 1;
        return Ok(());
    }
    let mut k = ss;
    while k <= se {
        let (rs, coeff) = decode_coded(ac, r)?;
        let run = usize::from(rs >> 4);
        let size = rs & 0x0F;
        if size == 0 {
            if run != 15 {
                // EOBn: run length is 2^run plus `run` appended bits; this block is the first of
                // the run, so decrement once (§G.1.2.2, Table G.1).
                *eobrun = 1u32 << run;
                if run != 0 {
                    *eobrun += r.read_bits(run as u32)?;
                }
                *eobrun -= 1;
                return Ok(());
            }
            k += 16; // ZRL: sixteen zero coefficients
        } else {
            k += run;
            if k > se {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "JPEG: progressive AC run past band end",
                ));
            }
            r.consume(u32::from(size))?;
            block.insert(k, coeff << al);
            k += 1;
        }
    }
    Ok(())
}

/// Decodes one block's AC band in a successive-approximation refinement scan (`Ah ≠ 0`, §G.1.2.3 /
/// §G.2.2). For every coefficient with a non-zero history a correction bit is read (a 1-bit adds one
/// to the scaled magnitude); newly non-zero coefficients (`SSSS = 1`) are inserted per the run/size
/// symbols; EOB-run blocks still consume correction bits for their non-zero-history coefficients.
///
/// The band is walked over the block's history word rather than its coefficients (issue #1396): the
/// position a run of zeros leads to is a bit search, and the correction bits the run passes, which
/// are consecutive in the stream, are read together by [`correct`]. The per-coefficient walk this
/// replaced took its killable mutants with it, so the mutation survey here is smaller, not
/// stronger; `decode_ac_refine_matches_the_bit_serial_procedure` holds the two walks equal.
fn decode_ac_refine(
    r: &mut BitReader,
    block: &mut AcBlock,
    ss: usize,
    se: usize,
    al: u8,
    ac: &DecTable,
    eobrun: &mut u32,
) -> Result<()> {
    // The band positions still to visit, one bit each: `Ss..=Se` at first, `1 ≤ Ss ≤ Se ≤ 63`.
    let mut band = (u64::MAX << ss) & (u64::MAX >> (63 - se));
    if *eobrun == 0 {
        while band != 0 {
            let rs = decode_symbol(ac, r)?;
            let run = rs >> 4;
            let size = rs & 0x0F;
            let mut new_val = 0i32;
            if size != 0 {
                // In a refinement scan a newly non-zero coefficient always has magnitude 1; the one
                // appended bit is its sign (1 → positive, 0 → negative) (§G.1.2.3 rule a).
                if size != 1 {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: progressive AC refinement coefficient size ≠ 1",
                    ));
                }
                new_val = (r.read_bit()? * 2 - 1) << al;
            } else if run != 15 {
                // EOBn: the rest of this block (and following blocks) is handled by the EOB tail.
                *eobrun = 1u32 << run;
                if run != 0 {
                    *eobrun += r.read_bits(u32::from(run))?;
                }
                break;
            }
            // else run == 15 (ZRL): skip sixteen zero-history coefficients, new_val stays 0.

            // Drop the `run` zero-history positions the symbol skips; the lowest one left, if any,
            // is its target. `below` is every position under the target, or all 64 without one.
            let mut zeros = band & !*block.nonzero;
            for _ in 0..run {
                zeros &= zeros.wrapping_sub(1);
            }
            let target = zeros & zeros.wrapping_neg();
            let below = target.wrapping_sub(1);
            correct(r, block, band & below, al)?;
            if new_val != 0 {
                // The band ran out first: an error for a new coefficient, which has nowhere to go.
                // A ZRL's sixteen zeros merely end the band, as nothing is written for them.
                if target == 0 {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: progressive AC refinement past band end",
                    ));
                }
                block.insert(target.trailing_zeros() as usize, new_val);
            }
            band &= !(below | target);
        }
    }
    if *eobrun > 0 {
        // A block within an EOB run: no new coefficients, but non-zero-history coefficients in the
        // remaining band still receive their correction bits (§G.1.2.3).
        correct(r, block, band, al)?;
        *eobrun -= 1;
    }
    Ok(())
}

/// Reads one successive-approximation correction bit for each non-zero-history coefficient among
/// the zig-zag positions `within`, in band order, and applies it (§G.1.2.3): a 1-bit grows the
/// coefficient's magnitude by `2^al`, away from zero. The refined bit position is always previously
/// zero (the prior scan coded bit `Ah = Al + 1` and above), so no guard against a double-set is
/// needed.
///
/// The bits are taken up to 32 at a time, the most one [`BitReader::read_bits`] gives, and applied
/// without a branch on them: they are close to random, so a branch would often be mispredicted.
fn correct(r: &mut BitReader, block: &mut AcBlock, within: u64, al: u8) -> Result<()> {
    let mut pending = within & *block.nonzero;
    while pending != 0 {
        let count = pending.count_ones().min(32);
        let bits = r.read_bits(count)?;
        for i in (0..count).rev() {
            let coeff = &mut block.coeffs[ZIGZAG[pending.trailing_zeros() as usize]];
            let step = ((bits >> i & 1) as i32) << al;
            *coeff = coeff.wrapping_add(step * coeff.signum());
            pending &= pending - 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{parse_sof, parse_sos};

    /// The table `decode_ac_refine`'s tests decode with: `0x01` (a new coefficient) = `00`,
    /// `0xF0` (ZRL) = `01`, `0x00` (EOB0) = `10`, `0x21` (two zeros, then a new coefficient) =
    /// `110`.
    fn refine_table() -> DecTable {
        let mut bits = [0u8; 16];
        bits[1] = 3;
        bits[2] = 1;
        DecTable::from_bits(&bits, &[0x01, 0xF0, 0x00, 0x21]).unwrap()
    }

    /// `ProgComp::into_plane` writes a DC-only block without the transform, to the samples the
    /// transform gives: the same row of DC values, reconstructed with an empty history word and
    /// with one that sends every block through the transform.
    #[test]
    fn into_plane_writes_dc_only_blocks_as_the_transform_does() {
        let dcs = [
            0,
            1,
            -1,
            3,
            -4,
            5,
            127,
            -128,
            1023,
            -1024,
            32_767 << 13,
            -32_767 << 13,
        ];
        let plane = |history: u64| {
            let mut c = ProgComp::new(1, 1, dcs.len(), 1).unwrap();
            c.reserve();
            c.quant = [3; 64];
            c.nonzero.fill(history);
            for (bx, &dc) in dcs.iter().enumerate() {
                *c.dc_mut(bx, 0) = dc;
            }
            c.into_plane().unwrap().data
        };
        assert_eq!(plane(0), plane(1 << 1));
    }

    /// The history word of `block`: bit `k` set where zig-zag position `k ≥ 1` is non-zero.
    fn history(block: &[i32; 64]) -> u64 {
        (1..64)
            .filter(|&k| block[ZIGZAG[k]] != 0)
            .fold(0, |word, k| word + (1 << k))
    }

    /// Runs `decode_ac_refine` on a bare block, checking that it leaves the history word in step
    /// with the coefficients.
    fn refine_block(
        r: &mut BitReader,
        block: &mut [i32; 64],
        ss: usize,
        se: usize,
        al: u8,
        ac: &DecTable,
        eobrun: &mut u32,
    ) -> Result<()> {
        let mut nonzero = history(block);
        let mut ac_block = AcBlock {
            coeffs: block,
            nonzero: &mut nonzero,
        };
        let result = decode_ac_refine(r, &mut ac_block, ss, se, al, ac, eobrun);
        assert_eq!(nonzero, history(block), "history word out of step");
        result
    }

    /// The §G.1.2.3 refinement procedure one coefficient and one bit at a time, as Figure G.7 draws
    /// it: the reference `decode_ac_refine` is held to.
    fn refine_bit_serially(
        r: &mut BitReader,
        block: &mut [i32; 64],
        ss: usize,
        se: usize,
        al: u8,
        ac: &DecTable,
        eobrun: &mut u32,
    ) -> Result<()> {
        let correct_one = |r: &mut BitReader, coeff: &mut i32| -> Result<()> {
            if r.read_bit()? == 1 {
                *coeff += if *coeff > 0 { 1 << al } else { -1 << al };
            }
            Ok(())
        };
        let mut k = ss;
        while *eobrun == 0 && k <= se {
            let rs = decode_symbol(ac, r)?;
            let mut run = rs >> 4;
            let new = match rs & 0x0F {
                0 if run != 15 => {
                    *eobrun = (1 << run) + r.read_bits(run.into())?;
                    break;
                }
                0 => 0,
                _ if r.read_bit()? == 1 => 1 << al,
                _ => -1 << al,
            };
            loop {
                if k > se {
                    if new != 0 {
                        return Err(Error::invalid_input(
                            env!("CARGO_PKG_NAME"),
                            "JPEG: progressive AC refinement past band end",
                        ));
                    }
                    break;
                }
                let coeff = &mut block[ZIGZAG[k]];
                k += 1;
                if *coeff != 0 {
                    correct_one(r, coeff)?;
                } else if run == 0 {
                    *coeff = new;
                    break;
                } else {
                    run -= 1;
                }
            }
        }
        if *eobrun > 0 {
            for &nat in &ZIGZAG[k..=se] {
                if block[nat] != 0 {
                    correct_one(r, &mut block[nat])?;
                }
            }
            *eobrun -= 1;
        }
        Ok(())
    }

    /// `decode_ac_refine` against [`refine_bit_serially`] over fixed-seed random blocks, bands,
    /// point transforms and entropy data: the same coefficients, EOB run and stream position, or
    /// the same error. Histories run from empty to full, so a pass corrects from no coefficient to
    /// all 63 (two 32-bit reads); half the streams end at a marker and half are truncated, so both
    /// kinds of padding are read into.
    #[test]
    fn decode_ac_refine_matches_the_bit_serial_procedure() {
        // `00`, then `010`..`101`, then `1100` and `1101`; `111…` is undecodable.
        let mut bits = [0u8; 16];
        (bits[1], bits[2], bits[3]) = (1, 4, 2);
        let table =
            DecTable::from_bits(&bits, &[0x01, 0x00, 0xF0, 0x21, 0x10, 0xE1, 0x51]).unwrap();
        let mut state = 1396u64;
        let mut next = |below: usize| {
            state = state
                .wrapping_mul(0x5851_F42D_4C95_7F2D)
                .wrapping_add(0x1405_7B7E_F767_814F);
            (state >> 33) as usize % below
        };
        let (mut decoded, mut failed) = (0, 0);
        for case in 0..20_000 {
            let ss = 1 + next(63);
            let se = ss + next(64 - ss);
            let al = next(14) as u8;
            let density = next(9);
            let mut block = [0i32; 64];
            for coeff in &mut block {
                if next(8) < density {
                    *coeff = ((next(2) as i32 * 2 - 1) * (2 + next(8) as i32)) << al;
                }
            }
            let mut data: Vec<u8> = (0..next(24)).map(|_| next(0xFF) as u8).collect();
            if case % 2 == 0 {
                data.extend([0xFF, 0xD9]);
            }
            let run = next(3) as u32;

            let (mut got, mut got_run) = (block, run);
            let mut r = BitReader::new(&data, 0);
            let result = refine_block(&mut r, &mut got, ss, se, al, &table, &mut got_run);
            let (mut want, mut want_run) = (block, run);
            let mut reference = BitReader::new(&data, 0);
            let expected =
                refine_bit_serially(&mut reference, &mut want, ss, se, al, &table, &mut want_run);

            let message = |r: Result<()>| r.err().and_then(|e| e.static_message());
            let (result, expected) = (message(result), message(expected));
            assert_eq!(result, expected, "case {case}");
            if expected.is_none() {
                assert_eq!((got, got_run), (want, want_run), "case {case}");
                let position = |r: &mut BitReader| r.read_bits(16).ok();
                assert_eq!(position(&mut r), position(&mut reference), "case {case}");
                decoded += 1;
            } else {
                failed += 1;
            }
        }
        assert!(decoded > 1_000 && failed > 1_000, "{decoded} / {failed}");
    }

    /// `decode_ac_refine` (§G.1.2.3) over band 1..=3 holding `5` at 1 and zeros at 2 and 3: a new
    /// coefficient (sign bit `0`, so `−1`) is placed after the correction bit (`1`) that refines
    /// the `5` it passes, and the EOB0 that follows leaves 3 untouched and reads nothing more.
    /// Bits: `00` `0` `1` `10`, then `1`-padding.
    #[test]
    fn decode_ac_refine_inserts_after_correcting_what_it_passes() {
        let mut block = [0i32; 64];
        block[ZIGZAG[1]] = 5;
        let mut r = BitReader::new(&[0b0001_1011, 0xFF, 0xD9], 0);
        let mut eobrun = 0;
        refine_block(&mut r, &mut block, 1, 3, 0, &refine_table(), &mut eobrun).unwrap();
        assert_eq!(
            [block[ZIGZAG[1]], block[ZIGZAG[2]], block[ZIGZAG[3]]],
            [6, -1, 0]
        );
        assert_eq!(eobrun, 0);
        assert_eq!(r.read_bits(2).unwrap(), 0b11);
    }

    /// `check_scan_work` (issue #1322) admits exactly `8 · bytes · 32 767 / 15` block visits: one
    /// byte codes 17 475 blocks but not 17 476, and 15 bytes -- eight EOB14 runs -- code exactly
    /// 262 136 and not one more. No entropy data codes no block.
    #[test]
    fn check_scan_work_admits_exactly_the_eob_run_capacity() {
        let msg = |visits, bytes| check_scan_work(visits, bytes).err()?.static_message();
        assert_eq!(msg(17_475, 1), None);
        assert_eq!(
            msg(17_476, 1),
            Some("JPEG: progressive scan visits more blocks than its entropy data can code")
        );
        assert_eq!(msg(262_136, 15), None);
        assert!(msg(262_137, 15).is_some());
        assert!(msg(1, 0).is_some());
    }

    /// `decode_progressive_scan` reserves a component's grid only in a scan whose entropy data could
    /// code it (issue #1263): the SOF2 header alone reserves nothing, neither does a DC scan of one
    /// byte over 17 476 blocks, and the same byte over one block reserves that block's 64
    /// coefficients.
    #[test]
    fn a_scan_reserves_the_grid_only_once_its_entropy_data_could_code_it() {
        let mut tables = Tables::default();
        tables.quant[0] = Some([1; 64]);
        tables.dc[0] = Some(
            DecTable::from_bits(
                &{
                    let mut bits = [0u8; 16];
                    bits[0] = 1; // category 0 = `0`
                    bits
                },
                &[0],
            )
            .unwrap(),
        );
        // One byte of zero differences, then EOI.
        let data = [0x00, 0xFF, 0xD9];
        for (bw, bh, admitted) in [(68u16, 257u16, false), (1, 1, true)] {
            let mut sof = vec![8];
            sof.extend((bh * 8).to_be_bytes());
            sof.extend((bw * 8).to_be_bytes());
            sof.extend([1, 1, 0x11, 0]);
            let frame = parse_sof(&sof).unwrap();
            let scan = parse_sos(&[1, 1, 0, 0, 0, 0], &frame, true).unwrap();
            let mut comps = [ProgComp::new(1, 1, bw.into(), bh.into()).unwrap()];
            assert_eq!(comps[0].coeffs.len(), 0, "{bw}x{bh}: before any scan");
            let result = decode_progressive_scan(&data, 0, &frame, &scan, &tables, &mut comps);
            assert_eq!(result.is_ok(), admitted, "{bw}x{bh}");
            let reserved = if admitted { 64 } else { 0 };
            assert_eq!(comps[0].coeffs.len(), reserved, "{bw}x{bh}: after the scan");
        }
    }

    /// `decode_ac_refine`: a new coefficient whose run of zeros passes the band's end has nowhere
    /// to go. `0x21` (`110`) needs a third zero in a two-coefficient band.
    #[test]
    fn decode_ac_refine_rejects_a_new_coefficient_past_the_band() {
        let mut block = [0i32; 64];
        let mut r = BitReader::new(&[0b1101_1111, 0xFF, 0xD9], 0);
        let err = refine_block(&mut r, &mut block, 1, 2, 0, &refine_table(), &mut 0).unwrap_err();
        assert_eq!(
            err.static_message(),
            Some("JPEG: progressive AC refinement past band end")
        );
    }

    /// `decode_ac_refine`: a ZRL whose sixteen zeros pass the band's end only ends the band -- no
    /// error, nothing written, and no further symbol read (the six bits after its `01` are left).
    #[test]
    fn decode_ac_refine_ends_the_band_at_a_zrl_past_it() {
        let mut block = [0i32; 64];
        let mut r = BitReader::new(&[0b0110_1010, 0xFF, 0xD9], 0);
        let mut eobrun = 0;
        refine_block(&mut r, &mut block, 1, 2, 0, &refine_table(), &mut eobrun).unwrap();
        assert_eq!(block, [0; 64]);
        assert_eq!(eobrun, 0);
        assert_eq!(r.read_bits(6).unwrap(), 0b10_1010);
    }

    /// `decode_ac_refine` inside an EOB run: no symbol is decoded, and each non-zero-history
    /// coefficient of the band takes one correction bit in band order -- `0` leaves the `3`, `1`
    /// takes the `−2` to `−3` -- before the run counts down.
    #[test]
    fn decode_ac_refine_in_an_eob_run_only_corrects() {
        let mut block = [0i32; 64];
        block[ZIGZAG[1]] = 3;
        block[ZIGZAG[2]] = -2;
        let mut r = BitReader::new(&[0b0100_0000, 0xFF, 0xD9], 0);
        let mut eobrun = 1;
        refine_block(&mut r, &mut block, 1, 2, 0, &refine_table(), &mut eobrun).unwrap();
        assert_eq!([block[ZIGZAG[1]], block[ZIGZAG[2]]], [3, -3]);
        assert_eq!(eobrun, 0);
        assert_eq!(r.read_bits(6).unwrap(), 0);
    }
}
