//! A read-only view of a Sigma (Foveon) `MakerNote` (issue #986).

use gamut_ifd::{Ifd, ReadAt};

use super::{MakerNoteDialect, MakerNoteLayout, NO_COPY_CAP, read_note_ifd, text};
use crate::error::Result;

/// `SerialNumber`: text.
const SERIAL_NUMBER: u16 = 0x0002;
/// `DriveMode`: text.
const DRIVE_MODE: u16 = 0x0003;
/// `ResolutionMode`: text.
const RESOLUTION_MODE: u16 = 0x0004;
/// `AutofocusMode`: text.
const AUTOFOCUS_MODE: u16 = 0x0005;
/// `FocusSetting`: text.
const FOCUS_SETTING: u16 = 0x0006;
/// `WhiteBalance`: text.
const WHITE_BALANCE: u16 = 0x0007;
/// `ExposureMode`: text.
const EXPOSURE_MODE: u16 = 0x0008;
/// `MeteringMode`: text.
const METERING_MODE: u16 = 0x0009;
/// `LensRange`: text.
const LENS_RANGE: u16 = 0x000a;
/// `ColorSpace`: text.
const COLOR_SPACE: u16 = 0x000b;
/// `Exposure`: labelled text.
const EXPOSURE: u16 = 0x000c;
/// `Contrast`: labelled text.
const CONTRAST: u16 = 0x000d;
/// `Shadow`: labelled text.
const SHADOW: u16 = 0x000e;
/// `Highlight`: labelled text.
const HIGHLIGHT: u16 = 0x000f;
/// `Saturation`: labelled text.
const SATURATION: u16 = 0x0010;
/// `Sharpness`: labelled text.
const SHARPNESS: u16 = 0x0011;
/// `FillLight`: labelled text.
const FILL_LIGHT: u16 = 0x0012;
/// `ColorAdjustment`: labelled text.
const COLOR_ADJUSTMENT: u16 = 0x0014;
/// `AdjustmentMode`: text.
const ADJUSTMENT_MODE: u16 = 0x0015;
/// `Quality`: labelled text.
const QUALITY: u16 = 0x0016;
/// `Firmware`: text.
const FIRMWARE: u16 = 0x0017;
/// `Software`: text.
const SOFTWARE: u16 = 0x0018;
/// `AutoBracket`: text.
const AUTO_BRACKET: u16 = 0x0019;

/// The decoded IFD of a Sigma `MakerNote`: every entry, plus typed accessors for the tags staked
/// in `references/exif/sigma/README.md` (issue #986).
///
/// A Sigma note ([`MakerNoteDialect::Sigma`]) opens `SIGMA\0\0\0` (or `FOVEON\0\0` on
/// Foveon-branded files) and two version bytes, then holds its IFD at byte 10 in the outer
/// stream's byte order, with value offsets counting from the outer TIFF header. The view decodes
/// that IFD through [`gamut_ifd`] at the layout [`MakerNoteLayout::detect`] resolves, keeps every
/// entry as a [`Value`](gamut_ifd::Value) ([`SigmaMakerNote::ifd`]), and adds typed accessors for
/// those tags, after exiv2's `SigmaMakerNote::tagInfo_[]` (`third_party/exiv2/src/sigmamn_int.cpp`),
/// which is also the differential oracle.
///
/// exiv2 types every one of these tags as text, and each accessor returns the stored text up to
/// its first NUL, uninterpreted: a label such as `Expo:` that exiv2's printer strips is kept.
/// Later bodies write the adjustment tags (`exposure` through `fill_light`, and
/// `color_adjustment`) as `SRATIONAL` instead; such an entry stays in [`ifd`](Self::ifd) and its
/// accessor reads `None`.
///
/// The view never writes. The block it was read from re-emits byte-identically, because nothing
/// here changes it; see [`MakerNote`](super::MakerNote) on how the writer keeps the note's
/// file-absolute offsets valid.
///
/// Built by [`MakerNote::sigma`](super::MakerNote::sigma) from the note's own bytes, or by
/// [`read`](Self::read) from the whole TIFF stream.
#[derive(Debug, Clone, PartialEq)]
pub struct SigmaMakerNote {
    ifd: Ifd,
    unreadable: Vec<u16>,
}

impl SigmaMakerNote {
    /// Decodes the Sigma note laid out as `layout` that starts at `note_at` in `stream` — the TIFF
    /// stream the note sits in (the bytes after any `Exif\0\0` marker), or any [`ReadAt`] in that
    /// stream's offset space.
    ///
    /// `Ok(None)` unless `layout` is [`MakerNoteDialect::Sigma`]. An entry whose value cannot be
    /// read is left out of [`ifd`](Self::ifd) and named by
    /// [`unreadable_tags`](Self::unreadable_tags), as exiv2 skips it too.
    ///
    /// # Errors
    ///
    /// [`ExifError::Core`](crate::ExifError::Core) when the note's IFD — entry count, entries and
    /// next-IFD pointer — does not fit in `stream`, or `stream` fails;
    /// [`ExifError::BadOffset`](crate::ExifError::BadOffset) when `note_at` plus the IFD's offset
    /// overflows.
    pub fn read<S: ReadAt>(
        stream: S,
        note_at: u64,
        layout: MakerNoteLayout,
    ) -> Result<Option<Self>> {
        Self::read_capped(stream, note_at, layout, NO_COPY_CAP)
    }

    /// [`read`](Self::read) with the reader's copy budget capped at `copy_limit` bytes, as the
    /// view over the note's own bytes reads it (`open_note_ifd`).
    pub(crate) fn read_capped<S: ReadAt>(
        stream: S,
        note_at: u64,
        layout: MakerNoteLayout,
        copy_limit: u64,
    ) -> Result<Option<Self>> {
        if layout.dialect != MakerNoteDialect::Sigma {
            return Ok(None);
        }
        let (ifd, unreadable) = read_note_ifd(stream, note_at, layout, copy_limit)?;
        Ok(Some(Self { ifd, unreadable }))
    }

    /// Every entry of the note's IFD that could be read, by tag.
    #[must_use]
    pub fn ifd(&self) -> &Ifd {
        &self.ifd
    }

    /// The tags of the entries whose values could not be read (an offset past the source, or a
    /// malformed value), in on-disk order. Empty for a well-formed note.
    #[must_use]
    pub fn unreadable_tags(&self) -> &[u16] {
        &self.unreadable
    }

    /// `SerialNumber` (`0x0002`): the camera's serial number.
    #[must_use]
    pub fn serial_number(&self) -> Option<&str> {
        text(&self.ifd, SERIAL_NUMBER)
    }

    /// `DriveMode` (`0x0003`), e.g. `SINGLE`.
    #[must_use]
    pub fn drive_mode(&self) -> Option<&str> {
        text(&self.ifd, DRIVE_MODE)
    }

    /// `ResolutionMode` (`0x0004`), e.g. `HI`.
    #[must_use]
    pub fn resolution_mode(&self) -> Option<&str> {
        text(&self.ifd, RESOLUTION_MODE)
    }

    /// `AutofocusMode` (`0x0005`), e.g. `AF-S`.
    #[must_use]
    pub fn autofocus_mode(&self) -> Option<&str> {
        text(&self.ifd, AUTOFOCUS_MODE)
    }

    /// `FocusSetting` (`0x0006`), e.g. `AF`.
    #[must_use]
    pub fn focus_setting(&self) -> Option<&str> {
        text(&self.ifd, FOCUS_SETTING)
    }

    /// `WhiteBalance` (`0x0007`), e.g. `Auto`.
    #[must_use]
    pub fn white_balance(&self) -> Option<&str> {
        text(&self.ifd, WHITE_BALANCE)
    }

    /// `ExposureMode` (`0x0008`): whose first letter exiv2 prints as the mode (`P`rogram,
    /// `A`perture or `S`hutter priority, `M`anual).
    #[must_use]
    pub fn exposure_mode(&self) -> Option<&str> {
        text(&self.ifd, EXPOSURE_MODE)
    }

    /// `MeteringMode` (`0x0009`): whose first letter exiv2 prints as the mode (`A`verage,
    /// `C`enter, `8`-segment).
    #[must_use]
    pub fn metering_mode(&self) -> Option<&str> {
        text(&self.ifd, METERING_MODE)
    }

    /// `LensRange` (`0x000a`): the lens's focal-length range.
    #[must_use]
    pub fn lens_range(&self) -> Option<&str> {
        text(&self.ifd, LENS_RANGE)
    }

    /// `ColorSpace` (`0x000b`), e.g. `sRGB`.
    #[must_use]
    pub fn color_space(&self) -> Option<&str> {
        text(&self.ifd, COLOR_SPACE)
    }

    /// `Exposure` (`0x000c`): the exposure adjustment, label included (e.g. `Expo:+0.3`).
    #[must_use]
    pub fn exposure(&self) -> Option<&str> {
        text(&self.ifd, EXPOSURE)
    }

    /// `Contrast` (`0x000d`): label included (e.g. `Cont:-0.2`).
    #[must_use]
    pub fn contrast(&self) -> Option<&str> {
        text(&self.ifd, CONTRAST)
    }

    /// `Shadow` (`0x000e`): label included.
    #[must_use]
    pub fn shadow(&self) -> Option<&str> {
        text(&self.ifd, SHADOW)
    }

    /// `Highlight` (`0x000f`): label included.
    #[must_use]
    pub fn highlight(&self) -> Option<&str> {
        text(&self.ifd, HIGHLIGHT)
    }

    /// `Saturation` (`0x0010`): label included.
    #[must_use]
    pub fn saturation(&self) -> Option<&str> {
        text(&self.ifd, SATURATION)
    }

    /// `Sharpness` (`0x0011`): label included.
    #[must_use]
    pub fn sharpness(&self) -> Option<&str> {
        text(&self.ifd, SHARPNESS)
    }

    /// `FillLight` (`0x0012`): the X3 fill-light adjustment, label included.
    #[must_use]
    pub fn fill_light(&self) -> Option<&str> {
        text(&self.ifd, FILL_LIGHT)
    }

    /// `ColorAdjustment` (`0x0014`): label included.
    #[must_use]
    pub fn color_adjustment(&self) -> Option<&str> {
        text(&self.ifd, COLOR_ADJUSTMENT)
    }

    /// `AdjustmentMode` (`0x0015`).
    #[must_use]
    pub fn adjustment_mode(&self) -> Option<&str> {
        text(&self.ifd, ADJUSTMENT_MODE)
    }

    /// `Quality` (`0x0016`): label included (e.g. `Qual:12`).
    #[must_use]
    pub fn quality(&self) -> Option<&str> {
        text(&self.ifd, QUALITY)
    }

    /// `Firmware` (`0x0017`): the camera firmware's version.
    #[must_use]
    pub fn firmware(&self) -> Option<&str> {
        text(&self.ifd, FIRMWARE)
    }

    /// `Software` (`0x0018`): the software that wrote the file.
    #[must_use]
    pub fn software(&self) -> Option<&str> {
        text(&self.ifd, SOFTWARE)
    }

    /// `AutoBracket` (`0x0019`).
    #[must_use]
    pub fn auto_bracket(&self) -> Option<&str> {
        text(&self.ifd, AUTO_BRACKET)
    }
}

#[cfg(test)]
mod tests {
    use gamut_ifd::ByteOrder::{BigEndian as BE, LittleEndian as LE};
    use gamut_ifd::{ByteOrder, FieldType, Value};

    use super::super::{MakerNote, MakerNoteVendor};
    use super::*;

    /// One IFD entry to lay out: tag, field type, count, and the value's bytes in the note's order.
    struct Entry {
        tag: u16,
        ty: FieldType,
        count: u32,
        bytes: Vec<u8>,
    }

    fn ascii(tag: u16, text: &[u8]) -> Entry {
        Entry {
            tag,
            ty: FieldType::Ascii,
            count: text.len() as u32,
            bytes: text.to_vec(),
        }
    }

    fn srational(tag: u16, value: (i32, i32), order: ByteOrder) -> Entry {
        let bytes = [
            order.pack_u32(value.0 as u32),
            order.pack_u32(value.1 as u32),
        ]
        .concat();
        Entry {
            tag,
            ty: FieldType::SRational,
            count: 1,
            bytes,
        }
    }

    fn short(tag: u16, value: u16, order: ByteOrder) -> Entry {
        Entry {
            tag,
            ty: FieldType::Short,
            count: 1,
            bytes: order.pack_u16(value).to_vec(),
        }
    }

    /// A note: `header`, then an IFD in `order` with a zero next-IFD pointer, then each
    /// out-of-line value, addressed from `base` (the TIFF header's position relative to the note,
    /// so `note_at`).
    fn note(header: &[u8], entries: &[Entry], order: ByteOrder, base: u32) -> Vec<u8> {
        let count = entries.len() as u32;
        let mut data_at = header.len() as u32 + 2 + 12 * count + 4;
        let mut ifd = header.to_vec();
        ifd.extend_from_slice(&order.pack_u16(count as u16));
        let mut data = Vec::new();
        for entry in entries {
            ifd.extend_from_slice(&order.pack_u16(entry.tag));
            ifd.extend_from_slice(&order.pack_u16(entry.ty.code()));
            ifd.extend_from_slice(&order.pack_u32(entry.count));
            if entry.bytes.len() <= 4 {
                let mut word = entry.bytes.clone();
                word.resize(4, 0);
                ifd.extend_from_slice(&word);
            } else {
                ifd.extend_from_slice(&order.pack_u32(base + data_at));
                data.extend_from_slice(&entry.bytes);
                data_at += entry.bytes.len() as u32;
            }
        }
        ifd.extend_from_slice(&[0; 4]);
        ifd.extend_from_slice(&data);
        ifd
    }

    const SIGMA: &[u8] = b"SIGMA\0\0\0\x01\0";
    const FOVEON: &[u8] = b"FOVEON\0\0\x01\0";

    fn sigma(bytes: Vec<u8>) -> MakerNote {
        MakerNote {
            vendor: MakerNoteVendor::Sigma,
            bytes,
        }
    }

    /// One entry per accessor, each holding text no other accessor's tag holds, so reading the
    /// wrong tag is always visible. Some fit in the entry (four bytes or fewer, NUL included) and
    /// some lie out of line, so both placements are read.
    fn every_tag() -> Vec<Entry> {
        vec![
            ascii(SERIAL_NUMBER, b"1234567\0"),
            ascii(DRIVE_MODE, b"SINGLE\0"),
            ascii(RESOLUTION_MODE, b"HI\0"),
            ascii(AUTOFOCUS_MODE, b"AF-S\0"),
            ascii(FOCUS_SETTING, b"AF\0"),
            ascii(WHITE_BALANCE, b"Auto\0"),
            ascii(EXPOSURE_MODE, b"P\0"),
            ascii(METERING_MODE, b"8\0"),
            ascii(LENS_RANGE, b"17-70mm\0"),
            ascii(COLOR_SPACE, b"sRGB\0"),
            ascii(EXPOSURE, b"Expo:+0.3\0"),
            ascii(CONTRAST, b"Cont:-0.2\0"),
            ascii(SHADOW, b"Shad:+0.1\0"),
            ascii(HIGHLIGHT, b"High:-0.4\0"),
            ascii(SATURATION, b"Satu:+0.5\0"),
            ascii(SHARPNESS, b"Shar:-0.6\0"),
            ascii(FILL_LIGHT, b"Fill:+0.7\0"),
            ascii(COLOR_ADJUSTMENT, b"CC:0,0,1\0"),
            ascii(ADJUSTMENT_MODE, b"Custom Settings\0"),
            ascii(QUALITY, b"Qual:12\0"),
            ascii(FIRMWARE, b"1.03\0"),
            ascii(SOFTWARE, b"Sigma Photo Pro\0"),
            ascii(AUTO_BRACKET, b"1 of 3\0"),
        ]
    }

    fn assert_every_accessor(view: &SigmaMakerNote) {
        assert_eq!(view.serial_number(), Some("1234567"));
        assert_eq!(view.drive_mode(), Some("SINGLE"));
        assert_eq!(view.resolution_mode(), Some("HI"));
        assert_eq!(view.autofocus_mode(), Some("AF-S"));
        assert_eq!(view.focus_setting(), Some("AF"));
        assert_eq!(view.white_balance(), Some("Auto"));
        assert_eq!(view.exposure_mode(), Some("P"));
        assert_eq!(view.metering_mode(), Some("8"));
        assert_eq!(view.lens_range(), Some("17-70mm"));
        assert_eq!(view.color_space(), Some("sRGB"));
        assert_eq!(view.exposure(), Some("Expo:+0.3"));
        assert_eq!(view.contrast(), Some("Cont:-0.2"));
        assert_eq!(view.shadow(), Some("Shad:+0.1"));
        assert_eq!(view.highlight(), Some("High:-0.4"));
        assert_eq!(view.saturation(), Some("Satu:+0.5"));
        assert_eq!(view.sharpness(), Some("Shar:-0.6"));
        assert_eq!(view.fill_light(), Some("Fill:+0.7"));
        assert_eq!(view.color_adjustment(), Some("CC:0,0,1"));
        assert_eq!(view.adjustment_mode(), Some("Custom Settings"));
        assert_eq!(view.quality(), Some("Qual:12"));
        assert_eq!(view.firmware(), Some("1.03"));
        assert_eq!(view.software(), Some("Sigma Photo Pro"));
        assert_eq!(view.auto_bracket(), Some("1 of 3"));
        assert_eq!(view.ifd().fields().len(), 23);
        assert!(view.unreadable_tags().is_empty());
    }

    #[test]
    fn every_accessor_reads_its_own_tag_under_either_signature() {
        for header in [SIGMA, FOVEON] {
            for order in [LE, BE] {
                let note = sigma(note(header, &every_tag(), order, 200));
                let view = note.sigma(order, 200).expect("reads").expect("a view");
                assert_every_accessor(&view);
            }
        }
    }

    /// The note has no byte-order mark: its IFD is read in the outer stream's order.
    #[test]
    fn the_outer_order_decides_the_byte_order() {
        let entries = [short(0x0100, 0x0102, BE)];
        let bytes = note(SIGMA, &entries, BE, 0);
        let as_be = sigma(bytes.clone())
            .sigma(BE, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(as_be.ifd().get(0x0100), Some(&Value::Short(vec![0x0102])));
        // Read little-endian, the one-entry count is 256 entries that do not fit: an error.
        assert!(sigma(bytes).sigma(LE, 0).is_err());
    }

    /// Offsets count from the TIFF header: read as if the note stood at the stream's start, every
    /// out-of-line value points past it, while the whole stream reads the same as the note alone.
    #[test]
    fn offsets_count_from_the_tiff_header() {
        let order = LE;
        let bytes = note(SIGMA, &every_tag(), order, 200);
        let view = sigma(bytes.clone())
            .sigma(order, 0)
            .expect("reads")
            .expect("a view");
        assert_eq!(view.serial_number(), None);
        assert!(view.unreadable_tags().contains(&SERIAL_NUMBER));
        // An inline value has no offset and reads wherever the note stands.
        assert_eq!(view.resolution_mode(), Some("HI"));
        let mut stream = vec![0; 200];
        stream.extend_from_slice(&bytes);
        let layout = sigma(bytes.clone()).layout(order).expect("a layout");
        let read = SigmaMakerNote::read(&stream[..], 200, layout).expect("reads");
        assert_eq!(read, sigma(bytes).sigma(order, 200).expect("reads"));
    }

    /// The IFD ends in a next-IFD pointer: a note cut inside it is an error, not an empty view.
    #[test]
    fn a_note_without_its_next_ifd_pointer_is_an_error() {
        let order = LE;
        let bytes = note(SIGMA, &[ascii(DRIVE_MODE, b"S\0")], order, 0);
        assert_eq!(bytes.len(), 10 + 2 + 12 + 4);
        let layout = sigma(bytes.clone()).layout(order).expect("a layout");
        assert!(SigmaMakerNote::read(&bytes[..], 0, layout).is_ok());
        assert!(SigmaMakerNote::read(&bytes[..bytes.len() - 1], 0, layout).is_err());
    }

    /// A later body's `SRATIONAL` adjustment is not text: the accessor reads `None` and the value
    /// stays reachable through `ifd()`.
    #[test]
    fn a_numeric_adjustment_reads_as_none() {
        let order = LE;
        let note = sigma(note(
            SIGMA,
            &[srational(CONTRAST, (-2, 10), order)],
            order,
            0,
        ));
        let view = note.sigma(order, 0).expect("reads").expect("a view");
        assert_eq!(view.contrast(), None);
        assert_eq!(
            view.ifd().get(CONTRAST),
            Some(&Value::SRational(vec![(-2, 10)]))
        );
    }

    #[test]
    fn an_absent_tag_reads_as_none() {
        let order = LE;
        let note = sigma(note(SIGMA, &[ascii(DRIVE_MODE, b"S\0")], order, 0));
        let view = note.sigma(order, 0).expect("reads").expect("a view");
        assert_eq!(view.drive_mode(), Some("S"));
        assert_eq!(view.serial_number(), None);
        assert_eq!(view.auto_bracket(), None);
    }

    #[test]
    fn only_a_sigma_layout_is_read() {
        let order = LE;
        let bytes = note(SIGMA, &[ascii(DRIVE_MODE, b"S\0")], order, 0);
        for vendor in [MakerNoteVendor::Canon, MakerNoteVendor::Unknown] {
            let other = MakerNote {
                vendor,
                bytes: bytes.clone(),
            };
            assert_eq!(other.sigma(order, 0).expect("not an error"), None);
        }
        // A Sigma `Make` over a note with neither signature has no layout.
        let unsigned = sigma(note(
            b"SIGMB\0\0\0\x01\0",
            &[ascii(DRIVE_MODE, b"S\0")],
            order,
            0,
        ));
        assert_eq!(unsigned.sigma(order, 0).expect("not an error"), None);
    }
}
