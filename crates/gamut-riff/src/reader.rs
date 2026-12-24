//! Reading the RIFF/WebP chunk structure: validate the 12-byte WebP file header, then iterate the
//! contained chunks (RFC 9649 §2.3-§2.4).

use gamut_core::{Error, Result};

use crate::chunk::{CHUNK_HEADER_LEN, Chunk, RIFF_HEADER_LEN, pad_len};
use crate::fourcc::FourCc;

/// Iterator over the top-level chunks of a WebP file's `RIFF`/`WEBP` payload.
///
/// Build one with [`RiffReader::new`], which validates the 12-byte WebP file header (`RIFF` + file
/// size + `WEBP`) and bounds the chunk region to the declared file size. Each [`Iterator::next`]
/// yields the next [`Chunk`], or an
/// [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error (after which iteration
/// ends) when the stream is truncated or a chunk's size runs past the available data.
#[derive(Debug, Clone)]
pub struct RiffReader<'a> {
    /// Remaining bytes, positioned at the next chunk header. Emptied once exhausted or on error.
    rest: &'a [u8],
    /// Offset of `rest` within the complete RIFF input.
    offset: usize,
    /// Bytes of the input past the region the file-size field declares. Fixed at construction.
    trailing: usize,
}

impl<'a> RiffReader<'a> {
    /// Parses the 12-byte WebP file header and returns a reader positioned at the first chunk.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error if `data`
    /// is shorter than the 12-byte header, does not begin with the `RIFF` magic, has a form other
    /// than `WEBP`, or declares a file size that runs past the end of `data`.
    pub fn new(data: &'a [u8]) -> Result<Self> {
        // 12-byte header: 'RIFF' (4) + file size (4, little-endian) + form (4). Destructured rather
        // than indexed, so no byte below is read without the pattern having proved it present.
        let &[r0, r1, r2, r3, s0, s1, s2, s3, f0, f1, f2, f3, ..] = data else {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "RIFF: shorter than 12-byte file header",
            )
            .with_byte_offset(data.len() as u64));
        };
        if FourCc([r0, r1, r2, r3]) != FourCc::RIFF {
            return Err(
                Error::invalid_input(env!("CARGO_PKG_NAME"), "RIFF: missing RIFF magic")
                    .with_byte_offset(0),
            );
        }
        if FourCc([f0, f1, f2, f3]) != FourCc::WEBP {
            return Err(
                Error::invalid_input(env!("CARGO_PKG_NAME"), "RIFF: form is not WEBP")
                    .with_byte_offset(8),
            );
        }
        // file_size counts everything after the size field: the 'WEBP' form (4) plus the chunks, so
        // the chunk region is bytes 12..(8 + file_size). The checked split rejects a file_size
        // claiming more bytes than are present, and the `get` one below 4, which would end the
        // region before it starts. The sum is checked because `usize` is 32 bits on wasm32, where
        // `8 + u32::MAX` would wrap. Any trailing data past the region is ignored (RFC 9649 §2.4).
        let file_size = u32::from_le_bytes([s0, s1, s2, s3]) as usize;
        let Some((rest, trailing)) = file_size
            .checked_add(8)
            .and_then(|end| data.split_at_checked(end))
            .and_then(|(region, trailing)| Some((region.get(RIFF_HEADER_LEN..)?, trailing)))
        else {
            return Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "RIFF: declared file size out of range",
            )
            .with_byte_offset(4));
        };
        Ok(Self {
            rest,
            offset: RIFF_HEADER_LEN,
            trailing: trailing.len(),
        })
    }

    /// Pairs each chunk with the input offset of its 8-byte header — the one offset walk behind
    /// [`WebpLayout::parse`](crate::WebpLayout::parse)'s error offsets and
    /// [`c2pa_span`](crate::c2pa_span)'s ranges, so neither re-derives the framing arithmetic.
    pub(crate) fn located(mut self) -> impl Iterator<Item = Result<(usize, Chunk<'a>)>> {
        core::iter::from_fn(move || {
            let start = self.offset;
            self.next().map(|chunk| chunk.map(|chunk| (start, chunk)))
        })
    }

    /// Bytes of the input that lie past the region the RIFF file-size field declares.
    ///
    /// The spec says a file "SHOULD NOT contain any data after the data specified by _File Size_",
    /// but that "readers MAY parse such files, ignoring the trailing data" (RFC 9649 §2.4). This
    /// reader takes the permissive option, so a non-zero count here is the only way to notice that
    /// the input was not exactly the file it claimed to be — useful for a strict caller, or for
    /// recovering an appended payload such as a motion-photo stream.
    #[must_use]
    pub const fn trailing_bytes(&self) -> usize {
        self.trailing
    }
}

impl<'a> Iterator for RiffReader<'a> {
    type Item = Result<Chunk<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        // Framed by `split_*` rather than indexed: each split either proves the bytes present or
        // yields the typed error, so the size field — the number a hostile file chooses — never
        // drives a slice bound of its own.
        let Some((&[c0, c1, c2, c3, s0, s1, s2, s3], body)) =
            self.rest.split_first_chunk::<CHUNK_HEADER_LEN>()
        else {
            let offset = self.offset;
            self.rest = &[];
            return Some(Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "RIFF: truncated chunk header",
            )
            .with_byte_offset(offset as u64)));
        };
        let fourcc = FourCc([c0, c1, c2, c3]);
        let size = u32::from_le_bytes([s0, s1, s2, s3]);
        // `u32` → `usize` widens on every supported target (32- and 64-bit).
        let Some((payload, after)) = body.split_at_checked(size as usize) else {
            let offset = self.offset;
            self.rest = &[];
            return Some(Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "RIFF: chunk size exceeds remaining data",
            )
            .with_byte_offset(offset as u64)));
        };
        // `offset` plus the bytes framed so far stays within the input, whose length is a `usize`,
        // so neither this sum nor `end + pad` below can overflow.
        let end = self.offset + CHUNK_HEADER_LEN + payload.len();
        let pad = pad_len(size);
        // An odd payload is followed by a pad byte "which MUST be 0 to conform with RIFF"
        // (RFC 9649 §2.3). A non-conforming final chunk may omit it entirely — the `get` below
        // clamps for that — but a pad byte that is present and non-zero is malformed, and silently
        // skipping it would hide a byte an attacker controls.
        if let Some(&byte) = after.first()
            && pad == 1
            && byte != 0
        {
            self.rest = &[];
            return Some(Err(Error::invalid_input(
                env!("CARGO_PKG_NAME"),
                "RIFF: chunk pad byte is not zero",
            )
            .with_byte_offset(end as u64)));
        }
        // Advance past the RIFF pad byte. A non-conforming final chunk may omit it; `get` clamps so
        // the reader simply ends instead of erroring on it.
        self.rest = after.get(pad..).unwrap_or(&[]);
        self.offset = end + pad;
        Some(Ok(Chunk { fourcc, payload }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::RiffWriter;

    /// Builds a WebP file with the given chunks via the writer (the round-trip counterpart).
    fn build(chunks: &[(FourCc, &[u8])]) -> Vec<u8> {
        let mut w = RiffWriter::new();
        for (fourcc, payload) in chunks {
            w.write_chunk(*fourcc, payload).unwrap();
        }
        w.finish().unwrap()
    }

    #[test]
    fn roundtrips_multiple_chunks() {
        let file = build(&[
            (FourCc::VP8X, &[0xab; 10]),
            (FourCc::VP8L, &[1, 2, 3]), // odd → padded
            (FourCc::EXIF, &[0xee; 4]),
        ]);
        let got: Vec<Chunk> = RiffReader::new(&file)
            .unwrap()
            .map(|c| c.unwrap())
            .collect();
        assert_eq!(got.len(), 3);
        assert_eq!(
            got[0],
            Chunk {
                fourcc: FourCc::VP8X,
                payload: &[0xab; 10]
            }
        );
        assert_eq!(
            got[1],
            Chunk {
                fourcc: FourCc::VP8L,
                payload: &[1, 2, 3][..]
            }
        );
        assert_eq!(
            got[2],
            Chunk {
                fourcc: FourCc::EXIF,
                payload: &[0xee; 4]
            }
        );
    }

    #[test]
    fn empty_chunk_list_yields_nothing() {
        let file = RiffWriter::new().finish().unwrap();
        assert_eq!(RiffReader::new(&file).unwrap().count(), 0);
    }

    #[test]
    fn rejects_short_header() {
        assert!(RiffReader::new(b"RIFF").is_err());
    }

    #[test]
    fn rejects_bad_magic() {
        let mut file = build(&[(FourCc::VP8L, &[0; 4])]);
        file[0] = b'X';
        assert!(RiffReader::new(&file).is_err());
    }

    #[test]
    fn rejects_non_webp_form() {
        let mut file = build(&[(FourCc::VP8L, &[0; 4])]);
        file[8] = b'A'; // corrupt 'WEBP'
        assert!(RiffReader::new(&file).is_err());
    }

    #[test]
    fn rejects_file_size_past_end() {
        let mut file = build(&[(FourCc::VP8L, &[0; 4])]);
        file[4..8].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        assert!(RiffReader::new(&file).is_err());
    }

    #[test]
    fn rejects_a_file_size_that_does_not_cover_the_form() {
        // The file size counts the 'WEBP' form, so 0..=3 would end the chunk region before byte 12.
        // No mutant reaches this guard — it is the `get` that refuses the inverted range — so each
        // value is asserted, and 4 (an empty chunk list) pins the boundary from the other side.
        for size in 0u32..4 {
            let mut file = build(&[]);
            file[4..8].copy_from_slice(&size.to_le_bytes());
            let error = RiffReader::new(&file).expect_err("a file size below 4 is refused");
            assert_eq!(error.byte_offset(), Some(4), "file size {size}");
        }
        let file = build(&[]);
        assert_eq!(file[4..8], 4u32.to_le_bytes());
        assert_eq!(RiffReader::new(&file).unwrap().count(), 0);
    }

    #[test]
    fn reads_final_empty_payload_chunk() {
        // A zero-payload final chunk leaves exactly CHUNK_HEADER_LEN bytes — the `<` boundary. It is
        // a complete header, so it must be read (not rejected as "truncated").
        let file = build(&[(FourCc::VP8L, &[])]);
        let chunks: Vec<_> = RiffReader::new(&file)
            .unwrap()
            .map(|c| c.unwrap())
            .collect();
        assert_eq!(
            chunks,
            vec![Chunk {
                fourcc: FourCc::VP8L,
                payload: &[][..]
            }]
        );
    }

    #[test]
    fn rejects_a_non_zero_pad_byte() {
        // The pad byte after an odd payload "MUST be 0 to conform with RIFF" (§2.3). A reader that
        // just skipped it would let an attacker smuggle a byte through every odd-sized chunk.
        let mut file = build(&[(FourCc::VP8L, &[1, 2, 3]), (FourCc::EXIF, &[4, 5])]);
        // 12 header + 8 chunk header + 3 payload = 23 is the pad byte's offset.
        assert_eq!(file[23], 0, "the writer emits a zero pad byte");
        assert!(
            RiffReader::new(&file).unwrap().all(|c| c.is_ok()),
            "the conforming file parses"
        );

        file[23] = 0xFF;
        let mut reader = RiffReader::new(&file).unwrap();
        // The pad byte belongs to the chunk that precedes it, so that chunk is what fails — the
        // reader never hands out a chunk whose framing it has already found to be malformed.
        let error = reader.next().unwrap().unwrap_err();
        assert_eq!(error.origin(), Some("gamut-riff"));
        assert_eq!(error.byte_offset(), Some(23));
        assert!(reader.next().is_none(), "iteration stops after an error");
    }

    #[test]
    fn tolerates_a_final_chunk_that_omits_its_pad_byte() {
        // A non-conforming writer may leave the trailing pad byte off the last chunk. There is no
        // byte to check, so this must still read cleanly — the pad-byte guard applies only to a pad
        // byte that is actually present.
        let mut w = RiffWriter::new();
        w.write_chunk(FourCc::VP8L, &[1, 2, 3]).unwrap();
        let mut file = w.finish().unwrap();
        file.pop(); // drop the pad byte
        let new_size = u32::try_from(file.len() - 8).unwrap();
        file[4..8].copy_from_slice(&new_size.to_le_bytes());

        let chunks: Vec<_> = RiffReader::new(&file)
            .unwrap()
            .map(|c| c.unwrap())
            .collect();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].payload, &[1, 2, 3]);
    }

    #[test]
    fn trailing_bytes_counts_data_past_the_declared_file_size() {
        let file = build(&[(FourCc::VP8L, &[0; 4])]);
        assert_eq!(
            RiffReader::new(&file).unwrap().trailing_bytes(),
            0,
            "a file that is exactly its declared size has no trailing data"
        );

        // Appending without touching the size field is how a motion-photo stream rides along. The
        // chunks still parse; the appended bytes are reported, not silently lost.
        let mut appended = file.clone();
        appended.extend_from_slice(b"appended payload");
        let reader = RiffReader::new(&appended).unwrap();
        assert_eq!(reader.trailing_bytes(), 16);
        assert_eq!(reader.count(), 1, "trailing data is not parsed as chunks");
    }

    #[test]
    fn errors_on_chunk_size_exceeding_data() {
        let mut file = build(&[(FourCc::VP8L, &[0; 4])]);
        // The chunk has 4 payload bytes available; declare 5 — one past the end, the boundary the
        // checked payload split must refuse rather than admit.
        file[16..20].copy_from_slice(&5u32.to_le_bytes());
        let mut reader = RiffReader::new(&file).unwrap();
        let error = reader.next().unwrap().unwrap_err();
        assert_eq!(error.origin(), Some("gamut-riff"));
        assert_eq!(error.byte_offset(), Some(12));
        assert!(reader.next().is_none(), "iteration stops after an error");
    }

    #[test]
    fn errors_on_truncated_trailing_header() {
        // A valid VP8L chunk followed by 3 stray bytes (too few for another header). Hand-build so
        // the RIFF file size includes the stray bytes.
        let mut w = RiffWriter::new();
        w.write_chunk(FourCc::VP8L, &[0; 4]).unwrap();
        let mut file = w.finish().unwrap();
        file.extend_from_slice(&[1, 2, 3]);
        let new_size = u32::try_from(file.len() - 8).unwrap();
        file[4..8].copy_from_slice(&new_size.to_le_bytes());
        let results: Vec<_> = RiffReader::new(&file).unwrap().collect();
        assert_eq!(results.len(), 2);
        assert!(results[0].is_ok());
        let error = results[1]
            .as_ref()
            .expect_err("trailing partial header is an error");
        assert_eq!(error.byte_offset(), Some(24));
    }
}
