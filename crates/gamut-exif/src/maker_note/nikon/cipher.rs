//! The stream cipher a `Nikon3` note enciphers its version-gated records with (issue #1283).
//!
//! exiv2's `ncrypt` (`third_party/exiv2/src/makernote_int.cpp` from line 1069), keyed as its
//! `nikonCrypt` (lines 926–965) keys it; `references/exif/nikon/README.md` ("The record cipher")
//! cites both and records where the two substitution tables come from.

/// The first substitution table, indexed by the low byte of the serial number (`xlat[0]` of
/// `makernote_int.cpp` line 1070; see `references/exif/nikon/README.md` on its provenance).
const XLAT_SERIAL: [u8; 256] = [
    0xc1, 0xbf, 0x6d, 0x0d, 0x59, 0xc5, 0x13, 0x9d, 0x83, 0x61, 0x6b, 0x4f, 0xc7, 0x7f, 0x3d, 0x3d,
    0x53, 0x59, 0xe3, 0xc7, 0xe9, 0x2f, 0x95, 0xa7, 0x95, 0x1f, 0xdf, 0x7f, 0x2b, 0x29, 0xc7, 0x0d,
    0xdf, 0x07, 0xef, 0x71, 0x89, 0x3d, 0x13, 0x3d, 0x3b, 0x13, 0xfb, 0x0d, 0x89, 0xc1, 0x65, 0x1f,
    0xb3, 0x0d, 0x6b, 0x29, 0xe3, 0xfb, 0xef, 0xa3, 0x6b, 0x47, 0x7f, 0x95, 0x35, 0xa7, 0x47, 0x4f,
    0xc7, 0xf1, 0x59, 0x95, 0x35, 0x11, 0x29, 0x61, 0xf1, 0x3d, 0xb3, 0x2b, 0x0d, 0x43, 0x89, 0xc1,
    0x9d, 0x9d, 0x89, 0x65, 0xf1, 0xe9, 0xdf, 0xbf, 0x3d, 0x7f, 0x53, 0x97, 0xe5, 0xe9, 0x95, 0x17,
    0x1d, 0x3d, 0x8b, 0xfb, 0xc7, 0xe3, 0x67, 0xa7, 0x07, 0xf1, 0x71, 0xa7, 0x53, 0xb5, 0x29, 0x89,
    0xe5, 0x2b, 0xa7, 0x17, 0x29, 0xe9, 0x4f, 0xc5, 0x65, 0x6d, 0x6b, 0xef, 0x0d, 0x89, 0x49, 0x2f,
    0xb3, 0x43, 0x53, 0x65, 0x1d, 0x49, 0xa3, 0x13, 0x89, 0x59, 0xef, 0x6b, 0xef, 0x65, 0x1d, 0x0b,
    0x59, 0x13, 0xe3, 0x4f, 0x9d, 0xb3, 0x29, 0x43, 0x2b, 0x07, 0x1d, 0x95, 0x59, 0x59, 0x47, 0xfb,
    0xe5, 0xe9, 0x61, 0x47, 0x2f, 0x35, 0x7f, 0x17, 0x7f, 0xef, 0x7f, 0x95, 0x95, 0x71, 0xd3, 0xa3,
    0x0b, 0x71, 0xa3, 0xad, 0x0b, 0x3b, 0xb5, 0xfb, 0xa3, 0xbf, 0x4f, 0x83, 0x1d, 0xad, 0xe9, 0x2f,
    0x71, 0x65, 0xa3, 0xe5, 0x07, 0x35, 0x3d, 0x0d, 0xb5, 0xe9, 0xe5, 0x47, 0x3b, 0x9d, 0xef, 0x35,
    0xa3, 0xbf, 0xb3, 0xdf, 0x53, 0xd3, 0x97, 0x53, 0x49, 0x71, 0x07, 0x35, 0x61, 0x71, 0x2f, 0x43,
    0x2f, 0x11, 0xdf, 0x17, 0x97, 0xfb, 0x95, 0x3b, 0x7f, 0x6b, 0xd3, 0x25, 0xbf, 0xad, 0xc7, 0xc5,
    0xc5, 0xb5, 0x8b, 0xef, 0x2f, 0xd3, 0x07, 0x6b, 0x25, 0x49, 0x95, 0x25, 0x49, 0x6d, 0x71, 0xc7,
];

/// The second substitution table, indexed by the XOR of the shutter count's four bytes (`xlat[1]`
/// of `makernote_int.cpp` line 1085).
const XLAT_COUNT: [u8; 256] = [
    0xa7, 0xbc, 0xc9, 0xad, 0x91, 0xdf, 0x85, 0xe5, 0xd4, 0x78, 0xd5, 0x17, 0x46, 0x7c, 0x29, 0x4c,
    0x4d, 0x03, 0xe9, 0x25, 0x68, 0x11, 0x86, 0xb3, 0xbd, 0xf7, 0x6f, 0x61, 0x22, 0xa2, 0x26, 0x34,
    0x2a, 0xbe, 0x1e, 0x46, 0x14, 0x68, 0x9d, 0x44, 0x18, 0xc2, 0x40, 0xf4, 0x7e, 0x5f, 0x1b, 0xad,
    0x0b, 0x94, 0xb6, 0x67, 0xb4, 0x0b, 0xe1, 0xea, 0x95, 0x9c, 0x66, 0xdc, 0xe7, 0x5d, 0x6c, 0x05,
    0xda, 0xd5, 0xdf, 0x7a, 0xef, 0xf6, 0xdb, 0x1f, 0x82, 0x4c, 0xc0, 0x68, 0x47, 0xa1, 0xbd, 0xee,
    0x39, 0x50, 0x56, 0x4a, 0xdd, 0xdf, 0xa5, 0xf8, 0xc6, 0xda, 0xca, 0x90, 0xca, 0x01, 0x42, 0x9d,
    0x8b, 0x0c, 0x73, 0x43, 0x75, 0x05, 0x94, 0xde, 0x24, 0xb3, 0x80, 0x34, 0xe5, 0x2c, 0xdc, 0x9b,
    0x3f, 0xca, 0x33, 0x45, 0xd0, 0xdb, 0x5f, 0xf5, 0x52, 0xc3, 0x21, 0xda, 0xe2, 0x22, 0x72, 0x6b,
    0x3e, 0xd0, 0x5b, 0xa8, 0x87, 0x8c, 0x06, 0x5d, 0x0f, 0xdd, 0x09, 0x19, 0x93, 0xd0, 0xb9, 0xfc,
    0x8b, 0x0f, 0x84, 0x60, 0x33, 0x1c, 0x9b, 0x45, 0xf1, 0xf0, 0xa3, 0x94, 0x3a, 0x12, 0x77, 0x33,
    0x4d, 0x44, 0x78, 0x28, 0x3c, 0x9e, 0xfd, 0x65, 0x57, 0x16, 0x94, 0x6b, 0xfb, 0x59, 0xd0, 0xc8,
    0x22, 0x36, 0xdb, 0xd2, 0x63, 0x98, 0x43, 0xa1, 0x04, 0x87, 0x86, 0xf7, 0xa6, 0x26, 0xbb, 0xd6,
    0x59, 0x4d, 0xbf, 0x6a, 0x2e, 0xaa, 0x2b, 0xef, 0xe6, 0x78, 0xb6, 0x4e, 0xe0, 0x2f, 0xdc, 0x7c,
    0xbe, 0x57, 0x19, 0x32, 0x7e, 0x2a, 0xd0, 0xb8, 0xba, 0x29, 0x00, 0x3c, 0x52, 0x7d, 0xa8, 0x49,
    0x3b, 0x2d, 0xeb, 0x25, 0x49, 0xfa, 0xa3, 0xaa, 0x39, 0xa7, 0xc5, 0xa7, 0x50, 0x11, 0x36, 0xfb,
    0xc6, 0x67, 0x4a, 0xf5, 0xa5, 0x12, 0x65, 0x7e, 0xb0, 0xdf, 0xaf, 0x4e, 0xb3, 0x61, 0x7f, 0x2f,
];

/// The serial number exiv2 substitutes for a `SerialNumber` that is not a decimal number, when
/// the body's `Model` names a D50 (`makernote_int.cpp` line 956).
const D50_SERIAL: u32 = 0x22;
/// The substitute for every other such body (line 958).
const OTHER_SERIAL: u32 = 0x60;

/// The key of a `Nikon3` note's record cipher: the body's serial number and shutter count
/// (`SerialNumber` `0x001d` and `ShutterCount` `0x00a7`), as exiv2's `nikonCrypt` reads them.
///
/// Built by [`Nikon3Tags::cipher_key`](super::Nikon3Tags::cipher_key) from a note, or by
/// [`new`](Self::new) from the two numbers. The cipher XORs a keystream over the bytes, so
/// [`apply`](Self::apply) both enciphers and deciphers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NikonCipherKey {
    serial: u32,
    shutter_count: u32,
}

impl NikonCipherKey {
    /// The key for a body of serial number `serial` at shutter count `shutter_count`.
    #[must_use]
    pub fn new(serial: u32, shutter_count: u32) -> Self {
        Self {
            serial,
            shutter_count,
        }
    }

    /// The serial number the key was built from: `SerialNumber` read as a decimal number, or
    /// exiv2's substitute for one that is not (`0x22` for a D50, `0x60` otherwise).
    #[must_use]
    pub fn serial(&self) -> u32 {
        self.serial
    }

    /// The shutter count the key was built from.
    #[must_use]
    pub fn shutter_count(&self) -> u32 {
        self.shutter_count
    }

    /// XORs the cipher's keystream over `bytes`, its first byte taking the keystream's first
    /// byte: enciphers plain bytes, and deciphers enciphered ones. A record is enciphered from the
    /// byte [`NikonRecord::cipher_start`](super::NikonRecord::cipher_start) names, so that is the
    /// slice to pass.
    pub fn apply(&self, bytes: &mut [u8]) {
        let [serial, ..] = self.serial.to_le_bytes();
        let count = self
            .shutter_count
            .to_le_bytes()
            .into_iter()
            .fold(0, |key, byte| key ^ byte);
        let step = XLAT_SERIAL[usize::from(serial)];
        let mut stream = XLAT_COUNT[usize::from(count)];
        let mut factor: u8 = 0x60;
        for byte in bytes {
            stream = stream.wrapping_add(step.wrapping_mul(factor));
            factor = factor.wrapping_add(1);
            *byte ^= stream;
        }
    }
}

/// The serial number exiv2 keys the cipher with, given the note's `SerialNumber` text and the
/// body's `Model`: the text as a decimal number when it is one, else `0x22` for a model containing
/// `D50` and `0x60` for any other non-empty model, else nothing (`makernote_int.cpp` lines
/// 943–960).
pub(super) fn serial(serial_number: &str, model: Option<&str>) -> Option<u32> {
    if let Some(serial) = decimal(serial_number) {
        return Some(serial);
    }
    match model? {
        "" => None,
        model if model.contains("D50") => Some(D50_SERIAL),
        _ => Some(OTHER_SERIAL),
    }
}

/// `text` read as exiv2's `stringTo<uint32_t>` reads it, through a C++ `istream`: optional
/// whitespace, an optional sign, decimal digits that fit a `u32`, optional whitespace, and nothing
/// else. A minus sign negates modulo 2³², as `num_get` does for an unsigned type.
fn decimal(text: &str) -> Option<u32> {
    // The C locale's `isspace`, which `char::is_ascii_whitespace` misses only in vertical tab.
    let text = text.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r'));
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    // `u32::from_str` would accept a second sign; the stream does not.
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let magnitude: u32 = digits.parse().ok()?;
    Some(if negative {
        magnitude.wrapping_neg()
    } else {
        magnitude
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keystream for serial 3001234 (`0x002dcb92`, low byte `0x92`) at shutter count 56789
    /// (`0x0000ddd5`, bytes XOR to `0x08`), worked by hand from `ncrypt`:
    /// `ci = XLAT_SERIAL[0x92] = 0xe3`, `cj = XLAT_COUNT[0x08] = 0xd4`, then `cj += ci * ck++`
    /// from `ck = 0x60` — so the first byte is `0xd4 + 0x20 = 0xf4`.
    #[test]
    fn the_keystream_follows_ncrypt() {
        let key = NikonCipherKey::new(3_001_234, 56_789);
        let mut bytes = [0; 3];
        key.apply(&mut bytes);
        let (ci, mut cj) = (0xe3_u8, 0xd4_u8);
        let mut want = [0; 3];
        for (i, byte) in want.iter_mut().enumerate() {
            cj = cj.wrapping_add(ci.wrapping_mul(0x60 + i as u8));
            *byte = cj;
        }
        assert_eq!(bytes, want);
        assert_eq!(bytes[0], 0xf4);
    }

    /// Every byte of the serial but the low one, and the shutter count only through the XOR of
    /// its bytes, leaves the keystream unchanged; changing either changes it.
    #[test]
    fn the_key_reads_the_serials_low_byte_and_the_counts_byte_xor() {
        let stream = |serial, count| {
            let mut bytes = [0; 8];
            NikonCipherKey::new(serial, count).apply(&mut bytes);
            bytes
        };
        let base = stream(0x0000_0072, 0x0000_ddd5);
        assert_eq!(stream(0xabcd_ef72, 0x0000_ddd5), base);
        assert_eq!(stream(0x0000_0072, 0xd5dd_0000), base);
        assert_ne!(stream(0x0000_0073, 0x0000_ddd5), base);
        assert_ne!(stream(0x0000_0072, 0x0000_ddd4), base);
        // An OR or AND fold would map these two counts together; the XOR does not.
        assert_ne!(
            stream(0x0000_0072, 0x0000_0303),
            stream(0x0000_0072, 0x0000_0300)
        );
    }

    /// The keystream runs past the point where `ck` wraps (256 bytes), with no panic.
    #[test]
    fn applying_twice_restores_the_bytes() {
        let key = NikonCipherKey::new(0x60, 0xffff_ffff);
        let plain: Vec<u8> = (0..600).map(|i| (i % 256) as u8).collect();
        let mut bytes = plain.clone();
        key.apply(&mut bytes);
        assert_ne!(bytes, plain);
        key.apply(&mut bytes);
        assert_eq!(bytes, plain);
    }

    #[test]
    fn the_key_keeps_both_numbers() {
        let key = NikonCipherKey::new(7, 9);
        assert_eq!((key.serial(), key.shutter_count()), (7, 9));
    }

    #[test]
    fn a_decimal_serial_reads_as_istream_reads_it() {
        assert_eq!(decimal("3001234"), Some(3_001_234));
        // Each of the C locale's six whitespace characters, one alternative of the trim each.
        assert_eq!(decimal(" \t\x0b+42\r\n\x0c"), Some(42));
        assert_eq!(decimal("-1"), Some(u32::MAX));
        assert_eq!(decimal("4294967295"), Some(u32::MAX));
    }

    /// Each refusal: no digits, a second sign, trailing text, inner space, and overflow.
    #[test]
    fn a_non_decimal_serial_is_refused() {
        for text in [
            "",
            " ",
            "-",
            "+-1",
            "++1",
            "12ab",
            "12 34",
            "4294967296",
            "0x10",
        ] {
            assert_eq!(decimal(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_non_decimal_serial_falls_back_on_the_model() {
        assert_eq!(serial("123", None), Some(123));
        assert_eq!(serial("No. 1", Some("NIKON D50")), Some(D50_SERIAL));
        // exiv2 tests containment, so a D5000 takes the D50's substitute too.
        assert_eq!(serial("No. 1", Some("NIKON D5000")), Some(D50_SERIAL));
        assert_eq!(serial("No. 1", Some("NIKON D300")), Some(OTHER_SERIAL));
        assert_eq!(serial("No. 1", Some("")), None);
        assert_eq!(serial("No. 1", None), None);
    }
}
