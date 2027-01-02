//! A lazy, streaming IFD reader over any [`ReadAt`] source.
//!
//! Where [`read`](crate::read) eagerly materialises every value from a full in-memory slice,
//! [`IfdReader`] fetches only what is asked for: [`read_ifd`](IfdReader::read_ifd) reads a
//! directory *body* (count, entries, next pointer — one small contiguous span), leaving each
//! entry raw; a value's bytes are fetched and decoded on demand by [`value`](IfdReader::value).
//! Over a multi-hundred-MB camera file the parse therefore touches kilobytes — the header, the
//! directories on the path a decoder actually follows, and the values it actually reads.
//!
//! This module is **the** parser: the slice functions ([`read`](crate::read),
//! [`read_ifd_at`](crate::read_ifd_at)) are thin wrappers over an `IfdReader<&[u8]>`, the
//! sub-IFD tree walk exists only as [`IfdReader::read_tree`], and
//! [`read_audited`](crate::read_audited) takes any [`ReadAt`] source, so there is exactly one
//! directory-body walk and one set of
//! hostile-input guards (the chain loop/length guard, the sub-IFD depth/cycle guards) —
//! byte-accounting or robustness rules cannot drift between two copies.
//! `tests/robustness.rs` still drives both entry points over the hostile corpus as a
//! regression gate on the wrappers.

use std::collections::{BTreeMap, BTreeSet};

use gamut_core::{Error, ErrorKind, Result};

use crate::audit::AuditFinding;
use crate::reader::{ChainGuard, offset_at, read_header, resolve_pointers_with, u16_at};
use crate::segment::{Claim, SegmentMap, SpanKind};
use crate::value::UnknownValue;
use crate::{ByteOrder, Field, FieldType, Ifd, ReadAt, TiffFile, Value, Variant};

/// A lazy, streaming IFD reader: walks TIFF structure through positioned reads on a [`ReadAt`]
/// source instead of requiring the whole file as a slice.
///
/// Construct with [`open`](Self::open) for a headered TIFF/IFD stream, or
/// [`with_layout`](Self::with_layout) for a bare directory whose byte order and variant are
/// known from an enclosing container (a maker note, an embedded TIFF block).
///
/// The laziness contract: [`read_ifd`](Self::read_ifd) touches only the directory body,
/// [`value`](Self::value) only that value's span — over a multi-hundred-MB camera file the
/// whole parse reads kilobytes.
///
/// # What one reader copies
///
/// Over its lifetime a reader copies at most its source's length in directory bodies and
/// out-of-line values: every directory [`read_ifd`](Self::read_ifd) reads, and every out-of-line
/// value a decode ([`decode_ifd`](Self::decode_ifd) and its siblings,
/// [`read_file`](Self::read_file), [`read_tree`](Self::read_tree)) copies, is charged against that
/// length, and the read that would pass it fails with
/// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) before it allocates. A
/// directory is charged once per offset, its body when first read and its values when first
/// decoded whole, so reading or decoding it again is free. A value its source denies
/// ([`ReadAt::readable`]) is refused before it is charged or allocated, so it never spends budget
/// a readable value needs. A value whose read fails after that check stays charged, so the
/// buffers a reader allocates for values, read or not, total at most the budget. A decode that
/// fails, or a [lenient](Self::decode_ifd_lenient) one that skipped an entry, paid for only part
/// of its values, so the next decode of that offset — in any mode — is charged in full again.
/// [`value`](Self::value) is not charged: each call is the caller's own on-demand fetch, bounded
/// by the source's length.
///
/// [`with_copy_limit`](Self::with_copy_limit) caps that budget below the source's length, for a
/// source that addresses more bytes than it holds — a maker note placed at its offset in the
/// enclosing file's address space reports a length of that offset plus the note, though it holds
/// only the note. The cap only ever lowers the budget: the effective limit is the smaller of the
/// cap and the source's length.
///
/// TIFF 6.0 §7 ("No Duplicate Pointers", p. 26) says no data *should* be referenced from more than
/// one place, for field value offsets and offset fields alike, and that readers are under no
/// obligation to detect it. That "should" is what permits a reader to refuse shared values, not a
/// promise that no file shares them. The refusal comes only when the bytes counted more than once
/// exceed the bytes the reader never charges — the 8-byte header, and the pixel and thumbnail data
/// its directories point at but it does not copy — so a file sharing a few small values between
/// its pages stays far inside the bound. Without it, entries naming one blob copied it once each —
/// 65 535 tags and a 10 MB value copied about 650 GB — and directories at distinct but overlapping
/// offsets parsed one run of records again and again (#1316). What it stops accepting is a file
/// whose directories and values, counting each time one is named, need more bytes than the file
/// holds. Overlapping storage short of the bound still parses, report-not-reject (#262).
///
/// To keep that bound across a walk that reads many directories by hand — a sub-IFD walk, a
/// pointer resolved through [`resolve_subtree`](crate::resolve_subtree) — drive the whole walk
/// through one reader. [`read_ifd_at`](crate::read_ifd_at) opens a reader per call, so each call is
/// bounded alone.
#[derive(Debug)]
pub struct IfdReader<S> {
    source: S,
    order: ByteOrder,
    variant: Variant,
    first: u64,
    budget: CopyBudget,
}

/// The bytes an [`IfdReader`] has copied out of its source, held to a limit: the directory bodies
/// and out-of-line values its type docs say are charged.
#[derive(Debug, Default)]
struct CopyBudget {
    /// Bytes charged so far.
    spent: u64,
    /// The bytes that may be charged before [`cap`](Self::cap); `None` is the source's length.
    /// Only the [`audit`](crate::audit) walk sets it, so that a chain it reads through a
    /// [`Rebased`](crate::Rebased) view shares the whole file's budget — which may exceed the
    /// view's own length.
    limit: Option<u64>,
    /// The caller's cap from [`IfdReader::with_copy_limit`]; `None` is no cap. The bytes that may
    /// be charged are the smaller of this and `limit`, so a cap never raises the budget.
    cap: Option<u64>,
    /// The directory offsets whose bodies are charged.
    bodies: BTreeSet<u64>,
    /// The directory offsets whose values are charged.
    decoded: BTreeSet<u64>,
}

/// The refusal a reader gives past its copy budget (see [`IfdReader`]).
pub(crate) const OVER_BUDGET: &str =
    "TIFF: directories and values need more bytes than the input holds";

/// A decoded directory and what decoding it discarded: what
/// [`IfdReader::decode_ifd_reporting`] and [`IfdReader::decode_ifd_lenient`] return.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedIfd {
    /// The decoded directory.
    pub ifd: Ifd,
    /// One finding per entry the directory does not hold — shadowed by a later duplicate tag, or
    /// (lenient decode only) unreadable — in the order the method documents.
    pub findings: Vec<AuditFinding>,
}

/// A decoded directory and its next-IFD pointer: what
/// [`IfdReader::read_ifd_at_audited`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct ChainedIfd {
    /// The decoded directory.
    pub ifd: Ifd,
    /// The directory's next-IFD offset; `0` ends the chain.
    pub next: u64,
}

/// One directory read raw: entries undecoded, values unfetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawIfd {
    /// The absolute offset this directory was read from.
    pub offset: u64,
    /// The entries in on-disk order. TIFF 6.0 §2 requires ascending tags, but hostile files may
    /// not comply, so this preserves what the file said rather than sorting.
    pub entries: Vec<RawEntry>,
    /// The next-IFD offset (`0` if this is the last directory of its chain).
    pub next: u64,
}

impl RawIfd {
    /// Returns the first entry with `tag`, or `None` if absent.
    ///
    /// A linear scan: the on-disk order is untrusted, so no binary search is possible. (The
    /// eager [`Ifd`] keeps the *last* duplicate; a raw directory exposes all of them.)
    #[must_use]
    pub fn entry(&self, tag: u16) -> Option<&RawEntry> {
        self.entries.iter().find(|e| e.tag == tag)
    }
}

/// One undecoded IFD entry: the on-disk 12-byte (classic) or 20-byte (BigTIFF) record, with the
/// value/offset word kept as raw bytes in the file's byte order.
///
/// Keeping the word raw (rather than pre-decoding it as an integer) is what makes the later
/// [`IfdReader::value`] call byte-for-byte identical to the eager path: an inline value is
/// decoded from these bytes exactly as it would be from the entry record in the file — a
/// 3-byte inline `BYTE[3]` value has no integer meaning at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEntry {
    /// The 16-bit tag identifying the field.
    pub tag: u16,
    /// The raw on-disk field-type code — kept raw so unknown codes are representable; see
    /// [`field_type`](Self::field_type).
    pub type_code: u16,
    /// The declared value count (untrusted until sized against the source by
    /// [`IfdReader::value`]).
    pub count: u64,
    /// The absolute offset of this entry record, for diagnostics.
    pub offset: u64,
    /// The raw value/offset field in the file's byte order; classic TIFF fills `word[..4]`.
    word: [u8; 8],
}

impl RawEntry {
    /// The recognised field type, or `None` for an unknown code.
    ///
    /// An unknown-type entry cannot be decoded, but it is never dropped:
    /// [`IfdReader::decode_ifd`], [`IfdReader::read_file`], and [`IfdReader::value`] all
    /// preserve it verbatim as a [`Value::Unknown`], mirroring [`read`](crate::read).
    #[must_use]
    pub fn field_type(&self) -> Option<FieldType> {
        FieldType::from_code(self.type_code)
    }
}

impl<S: ReadAt> IfdReader<S> {
    /// Opens a TIFF/IFD stream: parses and validates the header (byte-order mark, magic, and —
    /// for BigTIFF — the fixed offset-size/reserved fields), like [`read_header`].
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// header is not valid, or an [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the
    /// source fails.
    pub fn open(mut source: S) -> Result<Self> {
        // Read exactly the 8-byte classic header first; only a BigTIFF magic (43, in either
        // byte order) needs the rest of its 16-byte header. Fetching precisely what the parse
        // consumes keeps a tracked read ledger byte-exact — a blanket 16-byte probe would
        // "read" 8 bytes of a classic file's first directory that no structure claims.
        let len = source.len()?;
        let mut head = [0u8; 16];
        // Both casts take a value `min` has held to at most 16, and `big` implies `len >= 8`, so
        // `rest` is 0..=8 and every slice below stays inside the 16-byte `head`.
        let first8 = len.min(8) as usize;
        source.read_exact_at(0, &mut head[..first8])?;
        let big = first8 == 8 && (head[2..4] == [0x2b, 0x00] || head[2..4] == [0x00, 0x2b]);
        let head_len = if big {
            let rest = (len.min(16) as usize) - 8;
            source.read_exact_at(8, &mut head[8..8 + rest])?;
            8 + rest
        } else {
            first8
        };
        let header = read_header(&head[..head_len])?;
        Ok(Self {
            source,
            order: header.order,
            variant: header.variant,
            first: header.first_ifd,
            budget: CopyBudget::default(),
        })
    }

    /// Wraps a source that carries **no header** — a maker-note mini-IFD, or any directory
    /// whose byte order and variant are known from an enclosing container. The first-IFD offset
    /// is `0` (meaning "none"); drive the reader with [`read_ifd`](Self::read_ifd) at explicit
    /// offsets, typically over a [`Rebased`](crate::Rebased) source so the directory's internal
    /// offsets resolve.
    #[must_use]
    pub fn with_layout(source: S, order: ByteOrder, variant: Variant) -> Self {
        Self {
            source,
            order,
            variant,
            first: 0,
            budget: CopyBudget::default(),
        }
    }

    /// Starts this reader's copy budget at `spent` bytes of `limit`, rather than at none of the
    /// source's length: how the [`audit`](crate::audit) walk carries one budget across the
    /// readers it opens.
    pub(crate) fn with_budget(mut self, spent: u64, limit: u64) -> Self {
        self.budget.spent = spent;
        self.budget.limit = Some(limit);
        self
    }

    /// Caps this reader's copy budget (see [`IfdReader`]) at `limit` bytes. The cap only lowers
    /// the budget, never raises it: the charged bytes total at most the smaller of `limit` and the
    /// source's length, and a second call keeps the smaller of the two caps.
    ///
    /// What is charged: a directory's body the first time its offset is read, and the out-of-line
    /// values a decode copies until that offset has been decoded whole once. Reading a directory
    /// again, or decoding again an offset already decoded whole, is not charged. A decode that
    /// failed, or a lenient one that skipped an entry, did not pay in full, so the next decode of
    /// that offset is charged in full again. [`value`](Self::value) is not charged, so the cap
    /// does not bound it; each call is bounded by the source's length alone.
    ///
    /// For a source whose length counts bytes it does not hold — a maker note read in the
    /// enclosing file's offset space, its length the note's offset plus the note's size — cap the
    /// reader at the bytes the source does hold, so the bound scales with them rather than with a
    /// file-chosen offset. Once the cap is spent, the read or decode that would pass it fails with
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput).
    #[must_use]
    pub fn with_copy_limit(mut self, limit: u64) -> Self {
        self.budget.cap = Some(self.budget.cap.map_or(limit, |cap| cap.min(limit)));
        self
    }

    /// The bytes this reader's copy budget has charged, including any it started with.
    pub(crate) fn spent(&self) -> u64 {
        self.budget.spent
    }

    /// Charges `bytes` to the copy budget, or refuses them if the total would pass its limit.
    fn charge(&mut self, bytes: u64) -> Result<()> {
        let limit = match self.budget.limit {
            Some(limit) => limit,
            None => self.source.len()?,
        };
        let limit = self.budget.cap.map_or(limit, |cap| cap.min(limit));
        match self.budget.spent.checked_add(bytes) {
            Some(spent) if spent <= limit => {
                self.budget.spent = spent;
                Ok(())
            }
            _ => Err(Error::invalid_input(env!("CARGO_PKG_NAME"), OVER_BUDGET)),
        }
    }

    /// The byte order the stream was written in.
    #[must_use]
    pub fn order(&self) -> ByteOrder {
        self.order
    }

    /// Whether the stream is classic TIFF or BigTIFF.
    #[must_use]
    pub fn variant(&self) -> Variant {
        self.variant
    }

    /// The header's first-IFD offset (`0` when constructed with
    /// [`with_layout`](Self::with_layout)).
    #[must_use]
    pub fn first_ifd_offset(&self) -> u64 {
        self.first
    }

    /// Reads the directory at `offset`: its raw entries and next-IFD offset, in two small
    /// positioned reads (the count field, then the body). Values are neither fetched nor
    /// decoded.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// directory is truncated, extends past the end of the source, or its entry count overflows;
    /// an [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the source fails.
    pub fn read_ifd(&mut self, offset: u64) -> Result<RawIfd> {
        self.read_ifd_body(offset, true)
    }

    /// Reads the directory at `offset` as one the format defines **without** a next-IFD
    /// pointer: its entry count and raw entries, and nothing after them. The returned
    /// [`RawIfd::next`] is `0`.
    ///
    /// Some maker-note dialects store a bare directory that ends right after its last entry
    /// (exiv2 builds Sony type-1 and Panasonic notes with `hasNext = false`). Reading those with
    /// [`read_ifd`](Self::read_ifd) would either refuse a note that ends at its last entry or
    /// read 4 (classic) / 8 (BigTIFF) bytes that are not part of the directory. Here those bytes
    /// are neither bounds-checked, counted in the body, nor fetched; every other check is
    /// [`read_ifd`](Self::read_ifd)'s.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// count or entries are truncated, extend past the end of the source, or the entry count
    /// overflows; an [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the source fails.
    pub fn read_ifd_unterminated(&mut self, offset: u64) -> Result<RawIfd> {
        self.read_ifd_body(offset, false)
    }

    /// The one directory-body read behind [`read_ifd`](Self::read_ifd) and
    /// [`read_ifd_unterminated`](Self::read_ifd_unterminated): `has_next` says whether the
    /// directory carries a next-IFD pointer after its entries.
    fn read_ifd_body(&mut self, offset: u64, has_next: bool) -> Result<RawIfd> {
        let entry_size = self.variant.entry_size() as u64;
        let count_size = self.variant.count_size() as u64;
        // The next-IFD pointer's bytes, or none: an unterminated directory ends at its last entry.
        let pointer_size = if has_next {
            self.variant.offset_size() as u64
        } else {
            0
        };
        let len = self.source.len()?;

        let mut count_buf = [0u8; 8];
        self.source
            .read_exact_at(offset, &mut count_buf[..count_size as usize])?;
        let count = match self.variant {
            Variant::Classic => u64::from(self.order.u16([count_buf[0], count_buf[1]])),
            #[cfg(feature = "bigtiff")]
            Variant::Big => self.order.u64(count_buf),
        };

        // Checked in u64 end to end (no `usize` truncation): a hostile 8-byte BigTIFF count can
        // overflow the multiply, and any of the sums can wrap near u64::MAX.
        let entries_start = offset.checked_add(count_size).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: IFD entry count overflow")
        })?;
        let body_size = count
            .checked_mul(entry_size)
            .and_then(|n| n.checked_add(pointer_size))
            .ok_or_else(|| {
                Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: IFD entry count overflow")
            })?;
        let body_end = entries_start.checked_add(body_size).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: IFD entry count overflow")
        })?;
        // Bound the directory to the source *before* allocating, so a corrupt count fails fast;
        // this also bounds the body buffer and entry vector by the source length.
        if body_end > len {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: IFD extends past end of file",
            ));
        }
        let body_len = usize::try_from(body_size).map_err(|_| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: IFD entry count overflow")
        })?;
        // Charged once per offset (see `IfdReader`), and recorded only once the charge holds, so
        // a refused directory is refused again rather than read free the second time. The sum
        // cannot overflow: `body_end` already holds it.
        if !self.budget.bodies.contains(&offset) {
            self.charge(count_size + body_size)?;
            self.budget.bodies.insert(offset);
        }
        let mut body = vec![0u8; body_len];
        self.source.read_exact_at(entries_start, &mut body)?;

        // `body` is exactly `count` records and then the pointer, which is shorter than a record
        // (4 < 12, 8 < 20): the records are its whole chunks and the pointer the remainder, so
        // the walk is bounded by the bytes read rather than by the declared count.
        let records = body.chunks_exact(self.variant.entry_size());
        let pointer = records.remainder();
        // A record is tag (2), type (2), count and value word (one offset width each).
        let word_at = 4 + self.variant.offset_size();
        let mut entries = Vec::with_capacity(records.len());
        let mut record_at = entries_start;
        for record in records {
            let mut word = [0u8; 8];
            for (to, from) in word.iter_mut().zip(record.iter().skip(word_at)) {
                *to = *from;
            }
            entries.push(RawEntry {
                tag: u16_at(record, 0, self.order)?,
                type_code: u16_at(record, 2, self.order)?,
                count: offset_at(record, 4, self.order, self.variant)?,
                offset: record_at,
                word,
            });
            // Cannot overflow: every record ends by `body_end`, which the checks above hold.
            record_at += entry_size;
        }
        let next = if has_next {
            offset_at(pointer, 0, self.order, self.variant)?
        } else {
            0
        };
        Ok(RawIfd {
            offset,
            entries,
            next,
        })
    }

    /// Fetches (if out of line) and decodes `entry`'s value.
    ///
    /// An entry whose field-type code is unrecognised yields a verbatim [`Value::Unknown`]
    /// (nothing is fetched — its payload cannot be sized), matching the eager readers.
    ///
    /// The value is not charged to the reader's copy budget (see [`IfdReader`]): each call copies
    /// at most the source's length, and how often to make it is the caller's choice.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error for a
    /// count overflow or an out-of-bounds value offset, or an
    /// [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the source fails.
    pub fn value(&mut self, entry: &RawEntry) -> Result<Value> {
        let Some(ty) = entry.field_type() else {
            return Ok(Value::Unknown(self.unknown_value(entry)?));
        };
        self.fetch_value(entry, ty, 0, None, false)
    }

    /// Captures an unknown-type entry's record verbatim (see [`Value::Unknown`]).
    fn unknown_value(&self, entry: &RawEntry) -> Result<UnknownValue> {
        let width = self.variant.offset_size();
        UnknownValue::new(
            entry.type_code,
            entry.count,
            &entry.word[..width],
            self.order,
            self.variant,
        )
    }

    /// The absolute offset of `entry`'s out-of-line value, or `None` if the value packs inline.
    ///
    /// `None` also for an unrecognised field type, whose byte length cannot be sized. The
    /// offset is *declared*, not validated — it may lie outside the source.
    #[must_use]
    pub fn value_offset(&self, entry: &RawEntry) -> Option<u64> {
        let ty = entry.field_type()?;
        // u128 so a hostile 64-bit count cannot wrap the multiply into "inline".
        let byte_len = u128::from(entry.count) * ty.size() as u128;
        if byte_len <= self.variant.inline_threshold() as u128 {
            return None;
        }
        Some(self.word_offset(entry))
    }

    /// Iterates the top-level IFD chain from the first-IFD offset, yielding each directory raw.
    ///
    /// The walk carries the same guards as [`read`](crate::read) — a repeated offset (loop) or
    /// a runaway chain is a typed error — and the iterator fuses after the first error.
    pub fn ifds(&mut self) -> IfdChain<'_, S> {
        IfdChain {
            next: self.first,
            reader: self,
            guard: ChainGuard::new(),
            done: false,
        }
    }

    /// Decodes every entry of `raw` into an [`Ifd`] — unknown field types are preserved
    /// verbatim as [`Value::Unknown`] and a duplicate tag keeps the last occurrence, the same
    /// semantics as the eager readers. The earlier occurrences are dropped without a signal here;
    /// [`decode_ifd_reporting`](Self::decode_ifd_reporting) returns the same directory and names
    /// them.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if a
    /// value is truncated or its offset is out of bounds, or an
    /// [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the source fails.
    pub fn decode_ifd(&mut self, raw: &RawIfd) -> Result<Ifd> {
        self.decode_ifd_inner(raw, None, None)
    }

    /// [`decode_ifd`](Self::decode_ifd), plus what it discarded: one
    /// [`AuditFinding::ShadowedEntry`] per entry the decoded [`Ifd`] does not hold because a later
    /// entry repeats its tag, in on-disk order. A directory with one entry per tag — every
    /// conforming one (TIFF 6.0 §2) — reports nothing.
    ///
    /// The [`Ifd`] is exactly the one `decode_ifd` returns; only the signal is added. It holds one
    /// value per tag, so writing it back emits the survivor alone and the findings are the only
    /// record that the shadowed entries existed (see [`AuditFinding::ShadowedEntry`]).
    ///
    /// # Errors
    ///
    /// As [`decode_ifd`](Self::decode_ifd): a shadowed entry's value is still decoded, so a
    /// malformed one fails the directory just as it does there.
    pub fn decode_ifd_reporting(&mut self, raw: &RawIfd) -> Result<DecodedIfd> {
        let ifd = self.decode_ifd_inner(raw, None, None)?;
        let mut findings = Vec::new();
        report_shadowed(raw.offset, raw.entries.iter(), 0, &mut findings);
        Ok(DecodedIfd { ifd, findings })
    }

    /// [`decode_ifd_reporting`](Self::decode_ifd_reporting) that **recovers** instead of failing:
    /// an entry whose value cannot be read is skipped and named by an
    /// [`AuditFinding::UnreadableEntry`], and the rest of the directory is still returned.
    ///
    /// Recovery is opted into per call, not per reader. Every other entry point —
    /// [`decode_ifd`](Self::decode_ifd), [`read_file`](Self::read_file), the slice readers and the
    /// [`audit`](crate::audit) walk — keeps failing the directory on such an entry, so a codec that
    /// relies on that keeps it without saying so, and only a caller that asks receives a partial
    /// directory.
    ///
    /// The result is exactly `decode_ifd_reporting` over `raw` with the unreadable entries removed:
    /// the findings are one [`UnreadableEntry`](AuditFinding::UnreadableEntry) per skipped entry in
    /// on-disk order, then that call's [`ShadowedEntry`](AuditFinding::ShadowedEntry) findings.
    /// So a skipped entry shadows nothing — a duplicate tag keeps its last *readable* occurrence —
    /// and on any directory `decode_ifd_reporting` accepts, the two return the same value.
    ///
    /// **Round trip.** The returned [`Ifd`] lacks every skipped field, so writing it back emits a
    /// well-formed directory without them; the findings are the only record that they existed.
    ///
    /// # Errors
    ///
    /// Only a failure the bytes do not explain: an [`ErrorKind::Io`](gamut_core::ErrorKind::Io)
    /// error from the source is propagated unchanged, because skipping an entry over a transport
    /// failure would report a readable file as damaged. An
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) failure is always
    /// recovered.
    pub fn decode_ifd_lenient(&mut self, raw: &RawIfd) -> Result<DecodedIfd> {
        let mut skipped = Vec::new();
        let ifd = self.decode_ifd_inner(raw, None, Some(&mut skipped))?;
        let mut findings: Vec<AuditFinding> = skipped
            .iter()
            .map(|entry| AuditFinding::UnreadableEntry {
                ifd: raw.offset,
                tag: entry.tag,
                offset: entry.offset,
            })
            .collect();
        let gone: BTreeSet<u64> = skipped.iter().map(|entry| entry.offset).collect();
        let kept = raw.entries.iter().filter(|e| !gone.contains(&e.offset));
        report_shadowed(raw.offset, kept, 0, &mut findings);
        Ok(DecodedIfd { ifd, findings })
    }

    /// Eagerly parses the whole top-level chain — [`read`](crate::read)'s streaming equivalent:
    /// `IfdReader::open(data)?.read_file()? == read(data)?` for any input, `Ok` or `Err`.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error under the
    /// same conditions as [`read`](crate::read) (including "no IFD" for an empty chain — which a
    /// [`with_layout`](Self::with_layout) reader always has), or an
    /// [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the source fails.
    pub fn read_file(&mut self) -> Result<TiffFile> {
        self.read_chain(None, None)
    }

    /// Like [`read_file`](Self::read_file), but additionally follows the given sub-IFD **pointer
    /// tags**, reconstructing the directory tree that [`write`](crate::write) flattens: each
    /// pointer field is replaced by a [`sub_ifds`](Ifd::sub_ifds) group holding its parsed
    /// children, recursively. Only directory bodies and the values they reference are read.
    ///
    /// The caller names the pointer tags because the structure alone cannot: which `LONG` tags
    /// hold directory offsets is tag *semantics* (e.g. `SubIFDs` 330, `ExifIFD` 34665, `GPSInfo`
    /// 34853, `Interoperability` 40965), which lives in the consuming codec. A named tag whose
    /// value is not an offset array (`LONG`, or BigTIFF `LONG8`/`IFD8`) is left in place as a
    /// regular field.
    ///
    /// This is [`write`](crate::write)'s inverse:
    /// `IfdReader::open(&write(&file)?[..])?.read_tree(tags)? == file` for any tree whose pointer
    /// tags are all named in `tags`. For per-pointer control (e.g. tolerating a malformed child),
    /// follow pointers manually with [`read_ifd`](Self::read_ifd) or
    /// [`resolve_subtree`](crate::resolve_subtree).
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error under the
    /// same conditions as [`read_file`](Self::read_file), or if the pointer graph is not a tree: a
    /// repeated or self-referential child offset, or nesting deeper than 16 levels
    /// ([`SubtreeScope::MAX_DEPTH`](crate::SubtreeScope::MAX_DEPTH) below each page); or if the
    /// pointers reach more than 65,536 sub-IFDs in all, counted across every page (the walk's
    /// directory budget, which bounds what a hostile pointer array can make the read parse). An
    /// [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error is returned if the source fails.
    pub fn read_tree(&mut self, pointer_tags: &[u16]) -> Result<TiffFile> {
        let mut file = self.read_file()?;
        // One visited set across every page, so two pages claiming one directory fail too.
        let mut visited = BTreeSet::new();
        let scope = crate::SubtreeScope::new(pointer_tags, pointer_tags);
        let mut fetch = |off: u64| {
            let raw = self.read_ifd(off)?;
            self.decode_ifd(&raw)
        };
        for ifd in &mut file.ifds {
            resolve_pointers_with(&mut fetch, ifd, scope, &mut visited, 0)?;
        }
        Ok(file)
    }

    /// Like [`read_file`](Self::read_file) but records **typed** byte-range claims into `map`:
    /// the header, every directory body, and every out-of-line value span, each tagged with a
    /// [`SpanKind`] and [`Claim::Parsed`].
    ///
    /// Drive it over a [`Tracked`](crate::Tracked) source and pass the ledger to
    /// [`SegmentMap::finish`] to machine-check the claims against the bytes physically read.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error under the
    /// same conditions as [`read_file`](Self::read_file).
    pub fn read_file_audited(&mut self, map: &mut SegmentMap) -> Result<TiffFile> {
        self.read_chain(Some(map), None)
    }

    /// Like `read_ifd` + `decode_ifd` with typed byte-range claims into `map`, mirroring
    /// [`read_file_audited`](Self::read_file_audited) for a sub-IFD reached via a pointer tag;
    /// returns the decoded directory with its next-IFD offset.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// directory or a value is out of bounds or truncated, or an
    /// [`ErrorKind::Io`](gamut_core::ErrorKind::Io) error if the source fails.
    pub fn read_ifd_at_audited(&mut self, offset: u64, map: &mut SegmentMap) -> Result<ChainedIfd> {
        let raw = self.read_ifd(offset)?;
        let ifd = self.decode_ifd_inner(&raw, Some(map), None)?;
        Ok(ChainedIfd {
            ifd,
            next: raw.next,
        })
    }

    /// [`read_ifd_at_audited`](Self::read_ifd_at_audited) for the [`audit`](crate::audit) walk,
    /// which also records the directory's shadowed entries and its string fields that are not UTF-8
    /// into `findings` — at `base` plus their offset, so a chain read through a
    /// [`Rebased`](crate::Rebased) view reports physical positions. Nothing is recorded for a
    /// directory that fails to decode.
    pub(crate) fn read_ifd_at_reporting(
        &mut self,
        offset: u64,
        map: &mut SegmentMap,
        findings: &mut Vec<AuditFinding>,
        base: u64,
    ) -> Result<ChainedIfd> {
        let raw = self.read_ifd(offset)?;
        let ifd = self.decode_ifd_inner(&raw, Some(map), None)?;
        report_shadowed(raw.offset, raw.entries.iter(), base, findings);
        report_non_utf8_text(&raw, &ifd, base, findings);
        Ok(ChainedIfd {
            ifd,
            next: raw.next,
        })
    }

    /// The underlying source — how a codec reads its strip/tile/blob bytes (which this crate
    /// never interprets) through the same handle it parses structure with.
    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    /// Unwraps the reader, returning the source.
    #[must_use]
    pub fn into_inner(self) -> S {
        self.source
    }

    /// The eager top-level walk behind [`read_file`](Self::read_file), its audited variant
    /// (header, per-directory body, and value-span claims), and the [`audit`](crate::audit) walk,
    /// which also asks for each directory's shadowed entries and string fields that are not UTF-8.
    pub(crate) fn read_chain(
        &mut self,
        mut map: Option<&mut SegmentMap>,
        mut findings: Option<&mut Vec<AuditFinding>>,
    ) -> Result<TiffFile> {
        if let Some(m) = map.as_deref_mut() {
            m.claim(
                0,
                self.variant.header_size() as u64,
                SpanKind::Header,
                Claim::Parsed,
            );
        }
        let mut ifds = Vec::new();
        let mut guard = ChainGuard::new();
        let mut offset = self.first;
        while offset != 0 {
            guard.admit(offset)?;
            let raw = self.read_ifd(offset)?;
            let ifd = self.decode_ifd_inner(&raw, map.as_deref_mut(), None)?;
            if let Some(sink) = findings.as_deref_mut() {
                report_shadowed(raw.offset, raw.entries.iter(), 0, sink);
                report_non_utf8_text(&raw, &ifd, 0, sink);
            }
            ifds.push(ifd);
            offset = raw.next;
        }
        if ifds.is_empty() {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: file has no IFD",
            ));
        }
        Ok(TiffFile {
            order: self.order,
            variant: self.variant,
            ifds,
        })
    }

    /// Decodes `raw`'s entries with optional byte-range claims: unknown types preserved
    /// verbatim (their record sits inside the body claim; their unsizable payload deliberately
    /// stays unclaimed), last duplicate wins, out-of-line spans claimed only after a successful
    /// decode.
    ///
    /// With a `skipped` sink the decode recovers: an entry whose value fails with an
    /// [`ErrorKind::InvalidInput`] error is pushed there and left out of the [`Ifd`] instead of
    /// failing the directory. Any other error kind — a transport failure — still propagates.
    /// (An unknown-type entry cannot fail: its word is always the variant's offset width.)
    fn decode_ifd_inner<'r>(
        &mut self,
        raw: &'r RawIfd,
        mut map: Option<&mut SegmentMap>,
        mut skipped: Option<&mut Vec<&'r RawEntry>>,
    ) -> Result<Ifd> {
        if let Some(m) = map.as_deref_mut() {
            // The directory body — count field, entry records (inline values included), and the
            // next-IFD pointer — is one contiguous span, exactly as `read_ifd` fetched it.
            let body = self.variant.count_size() as u64
                + raw.entries.len() as u64 * self.variant.entry_size() as u64
                + self.variant.offset_size() as u64;
            m.claim(
                raw.offset,
                body,
                SpanKind::IfdBody { ifd: raw.offset },
                Claim::Parsed,
            );
        }
        // A directory's values are charged the first time it is decoded whole (see `IfdReader`);
        // one that fails to decode, or whose lenient decode skipped an entry, is charged again
        // next time, so a retry cannot copy uncharged what the first decode never paid for.
        let charge = !self.budget.decoded.contains(&raw.offset);
        let mut whole = true;
        // Collected in file order and sorted once (`Ifd::from_fields`), which keeps `Ifd::set`'s
        // last-wins without its per-entry insert into a sorted list.
        let mut fields = Vec::with_capacity(raw.entries.len());
        for entry in &raw.entries {
            let Some(ty) = entry.field_type() else {
                let value = Value::Unknown(self.unknown_value(entry)?);
                fields.push(Field {
                    tag: entry.tag,
                    value,
                });
                continue;
            };
            match self.fetch_value(entry, ty, raw.offset, map.as_deref_mut(), charge) {
                Ok(value) => fields.push(Field {
                    tag: entry.tag,
                    value,
                }),
                Err(e) => match skipped.as_deref_mut() {
                    Some(sink) if e.kind() == ErrorKind::InvalidInput => {
                        sink.push(entry);
                        whole = false;
                    }
                    _ => return Err(e),
                },
            }
        }
        if whole {
            self.budget.decoded.insert(raw.offset);
        }
        Ok(Ifd::from_fields(fields))
    }

    /// Fetches and decodes one entry's value: inline straight from the raw word, out of line
    /// via a bounds-checked positioned read. With a map, the out-of-line on-disk span
    /// (`count * type size`, padding included) is claimed after a successful decode. With
    /// `charge`, an out-of-line value the source does not deny ([`ReadAt::readable`]) is charged
    /// to the copy budget before it is allocated, and stays charged when the read then fails.
    fn fetch_value(
        &mut self,
        entry: &RawEntry,
        ty: FieldType,
        ifd_offset: u64,
        map: Option<&mut SegmentMap>,
        charge: bool,
    ) -> Result<Value> {
        let count = usize::try_from(entry.count).map_err(|_| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: field length overflow")
        })?;
        let byte_len = count.checked_mul(ty.size()).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "TIFF: field length overflow")
        })?;
        let inline = self.variant.inline_threshold();
        if byte_len <= inline {
            // Byte-for-byte the eager path's inline decode: the word kept the file's byte
            // order, and the window is the full inline width, exactly like the entry record.
            return Value::decode(ty, count, &entry.word[..inline], self.order);
        }
        let voff = self.word_offset(entry);
        let len = self.source.len()?;
        // The two-error distinction the slice path makes: an offset past the end is one thing,
        // a value that starts in bounds but runs past the end is another. Checking the span
        // *before* allocating also keeps a hostile count from becoming an allocation bomb.
        if voff > len {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: value offset out of bounds",
            ));
        }
        // The span must end within the source's length *and* be one the source admits, both
        // before the charge and the allocation: a placed source's length admits bytes it cannot
        // read, and a value there must cost nothing (#1277). The length check stays beside
        // `readable` so an override can only narrow the span, never widen it past `len`.
        let end = voff.checked_add(byte_len as u64);
        if end.is_none_or(|end| end > len) || !self.source.readable(voff, byte_len as u64)? {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "TIFF: field value out of bounds",
            ));
        }
        // Charged before it is allocated, and kept when the read then fails: every buffer a
        // decode allocates is charged, so failed reads cannot allocate past the budget either
        // (#1277). A source that knows it cannot read a span denies it above, before the charge.
        if charge {
            self.charge(byte_len as u64)?;
        }
        let mut bytes = vec![0u8; byte_len];
        self.source.read_exact_at(voff, &mut bytes)?;
        let value = Value::decode(ty, count, &bytes, self.order)?;
        if let Some(m) = map {
            m.claim(
                voff,
                byte_len as u64,
                SpanKind::Value {
                    ifd: ifd_offset,
                    tag: entry.tag,
                },
                Claim::Parsed,
            );
        }
        Ok(value)
    }

    /// Decodes the entry's raw word as a value offset (`u32` classic, `u64` BigTIFF).
    fn word_offset(&self, entry: &RawEntry) -> u64 {
        match self.variant {
            Variant::Classic => u64::from(self.order.u32([
                entry.word[0],
                entry.word[1],
                entry.word[2],
                entry.word[3],
            ])),
            #[cfg(feature = "bigtiff")]
            Variant::Big => self.order.u64(entry.word),
        }
    }
}

/// Appends an [`AuditFinding::ShadowedEntry`] for every one of `entries` (directory `ifd`'s, in
/// on-disk order) that a later one repeats the tag of — the ones [`Ifd::set`]'s last-wins leaves
/// out of the decoded directory — in on-disk order, with both offsets shifted by `base`.
///
/// `entries` is every entry the decode kept: all of them, except under
/// [`IfdReader::decode_ifd_lenient`], whose skipped entries were never set and so shadow nothing.
///
/// One backwards pass over a set of the tags already seen, so a hostile 65 535-entry directory
/// costs a linear scan rather than a quadratic one.
fn report_shadowed<'r>(
    ifd: u64,
    entries: impl DoubleEndedIterator<Item = &'r RawEntry>,
    base: u64,
    findings: &mut Vec<AuditFinding>,
) {
    let mut later = BTreeSet::new();
    let start = findings.len();
    for entry in entries.rev() {
        if !later.insert(entry.tag) {
            findings.push(AuditFinding::ShadowedEntry {
                ifd: base + ifd,
                tag: entry.tag,
                offset: base + entry.offset,
            });
        }
    }
    findings[start..].reverse();
}

/// Appends an [`AuditFinding::NonUtf8Ascii`] for every [`Value::NonUtf8Ascii`] in `ifd`, the whole
/// decode of `raw`, and an [`AuditFinding::InvalidUtf8`] for every [`Value::InvalidUtf8`], in tag
/// order, with both offsets shifted by `base`.
///
/// The entry named is the last one under its tag, the one [`Ifd::set`]'s last-wins keeps. The
/// offsets are collected in one pass, and only when there is a field to name, so a directory full
/// of them costs no scan per field.
fn report_non_utf8_text(raw: &RawIfd, ifd: &Ifd, base: u64, findings: &mut Vec<AuditFinding>) {
    let mut fields = ifd
        .fields()
        .iter()
        .filter(|field| matches!(field.value, Value::NonUtf8Ascii(_) | Value::InvalidUtf8(_)))
        .peekable();
    if fields.peek().is_none() {
        return;
    }
    let kept: BTreeMap<u16, u64> = raw.entries.iter().map(|e| (e.tag, e.offset)).collect();
    let ifd = base + raw.offset;
    findings.extend(fields.filter_map(|field| {
        let tag = field.tag;
        let offset = base + kept.get(&tag)?;
        Some(match field.value {
            Value::InvalidUtf8(_) => AuditFinding::InvalidUtf8 { ifd, tag, offset },
            _ => AuditFinding::NonUtf8Ascii { ifd, tag, offset },
        })
    }));
}

/// Iterator over a top-level IFD chain, from [`IfdReader::ifds`]. Yields each directory raw;
/// fuses (returns `None` forever) after the first error.
#[derive(Debug)]
pub struct IfdChain<'a, S> {
    reader: &'a mut IfdReader<S>,
    next: u64,
    guard: ChainGuard,
    done: bool,
}

impl<S: ReadAt> Iterator for IfdChain<'_, S> {
    type Item = Result<RawIfd>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done || self.next == 0 {
            return None;
        }
        if let Err(e) = self.guard.admit(self.next) {
            self.done = true;
            return Some(Err(e));
        }
        match self.reader.read_ifd(self.next) {
            Ok(raw) => {
                self.next = raw.next;
                Some(Ok(raw))
            }
            Err(e) => {
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{read, write};

    fn classic_le(ifds: Vec<Ifd>) -> Vec<u8> {
        write(&TiffFile {
            order: ByteOrder::LittleEndian,
            variant: Variant::Classic,
            ifds,
        })
        .expect("write")
    }

    #[test]
    fn open_parses_headers_like_the_slice_reader() {
        let r = IfdReader::open(&b"II\x2a\x00\x08\x00\x00\x00"[..]).expect("classic header");
        assert_eq!(r.order(), ByteOrder::LittleEndian);
        assert_eq!(r.variant(), Variant::Classic);
        assert_eq!(r.first_ifd_offset(), 8);
        assert!(IfdReader::open(&b"II\x2a"[..]).is_err()); // too short
        assert!(IfdReader::open(&b"XX\x2a\x00\x08\x00\x00\x00"[..]).is_err()); // bad BOM
    }

    #[cfg(feature = "bigtiff")]
    #[test]
    fn open_parses_bigtiff_headers() {
        let head = b"II\x2b\x00\x08\x00\x00\x00\x10\x00\x00\x00\x00\x00\x00\x00";
        let r = IfdReader::open(&head[..]).expect("bigtiff header");
        assert_eq!(r.variant(), Variant::Big);
        assert_eq!(r.first_ifd_offset(), 16);
        // A BigTIFF magic with a truncated header is rejected exactly like the slice path.
        assert!(IfdReader::open(&b"II\x2b\x00\x08\x00\x00\x00\x10\x00\x00\x00"[..]).is_err());
    }

    #[test]
    fn with_layout_has_no_first_ifd() {
        let data: &[u8] = &[];
        let mut r = IfdReader::with_layout(data, ByteOrder::BigEndian, Variant::Classic);
        assert_eq!(r.order(), ByteOrder::BigEndian);
        assert_eq!(r.variant(), Variant::Classic);
        assert_eq!(r.first_ifd_offset(), 0);
        // An empty chain is the same typed error the slice reader gives a first-IFD offset of 0.
        assert!(r.read_file().is_err());
        assert!(r.ifds().next().is_none());
    }

    /// The mutant-killer for the raw `word`: an inline value must decode with the file's byte
    /// order from the file's bytes, in both orders.
    #[test]
    fn inline_values_decode_in_both_byte_orders() {
        for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            let mut ifd = Ifd::new();
            ifd.set(256, Value::Short(vec![0x0102]));
            let bytes = write(&TiffFile {
                order,
                variant: Variant::Classic,
                ifds: vec![ifd],
            })
            .expect("write");
            let mut r = IfdReader::open(&bytes[..]).expect("open");
            let raw = r.read_ifd(r.first_ifd_offset()).expect("read_ifd");
            let entry = raw.entry(256).expect("entry").clone();
            assert_eq!(entry.count, 1);
            assert_eq!(r.value_offset(&entry), None, "2 bytes pack inline");
            assert_eq!(r.value(&entry).expect("value"), Value::Short(vec![0x0102]));
        }
    }

    /// The inline threshold is the variant's offset width: an exactly-4-byte value packs inline
    /// in classic, a 6-byte value does not.
    #[test]
    fn classic_inline_threshold_boundary() {
        let mut ifd = Ifd::new();
        ifd.set(256, Value::Long(vec![0x0A0B_0C0D])); // 4 bytes: inline
        ifd.set(258, Value::Short(vec![8, 8, 8])); // 6 bytes: out of line
        let bytes = classic_le(vec![ifd]);
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        // Entry records are 12 bytes apart, from entries_start = 8 (IFD offset) + 2 (count).
        assert_eq!(raw.entries[0].offset, 10);
        assert_eq!(raw.entries[1].offset, 22);
        let at_threshold = raw.entry(256).expect("256").clone();
        let past_threshold = raw.entry(258).expect("258").clone();
        assert_eq!(r.value_offset(&at_threshold), None);
        let voff = r.value_offset(&past_threshold).expect("out of line");
        assert!(voff >= 8, "value pool follows the directory");
        assert_eq!(
            r.value(&at_threshold).expect("value"),
            Value::Long(vec![0x0A0B_0C0D])
        );
        assert_eq!(
            r.value(&past_threshold).expect("value"),
            Value::Short(vec![8, 8, 8])
        );
    }

    /// The same 8-byte value sits out of line in classic TIFF and inline in BigTIFF — pinning
    /// the 4-vs-8 threshold from both sides with one fixture value.
    #[cfg(feature = "bigtiff")]
    #[test]
    fn bigtiff_inline_threshold_is_eight_bytes() {
        for (variant, inline) in [(Variant::Classic, false), (Variant::Big, true)] {
            let mut ifd = Ifd::new();
            ifd.set(282, Value::Rational(vec![(300, 1)])); // 8 bytes
            let bytes = write(&TiffFile {
                order: ByteOrder::LittleEndian,
                variant,
                ifds: vec![ifd],
            })
            .expect("write");
            let mut r = IfdReader::open(&bytes[..]).expect("open");
            let raw = r.read_ifd(r.first_ifd_offset()).expect("read_ifd");
            let entry = raw.entry(282).expect("entry").clone();
            assert_eq!(r.value_offset(&entry).is_none(), inline, "{variant:?}");
            assert_eq!(
                r.value(&entry).expect("value"),
                Value::Rational(vec![(300, 1)])
            );
        }
    }

    /// Raw-entry bookkeeping pinned on a hand-written file (the reader.rs unknown-field
    /// fixture): entry offsets, the unknown type code surfacing raw, and decode-time verbatim
    /// preservation.
    #[test]
    fn raw_entries_expose_unknown_types_and_offsets() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, first IFD @ 8
            0x01, 0x00, // entry count = 1
            0x99, 0x99, // tag 0x9999
            0xf0, 0x00, // type 0xF0 (unknown)
            0x02, 0x00, 0x00, 0x00, // value count = 2
            0x2a, 0x00, 0x00, 0x00, // value/offset word
            0x00, 0x00, 0x00, 0x00, // next IFD = 0
        ];
        let mut r = IfdReader::open(data).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        assert_eq!(raw.offset, 8);
        assert_eq!(raw.next, 0);
        assert_eq!(raw.entries.len(), 1);
        let entry = raw.entries[0].clone();
        assert_eq!(entry.tag, 0x9999);
        assert_eq!(entry.type_code, 0xF0);
        assert_eq!(entry.field_type(), None);
        assert_eq!(entry.count, 2);
        assert_eq!(entry.offset, 10);
        assert_eq!(r.value_offset(&entry), None);
        // `value` yields the preserved record — nothing to fetch, nothing dropped.
        let Ok(Value::Unknown(u)) = r.value(&entry) else {
            panic!("expected a preserved Value::Unknown");
        };
        assert_eq!(u.type_code(), 0xF0);
        assert_eq!(u.count(), 2);
        assert_eq!(u.word(), &[0x2a, 0x00, 0x00, 0x00]);
        // Decode preserves the unknown entry too, and the audited read stays fully
        // classified: the entry record sits inside the directory-body claim.
        assert_eq!(r.decode_ifd(&raw).expect("decode").fields().len(), 1);
        let mut map = SegmentMap::new(data.len() as u64);
        let file = r.read_file_audited(&mut map).expect("read_file");
        assert_eq!(file.ifds[0].get(0x9999), Some(&Value::Unknown(u)));
        let report = map.finish(None);
        assert!(report.is_fully_classified(), "report: {report:?}");
    }

    /// A duplicate tag: the raw directory preserves both occurrences ([`RawIfd::entry`] finds
    /// the first), while decode keeps the last — the eager readers' semantics.
    #[test]
    fn duplicate_tags_raw_first_decoded_last() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, first IFD @ 8
            0x02, 0x00, // entry count = 2
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
            0x00, // tag 256 SHORT = 1
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00,
            0x00, // tag 256 SHORT = 2
            0x00, 0x00, 0x00, 0x00, // next IFD = 0
        ];
        let mut r = IfdReader::open(data).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        assert_eq!(raw.entries.len(), 2);
        let first = raw.entry(256).expect("first").clone();
        assert_eq!(r.value(&first).expect("value"), Value::Short(vec![1]));
        let ifd = r.decode_ifd(&raw).expect("decode");
        assert_eq!(ifd.get(256), Some(&Value::Short(vec![2])));
        // The slice reader agrees on last-wins.
        assert_eq!(read(data).expect("read").ifds[0].get_u32(256), Some(2));
    }

    /// `decode_ifd_reporting` returns `decode_ifd`'s directory and names every entry it shadowed,
    /// in on-disk order: a tag written three times around another tag shadows its first two.
    #[test]
    fn decode_ifd_reporting_names_each_shadowed_entry_in_disk_order() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, first IFD @ 8
            0x04, 0x00, // entry count = 4
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
            0x00, // @10: tag 256 SHORT = 1
            0x01, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00,
            0x00, // @22: tag 257 SHORT = 5
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00,
            0x00, // @34: tag 256 SHORT = 2
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00,
            0x00, // @46: tag 256 SHORT = 3
            0x00, 0x00, 0x00, 0x00, // next IFD = 0
        ];
        let mut r = IfdReader::open(data).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        let DecodedIfd { ifd, findings } = r.decode_ifd_reporting(&raw).expect("decode");
        assert_eq!(ifd, r.decode_ifd(&raw).expect("decode"));
        assert_eq!(
            findings,
            vec![
                AuditFinding::ShadowedEntry {
                    ifd: 8,
                    tag: 256,
                    offset: 10,
                },
                AuditFinding::ShadowedEntry {
                    ifd: 8,
                    tag: 256,
                    offset: 34,
                },
            ]
        );
    }

    /// One entry per tag — every conforming directory — reports nothing.
    #[test]
    fn decode_ifd_reporting_is_silent_on_a_conforming_directory() {
        let mut ifd = Ifd::new();
        ifd.set(256, Value::Short(vec![1]));
        ifd.set(258, Value::Short(vec![8, 8, 8]));
        let bytes = classic_le(vec![ifd.clone()]);
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        assert_eq!(
            r.decode_ifd_reporting(&raw).expect("decode"),
            DecodedIfd {
                ifd,
                findings: Vec::new()
            }
        );
    }

    /// A directory at 8 of `entries` 12-byte classic little-endian records, then `next = 0` and
    /// nothing else — so any out-of-line offset past the body lies outside the source.
    fn le_directory(entries: &[[u8; 12]]) -> Vec<u8> {
        let mut data = vec![b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00];
        data.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for entry in entries {
            data.extend_from_slice(entry);
        }
        data.extend_from_slice(&[0, 0, 0, 0]);
        data
    }

    /// A classic little-endian entry record: `tag`, `type_code`, `count`, then the value word.
    fn le_entry(tag: u16, type_code: u16, count: u32, word: [u8; 4]) -> [u8; 12] {
        let mut record = [0u8; 12];
        record[..2].copy_from_slice(&tag.to_le_bytes());
        record[2..4].copy_from_slice(&type_code.to_le_bytes());
        record[4..8].copy_from_slice(&count.to_le_bytes());
        record[8..].copy_from_slice(&word);
        record
    }

    /// `SHORT[3]` (6 bytes, out of line) at offset `0xFFFF`, far past any test source's end.
    fn dangling_short(tag: u16) -> [u8; 12] {
        le_entry(tag, 3, 3, [0xff, 0xff, 0, 0])
    }

    /// An inline `SHORT` with value `v`.
    fn short(tag: u16, v: u16) -> [u8; 12] {
        let [lo, hi] = v.to_le_bytes();
        le_entry(tag, 3, 1, [lo, hi, 0, 0])
    }

    /// One unreadable entry costs exactly itself: `decode_ifd` fails the directory, the lenient
    /// decode keeps the readable entries on either side and names the skipped one by directory,
    /// tag and record offset.
    #[test]
    fn decode_ifd_lenient_skips_an_unreadable_entry_and_keeps_the_rest() {
        let data = le_directory(&[short(256, 1), dangling_short(258), short(259, 5)]);
        let mut r = IfdReader::open(&data[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        assert!(r.decode_ifd(&raw).is_err(), "the strict decode fails");

        let mut want = Ifd::new();
        want.set(256, Value::Short(vec![1]));
        want.set(259, Value::Short(vec![5]));
        assert_eq!(
            r.decode_ifd_lenient(&raw).expect("lenient"),
            DecodedIfd {
                ifd: want,
                findings: vec![AuditFinding::UnreadableEntry {
                    ifd: 8,
                    tag: 258,
                    offset: 22,
                }]
            }
        );
    }

    /// A skipped entry was never set, so it shadows nothing: a tag whose *last* occurrence is
    /// unreadable keeps its last readable one, and only the readable occurrences before that are
    /// shadowed. Unreadable findings come first, then shadowed ones, each in on-disk order.
    #[test]
    fn decode_ifd_lenient_keeps_the_last_readable_duplicate() {
        let data = le_directory(&[
            short(256, 1),
            short(256, 2),
            dangling_short(256),
            dangling_short(257),
        ]);
        let mut r = IfdReader::open(&data[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        let DecodedIfd { ifd, findings } = r.decode_ifd_lenient(&raw).expect("lenient");
        assert_eq!(ifd.get(256), Some(&Value::Short(vec![2])));
        assert_eq!(ifd.get(257), None);
        assert_eq!(
            findings,
            vec![
                AuditFinding::UnreadableEntry {
                    ifd: 8,
                    tag: 256,
                    offset: 34,
                },
                AuditFinding::UnreadableEntry {
                    ifd: 8,
                    tag: 257,
                    offset: 46,
                },
                AuditFinding::ShadowedEntry {
                    ifd: 8,
                    tag: 256,
                    offset: 10,
                },
            ]
        );
    }

    /// On a directory every entry of which reads, the lenient decode is `decode_ifd_reporting`:
    /// same directory, same shadowed findings, nothing else.
    #[test]
    fn decode_ifd_lenient_agrees_with_reporting_on_a_readable_directory() {
        let data = le_directory(&[short(256, 1), short(258, 8), short(256, 2)]);
        let mut r = IfdReader::open(&data[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        let lenient = r.decode_ifd_lenient(&raw).expect("lenient");
        assert_eq!(lenient, r.decode_ifd_reporting(&raw).expect("reporting"));
        assert_eq!(lenient.findings.len(), 1, "the first 256 is shadowed");
    }

    /// A transport failure is not a damaged entry: the lenient decode propagates it unchanged
    /// instead of reporting a readable value as unreadable.
    #[test]
    fn decode_ifd_lenient_propagates_a_transport_failure() {
        struct FailsAt<'a> {
            bytes: &'a [u8],
            offset: u64,
        }
        impl ReadAt for FailsAt<'_> {
            fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
                if offset == self.offset {
                    return Err(Error::from(std::io::Error::other("injected")));
                }
                self.bytes.read_exact_at(offset, buf)
            }
            fn len(&mut self) -> Result<u64> {
                Ok(self.bytes.len() as u64)
            }
        }

        let mut ifd = Ifd::new();
        ifd.set(258, Value::Short(vec![8, 8, 8])); // out of line
        let bytes = classic_le(vec![ifd]);
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        let voff = r.value_offset(&raw.entries[0]).expect("out of line");

        let mut failing = IfdReader::open(FailsAt {
            bytes: &bytes,
            offset: voff,
        })
        .expect("open");
        let error = failing.decode_ifd_lenient(&raw).expect_err("transport");
        assert_eq!(error.kind(), ErrorKind::Io);
    }

    #[test]
    fn chain_iterates_and_fuses_on_a_loop() {
        let mut a = Ifd::new();
        a.set(256, Value::Short(vec![1]));
        let mut b = Ifd::new();
        b.set(256, Value::Short(vec![2]));
        let bytes = classic_le(vec![a, b]);
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        let raws: Vec<_> = r.ifds().collect();
        assert_eq!(raws.len(), 2);
        assert!(raws.iter().all(Result::is_ok));

        // A next pointer aimed at its own directory: one raw directory, then the loop error,
        // then the iterator is fused.
        let looped: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, first IFD @ 8
            0x00, 0x00, // entry count = 0
            0x08, 0x00, 0x00, 0x00, // next IFD = 8 (itself)
        ];
        let mut r = IfdReader::open(looped).expect("open");
        let mut chain = r.ifds();
        assert!(chain.next().expect("first directory").is_ok());
        assert!(chain.next().expect("loop error").is_err());
        assert!(chain.next().is_none(), "fused after the error");
        // The eager equivalents surface the same loop as a typed error.
        assert!(r.read_file().is_err());
        assert!(read(looped).is_err());
    }

    /// A hostile declared count fails typed — before any value-sized allocation.
    #[test]
    fn hostile_value_count_is_bounded() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, first IFD @ 8
            0x01, 0x00, // entry count = 1
            0x00, 0x01, // tag 256
            0x03, 0x00, // type 3 (SHORT)
            0xff, 0xff, 0xff, 0xff, // value count = u32::MAX
            0x1a, 0x00, 0x00, 0x00, // value offset
            0x00, 0x00, 0x00, 0x00, // next IFD = 0
        ];
        let mut r = IfdReader::open(data).expect("open");
        let raw = r.read_ifd(8).expect("directory itself is fine");
        let entry = raw.entries[0].clone();
        assert_eq!(entry.count, u64::from(u32::MAX));
        assert_eq!(r.value_offset(&entry), Some(26), "declared, not validated");
        assert!(matches!(
            r.value(&entry),
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
        // A count whose directory would run past the source also fails before allocating.
        let mut huge = data.to_vec();
        huge[8] = 0xff;
        huge[9] = 0xff; // entry count = 65535 in a 26-byte file
        let mut r = IfdReader::open(&huge[..]).expect("open");
        assert!(matches!(
            r.read_ifd(8),
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput
        ));
    }

    /// The out-of-line two-error distinction the slice path makes, reproduced through a source.
    #[test]
    fn out_of_line_bounds_errors_match_the_slice_path() {
        let mut ifd = Ifd::new();
        ifd.set(258, Value::Short(vec![8, 8, 8])); // 6 bytes -> out of line
        let bytes = classic_le(vec![ifd]);
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        let raw = r.read_ifd(8).expect("read_ifd");
        let entry = raw.entries[0].clone();
        let voff = r.value_offset(&entry).expect("out of line");

        // Truncate so the value starts in bounds but runs past the end.
        let short = &bytes[..voff as usize + 2];
        let mut r_short = IfdReader::open(short).expect("open");
        match r_short.value(&entry) {
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput => {
                assert_eq!(
                    error.static_message(),
                    Some("TIFF: field value out of bounds")
                )
            }
            other => panic!("expected truncated-value error, got {other:?}"),
        }
        // Truncate so the offset itself is past the end.
        let shorter = &bytes[..voff as usize - 2];
        let mut r_off = IfdReader::open(shorter).expect("open");
        match r_off.value(&entry) {
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput => {
                assert_eq!(
                    error.static_message(),
                    Some("TIFF: value offset out of bounds")
                )
            }
            other => panic!("expected offset error, got {other:?}"),
        }
        // The boundary between the two: an offset exactly at EOF is an *empty* value span, not
        // an out-of-bounds offset — the slice path's `data.get(voff..)` semantics.
        let at_end = &bytes[..voff as usize];
        let mut r_end = IfdReader::open(at_end).expect("open");
        match r_end.value(&entry) {
            Err(error) if error.kind() == gamut_core::ErrorKind::InvalidInput => {
                assert_eq!(
                    error.static_message(),
                    Some("TIFF: field value out of bounds")
                )
            }
            other => panic!("expected truncated-value error, got {other:?}"),
        }
    }

    /// `read_tree`'s streaming equivalent inverts `write` exactly like the slice version.
    #[test]
    fn streaming_read_tree_inverts_write() {
        let mut grandchild = Ifd::new();
        grandchild.set(33434, Value::Rational(vec![(1, 200)]));
        let mut raw_a = Ifd::new();
        raw_a.set(256, Value::Short(vec![16]));
        raw_a.set_sub_ifd(34665, vec![grandchild]);
        let mut raw_b = Ifd::new();
        raw_b.set(256, Value::Short(vec![8]));
        let mut root = Ifd::new();
        root.set(256, Value::Short(vec![640]));
        root.set_sub_ifd(330, vec![raw_a, raw_b]);
        let file = TiffFile {
            order: ByteOrder::LittleEndian,
            variant: Variant::Classic,
            ifds: vec![root],
        };
        let bytes = write(&file).expect("write");
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        assert_eq!(r.read_tree(&[330, 34665]).expect("read_tree"), file);
        // And the sub-IFD cycle guard is the shared one: the reader.rs self-pointer fixture.
        let cyclic: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, //
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, //
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ];
        let mut r = IfdReader::open(cyclic).expect("open");
        assert!(r.read_file().is_ok());
        assert!(r.read_tree(&[330]).is_err());
    }

    /// The audited streaming walk classifies a whole written tree (root chain + a followed
    /// sub-IFD) with no unclassified bytes.
    #[test]
    fn audited_walk_fully_classifies_a_tree() {
        let mut child = Ifd::new();
        child.set(256, Value::Short(vec![16]));
        child.set(258, Value::Short(vec![8, 8, 8]));
        let mut root = Ifd::new();
        root.set(256, Value::Short(vec![640]));
        root.set(258, Value::Short(vec![8, 8, 8]));
        root.set_sub_ifd(330, vec![child]);
        let bytes = classic_le(vec![root]);

        let mut r = IfdReader::open(&bytes[..]).expect("open");
        let mut map = SegmentMap::new(bytes.len() as u64);
        let file = r.read_file_audited(&mut map).expect("read_file");
        let child_off = u64::from(file.ifds[0].get_u32(330).expect("pointer"));
        let child = r
            .read_ifd_at_audited(child_off, &mut map)
            .expect("stream child");
        assert_eq!(child.next, 0);
        let report = map.finish(None);
        assert!(report.is_fully_classified(), "report: {report:?}");
    }

    #[test]
    fn source_accessors_round_trip() {
        let bytes = classic_le(vec![{
            let mut ifd = Ifd::new();
            ifd.set(256, Value::Short(vec![1]));
            ifd
        }]);
        let mut r = IfdReader::open(&bytes[..]).expect("open");
        // Read a byte through the reader's own source handle (how a codec fetches strips).
        let mut head = [0u8; 2];
        r.source_mut()
            .read_exact_at(0, &mut head)
            .expect("source read");
        assert_eq!(&head, b"II");
        assert_eq!(r.into_inner(), &bytes[..]);
    }

    /// A file of one directory whose `k` `UNDEFINED` entries all name one `len`-byte blob placed
    /// after it: `8 + 2 + 12k + 4 + len` bytes, of which the reader charges the body
    /// (`2 + 12k + 4`) and `k` copies of the blob.
    fn entries_sharing_a_blob(k: u16, len: u32) -> Vec<u8> {
        let blob_at = 8 + 2 + 12 * u32::from(k) + 4;
        let records: Vec<[u8; 12]> = (0..k)
            .map(|i| le_entry(0x8000 + i, 7, len, blob_at.to_le_bytes()))
            .collect();
        let mut data = le_directory(&records);
        data.extend((0..len).map(|b| b as u8));
        data
    }

    /// #1316: entries naming the same value bytes are charged once each, so the copies cannot
    /// pass the input's length. Two entries naming an 8-byte blob charge the body and the blob
    /// twice, the second copy standing in for the uncharged 8-byte header: exactly the file's
    /// length, so the pair parses. A 9-byte blob is one byte past it.
    #[test]
    fn entries_naming_one_value_are_held_to_the_input_length() {
        let at_limit = entries_sharing_a_blob(2, 8);
        let file = read(&at_limit).expect("the copies fit the input");
        assert_eq!(file.ifds[0].fields().len(), 2);

        let past = entries_sharing_a_blob(2, 9);
        let error = read(&past).expect_err("the copies pass the input");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(error.static_message(), Some(OVER_BUDGET));
    }

    /// The bound scales with the attack rather than with a constant: 4 096 entries naming one
    /// 4 KiB blob would copy 16 MiB out of a 53 KiB file, and are refused.
    #[test]
    fn many_entries_naming_one_blob_are_refused() {
        let data = entries_sharing_a_blob(4096, 4096);
        let error = IfdReader::open(&data[..])
            .and_then(|mut r| r.read_tree(&[]))
            .expect_err("refused");
        assert_eq!(error.static_message(), Some(OVER_BUDGET));
    }

    /// Directories at distinct offsets are charged each, however they overlap: zero bytes read as
    /// empty six-byte directories at every even offset, so a twelve-byte source holds two of them
    /// and refuses the third. Reading one again is free.
    #[test]
    fn overlapping_directories_are_charged_once_per_offset() {
        let zeros = [0u8; 12];
        let mut r = IfdReader::with_layout(&zeros[..], ByteOrder::LittleEndian, Variant::Classic);
        r.read_ifd(0).expect("first");
        r.read_ifd(2).expect("second");
        r.read_ifd(0).expect("a directory read again costs nothing");
        let error = r.read_ifd(4).expect_err("third");
        assert_eq!(error.static_message(), Some(OVER_BUDGET));
        // The refused offset was not recorded as charged, so it stays refused.
        assert_eq!(
            r.read_ifd(4).expect_err("still refused").static_message(),
            Some(OVER_BUDGET)
        );
    }

    /// Decoding a directory again charges nothing, and [`IfdReader::value`] is never charged: at a
    /// budget the first decode fills exactly, both still read.
    #[test]
    fn redecoding_and_on_demand_values_are_not_charged() {
        let data = entries_sharing_a_blob(2, 8);
        let mut r = IfdReader::open(&data[..]).expect("open");
        let raw = r.read_ifd(8).expect("read");
        let first = r.decode_ifd(&raw).expect("decode");
        assert_eq!(r.spent(), data.len() as u64);
        assert_eq!(r.decode_ifd(&raw).expect("decode again"), first);
        assert_eq!(
            r.decode_ifd_lenient(&raw).expect("lenient").ifd,
            first,
            "the lenient decode skips nothing"
        );
        let value = r.value(&raw.entries[0]).expect("on demand");
        assert_eq!(value.count(), 8);
        assert_eq!(r.spent(), data.len() as u64);
    }

    /// A strict decode that fails is charged again when retried: only a decode that completes
    /// marks its directory's values as paid for.
    #[test]
    fn a_failed_decode_is_charged_again() {
        // The directory ends at 38; the 8-byte value the first entry names follows it.
        let mut padded = le_directory(&[
            le_entry(0x8000, 7, 8, 38u32.to_le_bytes()),
            dangling_short(2),
        ]);
        padded.extend([0u8; 8]);
        let mut r = IfdReader::open(&padded[..]).expect("open");
        let raw = r.read_ifd(8).expect("read");
        let after_read = r.spent();
        assert!(r.decode_ifd(&raw).is_err(), "the dangling entry fails it");
        assert_eq!(r.spent(), after_read + 8);
        assert!(r.decode_ifd(&raw).is_err());
        assert_eq!(r.spent(), after_read + 16, "charged again");
    }

    /// Under the lenient decode a value past the budget is one more unreadable entry, not a
    /// failed directory.
    #[test]
    fn the_lenient_decode_skips_a_value_past_the_budget() {
        let data = entries_sharing_a_blob(2, 9);
        let mut r = IfdReader::open(&data[..]).expect("open");
        let raw = r.read_ifd(8).expect("read");
        let decoded = r.decode_ifd_lenient(&raw).expect("recovers");
        assert_eq!(decoded.ifd.fields().len(), 1);
        assert!(matches!(
            decoded.findings.as_slice(),
            [AuditFinding::UnreadableEntry { tag: 0x8001, .. }]
        ));
    }

    /// A lenient decode that skipped an entry did not pay for the directory's values, so a later
    /// decode of the same offset is charged in full rather than copying them free: here the strict
    /// re-decode is refused at the budget, and a lenient one skips again.
    #[test]
    fn a_lenient_decode_that_skipped_does_not_pay_for_a_redecode() {
        let data = entries_sharing_a_blob(2, 9);
        let mut r = IfdReader::open(&data[..]).expect("open");
        let raw = r.read_ifd(8).expect("read");
        assert_eq!(
            r.decode_ifd_lenient(&raw).expect("lenient").findings.len(),
            1
        );
        let spent = r.spent();
        let error = r.decode_ifd(&raw).expect_err("the re-decode is charged");
        assert_eq!(error.static_message(), Some(OVER_BUDGET));
        assert_eq!(r.spent(), spent, "the refused copy was not charged");
        let again = r.decode_ifd_lenient(&raw).expect("lenient again");
        assert!(
            again.ifd.fields().is_empty(),
            "both copies are past the budget"
        );
        assert_eq!(again.findings.len(), 2);
    }

    /// A source that holds `bytes` placed at `at` in a larger address space, as a maker note read
    /// in its enclosing file's offsets is (#1319): its length is `at + bytes.len()`, though it
    /// holds only `bytes`, and nothing below `at` is readable. Nothing of the space is allocated.
    struct Placed<'a> {
        at: u64,
        bytes: &'a [u8],
    }

    impl ReadAt for Placed<'_> {
        fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
            let start = offset
                .checked_sub(self.at)
                .ok_or_else(|| Error::invalid_input("test", "below the placed bytes"))?;
            let mut bytes = self.bytes;
            bytes.read_exact_at(start, buf)
        }

        fn len(&mut self) -> Result<u64> {
            Ok(self.at + self.bytes.len() as u64)
        }

        fn readable(&mut self, offset: u64, len: u64) -> Result<bool> {
            match offset.checked_sub(self.at) {
                Some(start) => {
                    let mut bytes = self.bytes;
                    bytes.readable(start, len)
                }
                None => Ok(false),
            }
        }
    }

    /// A bare directory (no header) placed at `at`, whose two `UNDEFINED` entries both name one
    /// `len`-byte blob after it: `30 + len` bytes, all of them charged by one decode, after which
    /// the second copy of the blob is the next charge.
    fn placed_directory_sharing_a_blob(at: u32, len: u32) -> Vec<u8> {
        let blob_at = at + 2 + 2 * 12 + 4;
        let mut note = 2u16.to_le_bytes().to_vec();
        for tag in [0x8000, 0x8001] {
            note.extend_from_slice(&le_entry(tag, 7, len, blob_at.to_le_bytes()));
        }
        note.extend_from_slice(&[0, 0, 0, 0]);
        note.extend((0..len).map(|b| b as u8));
        note
    }

    /// #1319: a reader over a source addressing `0xF000_0000` bytes more than it holds would copy
    /// a shared value once per entry under the source's length; capped at the bytes held, it
    /// copies the directory and one copy of the value — exactly the cap — and refuses the second.
    #[test]
    fn copy_limit_caps_budget_below_source_len() {
        const AT: u32 = 0xF000_0000;
        let note = placed_directory_sharing_a_blob(AT, 64);
        let held = note.len() as u64;
        let open = || {
            IfdReader::with_layout(
                Placed {
                    at: u64::from(AT),
                    bytes: &note,
                },
                ByteOrder::LittleEndian,
                Variant::Classic,
            )
        };

        let mut uncapped = open();
        let raw = uncapped.read_ifd(u64::from(AT)).expect("read");
        assert_eq!(uncapped.decode_ifd(&raw).expect("decode").fields().len(), 2);
        assert_eq!(uncapped.spent(), held + 64, "the blob is copied twice");

        let mut capped = open().with_copy_limit(held);
        let raw = capped.read_ifd(u64::from(AT)).expect("read");
        let error = capped
            .decode_ifd(&raw)
            .expect_err("the second copy passes the cap");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(error.static_message(), Some(OVER_BUDGET));
        assert_eq!(capped.spent(), held, "it copied exactly the cap");
    }

    /// A value the source denies ([`ReadAt::readable`]) is refused before its charge (#1277):
    /// here the source's length admits a 64-byte value placed below the bytes it holds, and its
    /// charge would fit the cap of exactly the bytes held. Charged, it would leave no room for
    /// the readable 64-byte value after it.
    #[test]
    fn a_value_the_source_denies_is_refused_before_its_charge() {
        const AT: u32 = 1000;
        let blob_at = AT + 2 + 2 * 12 + 4;
        let mut note = 2u16.to_le_bytes().to_vec();
        note.extend_from_slice(&le_entry(0x8000, 7, 64, (AT - 100).to_le_bytes()));
        note.extend_from_slice(&le_entry(0x8001, 7, 64, blob_at.to_le_bytes()));
        note.extend_from_slice(&[0, 0, 0, 0]);
        note.extend([0xA5; 64]);
        let held = note.len() as u64;
        let mut r = IfdReader::with_layout(
            Placed {
                at: u64::from(AT),
                bytes: &note,
            },
            ByteOrder::LittleEndian,
            Variant::Classic,
        )
        .with_copy_limit(held);
        let raw = r.read_ifd(u64::from(AT)).expect("read");
        let body = r.spent();

        let error = r
            .decode_ifd(&raw)
            .expect_err("the first value is unreadable");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("TIFF: field value out of bounds")
        );
        assert_eq!(r.spent(), body, "the denied value was not charged");

        let decoded = r.decode_ifd_lenient(&raw).expect("lenient");
        assert!(matches!(
            decoded.findings.as_slice(),
            [AuditFinding::UnreadableEntry { tag: 0x8000, .. }]
        ));
        assert_eq!(decoded.ifd.fields().len(), 1, "the in-note value reads");
        assert_eq!(r.spent(), held, "only the readable value was charged");
    }

    /// A [`Placed`] source that counts the bytes every read asks for: each is a buffer the reader
    /// allocated first.
    struct Counting<'a> {
        inner: Placed<'a>,
        asked: u64,
    }

    impl ReadAt for Counting<'_> {
        fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
            self.asked += buf.len() as u64;
            self.inner.read_exact_at(offset, buf)
        }

        fn len(&mut self) -> Result<u64> {
            self.inner.len()
        }

        fn readable(&mut self, offset: u64, len: u64) -> Result<bool> {
            self.inner.readable(offset, len)
        }
    }

    /// #1277 review: 65 535 entries each naming a 4 096-byte value below a placed directory. Each
    /// fits the budget left after the body, so before the source was asked first, a lenient
    /// decode allocated, zeroed and refunded each one — 268 MB here, and 1.83 s at the review's
    /// 4 MiB values. Denied before the charge, the decode allocates nothing for them: every byte
    /// asked of the source is the directory body's.
    #[test]
    fn a_lenient_decode_of_denied_values_allocates_nothing_for_them() {
        const AT: u32 = 1 << 20;
        const ENTRIES: u16 = u16::MAX;
        let mut note = ENTRIES.to_le_bytes().to_vec();
        for tag in 0..ENTRIES {
            note.extend_from_slice(&le_entry(tag, 7, 4096, (AT - 4096).to_le_bytes()));
        }
        note.extend_from_slice(&[0, 0, 0, 0]);
        let held = note.len() as u64;
        let mut r = IfdReader::with_layout(
            Counting {
                inner: Placed {
                    at: u64::from(AT),
                    bytes: &note,
                },
                asked: 0,
            },
            ByteOrder::LittleEndian,
            Variant::Classic,
        )
        .with_copy_limit(2 * held);
        let raw = r.read_ifd(u64::from(AT)).expect("read");
        let decoded = r.decode_ifd_lenient(&raw).expect("lenient");
        assert!(decoded.ifd.fields().is_empty());
        assert_eq!(decoded.findings.len(), usize::from(ENTRIES));
        assert_eq!(r.spent(), held, "no value was charged");
        assert_eq!(r.source.asked, held, "no value was allocated");
    }

    /// A source that admits every span but fails each read at or past `fail_from` as malformed
    /// input, counting the bytes every read asks for.
    struct FailsFrom<'a> {
        bytes: &'a [u8],
        fail_from: u64,
        asked: u64,
    }

    impl ReadAt for FailsFrom<'_> {
        fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
            self.asked += buf.len() as u64;
            if offset >= self.fail_from {
                return Err(Error::invalid_input("test", "unreadable"));
            }
            let mut bytes = self.bytes;
            bytes.read_exact_at(offset, buf)
        }

        fn len(&mut self) -> Result<u64> {
            Ok(self.bytes.len() as u64)
        }
    }

    /// #1277 review: a failed read stays charged, so the buffers failed reads allocate total at
    /// most the budget. 65 535 entries each name a 4 096-byte value whose read fails after the
    /// source admitted it; the first fills the budget the body leaves and every later one is
    /// refused before it allocates. Refunded, each entry allocated its 4 096 bytes again: 268 MB
    /// against a 790 KB budget.
    #[test]
    fn failed_value_reads_allocate_at_most_the_budget_in_total() {
        const ENTRIES: u16 = u16::MAX;
        const VALUE: u32 = 4096;
        let body = 2 + 12 * u64::from(ENTRIES) + 4;
        let value_at = u32::try_from(body).expect("fits");
        let mut data = ENTRIES.to_le_bytes().to_vec();
        for tag in 0..ENTRIES {
            data.extend_from_slice(&le_entry(tag, 7, VALUE, value_at.to_le_bytes()));
        }
        data.extend_from_slice(&[0, 0, 0, 0]);
        data.extend([0xA5; VALUE as usize]);
        let budget = data.len() as u64;
        let mut r = IfdReader::with_layout(
            FailsFrom {
                bytes: &data,
                fail_from: body,
                asked: 0,
            },
            ByteOrder::LittleEndian,
            Variant::Classic,
        );
        let raw = r.read_ifd(0).expect("read");
        let decoded = r.decode_ifd_lenient(&raw).expect("lenient");
        assert!(decoded.ifd.fields().is_empty());
        assert_eq!(decoded.findings.len(), usize::from(ENTRIES));
        assert_eq!(r.spent(), budget, "the failed read stayed charged");
        assert_eq!(r.source.asked, budget, "one value was allocated in all");
    }

    /// A source whose `readable` override admits every span, even past its own length, counting
    /// the bytes every read asks for.
    struct AdmitsPastLen<'a> {
        bytes: &'a [u8],
        asked: u64,
    }

    impl ReadAt for AdmitsPastLen<'_> {
        fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
            self.asked += buf.len() as u64;
            let mut bytes = self.bytes;
            bytes.read_exact_at(offset, buf)
        }

        fn len(&mut self) -> Result<u64> {
            Ok(self.bytes.len() as u64)
        }

        fn readable(&mut self, _offset: u64, _len: u64) -> Result<bool> {
            Ok(true)
        }
    }

    /// #1277 review: `readable` can only narrow the span check. A source admitting a 1 MiB value
    /// that runs past its length still has it refused by the uncharged `value` path before
    /// anything is allocated for it — the only bytes asked of the source are the directory's.
    #[test]
    fn a_readable_override_past_len_is_refused_before_allocating() {
        let mut data = 1u16.to_le_bytes().to_vec();
        data.extend_from_slice(&le_entry(0x8000, 7, 1 << 20, 18u32.to_le_bytes()));
        data.extend_from_slice(&[0, 0, 0, 0]);
        let mut r = IfdReader::with_layout(
            AdmitsPastLen {
                bytes: &data,
                asked: 0,
            },
            ByteOrder::LittleEndian,
            Variant::Classic,
        );
        let raw = r.read_ifd(0).expect("read");
        let body = r.source.asked;
        let error = r.value(&raw.entries[0]).expect_err("runs past the source");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(
            error.static_message(),
            Some("TIFF: field value out of bounds")
        );
        assert_eq!(r.source.asked, body, "nothing was allocated for the value");
    }

    /// The cap lowers the budget and never raises it: a cap past the source's length leaves the
    /// source's length the limit, so a file one byte over it is still refused.
    #[test]
    fn copy_limit_does_not_raise_budget_above_source_len() {
        let past = entries_sharing_a_blob(2, 9);
        let source_len = past.len() as u64;
        for cap in [source_len + 1, u64::MAX] {
            let mut r = IfdReader::open(&past[..])
                .expect("open")
                .with_copy_limit(cap);
            let error = r
                .read_tree(&[])
                .expect_err("still past the source's length");
            assert_eq!(error.static_message(), Some(OVER_BUDGET), "cap {cap}");
        }
    }

    /// A second cap keeps the smaller of the two, so a later, looser call cannot undo an earlier
    /// one: a file that fits its own length is refused under a one-byte cap however it is
    /// re-capped.
    #[test]
    fn a_second_copy_limit_keeps_the_smaller() {
        let fits = entries_sharing_a_blob(2, 8);
        for (first, second) in [(1, u64::MAX), (u64::MAX, 1)] {
            let mut r = IfdReader::open(&fits[..])
                .expect("open")
                .with_copy_limit(first)
                .with_copy_limit(second);
            let error = r.read_tree(&[]).expect_err("capped at one byte");
            assert_eq!(error.static_message(), Some(OVER_BUDGET));
        }
    }
}
