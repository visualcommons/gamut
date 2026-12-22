//! The typed fields of a deciphered `Nikon3` record (issue #1283): every element exiv2's
//! binary-array definitions (`third_party/exiv2/src/tiffimage_int.cpp` lines 608–893) decode
//! under a name its tag tables (`nikonmn_int.cpp` lines 1273–1636) give.
//!
//! A field is read at the byte exiv2's definition places it, in the record's byte order — big-
//! endian for `ShotInfo` (its `bigEndian` configurations), the note's own for `ColorBalance` and
//! `LensData` (`invalidByteOrder`, inherited from the note) — and is `None` when the layout has no
//! such field or the record does not hold all of its bytes.

use gamut_ifd::ByteOrder;

use super::Nikon3Tags;
use super::cipher::{self, NikonCipherKey};
use super::record::{NikonRecord, NikonRecordKind, NikonRecordLayout};

/// The record accessors that decipher, kept beside the types they build.
impl Nikon3Tags<'_> {
    /// The key the records are enciphered under, as exiv2's `nikonCrypt` builds it: `SerialNumber`
    /// read as a decimal number — or, when it is not one, `0x22` for a `model` containing `D50`
    /// and `0x60` for any other non-empty `model` — and `ShutterCount`.
    ///
    /// `model` is the body's `Model` (`0x0110` of IFD0, outside the note), consulted only for a
    /// non-numeric serial. `None` when `SerialNumber` or `ShutterCount` is absent or not of the
    /// type its accessor reads ([`serial_number`](Self::serial_number),
    /// [`shutter_count`](Self::shutter_count)), or when the serial is not a number and `model` is
    /// `None` or empty.
    #[must_use]
    pub fn cipher_key(&self, model: Option<&str>) -> Option<NikonCipherKey> {
        let shutter_count = self.shutter_count()?;
        let serial = cipher::serial(self.serial_number()?, model)?;
        Some(NikonCipherKey::new(serial, shutter_count))
    }

    /// `kind`'s record, its layout, and its bytes deciphered under the note's key (`model` as for
    /// [`cipher_key`](Self::cipher_key)), for a `Nikon3` note.
    fn plain(
        &self,
        kind: NikonRecordKind,
        model: Option<&str>,
    ) -> Option<(NikonRecordLayout, ByteOrder, Vec<u8>)> {
        let order = self.records_order?;
        let record = NikonRecord::read(self.ifd, kind)?;
        let layout = record.layout()?;
        let plain = record.deciphered(self.cipher_key(model))?;
        Some((layout, order, plain))
    }

    /// `ShotInfo` (`0x0091`) deciphered and typed (`model` as for
    /// [`cipher_key`](Self::cipher_key)). `None` for a `Nikon1` note, an absent record, a
    /// version exiv2 selects no layout for, or enciphered bytes with no key.
    #[must_use]
    pub fn shot_info_fields(&self, model: Option<&str>) -> Option<NikonShotInfo> {
        let (layout, _, plain) = self.plain(NikonRecordKind::ShotInfo, model)?;
        Some(NikonShotInfo::new(layout, plain))
    }

    /// `ColorBalance` (`0x0097`) deciphered and typed; `None` as for
    /// [`shot_info_fields`](Self::shot_info_fields).
    #[must_use]
    pub fn color_balance_fields(&self, model: Option<&str>) -> Option<NikonColorBalance> {
        let (layout, order, plain) = self.plain(NikonRecordKind::ColorBalance, model)?;
        Some(NikonColorBalance::new(layout, order, plain))
    }

    /// `LensData` (`0x0098`) deciphered and typed; `None` as for
    /// [`shot_info_fields`](Self::shot_info_fields).
    #[must_use]
    pub fn lens_data_fields(&self, model: Option<&str>) -> Option<NikonLensData> {
        let (layout, order, plain) = self.plain(NikonRecordKind::LensData, model)?;
        Some(NikonLensData::new(layout, order, plain))
    }
}

/// A deciphered record: its layout, the byte order its multi-byte fields are read in, and its
/// bytes with the cipher removed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plain {
    layout: NikonRecordLayout,
    order: ByteOrder,
    bytes: Vec<u8>,
}

impl Plain {
    fn u8(&self, at: Option<usize>) -> Option<u8> {
        self.bytes.get(at?).copied()
    }

    fn u16(&self, at: Option<usize>) -> Option<u16> {
        let bytes = self.bytes.get(at?..)?.first_chunk::<2>()?;
        Some(self.order.u16(*bytes))
    }

    fn u32(&self, at: Option<usize>) -> Option<u32> {
        let bytes = self.bytes.get(at?..)?.first_chunk::<4>()?;
        Some(self.order.u32(*bytes))
    }

    fn pair(&self, at: Option<usize>) -> Option<[u8; 2]> {
        self.bytes.get(at?..)?.first_chunk::<2>().copied()
    }

    fn quad(&self, at: Option<usize>) -> Option<[u16; 4]> {
        let at = at?;
        Some([
            self.u16(Some(at))?,
            self.u16(Some(at + 2))?,
            self.u16(Some(at + 4))?,
            self.u16(Some(at + 6))?,
        ])
    }
}

/// Where each `ShotInfo` field stands in a layout, `None` where the layout has none.
#[derive(Clone, Copy)]
struct ShotInfoAt {
    shutter_count: Option<usize>,
    flash_level: Option<usize>,
    iso: Option<usize>,
    af_fine_tune_adj: Option<usize>,
    shutter_count1: Option<usize>,
    deleted_image_count: Option<usize>,
    vibration_reduction: Option<usize>,
    vibration_reduction1: Option<usize>,
    shutter_count2: Option<usize>,
    vibration_reduction2: Option<usize>,
}

const NO_SHOT_INFO: ShotInfoAt = ShotInfoAt {
    shutter_count: None,
    flash_level: None,
    iso: None,
    af_fine_tune_adj: None,
    shutter_count1: None,
    deleted_image_count: None,
    vibration_reduction: None,
    vibration_reduction1: None,
    shutter_count2: None,
    vibration_reduction2: None,
};

/// `nikonSi1Def` … `nikonSi5Def` (`tiffimage_int.cpp` lines 620–702); `NikonSi01xx` shares the
/// `02xx` definition (line 721).
fn shot_info_at(layout: NikonRecordLayout) -> ShotInfoAt {
    use NikonRecordLayout as L;
    match layout {
        L::ShotInfoD80 => ShotInfoAt {
            shutter_count: Some(586),
            ..NO_SHOT_INFO
        },
        L::ShotInfoD40 => ShotInfoAt {
            shutter_count: Some(582),
            flash_level: Some(738),
            ..NO_SHOT_INFO
        },
        L::ShotInfoD300a => ShotInfoAt {
            iso: Some(604),
            shutter_count: Some(633),
            af_fine_tune_adj: Some(721),
            ..NO_SHOT_INFO
        },
        L::ShotInfoD300b => ShotInfoAt {
            shutter_count: Some(644),
            af_fine_tune_adj: Some(732),
            ..NO_SHOT_INFO
        },
        L::ShotInfo02xx | L::ShotInfo01xx => ShotInfoAt {
            shutter_count1: Some(106),
            deleted_image_count: Some(110),
            vibration_reduction: Some(117),
            vibration_reduction1: Some(130),
            shutter_count2: Some(343),
            vibration_reduction2: Some(430),
            iso: Some(598),
            shutter_count: Some(630),
            ..NO_SHOT_INFO
        },
        _ => NO_SHOT_INFO,
    }
}

/// A `Nikon3` note's `ShotInfo` record (`0x0091`), deciphered and typed by its
/// [`layout`](Self::layout); from [`Nikon3Tags::shot_info_fields`](super::Nikon3Tags::shot_info_fields).
///
/// Each accessor is the exiv2 element `Exif.<group>.<Name>` of the layout's
/// [`group`](NikonRecordLayout::group), raw as stored (big-endian), and `None` where the layout
/// defines no such element or the record ends before its last byte. Which layout carries which
/// field is tabled in `references/exif/nikon/README.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NikonShotInfo {
    plain: Plain,
}

impl NikonShotInfo {
    pub(super) fn new(layout: NikonRecordLayout, bytes: Vec<u8>) -> Self {
        Self {
            plain: Plain {
                layout,
                order: ByteOrder::BigEndian,
                bytes,
            },
        }
    }

    fn at(&self) -> ShotInfoAt {
        shot_info_at(self.plain.layout)
    }

    /// The layout the record's version selected.
    #[must_use]
    pub fn layout(&self) -> NikonRecordLayout {
        self.plain.layout
    }

    /// The whole record, version included, with its enciphered bytes deciphered.
    #[must_use]
    pub fn deciphered(&self) -> &[u8] {
        &self.plain.bytes
    }

    /// `ShutterCount`: the body's actuation count.
    #[must_use]
    pub fn shutter_count(&self) -> Option<u32> {
        self.plain.u32(self.at().shutter_count)
    }

    /// `FlashLevel` (the D40 only).
    #[must_use]
    pub fn flash_level(&self) -> Option<u8> {
        self.plain.u8(self.at().flash_level)
    }

    /// `ISO`: Nikon's ISO code (exiv2 prints `100 × 2^(code / 12 − 5)`). Typed for the D300 (a)
    /// and the `02xx`/`01xx` layouts; exiv2 names one for the D300 (b) too but does not decode it.
    #[must_use]
    pub fn iso(&self) -> Option<u8> {
        self.plain.u8(self.at().iso)
    }

    /// `AFFineTuneAdj` (the D300 layouts): a code exiv2 maps to the adjustment in steps.
    #[must_use]
    pub fn af_fine_tune_adj(&self) -> Option<u16> {
        self.plain.u16(self.at().af_fine_tune_adj)
    }

    /// `ShutterCount1` (`02xx`/`01xx`).
    #[must_use]
    pub fn shutter_count1(&self) -> Option<u32> {
        self.plain.u32(self.at().shutter_count1)
    }

    /// `DeletedImageCount` (`02xx`/`01xx`).
    #[must_use]
    pub fn deleted_image_count(&self) -> Option<u32> {
        self.plain.u32(self.at().deleted_image_count)
    }

    /// `VibrationReduction` (`02xx`/`01xx`): 0 off, 1–3 on.
    #[must_use]
    pub fn vibration_reduction(&self) -> Option<u8> {
        self.plain.u8(self.at().vibration_reduction)
    }

    /// `VibrationReduction1` (`02xx`/`01xx`).
    #[must_use]
    pub fn vibration_reduction1(&self) -> Option<u8> {
        self.plain.u8(self.at().vibration_reduction1)
    }

    /// `ShutterCount2` (`02xx`/`01xx`): two `UNDEFINED` bytes, as stored.
    #[must_use]
    pub fn shutter_count2(&self) -> Option<[u8; 2]> {
        self.plain.pair(self.at().shutter_count2)
    }

    /// `VibrationReduction2` (`02xx`/`01xx`): 0 n/a, `0x0c` off, `0x0f` on.
    #[must_use]
    pub fn vibration_reduction2(&self) -> Option<u8> {
        self.plain.u8(self.at().vibration_reduction2)
    }
}

/// `nikonCb1Def` … `nikonCb4Def` (`tiffimage_int.cpp` lines 856–888): where the four white-balance
/// levels stand, and the channel order exiv2's key names them in (`nikonmn_int.cpp` lines
/// 1395–1481).
fn levels_at(layout: NikonRecordLayout) -> Option<(usize, &'static str)> {
    use NikonRecordLayout as L;
    match layout {
        L::ColorBalance1 => Some((72, "RBGG")),
        L::ColorBalance2 => Some((10, "RGGB")),
        L::ColorBalance2a => Some((18, "RGGB")),
        L::ColorBalance2b => Some((290, "RGGB")),
        L::ColorBalance3 => Some((20, "RGBG")),
        L::ColorBalance4 => Some((294, "GRBG")),
        _ => None,
    }
}

/// A `Nikon3` note's `ColorBalance` record (`0x0097`), deciphered and typed by its
/// [`layout`](Self::layout); from
/// [`Nikon3Tags::color_balance_fields`](super::Nikon3Tags::color_balance_fields).
///
/// exiv2 names one element per layout: the four white-balance levels, `SHORT`s in the note's byte
/// order, keyed `Exif.<group>.WB_<order>Levels` with [`levels_order`](Self::levels_order) the
/// channel order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NikonColorBalance {
    plain: Plain,
}

impl NikonColorBalance {
    pub(super) fn new(layout: NikonRecordLayout, order: ByteOrder, bytes: Vec<u8>) -> Self {
        Self {
            plain: Plain {
                layout,
                order,
                bytes,
            },
        }
    }

    /// The layout the record's version selected.
    #[must_use]
    pub fn layout(&self) -> NikonRecordLayout {
        self.plain.layout
    }

    /// The whole record, version included, with its enciphered bytes deciphered.
    #[must_use]
    pub fn deciphered(&self) -> &[u8] {
        &self.plain.bytes
    }

    /// The white-balance levels, four `SHORT`s in [`levels_order`](Self::levels_order), or `None`
    /// when the record ends before the last of them.
    #[must_use]
    pub fn levels(&self) -> Option<[u16; 4]> {
        self.plain
            .quad(levels_at(self.plain.layout).map(|(at, _)| at))
    }

    /// The channel order of [`levels`](Self::levels), one letter per level: `"RBGG"` (layout 1),
    /// `"RGGB"` (2, 2a, 2b), `"RGBG"` (3) or `"GRBG"` (4).
    #[must_use]
    pub fn levels_order(&self) -> &'static str {
        levels_at(self.plain.layout).map_or("", |(_, order)| order)
    }
}

/// Where each `LensData` field stands in a layout, `None` where the layout has none.
#[derive(Clone, Copy)]
struct LensDataAt {
    exit_pupil_position: Option<usize>,
    af_aperture: Option<usize>,
    focus_position: Option<usize>,
    focus_distance: Option<usize>,
    focal_length: Option<usize>,
    lens_id_number: Option<usize>,
    lens_f_stops: Option<usize>,
    min_focal_length: Option<usize>,
    max_focal_length: Option<usize>,
    max_aperture_at_min_focal: Option<usize>,
    max_aperture_at_max_focal: Option<usize>,
    mcu_version: Option<usize>,
    effective_max_aperture: Option<usize>,
    lens_id: Option<usize>,
    max_aperture: Option<usize>,
    f_number: Option<usize>,
    focal_length2: Option<usize>,
    focus_distance2: Option<usize>,
}

const NO_LENS_DATA: LensDataAt = LensDataAt {
    exit_pupil_position: None,
    af_aperture: None,
    focus_position: None,
    focus_distance: None,
    focal_length: None,
    lens_id_number: None,
    lens_f_stops: None,
    min_focal_length: None,
    max_focal_length: None,
    max_aperture_at_min_focal: None,
    max_aperture_at_max_focal: None,
    mcu_version: None,
    effective_max_aperture: None,
    lens_id: None,
    max_aperture: None,
    f_number: None,
    focal_length2: None,
    focus_distance2: None,
};

/// `Nikon3MakerNote::tagInfoLd1_` … `tagInfoLd4_` (`nikonmn_int.cpp` lines 1485–1636). The
/// `LensData` arrays do not concatenate gaps, so every byte is an element and every named offset
/// decodes; the `SHORT`s of layout 4 are `nikonLd4Def`'s (`tiffimage_int.cpp` lines 773–780).
fn lens_data_at(layout: NikonRecordLayout) -> LensDataAt {
    use NikonRecordLayout as L;
    // Layouts 2–4 open alike; only where `FocusPosition` and what follows it stand differs.
    let opening = |focus_position, focus_distance| LensDataAt {
        exit_pupil_position: Some(4),
        af_aperture: Some(5),
        focus_position: Some(focus_position),
        focus_distance: Some(focus_distance),
        focal_length: Some(focus_distance + 1),
        lens_id_number: Some(focus_distance + 2),
        lens_f_stops: Some(focus_distance + 3),
        min_focal_length: Some(focus_distance + 4),
        max_focal_length: Some(focus_distance + 5),
        max_aperture_at_min_focal: Some(focus_distance + 6),
        max_aperture_at_max_focal: Some(focus_distance + 7),
        mcu_version: Some(focus_distance + 8),
        effective_max_aperture: Some(focus_distance + 9),
        ..NO_LENS_DATA
    };
    match layout {
        L::LensData1 => LensDataAt {
            lens_id_number: Some(6),
            lens_f_stops: Some(7),
            min_focal_length: Some(8),
            max_focal_length: Some(9),
            max_aperture_at_min_focal: Some(10),
            max_aperture_at_max_focal: Some(11),
            mcu_version: Some(12),
            ..NO_LENS_DATA
        },
        L::LensData2 => opening(8, 9),
        L::LensData3 => opening(8, 10),
        L::LensData4 => LensDataAt {
            lens_id: Some(48),
            max_aperture: Some(54),
            f_number: Some(56),
            focal_length2: Some(60),
            focus_distance2: Some(78),
            ..opening(9, 11)
        },
        _ => NO_LENS_DATA,
    }
}

/// A `Nikon3` note's `LensData` record (`0x0098`), deciphered and typed by its
/// [`layout`](Self::layout); from [`Nikon3Tags::lens_data_fields`](super::Nikon3Tags::lens_data_fields).
///
/// Each accessor is the exiv2 element `Exif.<group>.<Name>` of the layout's
/// [`group`](NikonRecordLayout::group), raw as stored (`SHORT`s in the note's byte order), and
/// `None` where the layout defines no such element or the record ends before its last byte. The
/// values are Nikon's codes (exiv2 prints a focal length as `5 × 2^(code / 24)` mm, an aperture as
/// `2^(code / 24)`, …); which layout carries which is tabled in `references/exif/nikon/README.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NikonLensData {
    plain: Plain,
}

impl NikonLensData {
    pub(super) fn new(layout: NikonRecordLayout, order: ByteOrder, bytes: Vec<u8>) -> Self {
        Self {
            plain: Plain {
                layout,
                order,
                bytes,
            },
        }
    }

    fn at(&self) -> LensDataAt {
        lens_data_at(self.plain.layout)
    }

    /// The layout the record's version selected.
    #[must_use]
    pub fn layout(&self) -> NikonRecordLayout {
        self.plain.layout
    }

    /// The whole record, version included, with its enciphered bytes deciphered.
    #[must_use]
    pub fn deciphered(&self) -> &[u8] {
        &self.plain.bytes
    }

    /// `ExitPupilPosition` (layouts 2–4).
    #[must_use]
    pub fn exit_pupil_position(&self) -> Option<u8> {
        self.plain.u8(self.at().exit_pupil_position)
    }

    /// `AFAperture` (layouts 2–4).
    #[must_use]
    pub fn af_aperture(&self) -> Option<u8> {
        self.plain.u8(self.at().af_aperture)
    }

    /// `FocusPosition` (layouts 2–4).
    #[must_use]
    pub fn focus_position(&self) -> Option<u8> {
        self.plain.u8(self.at().focus_position)
    }

    /// `FocusDistance` (layouts 2–4).
    #[must_use]
    pub fn focus_distance(&self) -> Option<u8> {
        self.plain.u8(self.at().focus_distance)
    }

    /// `FocalLength` (layouts 2–4).
    #[must_use]
    pub fn focal_length(&self) -> Option<u8> {
        self.plain.u8(self.at().focal_length)
    }

    /// `LensIDNumber`.
    #[must_use]
    pub fn lens_id_number(&self) -> Option<u8> {
        self.plain.u8(self.at().lens_id_number)
    }

    /// `LensFStops`.
    #[must_use]
    pub fn lens_f_stops(&self) -> Option<u8> {
        self.plain.u8(self.at().lens_f_stops)
    }

    /// `MinFocalLength`.
    #[must_use]
    pub fn min_focal_length(&self) -> Option<u8> {
        self.plain.u8(self.at().min_focal_length)
    }

    /// `MaxFocalLength`.
    #[must_use]
    pub fn max_focal_length(&self) -> Option<u8> {
        self.plain.u8(self.at().max_focal_length)
    }

    /// `MaxApertureAtMinFocal`.
    #[must_use]
    pub fn max_aperture_at_min_focal(&self) -> Option<u8> {
        self.plain.u8(self.at().max_aperture_at_min_focal)
    }

    /// `MaxApertureAtMaxFocal`.
    #[must_use]
    pub fn max_aperture_at_max_focal(&self) -> Option<u8> {
        self.plain.u8(self.at().max_aperture_at_max_focal)
    }

    /// `MCUVersion`.
    #[must_use]
    pub fn mcu_version(&self) -> Option<u8> {
        self.plain.u8(self.at().mcu_version)
    }

    /// `EffectiveMaxAperture` (layouts 2–4).
    #[must_use]
    pub fn effective_max_aperture(&self) -> Option<u8> {
        self.plain.u8(self.at().effective_max_aperture)
    }

    /// `LensID` (layout 4): the Z-mount lens number.
    #[must_use]
    pub fn lens_id(&self) -> Option<u16> {
        self.plain.u16(self.at().lens_id)
    }

    /// `MaxAperture` (layout 4).
    #[must_use]
    pub fn max_aperture(&self) -> Option<u16> {
        self.plain.u16(self.at().max_aperture)
    }

    /// `FNumber` (layout 4).
    #[must_use]
    pub fn f_number(&self) -> Option<u16> {
        self.plain.u16(self.at().f_number)
    }

    /// `FocalLength2` (layout 4).
    #[must_use]
    pub fn focal_length2(&self) -> Option<u16> {
        self.plain.u16(self.at().focal_length2)
    }

    /// `FocusDistance2` (layout 4).
    #[must_use]
    pub fn focus_distance2(&self) -> Option<u16> {
        self.plain.u16(self.at().focus_distance2)
    }
}

#[cfg(test)]
mod tests {
    use gamut_ifd::ByteOrder::{BigEndian as BE, LittleEndian as LE};

    use super::*;

    /// `len` bytes, each its own offset modulo 251, so every field reads a distinct value.
    fn ramp(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    fn be16(at: u8) -> u16 {
        u16::from_be_bytes([at, at + 1])
    }

    fn be32(at: usize) -> u32 {
        let at = (at % 251) as u8;
        u32::from_be_bytes([at, at + 1, at + 2, at + 3])
    }

    #[test]
    fn each_shot_info_layout_reads_its_fields_big_endian() {
        use NikonRecordLayout as L;
        let d80 = NikonShotInfo::new(L::ShotInfoD80, ramp(1156));
        assert_eq!(d80.shutter_count(), Some(be32(586)));
        assert_eq!((d80.iso(), d80.flash_level()), (None, None));
        let d40 = NikonShotInfo::new(L::ShotInfoD40, ramp(1113));
        assert_eq!(d40.shutter_count(), Some(be32(582)));
        assert_eq!(d40.flash_level(), Some((738 % 251) as u8));
        let d300a = NikonShotInfo::new(L::ShotInfoD300a, ramp(5291));
        assert_eq!(d300a.iso(), Some((604 % 251) as u8));
        assert_eq!(d300a.shutter_count(), Some(be32(633)));
        assert_eq!(d300a.af_fine_tune_adj(), Some(be16((721 % 251) as u8)));
        let d300b = NikonShotInfo::new(L::ShotInfoD300b, ramp(5303));
        assert_eq!(d300b.shutter_count(), Some(be32(644)));
        assert_eq!(d300b.af_fine_tune_adj(), Some(be16((732 % 251) as u8)));
        assert_eq!(d300b.iso(), None);
        for layout in [L::ShotInfo02xx, L::ShotInfo01xx] {
            let info = NikonShotInfo::new(layout, ramp(640));
            assert_eq!(info.layout(), layout);
            assert_eq!(info.shutter_count1(), Some(be32(106)));
            assert_eq!(info.deleted_image_count(), Some(be32(110)));
            assert_eq!(info.vibration_reduction(), Some(117));
            assert_eq!(info.vibration_reduction1(), Some(130));
            assert_eq!(info.shutter_count2(), Some([92, 93]));
            assert_eq!(info.vibration_reduction2(), Some((430 % 251) as u8));
            assert_eq!(info.iso(), Some((598 % 251) as u8));
            assert_eq!(info.shutter_count(), Some(be32(630)));
            assert_eq!(info.af_fine_tune_adj(), None);
            assert_eq!(info.deciphered(), &ramp(640)[..]);
        }
    }

    /// A field whose last byte the record lacks reads `None` (exiv2 would decode the prefix);
    /// one that ends exactly at the record's end reads.
    #[test]
    fn a_field_past_the_records_end_reads_none() {
        let whole = NikonShotInfo::new(NikonRecordLayout::ShotInfo02xx, ramp(634));
        assert_eq!(whole.shutter_count(), Some(be32(630)));
        let short = NikonShotInfo::new(NikonRecordLayout::ShotInfo02xx, ramp(633));
        assert_eq!(short.shutter_count(), None);
        assert_eq!(short.iso(), Some((598 % 251) as u8));
        let pair = NikonShotInfo::new(NikonRecordLayout::ShotInfo02xx, ramp(344));
        assert_eq!(pair.shutter_count2(), None);
        let byte = NikonShotInfo::new(NikonRecordLayout::ShotInfo02xx, ramp(117));
        assert_eq!(byte.vibration_reduction(), None);
        let balance = NikonColorBalance::new(NikonRecordLayout::ColorBalance3, LE, ramp(27));
        assert_eq!(balance.levels(), None);
    }

    #[test]
    fn each_color_balance_layout_reads_its_levels_in_the_notes_order() {
        use NikonRecordLayout as L;
        let rows = [
            (L::ColorBalance1, 72, "RBGG"),
            (L::ColorBalance2, 10, "RGGB"),
            (L::ColorBalance2a, 18, "RGGB"),
            (L::ColorBalance2b, 290, "RGGB"),
            (L::ColorBalance3, 20, "RGBG"),
            (L::ColorBalance4, 294, "GRBG"),
        ];
        for (layout, at, order) in rows {
            let bytes = ramp(400);
            let le = |i: usize| u16::from_le_bytes([bytes[at + i], bytes[at + i + 1]]);
            let want = [le(0), le(2), le(4), le(6)];
            let balance = NikonColorBalance::new(layout, LE, bytes.clone());
            assert_eq!(balance.levels(), Some(want), "{layout:?}");
            assert_eq!(balance.levels_order(), order, "{layout:?}");
            assert_eq!(balance.layout(), layout);
            assert_eq!(balance.deciphered(), &bytes[..]);
            let be = NikonColorBalance::new(layout, BE, bytes.clone());
            assert_eq!(be.levels().map(|l| l[0]), Some(want[0].swap_bytes()));
        }
    }

    #[test]
    fn a_layout_of_another_record_types_nothing() {
        let lens = NikonRecordLayout::LensData3;
        assert_eq!(NikonShotInfo::new(lens, ramp(700)).shutter_count(), None);
        let balance = NikonColorBalance::new(lens, LE, ramp(400));
        assert_eq!((balance.levels(), balance.levels_order()), (None, ""));
        let shot = NikonRecordLayout::ShotInfo02xx;
        assert_eq!(NikonLensData::new(shot, LE, ramp(80)).mcu_version(), None);
    }

    /// Each layout's fields, by accessor, at the offset `tagInfoLd*_` names.
    #[test]
    fn each_lens_data_layout_reads_its_fields() {
        use NikonRecordLayout as L;
        type Read = fn(&NikonLensData) -> Option<u8>;
        let bytes: [(&str, Read); 13] = [
            ("ExitPupilPosition", NikonLensData::exit_pupil_position),
            ("AFAperture", NikonLensData::af_aperture),
            ("FocusPosition", NikonLensData::focus_position),
            ("FocusDistance", NikonLensData::focus_distance),
            ("FocalLength", NikonLensData::focal_length),
            ("LensIDNumber", NikonLensData::lens_id_number),
            ("LensFStops", NikonLensData::lens_f_stops),
            ("MinFocalLength", NikonLensData::min_focal_length),
            ("MaxFocalLength", NikonLensData::max_focal_length),
            (
                "MaxApertureAtMinFocal",
                NikonLensData::max_aperture_at_min_focal,
            ),
            (
                "MaxApertureAtMaxFocal",
                NikonLensData::max_aperture_at_max_focal,
            ),
            ("MCUVersion", NikonLensData::mcu_version),
            (
                "EffectiveMaxAperture",
                NikonLensData::effective_max_aperture,
            ),
        ];
        let at: [(L, [Option<u8>; 13]); 4] = [
            (
                L::LensData1,
                [None, None, None, None, None]
                    .into_iter()
                    .chain((6..=12).map(Some))
                    .chain([None])
                    .collect::<Vec<_>>()
                    .try_into()
                    .expect("13"),
            ),
            (
                L::LensData2,
                [4, 5, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18].map(Some),
            ),
            (
                L::LensData3,
                [4, 5, 8, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19].map(Some),
            ),
            (
                L::LensData4,
                [4, 5, 9, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20].map(Some),
            ),
        ];
        for (layout, offsets) in at {
            let lens = NikonLensData::new(layout, LE, ramp(80));
            assert_eq!(lens.layout(), layout);
            assert_eq!(lens.deciphered(), &ramp(80)[..]);
            for ((name, read), want) in bytes.iter().zip(offsets) {
                assert_eq!(read(&lens), want, "{layout:?} {name}");
            }
        }
    }

    #[test]
    fn lens_data_4_reads_its_shorts_in_the_notes_order() {
        let le = NikonLensData::new(NikonRecordLayout::LensData4, LE, ramp(80));
        let short = |at: u8| u16::from_le_bytes([at, at + 1]);
        assert_eq!(le.lens_id(), Some(short(48)));
        assert_eq!(le.max_aperture(), Some(short(54)));
        assert_eq!(le.f_number(), Some(short(56)));
        assert_eq!(le.focal_length2(), Some(short(60)));
        assert_eq!(le.focus_distance2(), Some(short(78)));
        let be = NikonLensData::new(NikonRecordLayout::LensData4, BE, ramp(80));
        assert_eq!(be.lens_id(), Some(be16(48)));
        let ld3 = NikonLensData::new(NikonRecordLayout::LensData3, LE, ramp(80));
        assert_eq!(ld3.lens_id(), None);
        assert_eq!(ld3.focus_distance2(), None);
    }
}
