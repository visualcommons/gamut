//! Low-level ISOBMFF box serialization ([`BoxBuilder`]) and parsing ([`BoxReader`]).
//!
//! All boxes here are byte-aligned big-endian, so these work on a plain byte buffer rather than a
//! bit-level writer. [`BoxBuilder::begin_box`] returns the position of the box's size field; the
//! matching [`BoxBuilder::end_box`] back-patches it once the body is written.
//! [`BoxBuilder::reserve_u32`] / [`BoxBuilder::patch_u32`] support the `iloc` `extent_offset`, which
//! can only be filled once the `mdat` payload position is known. [`BoxReader`] is the read dual: a
//! bounds-checked cursor that iterates a box list, never trusting a length from the stream without
//! checking it against the remaining bytes.
//!
//! Visibility: [`BoxBuilder`] is an internal writer detail and stays crate-private. [`append_box`] is
//! the public way to write one complete box, for a format whose file is a flat list of them
//! (`gamut-jxl`), and the only writer here that uses the 64-bit size form. [`BoxReader`]
//! and [`RawBox`] are re-exported from the crate root as the box-walk primitive a byte-accounting
//! consumer (e.g. `gamut-heic`) uses to map every byte of a file to a box; their public surface is
//! deliberately the walk only — [`BoxReader::new`], its [`Iterator`] impl,
//! [`BoxReader::position`], [`BoxReader::remaining`], and [`RawBox`]'s fields and
//! [`RawBox::payload`]. The scalar
//! big-endian field readers ([`BoxReader::u8`], `u16`, `u32`, `u64`, [`BoxReader::fourcc`],
//! [`BoxReader::bytes`]) stay crate-private: they decode box *bodies*, which is this crate's job,
//! not a consumer's.

use gamut_core::{Error, Result};

/// Appends one complete box to `out`: its header, then `payload`.
///
/// The header is the 8-byte form with a 32-bit size, or the 16-byte form with a 64-bit `largesize`
/// for a box of 4 GiB or more (ISO/IEC 14496-12 §4.2). [`BoxReader`] reads back either. The payload
/// is written as given: that of a `uuid` box starts with its 16-byte user type, and that of a
/// `FullBox` with its version and flags.
///
/// ```
/// use gamut_isobmff::{BoxReader, append_box};
///
/// let mut file = Vec::new();
/// append_box(&mut file, b"xml ", b"<x/>");
/// assert_eq!(file, b"\0\0\0\x0Cxml <x/>");
/// let read = BoxReader::new(&file).next().expect("one box").unwrap();
/// assert_eq!((&read.ty, read.body), (b"xml ", &b"<x/>"[..]));
/// ```
pub fn append_box(out: &mut Vec<u8>, box_type: &[u8; 4], payload: &[u8]) {
    append_header(out, box_type, payload.len() as u64);
    out.extend_from_slice(payload);
}

/// Appends the header of a box with `payload_len` bytes of payload.
///
/// Apart from [`append_box`] so that the switch to the 64-bit form is testable without 4 GiB.
fn append_header(out: &mut Vec<u8>, box_type: &[u8; 4], payload_len: u64) {
    // The size counts the header, whose length is that of the form in use. No slice is long enough
    // for either sum to overflow.
    match u32::try_from(payload_len + 8) {
        Ok(size) => {
            out.extend_from_slice(&size.to_be_bytes());
            out.extend_from_slice(box_type);
        }
        Err(_) => {
            // A 32-bit size of 1 says that a 64-bit one follows the type.
            out.extend_from_slice(&1u32.to_be_bytes());
            out.extend_from_slice(box_type);
            out.extend_from_slice(&(payload_len + 16).to_be_bytes());
        }
    }
}

/// Append-only big-endian box writer.
pub(crate) struct BoxBuilder {
    buf: Vec<u8>,
}

impl BoxBuilder {
    /// Creates an empty builder.
    pub(crate) fn new() -> Self {
        Self { buf: Vec::new() }
    }

    /// Opens a box of type `box_type`, writing a placeholder 32-bit size; returns the size field's
    /// position to pass to [`BoxBuilder::end_box`].
    pub(crate) fn begin_box(&mut self, box_type: &[u8; 4]) -> usize {
        let start = self.buf.len();
        self.buf.extend_from_slice(&[0, 0, 0, 0]);
        self.buf.extend_from_slice(box_type);
        start
    }

    /// Closes the box opened at `start`, back-patching its 32-bit size.
    pub(crate) fn end_box(&mut self, start: usize) {
        let size = (self.buf.len() - start) as u32;
        self.buf[start..start + 4].copy_from_slice(&size.to_be_bytes());
    }

    /// Writes a `FullBox` header (1-byte version, 3-byte flags).
    pub(crate) fn full_box(&mut self, version: u8, flags: u32) {
        self.buf.push(version);
        self.buf.extend_from_slice(&flags.to_be_bytes()[1..]);
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.buf.push(value);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.buf.extend_from_slice(&value.to_be_bytes());
    }

    pub(crate) fn bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Writes a 4-byte placeholder and returns its position for a later [`BoxBuilder::patch_u32`].
    pub(crate) fn reserve_u32(&mut self) -> usize {
        let pos = self.buf.len();
        self.buf.extend_from_slice(&[0, 0, 0, 0]);
        pos
    }

    /// Overwrites the 4 bytes at `pos` with `value` (big-endian).
    pub(crate) fn patch_u32(&mut self, pos: usize, value: u32) {
        self.buf[pos..pos + 4].copy_from_slice(&value.to_be_bytes());
    }

    /// Current length of the buffer (also the absolute file offset of the next byte written).
    pub(crate) fn len(&self) -> usize {
        self.buf.len()
    }

    /// Consumes the builder, returning the serialized bytes.
    pub(crate) fn into_vec(self) -> Vec<u8> {
        self.buf
    }
}

/// A bounds-checked big-endian cursor over a byte slice, used to walk a box list.
///
/// Every read is checked against the remaining bytes, so a truncated or malformed stream yields a
/// typed [`Error`] rather than a panic. It is the box-walk primitive re-exported for byte-accounting
/// consumers: [`new`](Self::new) opens a cursor over a slice, and the reader is an [`Iterator`]
/// yielding each [`RawBox`] in turn (with its [`offset`](RawBox::offset) within that slice) as a
/// [`Result`] — the iteration ends after the first error, so `collect::<Result<Vec<_>>>()` reads a
/// whole box list or reports its first fault. [`position`](Self::position) is the current cursor,
/// and [`remaining`](Self::remaining) is the unconsumed tail. To descend into a box, open a fresh
/// reader over its [`body`](RawBox::body), or over [`payload`](RawBox::payload) when a `uuid` box's
/// user type is framing rather than payload.
///
/// ```
/// use gamut_isobmff::BoxReader;
/// // Two consecutive boxes: an empty 8-byte `free`, then a `skip` with a 2-byte body.
/// let data = [
///     0, 0, 0, 8, b'f', b'r', b'e', b'e', // free: size 8, empty body
///     0, 0, 0, 10, b's', b'k', b'i', b'p', 0xAA, 0xBB, // skip: size 10, body {AA, BB}
/// ];
/// let mut r = BoxReader::new(&data);
///
/// let free = r.next().expect("first box").unwrap();
/// assert_eq!(&free.ty, b"free");
/// assert_eq!(free.offset, 0); // header starts at the slice start
/// assert!(free.body.is_empty());
/// assert_eq!(r.position(), 8); // cursor now past the first box
///
/// let skip = r.next().expect("second box").unwrap();
/// assert_eq!(&skip.ty, b"skip");
/// assert_eq!(skip.offset, 8); // header starts right after `free`; body is at 8 + 8 = 16
/// assert_eq!(skip.body, &[0xAA, 0xBB]);
/// assert_eq!(r.position(), 18);
///
/// assert_eq!(r.remaining(), 0);
/// assert!(r.next().is_none()); // clean end of the slice
/// ```
pub struct BoxReader<'a> {
    data: &'a [u8],
    pos: usize,
}

/// One box yielded by a [`BoxReader`]: its four-character type, a borrow of its body, and
/// the absolute offset of its header within the slice the reader was created over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawBox<'a> {
    /// The box type (its four-character code).
    pub ty: [u8; 4],
    /// The box body — the bytes after the complete size/type header. For a `uuid` box this starts
    /// with the 16-byte user type; [`payload`](Self::payload) omits that prefix.
    pub body: &'a [u8],
    /// The 16-byte user type for a `uuid` box, or `None` for every other box type.
    pub user_type: Option<[u8; 16]>,
    /// Absolute offset of this box's header within the slice the [`BoxReader`] was created over
    /// (the size field). After yielding this box, [`BoxReader::position`] is its authoritative end
    /// offset, including a 64-bit size header when present.
    pub offset: usize,
}

impl RawBox<'_> {
    /// Returns the box payload, excluding the 16-byte user type prefix of a `uuid` box.
    ///
    /// For every other box type this is identical to [`body`](Self::body).
    #[must_use]
    pub fn payload(&self) -> &[u8] {
        if self.user_type.is_some() {
            self.body.get(16..).unwrap_or_default()
        } else {
            self.body
        }
    }
}

impl<'a> BoxReader<'a> {
    /// Creates a cursor at the start of `data`.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// The current cursor position: the number of bytes consumed from the start of the slice, i.e.
    /// the absolute offset at which the next [`Iterator::next`] would read a header.
    #[must_use]
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Bytes not yet consumed.
    #[must_use]
    pub fn remaining(&self) -> usize {
        // `pos` only ever moves to an `end` that `bytes` just sliced out of `data`, or to
        // `data.len()` itself, so it never passes the end.
        self.data.len() - self.pos
    }

    /// Consumes `n` bytes, returning them, or an
    /// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if fewer remain.
    pub(crate) fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let offset = self.pos as u64;
        let end = self.pos.checked_add(n).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "ISOBMFF: length overflow")
                .with_byte_offset(offset)
        })?;
        let slice = self.data.get(self.pos..end).ok_or_else(|| {
            Error::invalid_input(env!("CARGO_PKG_NAME"), "ISOBMFF: unexpected end of box")
                .with_byte_offset(offset)
        })?;
        self.pos = end;
        Ok(slice)
    }

    // The scalar readers below index the slice `bytes(n)` returns, which is exactly `n` bytes
    // long or an error, so every index is in range.

    /// Reads one byte.
    pub(crate) fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    /// Reads a big-endian `u16`.
    pub(crate) fn u16(&mut self) -> Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    /// Reads a big-endian `u32`.
    pub(crate) fn u32(&mut self) -> Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Reads a big-endian `u64`.
    pub(crate) fn u64(&mut self) -> Result<u64> {
        let b = self.bytes(8)?;
        Ok(u64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Reads a four-character code.
    pub(crate) fn fourcc(&mut self) -> Result<[u8; 4]> {
        let b = self.bytes(4)?;
        Ok([b[0], b[1], b[2], b[3]])
    }

    /// Reads the box header and body at the cursor, advancing past it. The caller has checked that
    /// bytes remain; on error the cursor is left wherever the failed read stopped.
    fn read_box(&mut self) -> Result<RawBox<'a>> {
        let offset = self.pos;
        let size = self.u32()?;
        let ty = self.fourcc()?;
        let (size, header_size) = match size {
            // `offset` was `pos`, which never passes the end (see `remaining`).
            0 => (self.data.len() - offset, 8),
            1 => {
                let large_size = usize::try_from(self.u64()?).map_err(|_| {
                    Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "ISOBMFF: box size exceeds address space",
                    )
                    .with_byte_offset(offset as u64)
                })?;
                (large_size, 16)
            }
            size => (
                usize::try_from(size).map_err(|_| {
                    Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "ISOBMFF: box size exceeds address space",
                    )
                    .with_byte_offset(offset as u64)
                })?,
                8,
            ),
        };
        if size < header_size {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "ISOBMFF: box size smaller than header",
            )
            .with_byte_offset(offset as u64));
        }
        // `size >= header_size` was just checked.
        let body = self.bytes(size - header_size)?;
        let user_type = if &ty == b"uuid" {
            let Some(user_type) = body.first_chunk::<16>() else {
                return Err(Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "ISOBMFF: truncated uuid user type",
                )
                .with_byte_offset(offset as u64));
            };
            Some(*user_type)
        } else {
            None
        };
        Ok(RawBox {
            ty,
            body,
            user_type,
            offset,
        })
    }
}

impl<'a> Iterator for BoxReader<'a> {
    type Item = Result<RawBox<'a>>;

    /// Reads the next box header and body, advancing past it; `None` at a clean end of the slice.
    ///
    /// The yielded [`RawBox::offset`] records where this box's header began within the slice.
    ///
    /// A 32-bit `size` of 1 selects the following 64-bit `largesize`; a size of 0 extends the box
    /// through the end of this reader's slice. Of this crate's writers only [`append_box`] emits the
    /// 64-bit form.
    ///
    /// Yields an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if the
    /// header or body is truncated, the declared size is smaller than its header, a size cannot
    /// fit the platform address space, or a `uuid` body does not contain its complete 16-byte user
    /// type. After an error the iteration ends: the cursor moves to the end of the slice, so
    /// [`position`](BoxReader::position) is the slice length and the next call yields `None`. Read
    /// `position` *before* the call to learn where the malformed box began.
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining() == 0 {
            return None;
        }
        let result = self.read_box();
        if result.is_err() {
            self.pos = self.data.len();
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::{append_box, append_header};

    /// The header of a `jxlc` box with `payload_len` bytes of payload.
    fn header(payload_len: u64) -> Vec<u8> {
        let mut out = Vec::new();
        append_header(&mut out, b"jxlc", payload_len);
        out
    }

    #[test]
    fn a_box_is_appended_after_what_is_there() {
        let mut out = vec![0xEE];
        append_box(&mut out, b"free", &[]);
        append_box(&mut out, b"jxll", &[10]);
        assert_eq!(out, b"\xEE\0\0\0\x08free\0\0\0\x09jxll\x0A");
    }

    #[test]
    fn a_box_of_4_gib_takes_the_64_bit_size() {
        // The largest box a 32-bit size can state, header included, and the next one.
        assert_eq!(header(0xFFFF_FFF7), b"\xFF\xFF\xFF\xFFjxlc");
        assert_eq!(header(0xFFFF_FFF8), b"\0\0\0\x01jxlc\0\0\0\x01\0\0\0\x08");
    }
}
