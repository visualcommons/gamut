//! A `Nikon3` note's version-gated records: the stored bytes (issue #979) and the layout their
//! version selects, with where the cipher starts (issue #1283).

use gamut_ifd::Ifd;

use super::cipher::NikonCipherKey;
use super::{COLOR_BALANCE, LENS_DATA, SHOT_INFO, undefined};

/// Which of a `Nikon3` note's version-gated records a [`NikonRecord`] is.
///
/// `#[repr(u8)]` with permanent, append-only discriminants, so the value crosses a C boundary
/// unchanged.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NikonRecordKind {
    /// `ShotInfo` (`0x0091`).
    ShotInfo = 0,
    /// `ColorBalance` (`0x0097`).
    ColorBalance = 1,
    /// `LensData` (`0x0098`).
    LensData = 2,
}

impl NikonRecordKind {
    /// The record's tag in the note's IFD.
    #[must_use]
    pub fn tag(self) -> u16 {
        match self {
            NikonRecordKind::ShotInfo => SHOT_INFO,
            NikonRecordKind::ColorBalance => COLOR_BALANCE,
            NikonRecordKind::LensData => LENS_DATA,
        }
    }
}

/// The field layout a record's version selects: one of exiv2's binary-array configurations
/// (`third_party/exiv2/src/tiffimage_int.cpp` lines 608–893), chosen as its `nikonArrayIdx`
/// table chooses (`makernote_int.cpp` lines 874–900). Each variant names the exiv2 group its
/// fields are keyed under ([`group`](Self::group)); `references/exif/nikon/README.md` tables
/// which versions select which.
///
/// `#[repr(u8)]` with permanent, append-only discriminants, so the value crosses a C boundary
/// unchanged.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NikonRecordLayout {
    /// `ShotInfo` `0208` (the D80): `NikonSiD80`.
    ShotInfoD80 = 0,
    /// `ShotInfo` `0209` (the D40): `NikonSiD40`.
    ShotInfoD40 = 1,
    /// `ShotInfo` `0210` of 5291 bytes (the D300): `NikonSiD300a`.
    ShotInfoD300a = 2,
    /// `ShotInfo` `0210` of 5303 bytes (the D300 at firmware 1.10): `NikonSiD300b`.
    ShotInfoD300b = 3,
    /// Any other `ShotInfo` `02xx`: `NikonSi02xx`.
    ShotInfo02xx = 4,
    /// `ShotInfo` `01xx`: `NikonSi01xx`, the `02xx` fields unenciphered.
    ShotInfo01xx = 5,
    /// `ColorBalance` `0100` (the D100): `NikonCb1`.
    ColorBalance1 = 6,
    /// `ColorBalance` `0102` (the D2H): `NikonCb2`.
    ColorBalance2 = 7,
    /// `ColorBalance` `0205` (the D50): `NikonCb2a`.
    ColorBalance2a = 8,
    /// Any other `ColorBalance` `02xx` (the D2X, D2Hs, D200, D40): `NikonCb2b`.
    ColorBalance2b = 9,
    /// `ColorBalance` `0103` (the D70): `NikonCb3`.
    ColorBalance3 = 10,
    /// `ColorBalance` `0209`, `0212` or `0214` (the D3): `NikonCb4`.
    ColorBalance4 = 11,
    /// `LensData` `0100`: `NikonLd1`.
    LensData1 = 12,
    /// `LensData` `0101`, `0201`, `0202` or `0203`: `NikonLd2`.
    LensData2 = 13,
    /// `LensData` `0204`: `NikonLd3`.
    LensData3 = 14,
    /// `LensData` `0800`, `0801` or `0802` (the Z bodies): `NikonLd4`.
    LensData4 = 15,
}

impl NikonRecordLayout {
    /// The exiv2 group the layout's fields are keyed under (`Exif.<group>.<field>`;
    /// `third_party/exiv2/src/tags_int.cpp` lines 111–126).
    #[must_use]
    pub fn group(self) -> &'static str {
        use NikonRecordLayout as L;
        match self {
            L::ShotInfoD80 => "NikonSiD80",
            L::ShotInfoD40 => "NikonSiD40",
            L::ShotInfoD300a => "NikonSiD300a",
            L::ShotInfoD300b => "NikonSiD300b",
            L::ShotInfo02xx => "NikonSi02xx",
            L::ShotInfo01xx => "NikonSi01xx",
            L::ColorBalance1 => "NikonCb1",
            L::ColorBalance2 => "NikonCb2",
            L::ColorBalance2a => "NikonCb2a",
            L::ColorBalance2b => "NikonCb2b",
            L::ColorBalance3 => "NikonCb3",
            L::ColorBalance4 => "NikonCb4",
            L::LensData1 => "NikonLd1",
            L::LensData2 => "NikonLd2",
            L::LensData3 => "NikonLd3",
            L::LensData4 => "NikonLd4",
        }
    }
}

/// `nikonArrayIdx` (`makernote_int.cpp` lines 874–900) for `kind`: the layout a record of that
/// `version` and `len` bytes (version included) follows, and the byte its cipher starts at
/// (`None` for a plain record) — or `None` for a version exiv2 selects no layout for. The table
/// matches the first entry whose version is a prefix of the record's (and whose size, where it
/// gives one, is the record's), so the specific versions come before the `02`/`01` catch-alls.
fn select(
    kind: NikonRecordKind,
    version: [u8; 4],
    len: usize,
) -> Option<(NikonRecordLayout, Option<usize>)> {
    use NikonRecordKind as K;
    use NikonRecordLayout as L;
    let selected = match (kind, &version) {
        (K::ShotInfo, b"0208") => (L::ShotInfoD80, Some(4)),
        (K::ShotInfo, b"0209") => (L::ShotInfoD40, Some(4)),
        (K::ShotInfo, b"0210") if len == 5291 => (L::ShotInfoD300a, Some(4)),
        (K::ShotInfo, b"0210") if len == 5303 => (L::ShotInfoD300b, Some(4)),
        (K::ShotInfo, [b'0', b'2', ..]) => (L::ShotInfo02xx, Some(4)),
        (K::ShotInfo, [b'0', b'1', ..]) => (L::ShotInfo01xx, None),
        (K::ColorBalance, b"0100") => (L::ColorBalance1, None),
        (K::ColorBalance, b"0102") => (L::ColorBalance2, None),
        (K::ColorBalance, b"0103") => (L::ColorBalance3, None),
        (K::ColorBalance, b"0205") => (L::ColorBalance2a, Some(4)),
        (K::ColorBalance, b"0209" | b"0212" | b"0214") => (L::ColorBalance4, Some(284)),
        (K::ColorBalance, [b'0', b'2', ..]) => (L::ColorBalance2b, Some(284)),
        (K::LensData, b"0100") => (L::LensData1, None),
        (K::LensData, b"0101") => (L::LensData2, None),
        (K::LensData, b"0201" | b"0202" | b"0203") => (L::LensData2, Some(4)),
        (K::LensData, b"0204") => (L::LensData3, Some(4)),
        (K::LensData, b"0800" | b"0801" | b"0802") => (L::LensData4, Some(4)),
        _ => return None,
    };
    Some(selected)
}

/// One of a `Nikon3` note's version-gated records (`ShotInfo`, `ColorBalance`, `LensData`): the
/// record it is, its four version bytes, and the whole value verbatim.
///
/// The first four bytes of each record are an ASCII version (`"0100"`, `"0204"`, …) that decides
/// the layout of the rest ([`layout`](Self::layout)) — and, for most versions, that the rest is
/// enciphered from a fixed byte on ([`cipher_start`](Self::cipher_start)), keyed by the note's
/// `SerialNumber` and `ShutterCount` (a [`NikonCipherKey`]). [`bytes`](Self::bytes) is exactly
/// what the note stores, so the record re-emits byte-identically; the deciphered, typed fields
/// come from [`Nikon3Tags`](super::Nikon3Tags)' `*_fields` accessors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NikonRecord<'a> {
    kind: NikonRecordKind,
    version: [u8; 4],
    bytes: &'a [u8],
    selected: Option<(NikonRecordLayout, Option<usize>)>,
}

impl<'a> NikonRecord<'a> {
    /// `kind`'s record in `ifd`: an `UNDEFINED` value of at least its four version bytes;
    /// anything else is no record. The length floor is exiv2's (`nikonSelector` refuses a value
    /// under four bytes); the type check is gamut's own, since exiv2 reads the raw bytes of any
    /// type — its tag table types each record `UNDEFINED`, and only that type's value is the
    /// stored bytes as such, independent of byte order.
    pub(super) fn read(ifd: &'a Ifd, kind: NikonRecordKind) -> Option<Self> {
        let bytes = undefined(ifd, kind.tag())?;
        let version = *bytes.first_chunk::<4>()?;
        Some(Self {
            kind,
            version,
            bytes,
            selected: select(kind, version, bytes.len()),
        })
    }

    /// The record this is.
    #[must_use]
    pub fn kind(&self) -> NikonRecordKind {
        self.kind
    }

    /// The record's version: its first four bytes, as stored (ASCII digits in every body exiv2
    /// knows, e.g. `*b"0204"`).
    #[must_use]
    pub fn version(&self) -> [u8; 4] {
        self.version
    }

    /// The whole value verbatim, the version included and anything enciphered still enciphered.
    #[must_use]
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// The layout the version selects, or `None` for a version exiv2 knows no layout for (whose
    /// bytes are then only [`bytes`](Self::bytes)).
    #[must_use]
    pub fn layout(&self) -> Option<NikonRecordLayout> {
        self.selected.map(|(layout, _)| layout)
    }

    /// The byte the cipher starts at (counted from the record's first, so `4` right after the
    /// version), or `None` for a plain record or one of no known layout. The cipher runs to the
    /// record's end; a record that ends at or before this byte holds nothing enciphered.
    #[must_use]
    pub fn cipher_start(&self) -> Option<usize> {
        self.selected.and_then(|(_, start)| start)
    }

    /// The record with its enciphered bytes deciphered under `key`: a copy of
    /// [`bytes`](Self::bytes), the bytes from [`cipher_start`](Self::cipher_start) to the end
    /// XORed with `key`'s keystream. `None` when the version selects no layout, or when there are
    /// enciphered bytes and no key — exiv2 then decodes the enciphered bytes as they stand, which
    /// gamut refuses to type.
    pub(super) fn deciphered(&self, key: Option<NikonCipherKey>) -> Option<Vec<u8>> {
        let (_, start) = self.selected?;
        let mut plain = self.bytes.to_vec();
        if let Some(enciphered) = start.and_then(|start| plain.get_mut(start..))
            && !enciphered.is_empty()
        {
            key?.apply(enciphered);
        }
        Some(plain)
    }
}

#[cfg(test)]
mod tests {
    use gamut_ifd::Value;

    use super::*;

    #[test]
    fn record_kinds_name_their_tags_and_frozen_discriminants() {
        let kinds = [
            (NikonRecordKind::ShotInfo, 0x0091, 0),
            (NikonRecordKind::ColorBalance, 0x0097, 1),
            (NikonRecordKind::LensData, 0x0098, 2),
        ];
        for (kind, tag, discriminant) in kinds {
            assert_eq!(kind.tag(), tag, "{kind:?}");
            assert_eq!(kind as u8, discriminant, "{kind:?}");
        }
    }

    /// Exactly the four version bytes is a record; one byte fewer, another type, or no entry at
    /// all is none (exiv2's selector refuses the short one too).
    #[test]
    fn a_record_needs_its_four_version_bytes_as_undefined() {
        let mut ifd = Ifd::new();
        ifd.set(SHOT_INFO, Value::Undefined(b"0204".to_vec()));
        ifd.set(COLOR_BALANCE, Value::Undefined(b"010".to_vec()));
        ifd.set(LENS_DATA, Value::Byte(b"0101 data".to_vec()));
        let shot = NikonRecord::read(&ifd, NikonRecordKind::ShotInfo).expect("a record");
        assert_eq!(shot.version(), *b"0204");
        assert_eq!(shot.bytes(), b"0204");
        assert_eq!(NikonRecord::read(&ifd, NikonRecordKind::ColorBalance), None);
        assert_eq!(NikonRecord::read(&ifd, NikonRecordKind::LensData), None);
        assert_eq!(
            NikonRecord::read(&Ifd::new(), NikonRecordKind::ShotInfo),
            None
        );
    }

    /// Every row of `nikonArrayIdx` for the three records, one version per or-pattern
    /// alternative, with the layout and cipher start it selects.
    #[test]
    fn each_version_selects_exiv2s_layout_and_cipher_start() {
        use NikonRecordKind as K;
        use NikonRecordLayout as L;
        /// Record, version, length, and the layout and cipher start selected.
        type Row = (K, &'static [u8; 4], usize, L, Option<usize>);
        let rows: [Row; 26] = [
            (K::ShotInfo, b"0208", 1156, L::ShotInfoD80, Some(4)),
            (K::ShotInfo, b"0209", 1113, L::ShotInfoD40, Some(4)),
            (K::ShotInfo, b"0210", 5291, L::ShotInfoD300a, Some(4)),
            (K::ShotInfo, b"0210", 5303, L::ShotInfoD300b, Some(4)),
            // `0210` at any other length falls to the `02` catch-all.
            (K::ShotInfo, b"0210", 5292, L::ShotInfo02xx, Some(4)),
            (K::ShotInfo, b"0210", 5302, L::ShotInfo02xx, Some(4)),
            (K::ShotInfo, b"0221", 640, L::ShotInfo02xx, Some(4)),
            (K::ShotInfo, b"0100", 640, L::ShotInfo01xx, None),
            (K::ColorBalance, b"0100", 80, L::ColorBalance1, None),
            (K::ColorBalance, b"0102", 80, L::ColorBalance2, None),
            (K::ColorBalance, b"0103", 80, L::ColorBalance3, None),
            (K::ColorBalance, b"0205", 80, L::ColorBalance2a, Some(4)),
            (K::ColorBalance, b"0209", 400, L::ColorBalance4, Some(284)),
            (K::ColorBalance, b"0212", 400, L::ColorBalance4, Some(284)),
            (K::ColorBalance, b"0214", 400, L::ColorBalance4, Some(284)),
            (K::ColorBalance, b"0207", 400, L::ColorBalance2b, Some(284)),
            (K::LensData, b"0100", 20, L::LensData1, None),
            (K::LensData, b"0101", 20, L::LensData2, None),
            (K::LensData, b"0201", 20, L::LensData2, Some(4)),
            (K::LensData, b"0202", 20, L::LensData2, Some(4)),
            (K::LensData, b"0203", 20, L::LensData2, Some(4)),
            (K::LensData, b"0204", 20, L::LensData3, Some(4)),
            (K::LensData, b"0800", 80, L::LensData4, Some(4)),
            (K::LensData, b"0801", 80, L::LensData4, Some(4)),
            (K::LensData, b"0802", 80, L::LensData4, Some(4)),
            (K::ShotInfo, b"02\0\0", 8, L::ShotInfo02xx, Some(4)),
        ];
        for (kind, version, len, layout, start) in rows {
            assert_eq!(
                select(kind, *version, len),
                Some((layout, start)),
                "{kind:?} {version:?} {len}"
            );
        }
    }

    /// A version no row matches selects nothing, the catch-alls staying within their record.
    #[test]
    fn an_unknown_version_selects_no_layout() {
        use NikonRecordKind as K;
        for (kind, version) in [
            (K::ShotInfo, b"0300"),
            (K::ShotInfo, b"1200"),
            (K::ColorBalance, b"0101"),
            (K::ColorBalance, b"0300"),
            (K::LensData, b"0102"),
            (K::LensData, b"0205"),
            (K::LensData, b"0803"),
        ] {
            assert_eq!(select(kind, *version, 64), None, "{kind:?} {version:?}");
        }
    }

    #[test]
    fn layouts_name_exiv2s_groups_and_frozen_discriminants() {
        use NikonRecordLayout as L;
        let layouts = [
            (L::ShotInfoD80, "NikonSiD80"),
            (L::ShotInfoD40, "NikonSiD40"),
            (L::ShotInfoD300a, "NikonSiD300a"),
            (L::ShotInfoD300b, "NikonSiD300b"),
            (L::ShotInfo02xx, "NikonSi02xx"),
            (L::ShotInfo01xx, "NikonSi01xx"),
            (L::ColorBalance1, "NikonCb1"),
            (L::ColorBalance2, "NikonCb2"),
            (L::ColorBalance2a, "NikonCb2a"),
            (L::ColorBalance2b, "NikonCb2b"),
            (L::ColorBalance3, "NikonCb3"),
            (L::ColorBalance4, "NikonCb4"),
            (L::LensData1, "NikonLd1"),
            (L::LensData2, "NikonLd2"),
            (L::LensData3, "NikonLd3"),
            (L::LensData4, "NikonLd4"),
        ];
        for (discriminant, (layout, group)) in layouts.into_iter().enumerate() {
            assert_eq!(layout.group(), group);
            assert_eq!(layout as usize, discriminant, "{layout:?}");
        }
    }

    /// `f` of the `LensData` record holding `bytes`.
    fn lens<R>(bytes: &[u8], f: impl FnOnce(NikonRecord<'_>) -> R) -> R {
        let mut ifd = Ifd::new();
        ifd.set(LENS_DATA, Value::Undefined(bytes.to_vec()));
        f(NikonRecord::read(&ifd, NikonRecordKind::LensData).expect("a record"))
    }

    #[test]
    fn a_record_exposes_its_layout_and_cipher_start() {
        let at = |record: NikonRecord<'_>| (record.layout(), record.cipher_start());
        let enciphered = lens(b"0204abcd", at);
        assert_eq!(enciphered, (Some(NikonRecordLayout::LensData3), Some(4)));
        let plain = lens(b"0100abcd", at);
        assert_eq!(plain, (Some(NikonRecordLayout::LensData1), None));
        assert_eq!(lens(b"9999abcd", at), (None, None));
    }

    #[test]
    fn deciphering_xors_the_keystream_from_the_cipher_start() {
        let key = NikonCipherKey::new(3_001_234, 56_789);
        let mut want = *b"0204\0\0\0\0";
        key.apply(&mut want[4..]);
        let plain = lens(b"0204\0\0\0\0", |record| record.deciphered(Some(key)));
        assert_eq!(plain, Some(want.to_vec()));
    }

    /// A plain record needs no key and comes back as stored; so does an enciphering version
    /// whose record ends at the cipher's start (exiv2's `size <= start` refusal).
    #[test]
    fn a_record_with_nothing_enciphered_needs_no_key() {
        let plain = lens(b"0100abcd", |record| record.deciphered(None));
        assert_eq!(plain, Some(b"0100abcd".to_vec()));
        let bare = lens(b"0204", |record| record.deciphered(None));
        assert_eq!(bare, Some(b"0204".to_vec()));
    }

    /// Refusals: enciphered bytes with no key, and a version of no known layout.
    #[test]
    fn deciphering_refuses_without_a_key_or_a_layout() {
        let key = NikonCipherKey::new(1, 1);
        assert_eq!(lens(b"0204abcd", |record| record.deciphered(None)), None);
        let unknown = lens(b"9999abcd", |record| record.deciphered(Some(key)));
        assert_eq!(unknown, None);
    }
}
