//! Lossless JPEG: the T.81 lossless process (Annex H, SOF3, Huffman-coded) — the raw compression
//! DNG names `Compression = 7`, and the reason this module exists.
//!
//! This is the Huffman-coded, prediction-based *lossless* JPEG (not the lossy DCT codec): each
//! sample's prediction error (§H.1.2) is Huffman-coded by magnitude category plus mantissa bits,
//! exactly as a DCT DC difference is (§F.1.2.1), so the coder shares this crate's entropy machinery:
//! the magnitude category and additional bits, the byte-stuffing entropy-coded-segment writer, the
//! marker and DHT writers, and `EXTEND`. Image planes map to JPEG components (up to four),
//! interleaved in a single scan. Differences are reduced modulo 2^16 so they always fit a category
//! `0..=16`, and reconstruction wraps to match the reference decoder.
//!
//! **Decode** covers the full process-14 envelope a conformant reader needs — any predictor
//! `Ss = 1..=7` (T.81 Table H.1), the point transform (`Al`), per-component Huffman tables
//! (multi-table `DHT` segments, up to four destinations), and restart markers (`DRI`/`RSTn`) —
//! and is differentially tested against the Adobe DNG SDK's codec. Non-interleaved multi-scan
//! files, subsampled components, and DNL-deferred heights are rejected as unsupported. Its marker
//! walk, bit reader and decode table are its own rather than the DCT decoder's: it skips stray
//! bytes between segments, and it accepts an over-subscribed `BITS` list by leaving the excess
//! codes unreachable, where the DCT decoder rejects such a table — sharing the DCT decoder's would
//! narrow what this reader accepts.
//!
//! **Encode** is the [`LosslessEncoder`] builder — `cjpeg -lossless psv,Pt`'s parameters: any of
//! the seven [`Predictor`]s of Table H.1 ([`LosslessEncoder::with_predictor`]), the point
//! transform ([`LosslessEncoder::with_point_transform`], §A.4: the samples' low `Pt` bits are
//! discarded before coding and the decoder shifts the reconstruction back up), and a restart
//! interval ([`LosslessEncoder::with_restart_interval`]). Its default — predictor 1, no point
//! transform, no restarts — is the subset every reader must accept and the stream gamut-dng
//! writes. It names no colour space; [`LosslessEncoder::with_rgb`] labels the samples RGB. All components share one Huffman table, fitted to each call's own data: the optimal
//! 16-bit length-limited code of T.81 Annex K.2 (§K.2) over the frame's magnitude-category
//! histogram, built by [`gamut_bitstream::build_optimal_table`] and written in the frame's `DHT`.
//! A DNG writer calls it once per tile or strip, so each chunk carries its own table. The encoder
//! is checked against libjpeg-turbo's SOF3 decoder for every predictor at `Pt = 0..=2`.

use std::borrow::Cow;

use gamut_bitstream::build_optimal_table;
use gamut_core::{Error, Result};

use crate::bitwriter::BitWriter;
use crate::encoder::{additional_bits, magnitude_category};
use crate::huffman::{self, EncTable};
use crate::marker::code::{DHT, DRI, EOI, RST0, SOF3, SOI, SOS};
use crate::marker::{self, pack_nibbles};
use crate::scan::buffer_len;

/// A decoded lossless-JPEG frame.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LosslessJpeg {
    /// Samples per line.
    pub width: usize,
    /// Number of lines.
    pub height: usize,
    /// Interleaved components per sample.
    pub components: usize,
    /// Sample precision in bits (SOF3 `P`, `2..=16`).
    pub precision: u16,
    /// Interleaved samples, row-major, `width * height * components` long. The point transform,
    /// if any, is already applied (values are shifted back up).
    pub samples: Vec<u16>,
}

/// The byte every marker opens with, and the one byte-stuffing escapes (§B.1.1.2, §B.1.1.5).
const MARKER: u8 = 0xFF;

/// Reduces a raw prediction error to the canonical `[-32768, 32767]` range (mod 2^16).
fn reduce(diff: i32) -> i32 {
    if diff < -32768 {
        diff + 65536
    } else if diff > 32767 {
        diff - 65536
    } else {
        diff
    }
}

/// The T.81 prediction for the sample at `(x, y)` of component `c` (Table H.1 + the boundary
/// rules of §H.1.2), over already-reconstructed `samples` in the point-transformed domain.
///
/// `predictor` is the scan's `Ss` (`1..=7`); `precision`/`pt` give the default prediction
/// `2^(P - Pt - 1)`. `(origin_y, origin_x)` is where the current restart interval began (the
/// start of the scan, or the sample after the latest `RSTn`): the interval's first sample
/// predicts the default, the rest of that line predicts from the left neighbour, the first
/// sample of each later line predicts from above, and everywhere else the selected predictor
/// applies.
#[allow(clippy::too_many_arguments)] // mirrors the T.81 prediction context verbatim
fn predict(
    samples: &[u16],
    width: usize,
    comp: usize,
    x: usize,
    y: usize,
    c: usize,
    precision: u16,
    pt: u16,
    predictor: u8,
    origin: (usize, usize),
) -> i32 {
    let at = |xx: usize, yy: usize| i32::from(samples[(yy * width + xx) * comp + c]);
    let (origin_y, origin_x) = origin;
    if y == origin_y {
        if x == origin_x {
            return 1i32 << (precision - pt - 1);
        }
        return at(x - 1, y); // rest of the interval's first line: Ra
    }
    if x == 0 {
        return at(x, y - 1); // first sample of other lines: Rb
    }
    let ra = at(x - 1, y);
    let rb = at(x, y - 1);
    let rc = at(x - 1, y - 1);
    match predictor {
        1 => ra,
        2 => rb,
        3 => rc,
        4 => ra + rb - rc,
        5 => ra + ((rb - rc) >> 1),
        6 => rb + ((ra - rc) >> 1),
        // Validated to `1..=7` when the scan header is parsed.
        _ => (ra + rb) >> 1,
    }
}

/// A lossless-coding predictor: one row of T.81 Table H.1, selected by the scan header's `Ss`.
///
/// `#[repr(u8)]` with each discriminant the `Ss` value (the Table H.1 selection value) it writes.
/// Not `#[non_exhaustive]`: Table H.1 defines exactly these seven (`Ss = 0`, "no prediction", is
/// for the hierarchical mode's differential frames only). `Ra` is the reconstructed sample to the
/// left, `Rb` the one above, `Rc` the one above-left. The first line of the scan and of each
/// restart interval predicts from `Ra`, and the first sample of every other line from `Rb`
/// (§H.1.2.1), whatever is selected here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum Predictor {
    /// `Px = Ra` (`Ss = 1`): the left neighbour — the default, and DNG's usual choice.
    #[default]
    Left = 1,
    /// `Px = Rb` (`Ss = 2`): the neighbour above.
    Above = 2,
    /// `Px = Rc` (`Ss = 3`): the neighbour above-left.
    AboveLeft = 3,
    /// `Px = Ra + Rb − Rc` (`Ss = 4`): the plane through the three neighbours.
    Plane = 4,
    /// `Px = Ra + ((Rb − Rc) >> 1)` (`Ss = 5`): the left neighbour plus half the vertical
    /// gradient.
    LeftHalfGradient = 5,
    /// `Px = Rb + ((Ra − Rc) >> 1)` (`Ss = 6`): the neighbour above plus half the horizontal
    /// gradient.
    AboveHalfGradient = 6,
    /// `Px = (Ra + Rb) >> 1` (`Ss = 7`): the mean of the left and upper neighbours.
    Average = 7,
}

impl Predictor {
    /// Every predictor, in `Ss` order.
    pub const ALL: [Self; 7] = [
        Self::Left,
        Self::Above,
        Self::AboveLeft,
        Self::Plane,
        Self::LeftHalfGradient,
        Self::AboveHalfGradient,
        Self::Average,
    ];
}

/// A reusable lossless-JPEG (SOF3) encoder: the coding parameters `cjpeg -lossless psv,Pt`
/// exposes, applied to whatever [`Self::encode`] is handed.
///
/// [`Self::new`] (and [`Default`]) is predictor 1, no point transform and no restarts — the
/// subset every reader must accept. Every component of a frame shares one Huffman table, fitted to
/// that frame's own data (Annex K.2).
///
/// By default the stream does not say what its components mean: it has no APPn segment and numbers
/// them from 1. That suits samples the container describes, such as DNG raw data, but a reader of a
/// bare three-component file has to guess between RGB and YCbCr, and some guess YCbCr. For RGB
/// samples, ask for the label with [`Self::with_rgb`].
///
/// ```
/// use gamut_jpeg::lossless::{self, LosslessEncoder, Predictor};
///
/// let samples: Vec<u16> = (0..16 * 8).map(|i| (i * 37 % 4096) as u16).collect();
/// let jpeg = LosslessEncoder::new()
///     .with_predictor(Predictor::Plane)
///     .with_restart_interval(32) // two 16-sample lines per interval
///     .encode(&samples, 16, 8, 1, 12)?;
/// assert_eq!(lossless::decode(&jpeg)?.samples, samples);
/// # Ok::<(), gamut_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LosslessEncoder {
    predictor: Predictor,
    point_transform: u8,
    restart_interval: u16,
    rgb: bool,
}

impl Default for LosslessEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl LosslessEncoder {
    /// An encoder with [`Predictor::Left`], no point transform, no restart interval and no colour
    /// label.
    // The fields are spelled out rather than taken from `Default`, which delegates here (the
    // `JpegEncoder` shape): a `new() -> Default::default()` replacement then recurses instead of
    // returning the identical value.
    #[must_use]
    pub fn new() -> Self {
        Self {
            predictor: Predictor::Left,
            point_transform: 0,
            restart_interval: 0,
            rgb: false,
        }
    }

    /// Selects the [`Predictor`] (`Ss`) every sample past the first line and column is coded
    /// against.
    #[must_use]
    pub fn with_predictor(mut self, predictor: Predictor) -> Self {
        self.predictor = predictor;
        self
    }

    /// Sets the point transform `Pt` (§A.4, written as the scan header's `Al`): every sample is
    /// divided by `2^Pt` before coding, so its low `Pt` bits are **discarded** and a decoder
    /// returns `(sample >> Pt) << Pt`. `0` (the default) is truly lossless. Must be below the
    /// sample precision, checked by [`Self::encode`].
    #[must_use]
    pub fn with_point_transform(mut self, pt: u8) -> Self {
        self.point_transform = pt;
        self
    }

    /// Sets the restart interval `Ri` in MCUs — for this interleaved coder, one sample of every
    /// component — written as the `DRI` segment; a restart marker (`RSTn`) then separates every
    /// `mcus` MCUs and the prediction resets at each. `0` (the default) writes no `DRI`. T.81
    /// §H.1.1 requires a lossless restart interval to be a whole number of lines, so a non-zero
    /// value must be a multiple of the frame width, checked by [`Self::encode`].
    #[must_use]
    pub fn with_restart_interval(mut self, mcus: u16) -> Self {
        self.restart_interval = mcus;
        self
    }

    /// Labels the three components as R, G and B, in that order, so a reader need not guess the
    /// colour space: the stream gains an Adobe APP14 segment with `transform = 0` (TN #5116) and
    /// its component ids become `R`, `G`, `B`. The samples are coded as given; nothing is
    /// converted. Needs exactly three components, checked by [`Self::encode`].
    #[must_use]
    pub fn with_rgb(mut self) -> Self {
        self.rgb = true;
        self
    }

    /// Encodes interleaved `samples` (`width * height * components`, row-major) as a lossless
    /// JPEG at `precision` bits per sample.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if
    /// `precision` is not `2..=16`, `components` is not `1..=4`, a dimension is zero or exceeds
    /// 65535, `samples.len()` is not `width * height * components`, the point transform is not
    /// below `precision`, a non-zero restart interval is not a multiple of `width`, or
    /// [`Self::with_rgb`] is set and `components` is not 3.
    pub fn encode(
        &self,
        samples: &[u16],
        width: usize,
        height: usize,
        components: usize,
        precision: u16,
    ) -> Result<Vec<u8>> {
        if !(2..=16).contains(&precision) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless-JPEG precision must be 2..=16",
            ));
        }
        if !(1..=4).contains(&components) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless JPEG carries 1..=4 interleaved components",
            ));
        }
        if self.rgb && components != 3 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: a lossless JPEG labelled RGB must have three components",
            ));
        }
        if width == 0 || height == 0 || width > 65535 || height > 65535 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless-JPEG dimensions must be 1..=65535",
            ));
        }
        if samples.len() != width * height * components {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless-JPEG sample count must be width * height * components",
            ));
        }
        let pt = u16::from(self.point_transform);
        if pt >= precision {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless-JPEG point transform must be below the precision",
            ));
        }
        let ri = usize::from(self.restart_interval);
        if !ri.is_multiple_of(width) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: a lossless-JPEG restart interval must be a whole number of lines",
            ));
        }
        // Lines per restart interval; 0 when there are no restarts.
        let interval_lines = ri / width;
        // §A.4: the point transform divides every input sample by 2^Pt before prediction. Only a
        // non-zero transform pays for the shifted copy; the default codes the caller's slice.
        let shifted: Cow<'_, [u16]> = if pt == 0 {
            Cow::Borrowed(samples)
        } else {
            Cow::Owned(samples.iter().map(|&s| s >> pt).collect())
        };
        let geometry = Geometry {
            width,
            height,
            components,
            precision,
            pt,
            interval_lines,
        };
        let diffs = differences(&shifted, geometry, self.predictor);
        // gamut-bitstream's table, not this module's decode-side `HuffmanTable`.
        let gamut_bitstream::HuffmanTable {
            bits,
            values: huffval,
        } = build_optimal_table(&category_histogram(&diffs));
        let codes = EncTable::from_bits_values(&bits, &huffval);
        let mut out = Vec::new();
        marker::write_marker(&mut out, SOI);

        // The ids SOF3 and SOS name the components by: `R`, `G`, `B` under the RGB label (checked
        // above to have three), otherwise numbered from 1.
        let ids: &[u8] = if self.rgb {
            marker::write_app14_adobe(&mut out, 0);
            b"RGB"
        } else {
            &[1, 2, 3, 4][..components]
        };

        // SOF3 (§B.2.2): P, Y, X, Nf, then per component its id, H=1/V=1, and Tq=0 (unused).
        marker::write_segment_header(&mut out, SOF3, 8 + 3 * components);
        out.push(precision as u8);
        out.extend_from_slice(&(height as u16).to_be_bytes());
        out.extend_from_slice(&(width as u16).to_be_bytes());
        out.push(components as u8);
        for &id in ids {
            out.extend_from_slice(&[id, pack_nibbles(1, 1), 0]);
        }

        // DHT: one DC-class table (Tc = 0, Th = 0), fitted to this frame's categories.
        huffman::emit_dht_dynamic(&mut out, &[(0, 0, &bits, &huffval)]);
        if ri != 0 {
            marker::write_dri(&mut out, self.restart_interval);
        }

        // SOS (§B.2.3): every component on table 0; Ss = predictor, Se = 0, Ah = 0, Al = Pt.
        marker::write_segment_header(&mut out, SOS, 6 + 2 * components);
        out.push(components as u8);
        for &id in ids {
            out.extend_from_slice(&[id, 0]);
        }
        out.extend_from_slice(&[self.predictor as u8, 0, self.point_transform]);

        let mut writer = BitWriter::new(&mut out);
        for (y, line) in diffs.chunks_exact(width * components).enumerate() {
            // Every interval after the first opens with RSTn, `n` cycling mod 8 (§B.2.1). With no
            // restarts `interval_lines` is 0, of which no non-zero line is a multiple.
            if y != 0 && y.is_multiple_of(interval_lines) {
                writer.restart((y / interval_lines - 1) as u8);
            }
            for &diff in line {
                let diff = i32::from(diff);
                let ssss = magnitude_category(diff);
                // The table codes every category the histogram counted, and `diffs` is what it
                // counted.
                let (code, len) = codes.lookup(ssss).unwrap_or((0, 0));
                writer.write_bits(code, len);
                // Categories 0 and 16 carry no mantissa (§H.1.2.2, Table H.2); `1..16` do.
                if ssss < 16 {
                    writer.write_bits(additional_bits(diff, ssss), ssss);
                }
            }
        }
        writer.flush();
        marker::write_marker(&mut out, EOI);
        Ok(out)
    }
}

/// The frame shape [`differences`] predicts over: dimensions, precision, the point transform the
/// samples were already divided by, and the lines per restart interval (`0` for none).
#[derive(Clone, Copy)]
struct Geometry {
    width: usize,
    height: usize,
    components: usize,
    precision: u16,
    pt: u16,
    interval_lines: usize,
}

/// The prediction error of every sample, in scan order, reduced mod 2^16 to `[-32768, 32767]`
/// (so it fits an `i16`, the size of the sample it came from). `samples` are already in the
/// point-transformed domain.
///
/// The encoder needs the errors twice — once to count the table's histogram, once to code them —
/// so they are computed once here rather than predicted twice. Every restart interval begins a
/// line (§H.1.1), so its origin — where [`predict`] falls back to the default prediction — is
/// that line's first sample.
fn differences(samples: &[u16], g: Geometry, predictor: Predictor) -> Vec<i16> {
    let mut diffs = Vec::with_capacity(samples.len());
    let mut origin_y = 0;
    for y in 0..g.height {
        // Each interval's first line becomes the origin; with no restarts (`interval_lines == 0`,
        // so no remainder) the scan's first line stays it. Tracked rather than computed as
        // `y - y % n`, whose `- → +` twin agrees wherever the origin is consulted (`y == origin`).
        if y.checked_rem(g.interval_lines) == Some(0) {
            origin_y = y;
        }
        for x in 0..g.width {
            for c in 0..g.components {
                let actual = i32::from(samples[(y * g.width + x) * g.components + c]);
                let prediction = predict(
                    samples,
                    g.width,
                    g.components,
                    x,
                    y,
                    c,
                    g.precision,
                    g.pt,
                    predictor as u8,
                    (origin_y, 0),
                );
                // `reduce` lands in `[-32768, 32767]`, so the cast is exact.
                diffs.push(reduce(actual - prediction) as i16);
            }
        }
    }
    diffs
}

/// How many times each magnitude category `SSSS = 0..=16` (T.81 Table H.2) occurs in `diffs`: the
/// frequencies the Annex K.2 table is built over.
///
/// A frame can hold up to `65535 · 65535 · 4` samples, more than a `u32` counts, so a count
/// saturates. A saturated count stays non-zero, so every category that occurs still gets a code;
/// only the table's optimality, never its validity, is at stake past `u32::MAX` occurrences.
fn category_histogram(diffs: &[i16]) -> [u32; 17] {
    let mut freq = [0u32; 17];
    for &diff in diffs {
        let count = &mut freq[usize::from(magnitude_category(i32::from(diff)))];
        *count = count.saturating_add(1);
    }
    freq
}

/// MSB-first bit reader over a 64-bit accumulator that unstuffs `FF 00` and treats any other
/// marker as end-of-stream.
///
/// The accumulator is refilled a whole byte at a time, as many bytes as fit, so a Huffman probe
/// or a `receive(n)` is one shift rather than one call per bit. Read-ahead stops at a marker: the
/// reader never moves `pos` past one, and from there (or from the end of the data) it feeds fill
/// bytes — the marker's own `FF` bits, or zeros past the end — exactly as a one-byte reader would.
struct BitReader<'a> {
    data: &'a [u8],
    /// The next byte of `data` a refill loads.
    pos: usize,
    /// Buffered bits, left-aligned: bit 63 is the next bit to read; the low `64 - nbits` are zero.
    acc: u64,
    /// How many bits `acc` buffers.
    nbits: u32,
    /// How many of the buffered bits — always the leading ones — came from `data` rather than from
    /// fill. A restart marker is where it belongs only when no whole data byte is left buffered.
    data_bits: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            acc: 0,
            nbits: 0,
            data_bits: 0,
        }
    }

    /// Tops the accumulator up with every whole byte that fits, so at least 57 bits are buffered.
    fn refill(&mut self) {
        for _ in 0..(64 - self.nbits) / 8 {
            // (value, bytes consumed from `data`, data bits it adds)
            let (value, advance, bits) =
                match (self.data.get(self.pos), self.data.get(self.pos + 1)) {
                    // FF 00 is a stuffed FF data byte.
                    (Some(&MARKER), Some(&0x00)) => (MARKER, 2, 8),
                    // FF and any other follower (or none) is a marker: hold it and feed its FFs.
                    (Some(&MARKER), _) => (MARKER, 0, 0),
                    (Some(&byte), _) => (byte, 1, 8),
                    // Past the end of the data: feed zeros.
                    (None, _) => (0, 0, 0),
                };
            self.pos += advance;
            self.acc += u64::from(value) << (56 - self.nbits);
            self.nbits += 8;
            self.data_bits += bits;
        }
    }

    /// The next 16 bits, without consuming them. The caller has refilled.
    fn peek16(&self) -> u32 {
        (self.acc >> 48) as u32
    }

    /// Drops `count` bits from the front of the accumulator.
    fn consume(&mut self, count: u32) {
        self.acc <<= count;
        self.nbits -= count;
        self.data_bits = self.data_bits.saturating_sub(count);
    }

    /// Reads `count` (`1..=16`) bits as an unsigned value.
    fn receive(&mut self, count: u8) -> u32 {
        self.refill();
        let value = (self.acc >> (64 - u32::from(count))) as u32;
        self.consume(u32::from(count));
        value
    }

    /// Consumes an `RSTn` marker at a restart boundary: discards any pending padding bits (the
    /// entropy stream is byte-aligned before a restart marker) and requires the next two bytes to
    /// be `FF` + `expected` (T.81 §E.1.4/§H.2.2 — the modulo-8 sequence number must match).
    ///
    /// Fewer than eight buffered data bits are the current byte's padding, and `pos` is then the
    /// byte after it; eight or more mean a whole entropy-coded byte the interval left unread, so
    /// the marker is not where the restart interval says it is.
    fn sync_restart(&mut self, expected: u8) -> Result<()> {
        if self.data_bits < 8
            && self.data.get(self.pos) == Some(&MARKER)
            && self.data.get(self.pos + 1) == Some(&expected)
        {
            self.pos += 2;
            // Byte-align: drop the padding (and any fill read ahead from the marker).
            self.acc = 0;
            self.nbits = 0;
            self.data_bits = 0;
            Ok(())
        } else {
            Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless JPEG missing or out-of-sequence restart marker",
            )
            .with_byte_offset(self.pos as u64))
        }
    }
}

/// A Huffman table in decoding form (T.81 Annex C code generation, then §F.2.2.3's
/// `MINCODE`/`MAXCODE`/`VALPTR`), fronted by a direct lookup over the first eight bits.
///
/// Code values are generated in `u32`, so an over-subscribed `BITS` list (Kraft sum above one)
/// cannot wrap: its excess codes are simply values no `len`-bit read can equal, and stay
/// unreachable. `HUFFVAL` is used positionally, as §F.2.2.3 does, so a symbol listed twice
/// decodes from either of its codes.
struct HuffmanTable {
    /// `(length, symbol)` for every code of length `1..=8`, indexed by the next eight bits; a
    /// length of 0 marks a prefix no such code matches.
    lookup: [(u8, u8); 256],
    /// Per code length `9..=16` (indexed by length): the first code value of that length.
    first: [u32; 17],
    /// Per code length: one past the last code value of that length (`first` when it has none).
    end: [u32; 17],
    /// Per code length: the `huffval` index of the length's first code.
    valptr: [usize; 17],
    /// The symbols in code order.
    huffval: Vec<u8>,
}

impl HuffmanTable {
    /// Builds the decoding form of a DHT table; `huffval.len()` is the sum of `bits`.
    fn new(bits: &[u8; 16], huffval: &[u8]) -> Self {
        let mut table = Self {
            lookup: [(0, 0); 256],
            first: [0; 17],
            end: [0; 17],
            valptr: [0; 17],
            huffval: huffval.to_vec(),
        };
        let mut code = 0u32;
        let mut k = 0usize;
        for (len, &count) in (1..=16usize).zip(bits) {
            table.first[len] = code;
            table.valptr[len] = k;
            for &symbol in &huffval[k..k + usize::from(count)] {
                // A code of at most eight bits owns every lookup slot it prefixes. A code value
                // that does not fit its length (over-subscription) is unreachable and owns none.
                if len <= 8 && code < 1 << len {
                    let shift = 8 - len;
                    table.lookup[(code << shift) as usize..((code + 1) << shift) as usize]
                        .fill((len as u8, symbol));
                }
                code += 1;
            }
            k += usize::from(count);
            table.end[len] = code;
            code <<= 1;
        }
        table
    }
}

/// Decodes one Huffman symbol (the magnitude category): one lookup for codes of up to eight bits,
/// otherwise T.81 Figure F.16's per-length `MAXCODE` comparison over lengths `9..=16`.
fn decode_symbol(reader: &mut BitReader, table: &HuffmanTable) -> Result<u8> {
    reader.refill();
    let bits = reader.peek16();
    let (len, symbol) = table.lookup[(bits >> 8) as usize];
    if len != 0 {
        reader.consume(u32::from(len));
        return Ok(symbol);
    }
    // No code of eight bits or fewer prefixes the stream, so (Figure F.16's invariant) the code
    // read so far is at least `first[len]` at every longer length: only `end` needs comparing.
    for len in 9..=16usize {
        let code = bits >> (16 - len);
        if code < table.end[len] {
            reader.consume(len as u32);
            return Ok(table.huffval[table.valptr[len] + (code - table.first[len]) as usize]);
        }
    }
    Err(Error::invalid_input(
        env!("CARGO_PKG_NAME"),
        "JPEG: invalid lossless-JPEG Huffman code",
    )
    .with_byte_offset(reader.pos as u64))
}

/// Reconstructs a difference from its category `ssss` and the mantissa bits read from `reader`.
fn extend(reader: &mut BitReader, ssss: u8) -> i32 {
    if ssss == 0 {
        return 0;
    }
    if ssss == 16 {
        return -32768;
    }
    // `EXTEND` (Figure F.12), shared with the DCT decoder's DC differences.
    huffman::extend(reader.receive(ssss), ssss)
}

/// Reads a big-endian `u16` at `pos`.
fn be16(data: &[u8], pos: usize) -> Result<usize> {
    let b = pos
        .checked_add(2)
        .and_then(|end| data.get(pos..end))
        .ok_or_else(|| {
            Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: truncated lossless-JPEG marker",
            )
            .with_byte_offset(pos as u64)
        })?;
    Ok(usize::from(u16::from_be_bytes([b[0], b[1]])))
}

/// The SOF3 frame header.
struct Frame {
    precision: u16,
    width: usize,
    height: usize,
    /// Component identifiers, in frame order.
    component_ids: Vec<u8>,
}

/// The SOS scan header, resolved against the frame.
struct Scan {
    /// The predictor selector `Ss` (`1..=7`).
    predictor: u8,
    /// The point transform `Al`/`Pt`.
    point_transform: u16,
    /// Per component (in frame order): the Huffman table destination `Td`.
    table_ids: Vec<usize>,
}

/// Parses a SOF3 segment starting at its length field.
fn parse_sof3(data: &[u8], pos: usize) -> Result<Frame> {
    let precision = u16::from(
        *data
            .get(pos + 2)
            .ok_or_else(|| Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated SOF3"))?,
    );
    if !(2..=16).contains(&precision) {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless-JPEG precision must be 2..=16",
        ));
    }
    let height = be16(data, pos + 3)?;
    let width = be16(data, pos + 5)?;
    if height == 0 {
        // A zero height defers the line count to a DNL marker after the scan (§B.2.5).
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless JPEG with DNL-deferred height is not supported",
        ));
    }
    let count = usize::from(
        *data
            .get(pos + 7)
            .ok_or_else(|| Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated SOF3"))?,
    );
    if !(1..=4).contains(&count) {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless JPEG carries 1..=4 components",
        ));
    }
    let mut component_ids = Vec::with_capacity(count);
    for c in 0..count {
        let spec = data.get(pos + 8 + 3 * c..pos + 11 + 3 * c).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated SOF3 components")
        })?;
        if spec[1] != 0x11 {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JPEG: subsampled lossless-JPEG components are not supported",
            ));
        }
        component_ids.push(spec[0]);
    }
    Ok(Frame {
        precision,
        width,
        height,
        component_ids,
    })
}

/// Parses a DHT segment (possibly holding several tables) into the four destinations.
///
/// The loop walks the segment's own bytes: each table splits its `Tc/Th` byte, sixteen `BITS`
/// and `HUFFVAL` symbols off the front of what is left, and the loop ends when nothing is. Every
/// pass therefore consumes at least one byte whatever the length arithmetic says (#891). A table
/// that runs past the segment's declared end is truncated, the same rejection a table running
/// past the data is.
fn parse_dht(
    data: &[u8],
    pos: usize,
    len: usize,
    tables: &mut [Option<HuffmanTable>; 4],
) -> Result<()> {
    let truncated = || Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated DHT");
    let end = pos
        .checked_add(len)
        .filter(|e| *e <= data.len())
        .ok_or_else(truncated)?;
    let mut rest = data.get(pos + 2..end).ok_or_else(truncated)?;
    while let Some((&tc_th, tail)) = rest.split_first() {
        let (class, dest) = (tc_th >> 4, usize::from(tc_th & 0x0F));
        if class != 0 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless JPEG uses DC-class (Tc=0) Huffman tables",
            ));
        }
        if dest > 3 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: Huffman table destination must be 0..=3",
            ));
        }
        let (bits, tail) = tail.split_first_chunk::<16>().ok_or_else(truncated)?;
        let nvals: usize = bits.iter().map(|&b| usize::from(b)).sum();
        let (huffval, tail) = tail.split_at_checked(nvals).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated DHT values")
        })?;
        if huffval.iter().any(|&v| v > 16) {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless-JPEG Huffman symbols are magnitude categories 0..=16",
            ));
        }
        tables[dest] = Some(HuffmanTable::new(bits, huffval));
        rest = tail;
    }
    Ok(())
}

/// Parses the SOS header, resolving each scan component against the frame.
fn parse_sos(data: &[u8], pos: usize, frame: &Frame) -> Result<Scan> {
    let ns = usize::from(
        *data
            .get(pos + 2)
            .ok_or_else(|| Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated SOS"))?,
    );
    if ns != frame.component_ids.len() {
        return Err(Error::unsupported(
            env!("CARGO_PKG_NAME"),
            "JPEG: only single-scan (fully interleaved) lossless JPEG is supported",
        ));
    }
    let mut table_ids = Vec::with_capacity(ns);
    for (c, &id) in frame.component_ids.iter().enumerate() {
        let spec = data.get(pos + 3 + 2 * c..pos + 5 + 2 * c).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated SOS components")
        })?;
        if spec[0] != id {
            return Err(Error::unsupported(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless-JPEG scan components must follow the frame order",
            ));
        }
        // Td; Ta is unused in lossless. Table B.3 bounds Td to 0..=3 — the four destinations a
        // DHT can fill — and the selector indexes those four, so a wider nibble is malformed here
        // rather than an out-of-range index later (#1263).
        let td = usize::from(spec[1] >> 4);
        if td > 3 {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: scan Huffman table selector must be 0..=3",
            ));
        }
        table_ids.push(td);
    }
    let tail = data
        .get(pos + 3 + 2 * ns..pos + 6 + 2 * ns)
        .ok_or_else(|| Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated SOS"))?;
    let (ss, se, ah, al) = (
        tail[0],
        tail[1],
        u16::from(tail[2] >> 4),
        u16::from(tail[2] & 0x0F),
    );
    if !(1..=7).contains(&ss) {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless-JPEG predictor (Ss) must be 1..=7",
        ));
    }
    if se != 0 || ah != 0 {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless-JPEG scan header must have Se = 0 and Ah = 0",
        ));
    }
    if al >= frame.precision {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless-JPEG point transform must be below the precision",
        ));
    }
    Ok(Scan {
        predictor: ss,
        point_transform: al,
        table_ids,
    })
}

/// Decodes a lossless JPEG, returning its geometry and interleaved samples.
///
/// Accepts the full T.81 process-14 reader envelope: predictors 1–7, the point transform,
/// per-component Huffman tables, and restart intervals. See the module docs for what is
/// rejected as [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported).
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the markers
/// or entropy stream are malformed, or an
/// [`ErrorKind::Unsupported`](gamut_core::ErrorKind::Unsupported) error for conformant-but-unsupported shapes (multi-scan, subsampling,
/// DNL-deferred height).
pub fn decode(data: &[u8]) -> Result<LosslessJpeg> {
    if data.len() < 2 || data[0] != MARKER || data[1] != SOI {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: missing SOI marker",
        ));
    }
    let mut pos = 2;
    let mut frame: Option<Frame> = None;
    let mut tables: [Option<HuffmanTable>; 4] = [None, None, None, None];
    let mut restart_interval = 0usize;
    let mut scan = None;

    // Every pass consumes at least the `FF` and the marker code, so `data.len()` passes are never
    // what stops a stream: a header walk ends at SOS, at an error, or when the data runs out of
    // markers. The bound is there so that no arithmetic on `pos` — a segment length subtracted,
    // an offset multiplied — can turn the walk into a cycle (#891).
    for _ in 0..data.len() {
        // Find the next marker: skip to the first `FF` at or after `pos`. `position` returns an
        // offset strictly within `data[pos..]`, so there is no off-by-one bound to mutate. A
        // segment length running past the data leaves `pos` beyond it, which reads as no marker.
        let Some(off) = data
            .get(pos..)
            .and_then(|rest| rest.iter().position(|&b| b == MARKER))
        else {
            break;
        };
        // Any run of `FF` fill bytes may precede the marker code (T.81 B.1.1.2); the code is the
        // first byte after the run.
        let (fill, &marker) = data
            .get(pos + off..)
            .into_iter()
            .flatten()
            .enumerate()
            .find(|&(_, &b)| b != MARKER)
            .ok_or_else(|| {
                Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: truncated lossless JPEG")
            })?;
        pos += off + fill + 1;
        match marker {
            SOF3 => {
                if frame.is_some() {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: duplicate SOF3 frame header",
                    ));
                }
                let len = be16(data, pos)?;
                frame = Some(parse_sof3(data, pos)?);
                pos += len;
            }
            // Any other frame type (baseline/extended/progressive DCT, other lossless variants,
            // arithmetic coding) is not the DNG lossless process.
            0xC0..=0xC2 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xCC => {
                return Err(Error::unsupported(
                    env!("CARGO_PKG_NAME"),
                    "JPEG: only the SOF3 (lossless Huffman) JPEG process is supported",
                ));
            }
            DHT => {
                let len = be16(data, pos)?;
                parse_dht(data, pos, len, &mut tables)?;
                pos += len;
            }
            DRI => {
                let len = be16(data, pos)?;
                if len != 4 {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: DRI segment must be 4 bytes",
                    ));
                }
                restart_interval = be16(data, pos + 2)?;
                pos += len;
            }
            SOS => {
                let f = frame.as_ref().ok_or_else(|| {
                    Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: SOS before SOF3")
                })?;
                let len = be16(data, pos)?;
                scan = Some(parse_sos(data, pos, f)?);
                pos += len; // entropy data follows
                break;
            }
            EOI => {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "JPEG: lossless JPEG ended before SOS",
                ));
            }
            _ => {
                // Skip any other marker segment by its length.
                let len = be16(data, pos)?;
                pos += len;
            }
        }
    }

    let scan = scan.ok_or_else(|| {
        Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: lossless JPEG missing SOS")
    })?;
    let frame = frame.ok_or_else(|| {
        Error::invalid_input(env!("CARGO_PKG_NAME"), "JPEG: lossless JPEG missing SOF3")
    })?;
    let (width, height, components) = (frame.width, frame.height, frame.component_ids.len());
    if width == 0 {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless JPEG has zero dimensions",
        ));
    }
    // One resolved table reference per component (missing destinations are an error up front).
    let mut codes: Vec<&HuffmanTable> = Vec::with_capacity(components);
    for &id in &scan.table_ids {
        codes.push(tables[id].as_ref().ok_or_else(|| {
            Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: scan references an undefined Huffman table",
            )
        })?);
    }

    let count = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(components))
        .ok_or_else(|| {
            Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "JPEG: lossless JPEG dimensions overflow",
            )
        })?;
    // The SOF3 header is a few bytes asking for up to 65535 × 65535 × 4 samples, so the output is
    // reserved only once the scan is shown able to carry them. Every sample decodes one Huffman
    // code (T.81 §H.1.2.2 codes each difference by the Annex F DC procedure) and a code is
    // 1..=16 bits long (the BITS list of §C.2), so a scan of `n` bytes holds at most `8n` samples; the
    // bytes after the SOS header (stuffing, RSTn and EOI included) only loosen that bound. What it
    // stops accepting is a scan cut short by more than seven-eighths of its cheapest possible
    // coding, which the bit reader would otherwise pad out with zero bits into made-up samples.
    // An SOS length running past the data leaves no scan bytes at all.
    let scan_data = data.get(pos..).unwrap_or_default();
    if count.div_ceil(8) > scan_data.len() {
        return Err(Error::invalid_input(
            env!("CARGO_PKG_NAME"),
            "JPEG: lossless-JPEG scan holds fewer bits than its frame has samples",
        )
        .with_byte_offset(pos as u64));
    }
    // `count` is checked against usize but not yet against the address space: on a 32-bit target a
    // scan of 128 MiB or more passes the gate above with 2^30 samples, whose `u16`s exceed
    // `isize::MAX` bytes, so the reservation goes through `buffer_len` rather than panicking.
    let mut samples = vec![0u16; buffer_len::<u16>(&[count])?];
    let mut reader = BitReader::new(scan_data);
    let pt = scan.point_transform;
    // Restart-interval state: `origin` is where the current interval began (start of scan, or
    // the MCU after the latest RSTn); `mcus` counts MCUs within the interval; `rst` cycles 0..8.
    let mut origin = (0usize, 0usize);
    let mut mcus = 0usize;
    let mut rst = 0u8;
    for y in 0..height {
        for x in 0..width {
            if restart_interval > 0 && mcus == restart_interval {
                reader.sync_restart(RST0 + rst)?;
                rst = (rst + 1) % 8;
                mcus = 0;
                origin = (y, x);
            }
            for (c, code) in codes.iter().enumerate() {
                let ssss = decode_symbol(&mut reader, code)?;
                if ssss > 16 {
                    return Err(Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "JPEG: lossless-JPEG category out of range",
                    ));
                }
                let diff = extend(&mut reader, ssss);
                let px = predict(
                    &samples,
                    width,
                    components,
                    x,
                    y,
                    c,
                    frame.precision,
                    pt,
                    scan.predictor,
                    origin,
                );
                samples[(y * width + x) * components + c] = (px + diff) as u16;
            }
            mcus += 1;
        }
    }
    // Undo the point transform: reconstruction ran in the downshifted domain (§H.2.3).
    if pt > 0 {
        for sample in &mut samples {
            *sample <<= pt;
        }
    }
    Ok(LosslessJpeg {
        width,
        height,
        components,
        precision: frame.precision,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed, valid Huffman table over the 17 magnitude categories (`SSSS = 0..=16`), for the
    /// hand-built streams below: 15 codes of length 4 and 2 of length 5 (Kraft sum
    /// `15/16 + 2/32 = 1`). The encoder fits its own table; this one only has to be valid.
    const BITS: [u8; 16] = [0, 0, 0, 15, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    const HUFFVAL: [u8; 17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

    /// The default encoder (predictor 1, no point transform, no restarts) — the stream gamut-dng
    /// writes, and the configuration the pinned outputs below were recorded under.
    fn encode(
        samples: &[u16],
        width: usize,
        height: usize,
        components: usize,
        precision: u16,
    ) -> Result<Vec<u8>> {
        LosslessEncoder::new().encode(samples, width, height, components, precision)
    }

    /// [`differences`] under the default encoder's choices: predictor 1, `Pt = 0`, no restarts.
    fn predictor1_differences(
        samples: &[u16],
        width: usize,
        height: usize,
        components: usize,
        precision: u16,
    ) -> Vec<i16> {
        let geometry = Geometry {
            width,
            height,
            components,
            precision,
            pt: 0,
            interval_lines: 0,
        };
        differences(samples, geometry, Predictor::Left)
    }

    #[test]
    fn predictor_discriminants_are_the_table_h1_selection_values() {
        // Drift guard for the C-facing tag: `Ss` is the discriminant, in Table H.1 order.
        let ss: Vec<u8> = Predictor::ALL.iter().map(|&p| p as u8).collect();
        assert_eq!(ss, [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(Predictor::default(), Predictor::Left);
    }

    #[test]
    fn the_default_encoder_is_new() {
        assert_eq!(LosslessEncoder::default(), LosslessEncoder::new());
    }

    #[test]
    fn encode_writes_predictor_point_transform_and_restart_interval_in_the_headers() {
        // 4 wide, Ri = 8 = two lines: the DRI follows the DHT, and the SOS tail is Ss = 5, Se = 0,
        // Ah|Al = Pt = 3.
        let samples = test_samples(4, 4, 1, 12);
        let stream = LosslessEncoder::new()
            .with_predictor(Predictor::LeftHalfGradient)
            .with_point_transform(3)
            .with_restart_interval(8)
            .encode(&samples, 4, 4, 1, 12)
            .expect("encode");
        let dri = stream
            .windows(2)
            .position(|w| w == [MARKER, DRI])
            .expect("DRI");
        assert_eq!(stream[dri + 2..dri + 6], [0x00, 0x04, 0x00, 0x08]);
        let sos = stream.windows(2).position(|w| w == [MARKER, SOS]).unwrap();
        assert!(dri < sos);
        assert_eq!(stream[sos + 7..sos + 10], [5, 0, 3]);
        // No restart interval writes no DRI at all.
        let plain = encode(&samples, 4, 4, 1, 12).unwrap();
        assert!(!plain.windows(2).any(|w| w == [MARKER, DRI]));
    }

    #[test]
    fn every_predictor_point_transform_and_interval_round_trips_through_the_decoder() {
        // The decoder hands back (s >> Pt) << Pt: the low Pt bits are the transform's loss.
        let (w, h, c) = (5, 7, 2);
        for predictor in Predictor::ALL {
            for pt in 0..=2u8 {
                for ri in [0u16, 5, 15] {
                    let samples = test_samples(w, h, c, 12);
                    let stream = LosslessEncoder::new()
                        .with_predictor(predictor)
                        .with_point_transform(pt)
                        .with_restart_interval(ri)
                        .encode(&samples, w, h, c, 12)
                        .expect("encode");
                    let want: Vec<u16> = samples.iter().map(|&s| (s >> pt) << pt).collect();
                    let got = decode(&stream).expect("decode").samples;
                    assert_eq!(got, want, "{predictor:?} Pt={pt} Ri={ri}");
                }
            }
        }
    }

    #[test]
    fn the_rgb_label_adds_app14_and_renames_the_components_and_changes_nothing_else() {
        let samples = test_samples(4, 4, 3, 12);
        let plain = LosslessEncoder::new()
            .with_predictor(Predictor::Plane)
            .with_point_transform(1)
            .with_restart_interval(8);
        let labelled = plain
            .with_rgb()
            .encode(&samples, 4, 4, 3, 12)
            .expect("encode");
        let mut want = plain.encode(&samples, 4, 4, 3, 12).expect("encode");
        // Each id leads its component's entry: three bytes apart in SOF3, two in SOS.
        let sos = want.windows(2).position(|w| w == [MARKER, SOS]).unwrap();
        for (i, (number, letter)) in [(1, b'R'), (2, b'G'), (3, b'B')].into_iter().enumerate() {
            for at in [12 + 3 * i, sos + 5 + 2 * i] {
                assert_eq!(want[at], number);
                want[at] = letter;
            }
        }
        // APP14 right after SOI: Lp = 14, "Adobe", version 100, no flags, transform 0.
        let app14 = *b"\xFF\xEE\x00\x0EAdobe\x00\x64\x00\x00\x00\x00\x00";
        want.splice(2..2, app14);
        assert_eq!(labelled, want);
    }

    #[test]
    fn encode_refuses_the_rgb_label_without_exactly_three_components() {
        for components in [1, 2, 4] {
            let error = LosslessEncoder::new()
                .with_rgb()
                .encode(&[0; 4][..components], 1, 1, components, 8)
                .expect_err("only three components can be RGB");
            assert_eq!(
                error.kind(),
                gamut_core::ErrorKind::InvalidInput,
                "Nf={components}"
            );
        }
    }

    #[test]
    fn restart_markers_follow_each_interval_and_cycle_mod_8() {
        // 3 wide, one line per interval, 11 lines: ten RSTn markers, numbered 0..=7 then 0, 1.
        let samples = test_samples(3, 11, 1, 8);
        let stream = LosslessEncoder::new()
            .with_restart_interval(3)
            .encode(&samples, 3, 11, 1, 8)
            .expect("encode");
        let sos = stream.windows(2).position(|w| w == [MARKER, SOS]).unwrap();
        let rst: Vec<u8> = stream[sos..]
            .windows(2)
            .filter(|w| w[0] == MARKER && (RST0..RST0 + 8).contains(&w[1]))
            .map(|w| w[1] - RST0)
            .collect();
        assert_eq!(rst, [0, 1, 2, 3, 4, 5, 6, 7, 0, 1]);
        assert_eq!(decode(&stream).expect("decode").samples, samples);
    }

    #[test]
    fn each_restart_interval_opens_on_the_default_prediction() {
        // Two lines per interval: lines 0 and 2 start from 2^(P - Pt - 1); lines 1 and 3 start
        // from the sample above. Flat samples make every other difference zero.
        let samples = [100u16; 2 * 4];
        let g = Geometry {
            width: 2,
            height: 4,
            components: 1,
            precision: 8,
            pt: 1,
            interval_lines: 2,
        };
        assert_eq!(
            differences(&samples, g, Predictor::Above),
            [100 - 64, 0, 0, 0, 100 - 64, 0, 0, 0]
        );
    }

    #[test]
    fn encode_rejects_a_point_transform_at_the_precision_and_a_partial_line_interval() {
        let samples = [0u16; 4 * 2];
        let enc = |pt: u8, ri: u16| {
            LosslessEncoder::new()
                .with_point_transform(pt)
                .with_restart_interval(ri)
                .encode(&samples, 4, 2, 1, 8)
        };
        assert!(enc(7, 0).is_ok()); // Pt = P - 1 is the largest legal transform
        assert!(enc(8, 0).is_err());
        assert!(enc(9, 0).is_err()); // past the precision too, not only at it
        assert!(enc(0, 4).is_ok()); // one line
        assert!(enc(0, 12).is_ok()); // three lines, past the frame: no marker, still legal
        assert!(enc(0, 6).is_err()); // a line and a half (§H.1.1)
        assert!(enc(0, 2).is_err());
    }

    #[test]
    fn roundtrips_varied_shapes_and_depths() {
        for &precision in &[8u16, 12, 14, 16] {
            roundtrip(17, 9, 1, precision); // CFA-like single component, odd dims
            roundtrip(8, 8, 3, precision); // linear RGB
            roundtrip(1, 1, 1, precision); // smallest
        }
    }

    fn roundtrip(width: usize, height: usize, components: usize, precision: u16) {
        let max = (1u32 << precision) - 1;
        let samples: Vec<u16> = (0..width * height * components)
            .map(|i| ((i as u32).wrapping_mul(2654435761) % (max + 1)) as u16)
            .collect();
        let encoded = encode(&samples, width, height, components, precision).expect("encode");
        let decoded = decode(&encoded).expect("decode");
        assert_eq!(
            (
                decoded.width,
                decoded.height,
                decoded.components,
                decoded.precision
            ),
            (width, height, components, precision)
        );
        assert_eq!(
            decoded.samples, samples,
            "{width}x{height}x{components} @ {precision}-bit"
        );
    }

    /// Round-trips an explicit sample buffer (so we can hand-pick values that exercise the
    /// Huffman category math: zero, small/large positive and negative DC differences, and the
    /// full 16-bit extremes that drive `reduce`/`magnitude`/`extend`).
    fn roundtrip_samples(samples: &[u16], width: usize, height: usize, components: usize) {
        let encoded = encode(samples, width, height, components, 16).expect("encode");
        let decoded = decode(&encoded).expect("decode");
        assert_eq!(decoded.width, width);
        assert_eq!(decoded.height, height);
        assert_eq!(decoded.components, components);
        assert_eq!(decoded.samples, samples);
    }

    #[test]
    fn roundtrips_extreme_dc_differences() {
        // A single row whose neighbour deltas hit the category boundaries (incl. wrap-around so
        // `reduce` produces -32768 / 32767) and both signs of every magnitude.
        let row: Vec<u16> = vec![
            0, 65535, 0, 1, 0, 32768, 32767, 0, 2, 4, 8, 16, 256, 65280, 65535, 0,
        ];
        let len = row.len();
        roundtrip_samples(&row, len, 1, 1);
        // Same values down a single column (exercises the first-column "predict from above" path).
        roundtrip_samples(&row, 1, len, 1);
        // Two interleaved components with offset values (exercises per-component prediction).
        let mut two = Vec::new();
        for &v in &row {
            two.push(v);
            two.push(v ^ 0x8000);
        }
        roundtrip_samples(&two, len, 1, 2);
    }

    /// The encoder's whole stream for a 4x1 8-bit row, derived by hand. The row `128 129 129 127`
    /// predicts `128` (the default `2^(P-1)`, §H.1.2) and then its left neighbour, so the errors
    /// are `0 1 0 -2`: categories `0 1 0 2`, a histogram of `{0: 2, 1: 1, 2: 1}`. Annex K.2 over
    /// that histogram plus its reserved pseudo-symbol (frequency 1) merges the pseudo with
    /// category 2, then category 1 with that pair, then category 0 with the rest: lengths 1, 2, 3
    /// for categories 0, 1, 2 once the pseudo is dropped from length 3. That is BITS `1 1 1`,
    /// HUFFVAL `0 1 2`, codes `0`, `10`, `110` — where the fixed table this replaced gave every
    /// category a 4- or 5-bit code. The scan is `0 | 10 1 | 0 | 110 01`, padded with 1-bits.
    #[test]
    fn encode_writes_the_table_fitted_to_its_own_categories() {
        let row = [128u16, 129, 129, 127];
        assert_eq!(predictor1_differences(&row, 4, 1, 1, 8), [0, 1, 0, -2]);
        let mut expected_histogram = [0u32; 17];
        expected_histogram[..3].copy_from_slice(&[2, 1, 1]);
        assert_eq!(category_histogram(&[0, 1, 0, -2]), expected_histogram);
        #[rustfmt::skip]
        let expected = [
            MARKER, SOI,
            MARKER, SOF3, 0x00, 0x0B, 8, 0x00, 0x01, 0x00, 0x04, 1, 1, 0x11, 0x00,
            MARKER, DHT, 0x00, 0x16, 0x00,
            1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // BITS
            0, 1, 2, // HUFFVAL
            MARKER, SOS, 0x00, 0x08, 1, 1, 0x00, 1, 0, 0,
            0b0101_0110, 0b0111_1111, // 0 10 1 0 110 01, then 1-bit padding
            MARKER, EOI,
        ];
        assert_eq!(encode(&row, 4, 1, 1, 8).expect("encode"), expected);
    }

    /// 64-bit FNV-1a, the digest [`encode_output_is_pinned_across_shapes`] compares streams by.
    fn fnv1a(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
            (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Exact-output pin of the whole encoder over the shapes DNG writes (one CFA plane, linear
    /// RGB, a two-component reshaped CFA row) at every depth it writes: each stream's length and
    /// digest. Recorded before the encoder moved to `gamut-jpeg` (issue #1083), so the move can
    /// be shown to change no byte; a deliberate change to the coded stream updates the table.
    #[test]
    fn encode_output_is_pinned_across_shapes() {
        let cases: [(usize, usize, usize, u16, usize, u64); 6] = [
            (17, 9, 1, 12, 252, 16_516_583_429_893_623_948),
            (8, 8, 3, 16, 422, 14_924_464_246_093_301_445),
            (5, 4, 2, 8, 101, 12_734_914_668_429_163_001),
            (33, 21, 1, 14, 1346, 7_760_129_737_173_717_556),
            (16, 3, 4, 10, 302, 11_667_049_296_083_088_565),
            (1, 1, 1, 2, 50, 2_783_988_385_778_860_826),
        ];
        for (w, h, c, precision, len, digest) in cases {
            let stream =
                encode(&test_samples(w, h, c, precision), w, h, c, precision).expect("encode");
            assert_eq!(
                (stream.len(), fnv1a(&stream)),
                (len, digest),
                "{w}x{h}x{c} @ {precision}-bit"
            );
        }
    }

    /// `differences` walks interleaved components across rows: every component of every pixel
    /// gets the predictor-1 error against its own component's neighbour (left on a row, above at
    /// the start of a later row), reduced mod 2^16.
    #[test]
    fn differences_follow_components_across_rows() {
        // 2x2, two components, 16-bit. Row 0: (10, 500) (13, 400); row 1: (7, 65535) (9, 0).
        let samples = [10u16, 500, 13, 400, 7, 65535, 9, 0];
        assert_eq!(
            predictor1_differences(&samples, 2, 2, 2, 16),
            // The first pixel predicts 2^15, the next its left neighbour, and row 1 starts from
            // above: 10 - 32768, 500 - 32768, 3, -100, -3, (65535 - 500) - 65536, 2, 1 - 0.
            [-32758, -32268, 3, -100, -3, -501, 2, 1],
        );
    }

    /// A frame of one category gets a one-code table: the sole category takes code `0` and the
    /// reserved all-ones word `1` stays unused (§K.2), so every sample costs one bit.
    #[test]
    fn encode_codes_a_single_category_in_one_bit() {
        let flat = [2048u16; 9]; // 12-bit default prediction: every error is 0
        let stream = encode(&flat, 3, 3, 1, 12).expect("encode");
        let dht = 2 + 13; // SOI, then the 13-byte SOF3 segment
        assert_eq!(&stream[dht..dht + 5], [MARKER, DHT, 0x00, 0x14, 0x00]);
        assert_eq!(
            stream[dht + 5..dht + 21],
            [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(stream[dht + 21], 0); // HUFFVAL: category 0
        // Nine 0-bits, then seven 1-bits of padding.
        assert_eq!(stream[stream.len() - 4..], [0x00, 0x7F, MARKER, EOI]);
        assert_eq!(decode(&stream).expect("decode").samples, flat);
    }

    #[test]
    fn encode_validates_inputs() {
        assert!(encode(&[0], 1, 1, 1, 1).is_err()); // precision below 2
        assert!(encode(&[0], 1, 1, 1, 17).is_err()); // precision above 16
        assert!(encode(&[0; 5], 1, 1, 5, 16).is_err()); // five components
        assert!(encode(&[], 0, 1, 1, 16).is_err()); // zero width
        assert!(encode(&[0; 3], 2, 1, 1, 16).is_err()); // count mismatch
        assert!(encode(&[0; 4], 2, 2, 1, 16).is_ok());
    }

    #[test]
    fn reduce_wraps_at_exact_boundaries() {
        // Inside the canonical range: unchanged (kills `< -32768` -> `<= -32768`,
        // `> 32767` -> `>= 32767`).
        assert_eq!(reduce(-32768), -32768);
        assert_eq!(reduce(32767), 32767);
        // Just outside: wraps by exactly 2^16 (kills `> 32767` -> `==`, and the subtraction
        // operator mutants `-` -> `+` / `/`).
        assert_eq!(reduce(32768), -32768);
        assert_eq!(reduce(-32769), 32767);
        assert_eq!(reduce(40000), 40000 - 65536);
        assert_eq!(reduce(-40000), -40000 + 65536);
    }

    /// The shared DCT category and mantissa helpers cover the whole lossless range (Table H.2):
    /// the reduced difference `-32768` is category 16, which `encode` writes with no mantissa.
    #[test]
    fn shared_magnitude_helpers_cover_the_lossless_range() {
        let magnitude = |diff: i32| {
            let ssss = magnitude_category(diff);
            (ssss, additional_bits(diff, ssss))
        };
        assert_eq!(magnitude(0), (0, 0));
        assert_eq!(magnitude_category(-32768), 16);
        // Positive: mantissa == diff; negative: one's-complement low bits (diff - 1).
        assert_eq!(magnitude(1), (1, 1));
        assert_eq!(magnitude(-1), (1, 0));
        assert_eq!(magnitude(2), (2, 0b10));
        assert_eq!(magnitude(-2), (2, 0b01));
        assert_eq!(magnitude(32767), (15, 0x7fff));
        assert_eq!(magnitude(-32767), (15, 0));
    }

    #[test]
    fn extend_reconstructs_category_16_as_min() {
        // ssss == 16 reads no mantissa and must yield -32768 (kills the deleted unary `-`, which
        // would return 32768; observable only here since the decoder folds both mod 2^16).
        let mut reader = BitReader::new(&[]);
        assert_eq!(extend(&mut reader, 16), -32768);
        // ssss == 0 yields 0 with no bits consumed.
        let mut reader = BitReader::new(&[]);
        assert_eq!(extend(&mut reader, 0), 0);
    }

    #[test]
    fn bit_reader_holds_position_at_a_real_marker() {
        // `FF` followed by a non-`00` byte is a real marker (end of scan): the reader must leave
        // it in place and feed `1`-bits forever, across several refills, never advancing into the
        // bytes after it.
        let mut reader = BitReader::new(&[0xFF, 0xD9, 0x00]);
        for _ in 0..12 {
            assert_eq!(reader.receive(16), 0xFFFF);
        }
        assert_eq!((reader.pos, reader.data_bits), (0, 0));
        // A stuffed `FF 00` decodes to the data bits of `FF` then continues to the next byte; past
        // the end of the data the reader feeds zeros.
        let mut reader = BitReader::new(&[0xFF, 0x00, 0x5A, 0xC3]);
        assert_eq!(reader.receive(4), 0xF);
        assert_eq!(reader.receive(8), 0xF5); // straddles the stuffed FF and the 5A
        assert_eq!(reader.receive(12), 0xAC3);
        assert_eq!(reader.receive(16), 0);
        assert_eq!(reader.pos, 4);
    }

    #[test]
    fn bit_reader_reads_whole_values_across_refills() {
        // Twenty bytes read back as ten big-endian 16-bit values: more than one accumulator's
        // worth, so every refill has to append below what is still buffered.
        let data: Vec<u8> = (1..=20).map(|b| b * 11).collect();
        let mut reader = BitReader::new(&data);
        for pair in data.chunks(2) {
            assert_eq!(
                reader.receive(16),
                u32::from(pair[0]) * 256 + u32::from(pair[1])
            );
        }
        assert_eq!(reader.receive(1), 0);
    }

    /// Builds a valid 1x1x1 stream, then lets the caller mutate it.
    fn valid_stream() -> Vec<u8> {
        encode(&[12345u16], 1, 1, 1, 16).expect("encode")
    }

    #[test]
    fn encode_dimension_boundaries_are_exact() {
        for (width, height) in [(0, 1), (1, 0), (65536, 1), (1, 65536)] {
            let error = encode(&[], width, height, 1, 16).expect_err("invalid dimensions");
            assert!(
                error
                    .static_message()
                    .is_some_and(|message| message.contains("dimensions must be 1..=65535")),
                "unexpected error for {width}x{height}: {error:?}"
            );
        }

        let samples = vec![0u16; 65535];
        assert!(encode(&samples, 65535, 1, 1, 16).is_ok());
        assert!(encode(&samples, 1, 65535, 1, 16).is_ok());
    }

    #[test]
    fn four_component_header_ranges_are_exact() {
        let mut sof3 = vec![0, 20, 16, 0, 1, 0, 1, 4];
        for id in 1..=4 {
            sof3.extend_from_slice(&[id, 0x11, 0]);
        }
        let frame = parse_sof3(&sof3, 0).expect("four-component SOF3");
        assert_eq!(frame.component_ids, vec![1, 2, 3, 4]);

        let sos = [0, 14, 4, 1, 0, 2, 0, 3, 0, 4, 0, 1, 0, 0];
        let scan = parse_sos(&sos, 0, &frame).expect("four-component SOS");
        assert_eq!(scan.table_ids, vec![0, 0, 0, 0]);
    }

    #[test]
    fn dht_destination_boundary_is_exact() {
        let mut segment = vec![0, 19, 3];
        segment.extend_from_slice(&[0; 16]);
        let mut tables: [Option<HuffmanTable>; 4] = std::array::from_fn(|_| None);
        parse_dht(&segment, 0, segment.len(), &mut tables).expect("destination 3");
        assert!(tables[3].is_some());

        segment[2] = 4;
        let error = parse_dht(&segment, 0, segment.len(), &mut tables)
            .expect_err("destination 4 must be rejected");
        assert!(
            error
                .static_message()
                .is_some_and(|message| message.contains("destination must be 0..=3"))
        );
    }

    #[test]
    fn decode_rejects_bad_header() {
        // Too short / no SOI.
        assert!(decode(&[]).is_err());
        assert!(decode(&[MARKER, 0x00]).is_err());
        // `< 2` -> `==`: a 1-byte `FF` must error, not index `data[1]` out of bounds.
        assert!(decode(&[MARKER]).is_err());
        // `< 2` -> `<=`: a bare SOI (len 2) must reach the marker loop and fail with "missing SOS",
        // not the header's "not a JPEG" message.
        match decode(&[MARKER, SOI]) {
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput => {
                let m = error.static_message().unwrap_or_default();
                assert!(m.contains("missing SOS"), "got {m:?}")
            }
            Err(other) => panic!("expected missing-SOS error, got {other:?}"),
            Ok(_) => panic!("expected missing-SOS error, got Ok"),
        }
        // Corrupting only the SOI's `FF` (byte 0) must fail: the `||` chain has to OR the
        // marker checks, not AND them (kills both `||` -> `&&` in the header guard).
        let mut s = valid_stream();
        s[0] = 0x00;
        assert!(decode(&s).is_err());
    }

    #[test]
    fn decode_skips_stray_bytes_and_unknown_segments() {
        // A stray non-marker byte right after SOI must be scanned over to find SOF3 (kills
        // `!= MARKER` -> `==`, and the scan filter `< data.len()` -> `==`/`>`).
        let s = valid_stream();
        let mut spliced = s[..2].to_vec();
        spliced.push(0xAA);
        spliced.extend_from_slice(&s[2..]);
        let decoded = decode(&spliced).expect("decode past stray byte");
        assert_eq!(decoded.samples, vec![12345u16]);

        // An unknown marker segment (APP0-like) must be skipped by its length (kills the `_`-arm
        // `pos += len` -> `-=` / `*=`).
        let mut spliced = s[..2].to_vec();
        spliced.extend_from_slice(&[MARKER, 0xE0, 0x00, 0x04, 0x00, 0x00]); // FF E0, len=4, 2 pad
        spliced.extend_from_slice(&s[2..]);
        let decoded = decode(&spliced).expect("decode past unknown segment");
        assert_eq!(decoded.samples, vec![12345u16]);
    }

    #[test]
    fn decode_rejects_eoi_before_sos() {
        // An EOI marker encountered before SOS must error (kills `delete match arm EOI`, which
        // would treat EOI as a skippable segment and then decode the spliced-in real markers).
        let s = valid_stream();
        let mut spliced = s[..2].to_vec();
        spliced.extend_from_slice(&[MARKER, EOI, 0x00, 0x04, 0x00, 0x00]); // FF D9, len=4, 2 pad
        spliced.extend_from_slice(&s[2..]);
        assert!(decode(&spliced).is_err());
    }

    #[test]
    fn decode_rejects_zero_dimensions_and_dnl() {
        // Patch the SOF3 width field (bytes 9..11 of a 1x1 stream) to zero. The zero width is
        // rejected after header parsing.
        let mut s = valid_stream();
        s[9] = 0;
        s[10] = 0;
        assert!(decode(&s).is_err());
        // A zero height is a DNL-deferred line count — Unsupported, not silently mis-decoded.
        let mut s = valid_stream();
        s[7] = 0;
        s[8] = 0;
        assert!(matches!(
            decode(&s),
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));
    }

    /// An 8-bit, one-component, `width`×1 stream whose only Huffman code is the 1-bit `0` for
    /// category 0 — the cheapest coding T.81 admits, one bit per sample — followed by `scan` as
    /// its entropy-coded data (no EOI, so `scan` is every byte after the SOS header).
    fn one_bit_per_sample_stream(width: u16, scan: &[u8]) -> Vec<u8> {
        let mut bits = [0; 16];
        bits[0] = 1;
        // HUFFVAL: the one code means category 0.
        hand_table_stream(width, &bits, &[0], scan)
    }

    /// An 8-bit, one-component, predictor-1, `width`×1 stream over one hand-written Huffman
    /// table (`bits`/`huffval`, written verbatim — nothing checks them), followed by `scan` as its
    /// entropy-coded data (no EOI, so `scan` is every byte after the SOS header).
    fn hand_table_stream(width: u16, bits: &[u8; 16], huffval: &[u8], scan: &[u8]) -> Vec<u8> {
        let mut out = vec![MARKER, SOI, MARKER, SOF3, 0, 11, 8, 0, 1];
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[1, 1, 0x11, 0]);
        out.extend_from_slice(&[MARKER, DHT]);
        out.extend_from_slice(&((19 + huffval.len()) as u16).to_be_bytes());
        out.push(0x00); // Tc = 0, Th = 0
        out.extend_from_slice(bits);
        out.extend_from_slice(huffval);
        out.extend_from_slice(&[MARKER, SOS, 0, 8, 1, 1, 0x00, 1, 0, 0]);
        out.extend_from_slice(scan);
        out
    }

    #[test]
    fn a_symbol_listed_twice_decodes_from_either_code() {
        // Two 1-bit codes, `0` and `1`, both meaning category 0 (§F.2.2.3 reads HUFFVAL by
        // position, as the Adobe SDK does): `01` + `111111` padding is two samples at the 8-bit
        // default prediction.
        let mut bits = [0; 16];
        bits[0] = 2;
        let decoded =
            decode(&hand_table_stream(2, &bits, &[0, 0], &[0b0111_1111])).expect("decode");
        assert_eq!(decoded.samples, vec![128, 128]);
    }

    #[test]
    fn an_over_subscribed_table_decodes_its_reachable_codes() {
        // Three 1-bit codes (Kraft sum 3/2): `0` is category 0, `1` is category 1, and the third
        // code value, 2, fits no 1-bit read — it is unreachable, and must not reach the lookup.
        // `1` `1` (category 1, +1) then `0` (category 0) + `11111` padding: 129, 129.
        let mut bits = [0; 16];
        bits[0] = 3;
        let stream = hand_table_stream(2, &bits, &[0, 1, 2], &[0b1101_1111]);
        assert_eq!(decode(&stream).expect("decode").samples, vec![129, 129]);
    }

    /// A table reaching every code length: one code of each length 1..=14 (category `k < 14` is
    /// `k` one-bits and a zero), none of length 15, and categories 14..=16 as the 16-bit codes
    /// `FFFC`..=`FFFE`. Kraft sum `1 - 2^-16`: the all-ones code stays unassigned, as T.81 Annex C
    /// requires. So the eight-bit lookup, every longer length, and an empty length are all used.
    const BITS_EVERY_LENGTH: [u8; 16] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 3];

    /// Successive differences hitting every category 0..=16 once, as one 16-bit row predicted
    /// from the left (the first from the default 2^15).
    fn every_category_row() -> Vec<u16> {
        let mut diffs = vec![0i32];
        diffs.extend((0..15).map(|k| if k % 2 == 0 { 1 << k } else { -(1 << k) }));
        diffs.push(-32768);
        let mut previous = 32768i32;
        diffs
            .iter()
            .map(|d| {
                previous = (previous + d).rem_euclid(65536);
                previous as u16
            })
            .collect()
    }

    #[test]
    fn decodes_codes_of_every_length() {
        let row = every_category_row();
        let mut builder = StreamBuilder::simple(16, 1, 1);
        builder.bits = BITS_EVERY_LENGTH;
        let decoded = decode(&builder.build(&row, row.len(), 1)).expect("decode");
        assert_eq!(decoded.samples, row);
    }

    #[test]
    fn rejects_a_code_no_table_entry_matches() {
        // The crate's own table is complete at length 5; a table that stops after the fifteen
        // 4-bit codes leaves `1111x` unassigned, and sixteen one-bits match nothing.
        let mut bits = [0; 16];
        bits[3] = 15;
        let error = decode(&hand_table_stream(
            1,
            &bits,
            &HUFFVAL[..15],
            &[0xFF, 0x00, 0xFF, 0x00],
        ))
        .expect_err("unassigned code");
        assert_eq!(
            error.static_message(),
            Some("JPEG: invalid lossless-JPEG Huffman code")
        );
    }

    #[test]
    fn decode_bounds_the_frame_by_one_bit_per_sample_of_scan_data() {
        // Two scan bytes carry at most 16 one-bit samples. Exactly 16 decode (all at the
        // 8-bit default prediction, every difference being category 0) …
        let decoded = decode(&one_bit_per_sample_stream(16, &[0, 0])).expect("16 samples");
        assert_eq!(decoded.samples, vec![128u16; 16]);
        // … and a seventeenth is more than the scan can hold, rejected before any reservation.
        let error = decode(&one_bit_per_sample_stream(17, &[0, 0])).expect_err("17 samples");
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("JPEG: lossless-JPEG scan holds fewer bits than its frame has samples")
        );
    }

    #[test]
    fn decode_rejects_an_sos_length_past_the_end_of_the_stream() {
        // An SOS length running past the data leaves no entropy-coded bytes at all.
        let mut s = one_bit_per_sample_stream(1, &[0]);
        let sos_length = s.len() - 9;
        s[sos_length..sos_length + 2].copy_from_slice(&[0xFF, 0xFF]);
        let error = decode(&s).expect_err("SOS length past the end");
        assert_eq!(error.kind(), gamut_core::ErrorKind::InvalidInput);
    }

    #[test]
    fn decode_rejects_a_segment_length_past_the_end_of_the_stream() {
        // An APP0 length of 0xFFFF in a 6-byte stream moves the marker search past the data.
        let error = decode(&[MARKER, SOI, MARKER, 0xE0, 0xFF, 0xFF]).expect_err("APP0 past end");
        assert_eq!(
            error.static_message(),
            Some("JPEG: lossless JPEG missing SOS")
        );
        // The same overrun through the SOF3 arm: its 13-byte segment, otherwise well formed,
        // with the length field (bytes 4..6, after SOI and the marker) raised to 0xFFFF.
        let mut s = one_bit_per_sample_stream(1, &[0]);
        s.truncate(15);
        s[4..6].copy_from_slice(&[0xFF, 0xFF]);
        let error = decode(&s).expect_err("SOF3 past end");
        assert_eq!(
            error.static_message(),
            Some("JPEG: lossless JPEG missing SOS")
        );
    }

    // ------------------------------------------------------------------------------------------
    // A configurable stream builder covering the decode envelope the fixed `encode` cannot emit:
    // arbitrary predictors, a point transform, restart intervals, and per-component tables.
    // Prediction reuses the module's `predict`, so builder/decoder agreement alone cannot prove
    // the boundary rules — the Adobe-SDK differential suite (`mod sdk_differential` below) and the
    // hand-computed fixture below break that symmetry.
    // ------------------------------------------------------------------------------------------

    /// A second, distinct Huffman assignment (the categories in reverse), so selecting the wrong
    /// table destination misdecodes instead of accidentally agreeing.
    const HUFFVAL_REV: [u8; 17] = [16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0];

    /// Test-only bit writer with byte-stuffing plus restart-marker support.
    struct TestBits {
        out: Vec<u8>,
        acc: u32,
        nbits: u32,
    }

    impl TestBits {
        fn new() -> Self {
            Self {
                out: Vec::new(),
                acc: 0,
                nbits: 0,
            }
        }

        fn put(&mut self, value: u32, count: u8) {
            for i in (0..count).rev() {
                self.acc = (self.acc << 1) | ((value >> i) & 1);
                self.nbits += 1;
                if self.nbits == 8 {
                    let byte = self.acc as u8;
                    self.out.push(byte);
                    if byte == MARKER {
                        self.out.push(0x00);
                    }
                    self.acc = 0;
                    self.nbits = 0;
                }
            }
        }

        /// Pads to a byte boundary with 1-bits and emits a raw (unstuffed) restart marker.
        fn restart(&mut self, m: u8) {
            self.align();
            self.out.extend_from_slice(&[MARKER, RST0 + m]);
        }

        fn align(&mut self) {
            while self.nbits != 0 {
                self.put(1, 1);
            }
        }

        fn finish(mut self) -> Vec<u8> {
            self.align();
            self.out
        }
    }

    /// Builds a complete SOF3 stream with the given scan shape. `tables` lists the DHT
    /// destinations to define (all in one segment), each as `(dest, huffval)` over the shared
    /// `bits` lengths (the module's `BITS` unless overridden); `table_ids` gives each component's
    /// `Td`.
    struct StreamBuilder {
        precision: u16,
        predictor: u8,
        pt: u16,
        restart_interval: usize,
        bits: [u8; 16],
        tables: Vec<(u8, Vec<u8>)>,
        table_ids: Vec<u8>,
    }

    impl StreamBuilder {
        fn simple(precision: u16, predictor: u8, components: usize) -> Self {
            Self {
                precision,
                predictor,
                pt: 0,
                restart_interval: 0,
                bits: BITS,
                tables: vec![(0, HUFFVAL.to_vec())],
                table_ids: vec![0; components],
            }
        }

        fn build(&self, samples: &[u16], width: usize, height: usize) -> Vec<u8> {
            let components = self.table_ids.len();
            assert_eq!(samples.len(), width * height * components);
            let mut out = vec![MARKER, SOI];

            out.extend_from_slice(&[MARKER, SOF3]);
            out.extend_from_slice(&((8 + 3 * components) as u16).to_be_bytes());
            out.push(self.precision as u8);
            out.extend_from_slice(&(height as u16).to_be_bytes());
            out.extend_from_slice(&(width as u16).to_be_bytes());
            out.push(components as u8);
            for c in 0..components {
                out.extend_from_slice(&[(c + 1) as u8, 0x11, 0x00]);
            }

            // One DHT segment holding every destination back-to-back.
            out.extend_from_slice(&[MARKER, DHT]);
            let dht_len = 2 + self
                .tables
                .iter()
                .map(|(_, hv)| 17 + hv.len())
                .sum::<usize>();
            out.extend_from_slice(&(dht_len as u16).to_be_bytes());
            for (dest, huffval) in &self.tables {
                out.push(*dest); // Tc=0 | Th
                out.extend_from_slice(&self.bits);
                out.extend_from_slice(huffval);
            }

            if self.restart_interval > 0 {
                out.extend_from_slice(&[MARKER, DRI, 0x00, 0x04]);
                out.extend_from_slice(&(self.restart_interval as u16).to_be_bytes());
            }

            out.extend_from_slice(&[MARKER, SOS]);
            out.extend_from_slice(&((6 + 2 * components) as u16).to_be_bytes());
            out.push(components as u8);
            for (c, td) in self.table_ids.iter().enumerate() {
                out.extend_from_slice(&[(c + 1) as u8, td << 4]);
            }
            out.push(self.predictor);
            out.push(0); // Se
            out.push(self.pt as u8); // Ah=0 | Al

            // Entropy-code the point-transformed samples with the module's own prediction.
            let shifted: Vec<u16> = samples.iter().map(|&s| s >> self.pt).collect();
            let codes: Vec<EncTable> = self
                .table_ids
                .iter()
                .map(|td| {
                    let huffval = &self.tables.iter().find(|(d, _)| d == td).expect("table").1;
                    EncTable::from_bits_values(&self.bits, huffval)
                })
                .collect();
            let mut bits = TestBits::new();
            let mut origin = (0usize, 0usize);
            let mut mcus = 0usize;
            let mut rst = 0u8;
            for y in 0..height {
                for x in 0..width {
                    if self.restart_interval > 0 && mcus == self.restart_interval {
                        bits.restart(rst);
                        rst = (rst + 1) % 8;
                        mcus = 0;
                        origin = (y, x);
                    }
                    for c in 0..components {
                        let actual = i32::from(shifted[(y * width + x) * components + c]);
                        let pred = predict(
                            &shifted,
                            width,
                            components,
                            x,
                            y,
                            c,
                            self.precision,
                            self.pt,
                            self.predictor,
                            origin,
                        );
                        let diff = reduce(actual - pred);
                        let ssss = magnitude_category(diff);
                        let (code, len) = codes[c].lookup(ssss).expect("table codes category");
                        bits.put(u32::from(code), len);
                        if ssss != 0 && ssss < 16 {
                            bits.put(u32::from(additional_bits(diff, ssss)), ssss);
                        }
                    }
                    mcus += 1;
                }
            }
            out.extend_from_slice(&bits.finish());
            out.extend_from_slice(&[MARKER, EOI]);
            out
        }
    }

    fn test_samples(width: usize, height: usize, components: usize, precision: u16) -> Vec<u16> {
        let max = (1u32 << precision) - 1;
        (0..width * height * components)
            .map(|i| ((i as u32).wrapping_mul(40503).wrapping_add(17) % (max + 1)) as u16)
            .collect()
    }

    #[test]
    fn decodes_every_predictor_at_varied_precisions() {
        for predictor in 1..=7u8 {
            for &precision in &[2u16, 8, 12, 16] {
                let samples = test_samples(9, 7, 1, precision);
                let stream = StreamBuilder::simple(precision, predictor, 1).build(&samples, 9, 7);
                let decoded = decode(&stream)
                    .unwrap_or_else(|e| panic!("predictor {predictor} @ {precision}-bit: {e:?}"));
                assert_eq!(
                    decoded.samples, samples,
                    "predictor {predictor} @ {precision}-bit"
                );
            }
        }
    }

    #[test]
    fn decodes_the_point_transform() {
        for &pt in &[1u16, 4] {
            let samples = test_samples(8, 5, 1, 12);
            let mut builder = StreamBuilder::simple(12, 4, 1);
            builder.pt = pt;
            let decoded = decode(&builder.build(&samples, 8, 5)).expect("decode");
            // The point transform is lossy: low bits are gone, values return upshifted.
            let expected: Vec<u16> = samples.iter().map(|&s| (s >> pt) << pt).collect();
            assert_eq!(decoded.samples, expected, "Pt = {pt}");
        }
    }

    #[test]
    fn decodes_per_component_tables_from_one_dht_segment() {
        // Component 0 uses destination 0 (identity order), component 1 uses destination 1
        // (reversed order): a decoder that ignores Td and reuses one table misdecodes.
        let samples = test_samples(6, 4, 2, 12);
        let mut builder = StreamBuilder::simple(12, 1, 2);
        builder.tables = vec![(0, HUFFVAL.to_vec()), (1, HUFFVAL_REV.to_vec())];
        builder.table_ids = vec![0, 1];
        let decoded = decode(&builder.build(&samples, 6, 4)).expect("decode");
        assert_eq!(decoded.samples, samples);
    }

    #[test]
    fn decodes_restart_intervals() {
        // Row-aligned (interval == width) and non-aligned (interval straddles rows).
        for interval in [6usize, 4] {
            let samples = test_samples(6, 5, 1, 12);
            let mut builder = StreamBuilder::simple(12, 4, 1);
            builder.restart_interval = interval;
            let decoded = decode(&builder.build(&samples, 6, 5)).expect("decode");
            assert_eq!(decoded.samples, samples, "interval {interval}");
        }
        // More than 8 intervals: the RSTn sequence number must wrap modulo 8.
        let samples = test_samples(4, 12, 1, 8);
        let mut builder = StreamBuilder::simple(8, 2, 1);
        builder.restart_interval = 4;
        let decoded = decode(&builder.build(&samples, 4, 12)).expect("decode");
        assert_eq!(decoded.samples, samples);
    }

    /// A fully hand-computed stream (no shared helpers): 3x1, 8-bit, predictor 1, restart
    /// interval 2. Verifies the decoder against T.81 by hand — the first sample predicts
    /// `2^(P-1) = 128`, the second predicts from the left, and the sample after the restart
    /// marker predicts the default again (the reset), not its left neighbour.
    #[test]
    fn hand_computed_restart_stream_decodes_exactly() {
        #[rustfmt::skip]
        let stream = [
            0xFF, 0xD8, // SOI
            0xFF, 0xC3, 0x00, 0x0B, 8, 0x00, 0x01, 0x00, 0x03, 1, 0x01, 0x11, 0x00, // SOF3 3x1
            0xFF, 0xC4, 0x00, 0x24, 0x00, // DHT, Tc/Th = 0
            0, 0, 0, 15, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // BITS
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, // HUFFVAL
            0xFF, 0xDD, 0x00, 0x04, 0x00, 0x02, // DRI, Ri = 2
            0xFF, 0xDA, 0x00, 0x08, 1, 0x01, 0x00, 1, 0, 0x00, // SOS, Ss=1, Al=0
            // MCU 0: 100 - 128 = -28 -> ssss 5 (code 0101), mantissa (-29)&31 = 00011.
            // MCU 1: 101 - 100 = 1 -> ssss 1 (code 0001), mantissa 1. 14 bits + '11' padding:
            0b0101_0001, 0b1000_1111,
            0xFF, 0xD0, // RST0
            // MCU 2 (after reset): 50 - 128 = -78 -> ssss 7 (code 0111),
            // mantissa (-79)&127 = 0110001. 11 bits + '11111' padding:
            0b0111_0110, 0b0011_1111,
            0xFF, 0xD9, // EOI
        ];
        let decoded = decode(&stream).expect("decode");
        assert_eq!(
            (decoded.width, decoded.height, decoded.components),
            (3, 1, 1)
        );
        assert_eq!(decoded.samples, vec![100, 101, 50]);
    }

    /// The hand-computed restart stream above with its first interval's entropy bytes replaced.
    fn restart_stream_with_first_interval(interval: &[u8]) -> Vec<u8> {
        #[rustfmt::skip]
        let mut stream = vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xC3, 0x00, 0x0B, 8, 0x00, 0x01, 0x00, 0x03, 1, 0x01, 0x11, 0x00, // SOF3 3x1
            0xFF, 0xC4, 0x00, 0x24, 0x00, // DHT, Tc/Th = 0
            0, 0, 0, 15, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // BITS
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, // HUFFVAL
            0xFF, 0xDD, 0x00, 0x04, 0x00, 0x02, // DRI, Ri = 2
            0xFF, 0xDA, 0x00, 0x08, 1, 0x01, 0x00, 1, 0, 0x00, // SOS, Ss=1, Al=0
        ];
        stream.extend_from_slice(interval);
        // RST0, then MCU 2 as above (50 after the reset), then EOI.
        stream.extend_from_slice(&[0xFF, 0xD0, 0b0111_0110, 0b0011_1111, 0xFF, 0xD9]);
        stream
    }

    /// A whole entropy-coded byte the restart interval leaves unread means the `RSTn` marker is not
    /// where the interval ends, whether the interval's last byte was padded or ended exactly on
    /// a byte boundary — read-ahead past that byte must not make the marker look in place.
    #[test]
    fn an_unread_byte_before_a_restart_marker_is_rejected() {
        // 14 bits + '11' padding, as above.
        let padded = [0b0101_0001, 0b1000_1111];
        // MCU 1 as 105 instead: 105 - 100 = 5 -> ssss 3 (code 0011), mantissa 101 — 16 bits.
        let aligned = [0b0101_0001, 0b1001_1101];
        for (interval, second) in [(padded, 101), (aligned, 105)] {
            let stream = restart_stream_with_first_interval(&interval);
            let decoded = decode(&stream).expect("control stream decodes");
            assert_eq!(decoded.samples, vec![100, second, 50]);
            let mut extra = interval.to_vec();
            extra.push(0x00);
            let error = decode(&restart_stream_with_first_interval(&extra))
                .expect_err("unread byte before RST0");
            assert_eq!(
                error.static_message(),
                Some("JPEG: lossless JPEG missing or out-of-sequence restart marker")
            );
        }
    }

    /// The restart marker's modulo-8 sequence number is verified: RST1 where RST0 is due must
    /// fail rather than resynchronize silently.
    #[test]
    fn out_of_sequence_restart_marker_is_rejected() {
        let samples = test_samples(6, 2, 1, 8);
        let mut builder = StreamBuilder::simple(8, 1, 1);
        builder.restart_interval = 6;
        let mut stream = builder.build(&samples, 6, 2);
        // The only restart marker in the stream is FF D0; corrupt it to FF D1.
        let at = stream
            .windows(2)
            .position(|w| w == [0xFF, 0xD0])
            .expect("restart marker present");
        stream[at + 1] = 0xD1;
        assert!(decode(&stream).is_err());
    }

    #[test]
    fn scan_header_fields_are_validated() {
        let samples = test_samples(4, 3, 1, 12);
        let base = StreamBuilder::simple(12, 1, 1).build(&samples, 4, 3);
        // The scan tail is [Ss, Se, AhAl] just before the entropy data. SOS layout for one
        // component: FF DA | len(2) | Ns | Cs Td | Ss Se AhAl -> Ss sits at sos + 7.
        let sos = base
            .windows(2)
            .position(|w| w == [0xFF, 0xDA])
            .expect("SOS");
        let (ss_at, se_at, ahal_at) = (sos + 7, sos + 8, sos + 9);
        for bad_ss in [0u8, 8] {
            let mut s = base.clone();
            s[ss_at] = bad_ss;
            assert!(decode(&s).is_err(), "Ss = {bad_ss} must be rejected");
        }
        let mut s = base.clone();
        s[se_at] = 1; // Se must be 0
        assert!(decode(&s).is_err());
        let mut s = base.clone();
        s[ahal_at] = 0x10; // Ah must be 0
        assert!(decode(&s).is_err());
        let mut s = base.clone();
        s[ahal_at] = 12; // Al >= precision
        assert!(decode(&s).is_err());
        // The unmodified stream still decodes (the probe offsets are right).
        assert!(decode(&base).is_ok());
    }

    #[test]
    fn unsupported_shapes_are_rejected_as_unsupported() {
        let samples = test_samples(4, 3, 2, 12);
        let base = StreamBuilder::simple(12, 1, 2).build(&samples, 4, 3);

        // Subsampled component: patch the first component's H/V byte (SOF3 header).
        let mut s = base.clone();
        let sof = s.windows(2).position(|w| w == [0xFF, 0xC3]).expect("SOF3");
        s[sof + 11] = 0x21;
        assert!(matches!(
            decode(&s),
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));

        // Multi-scan: the scan lists fewer components than the frame (Ns=1 of 2). Rebuild the
        // SOS by hand: one component spec, fixed length.
        let mut s = base[..base
            .windows(2)
            .position(|w| w == [0xFF, 0xDA])
            .expect("SOS")]
            .to_vec();
        s.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 1, 0x01, 0x00, 1, 0, 0x00]);
        assert!(matches!(
            decode(&s),
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));

        // A non-SOF3 frame type.
        let mut s = base.clone();
        s[sof + 1] = 0xC0;
        assert!(matches!(
            decode(&s),
            Err(error) if error.kind() == gamut_core::ErrorKind::Unsupported
        ));

        // A duplicate SOF3 is malformed, not unsupported.
        let mut s = base.clone();
        let sof_seg = base[sof..sof + 2 + 8 + 3 * 2].to_vec();
        s.splice(sof..sof, sof_seg);
        assert!(matches!(
            decode(&s),
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
    }

    #[test]
    fn missing_referenced_table_is_rejected() {
        // The scan selects destination 1. Build a valid stream defining destinations 0 and 1,
        // then re-home the second table to destination 2, leaving Td = 1 dangling (the stream
        // layout is otherwise untouched).
        let samples = test_samples(4, 3, 1, 12);
        let mut builder = StreamBuilder::simple(12, 1, 1);
        builder.table_ids = vec![1];
        builder.tables = vec![(0, HUFFVAL.to_vec()), (1, HUFFVAL.to_vec())];
        let with_table = builder.build(&samples, 4, 3);
        assert!(decode(&with_table).is_ok(), "control stream must decode");
        let mut without = with_table;
        let dht = without
            .windows(2)
            .position(|w| w == [0xFF, 0xC4])
            .expect("DHT");
        // Second table's Tc/Th byte: after the 4-byte segment head and the first table's
        // 1 + 16 + 17 bytes.
        let second_dest = dht + 4 + 1 + 16 + HUFFVAL.len();
        assert_eq!(without[second_dest], 0x01, "probe must hit the Tc/Th byte");
        without[second_dest] = 0x02;
        assert!(decode(&without).is_err());
    }

    #[test]
    fn a_scan_table_selector_past_the_four_destinations_is_rejected_not_indexed() {
        // The `jpeg_decode` fuzz target's first finding (#1263): an SOS whose `Td` nibble is 7
        // indexed the four-slot table array and panicked. Table B.3 bounds `Td` to 0..=3, so 3
        // still selects a destination and 4 is refused before any table is looked up.
        let samples = test_samples(4, 3, 1, 12);
        let mut builder = StreamBuilder::simple(12, 1, 1);
        builder.table_ids = vec![3];
        builder.tables = vec![(3, HUFFVAL.to_vec())];
        let stream = builder.build(&samples, 4, 3);
        assert_eq!(decode(&stream).expect("Td = 3 decodes").samples, samples);
        let sos = stream.windows(2).position(|w| w == [MARKER, SOS]).unwrap();
        // FF DA, Ls (2), Ns, then Cs1 and its Td|Ta byte.
        assert_eq!(stream[sos + 6], 0x30, "probe must hit the Td|Ta byte");
        for td in [4u8, 7, 15] {
            let mut bad = stream.clone();
            bad[sos + 6] = td << 4;
            let err = decode(&bad).unwrap_err();
            assert_eq!(
                err.static_message(),
                Some("JPEG: scan Huffman table selector must be 0..=3"),
                "Td = {td}"
            );
        }
    }
    /// Differential conformance: the Adobe DNG SDK's own lossless-JPEG codec
    /// (`DecodeLosslessJPEG<Scalar>`, via `gamut_dng_oracle::decode_lossless_jpeg`) must decode
    /// the same streams to the same samples. This breaks the builder/decoder symmetry of the
    /// unit tests above: the SDK derives its predictions independently, so a boundary-rule or
    /// predictor bug on our side cannot cancel out.
    mod sdk_differential {
        use super::super::*;
        use super::{
            BITS_EVERY_LENGTH, HUFFVAL, HUFFVAL_REV, StreamBuilder, encode, every_category_row,
            test_samples,
        };

        fn assert_sdk_agrees(stream: &[u8], expected: &[u16], what: &str) {
            let ours = decode(stream).unwrap_or_else(|e| panic!("{what}: gamut decode: {e:?}"));
            assert_eq!(ours.samples, expected, "{what}: gamut decode");
            let theirs = gamut_dng_oracle::decode_lossless_jpeg(stream, expected.len())
                .unwrap_or_else(|e| panic!("{what}: SDK decode: {e}"));
            assert_eq!(ours.samples, theirs, "{what}: gamut vs SDK");
        }

        #[test]
        fn sdk_matches_our_encoder_output() {
            for &(w, h, c, precision) in &[
                (17usize, 9usize, 1usize, 12u16),
                (8, 8, 3, 16),
                (5, 4, 2, 8),
            ] {
                let samples = test_samples(w, h, c, precision);
                let stream = encode(&samples, w, h, c, precision).expect("encode");
                assert_sdk_agrees(&stream, &samples, "encoder output");
            }
        }

        /// A flat chunk at the default prediction `2^(P-1)` has every difference in category 0,
        /// so the fitted table is the degenerate one-code `BITS = 1 0 …` table
        /// (`encode_codes_a_single_category_in_one_bit` pins its bytes). The pseudo-random
        /// `test_samples` above never produce it; this puts that table in front of the SDK.
        #[test]
        fn sdk_matches_our_single_category_encoder_output() {
            for &(w, h, c, precision) in &[
                (3usize, 3usize, 1usize, 12u16),
                (17, 9, 1, 12),
                (8, 8, 3, 16),
                (5, 4, 2, 8),
            ] {
                let samples = vec![1u16 << (precision - 1); w * h * c];
                let stream = encode(&samples, w, h, c, precision).expect("encode");
                let dht = 2 + 2 + 8 + 3 * c; // SOI, then SOF3: marker plus `8 + 3·Nf` bytes
                assert_eq!(
                    stream[dht + 5..dht + 21],
                    [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                    "{w}x{h}x{c}@{precision}: one-code BITS",
                );
                assert_sdk_agrees(&stream, &samples, "single-category encoder output");
            }
        }

        /// The oracle's non-exporting entry point (`decode_lossless_jpeg_extent`) reaches the
        /// same decode as the exporting one: same stream in, same sample count out. The codec
        /// benchmark times the pair against each other to price the FFI export path, and that
        /// subtraction is only a price if the two decodes are otherwise identical.
        #[test]
        fn sdk_extent_entry_counts_the_same_samples_as_the_exporting_entry() {
            let samples = test_samples(8, 8, 3, 16);
            let stream = encode(&samples, 8, 8, 3, 16).expect("encode");
            let exported =
                gamut_dng_oracle::decode_lossless_jpeg(&stream, samples.len()).expect("SDK decode");
            let counted = gamut_dng_oracle::decode_lossless_jpeg_extent(&stream, samples.len())
                .expect("SDK extent decode");
            assert_eq!(counted, exported.len());
        }

        #[test]
        fn sdk_matches_every_predictor() {
            for predictor in 1..=7u8 {
                let samples = test_samples(9, 7, 1, 12);
                let stream = StreamBuilder::simple(12, predictor, 1).build(&samples, 9, 7);
                assert_sdk_agrees(&stream, &samples, &format!("predictor {predictor}"));
            }
        }

        #[test]
        fn sdk_matches_the_point_transform() {
            // The SDK's bare codec spools the *downshifted* values (its Pt upshift happens in
            // dng_read_image, above the codec); our decode returns them upshifted per §H.2.3.
            // So the comparison is on the downshifted domain: ours >> Pt == SDK.
            for &pt in &[1u16, 4] {
                let samples = test_samples(8, 5, 1, 12);
                let mut builder = StreamBuilder::simple(12, 4, 1);
                builder.pt = pt;
                let stream = builder.build(&samples, 8, 5);
                let ours = decode(&stream).expect("gamut decode");
                let expected: Vec<u16> = samples.iter().map(|&s| (s >> pt) << pt).collect();
                assert_eq!(ours.samples, expected, "Pt {pt}: gamut decode");
                let theirs = gamut_dng_oracle::decode_lossless_jpeg(&stream, expected.len())
                    .expect("SDK decode");
                let ours_down: Vec<u16> = ours.samples.iter().map(|&s| s >> pt).collect();
                assert_eq!(ours_down, theirs, "Pt {pt}: gamut (downshifted) vs SDK");
            }
        }

        #[test]
        fn sdk_matches_row_aligned_restarts() {
            // The SDK supports whole-row restart intervals only (restartInRows = Ri / width), so the
            // differential fixtures stay row-aligned; general intervals are covered by the internal
            // round-trip tests.
            for rows_per_interval in [1usize, 2] {
                let samples = test_samples(6, 6, 1, 12);
                let mut builder = StreamBuilder::simple(12, 5, 1);
                builder.restart_interval = 6 * rows_per_interval;
                let stream = builder.build(&samples, 6, 6);
                assert_sdk_agrees(
                    &stream,
                    &samples,
                    &format!("restart every {rows_per_interval} row(s)"),
                );
            }
        }

        #[test]
        fn sdk_matches_per_component_tables() {
            let samples = test_samples(6, 4, 2, 12);
            let mut builder = StreamBuilder::simple(12, 1, 2);
            builder.tables = vec![(0, HUFFVAL.to_vec()), (1, HUFFVAL_REV.to_vec())];
            builder.table_ids = vec![0, 1];
            let stream = builder.build(&samples, 6, 4);
            assert_sdk_agrees(&stream, &samples, "per-component tables");
        }

        /// Codes of every length 1..=16, so the SDK's own lookup-plus-`MAXCODE` decoder checks
        /// both halves of ours: the eight-bit lookup and the longer-code comparison.
        #[test]
        fn sdk_matches_codes_of_every_length() {
            let row = every_category_row();
            let mut builder = StreamBuilder::simple(16, 1, 1);
            builder.bits = BITS_EVERY_LENGTH;
            let stream = builder.build(&row, row.len(), 1);
            assert_sdk_agrees(&stream, &row, "codes of every length");
        }
    }
}
