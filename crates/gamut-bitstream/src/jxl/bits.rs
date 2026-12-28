//! The JPEG XL bit writer: fields packed from the least-significant bit of each byte upward
//! (ISO/IEC 18181-1, 9.2), plus the variable-length integer forms its headers and tables use.

/// An append-only, least-significant-bit-first bit buffer.
#[derive(Debug, Clone, Default)]
pub struct BitWriter {
    /// The completed bytes.
    bytes: Vec<u8>,
    /// The bits not yet forming a byte, from bit 0 up.
    pending: u64,
    /// How many bits of `pending` are in use: always below 8 between calls.
    pending_bits: u32,
}

impl BitWriter {
    /// Appends the low `n` bits of `value`, which must fit in them. `n` is at most 32.
    pub fn put(&mut self, value: u32, n: u32) {
        self.pending += u64::from(value) << self.pending_bits;
        self.pending_bits += n;
        let whole = self.pending_bits / 8;
        self.bytes
            .extend_from_slice(&self.pending.to_le_bytes()[..whole as usize]);
        self.pending >>= 8 * whole;
        self.pending_bits %= 8;
    }

    /// Appends `value` in the `U32` form: a 2-bit selector for the first of four
    /// `(bits, offset)` classes that holds it, then `value - offset` in that class's bits.
    ///
    /// The classes are contiguous from 0, each of at most 30 bits. A value above the last one has
    /// no form: a debug build panics, and a release build writes nothing.
    pub fn put_u32(&mut self, value: u32, classes: [(u32, u32); 4]) {
        for (selector, (bits, offset)) in (0u32..).zip(classes) {
            if value < offset + (1 << bits) {
                self.put(selector, 2);
                self.put(value - offset, bits);
                return;
            }
        }
        debug_assert!(false, "JXL: value outside its U32 classes");
    }

    /// Appends `value` in the `U8` form of the distribution tables: a zero flag, then the position
    /// of the leading one in 3 bits and the bits below it. `value` is below 256.
    pub fn put_u8(&mut self, value: u32) {
        match value.checked_ilog2() {
            None => self.put(0, 1),
            Some(log) => {
                self.put(1, 1);
                self.put(log, 3);
                self.put(value - (1 << log), log);
            }
        }
    }

    /// Pads with zero bits to the next byte boundary, and nothing when already on one.
    pub fn align(&mut self) {
        self.put(0, (8 - self.pending_bits) % 8);
    }

    /// Appends whole bytes. The writer must be on a byte boundary.
    pub fn put_bytes(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// The number of bits written so far.
    #[must_use]
    pub fn bit_len(&self) -> usize {
        8 * self.bytes.len() + self.pending_bits as usize
    }

    /// Appends the first `len` bits of `bytes`, taken from the low bit of each byte upward. `bytes`
    /// holds at least that many.
    pub fn put_bits(&mut self, bytes: &[u8], len: usize) {
        for &byte in &bytes[..len / 8] {
            self.put(u32::from(byte), 8);
        }
        if let Some(&last) = bytes[..len.div_ceil(8)].get(len / 8) {
            let bits = (len % 8) as u32;
            self.put(u32::from(last) % (1 << bits), bits);
        }
    }

    /// Pads to a byte boundary and returns the bytes.
    #[must_use]
    pub fn finish(mut self) -> Vec<u8> {
        self.align();
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::BitWriter;

    #[test]
    fn fields_fill_each_byte_from_its_low_bit() {
        let mut w = BitWriter::default();
        w.put(0b1, 1);
        w.put(0b01, 2);
        w.put(0x1FFF_FFFF, 32);
        assert_eq!(w.bit_len(), 35);
        // 1, then 01 above it, then 29 ones and three zeros above those.
        assert_eq!(w.finish(), [0xFB, 0xFF, 0xFF, 0xFF, 0x00]);
    }

    #[test]
    fn align_pads_to_a_byte_and_adds_nothing_on_a_boundary() {
        let mut w = BitWriter::default();
        w.align();
        assert_eq!(w.bit_len(), 0);
        w.put(1, 3);
        w.align();
        assert_eq!(w.bit_len(), 8);
        w.align();
        w.put_bytes(&[7, 9]);
        assert_eq!(w.finish(), [1, 7, 9]);
    }

    #[test]
    fn a_run_of_bits_lands_at_any_position() {
        let mut w = BitWriter::default();
        w.put(1, 1);
        // Whole bytes, then the low 3 bits of one whose others are set, then none at all.
        w.put_bits(&[0x81, 0xFF], 11);
        w.put_bits(&[], 0);
        assert_eq!(w.bit_len(), 12);
        w.put_bits(&[0x5A], 8);
        assert_eq!(w.finish(), [0x03, 0xAF, 0x05]);
    }

    /// The bits a `put` closure writes, as a value and a count.
    fn written(put: impl FnOnce(&mut BitWriter)) -> (u32, usize) {
        let mut w = BitWriter::default();
        put(&mut w);
        let len = w.bit_len();
        let mut bytes = w.finish();
        bytes.resize(4, 0);
        (u32::from_le_bytes(bytes.try_into().unwrap()), len)
    }

    #[test]
    fn a_u32_takes_the_first_class_that_holds_it() {
        let classes = [(0, 0), (0, 1), (4, 2), (6, 18)];
        for (value, bits, len) in [
            (0, 0b00, 2),
            (1, 0b01, 2),
            (2, 2, 6),
            (17, 2 + (15 << 2), 6),
            (18, 3, 8),
            (81, 3 + (63 << 2), 8),
        ] {
            assert_eq!(written(|w| w.put_u32(value, classes)), (bits, len));
        }
    }

    #[test]
    fn a_u8_is_its_leading_one_and_the_bits_below() {
        for (value, bits, len) in [
            (0, 0, 1),
            (1, 1, 4),
            (2, 1 + (1 << 1), 5),
            (3, 1 + (1 << 1) + (1 << 4), 5),
            (125, 1 + (6 << 1) + (61 << 4), 10),
        ] {
            assert_eq!(written(|w| w.put_u8(value)), (bits, len));
        }
    }
}
