//! The EXIF tags whose value is a small binary record ↔ the XMP structure CIPA DC-010 Annex A
//! gives each: OECF/SFR (A.2.4.5), CFAPattern (A.2.4.1), DeviceSettings (A.2.4.2) and
//! SourceExposureTimesOfCompositeImage (A.2.4.9). The record layouts are CIPA DC-008's (Exif 3.0):
//! Figure 16 (`OECF`, §4.6.6.7.6), Figure 20 (`SpatialFrequencyResponse`, §4.6.6.7.25), Figure 21
//! (`CFAPattern`, §4.6.6.7.34), Figure 23 (`DeviceSettingDescription`, §4.6.6.7.45) and Figure 25
//! (`SourceExposureTimesOfCompositeImage`, §4.6.6.7.49). Every `SHORT`, `RATIONAL` and UCS-2 unit
//! inside a record is in the byte order of the EXIF stream that carries it.
//!
//! A record converts only when its length is exactly what its counts call for, so the structure
//! carries every byte of it: a record with trailing or missing bytes is not converted. The one
//! leniency is `CFAPattern`'s dimensions, which some cameras write in the opposite byte order to
//! their stream (exiv2's test file `exiv2-bug884c.jpg`, a little-endian Pentax file whose pattern
//! begins `00 02 00 02`): where only the swapped reading fits the record's length, it is taken.

use gamut_exif::{ByteOrder, Value};
use gamut_xmp::{WellKnownNs, XmpArray, XmpItem, XmpProperty, XmpValue};

use super::to_exif::{parse_rational, parse_srational};

/// Which record layout a row converts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Layout {
    /// `OECF`: a table of `SRATIONAL` values under named columns.
    Oecf,
    /// `SpatialFrequencyResponse`: the OECF layout with `RATIONAL` values.
    Sfr,
    /// `CFAPattern`: a repeat-unit size and one byte per filter.
    Cfa,
    /// `DeviceSettingDescription`: a display size and NUL-terminated UCS-2 strings.
    DeviceSettings,
    /// `SourceExposureTimesOfCompositeImage`: seven summary times and the per-image times.
    CompositeTimes,
}

/// The seven summary times that open a `SourceExposureTimesOfCompositeImage` record, in order.
const COMPOSITE_TIMES: [&str; 7] = [
    "TotalExposurePeriod",
    "SumOfExposureTimesOfAll",
    "SumOfExposureTimesOfUsed",
    "MaxExposureTimesOfAll",
    "MaxExposureTimesOfUsed",
    "MinExposureTimesOfAll",
    "MinExposureTimesOfUsed",
];

/// A record → its XMP structure, or `None` when the record does not have the layout's length.
pub(super) fn record_to_xmp(value: &Value, record: Layout, order: ByteOrder) -> Option<XmpValue> {
    let Value::Undefined(bytes) = value else {
        return None;
    };
    let mut cursor = Cursor { bytes, order };
    let fields = match record {
        Layout::Oecf => table_to_xmp(&mut cursor, true)?,
        Layout::Sfr => table_to_xmp(&mut cursor, false)?,
        Layout::Cfa => cfa_to_xmp(bytes, order)?,
        Layout::DeviceSettings => settings_to_xmp(&mut cursor)?,
        Layout::CompositeTimes => composite_to_xmp(&mut cursor)?,
    };
    Some(XmpValue::Structured(fields))
}

/// An XMP structure → its record, or `None` when a field is missing, does not parse, or does not
/// agree with the counts.
pub(super) fn record_to_exif(
    prop: &XmpProperty,
    record: Layout,
    order: ByteOrder,
) -> Option<Value> {
    let XmpValue::Structured(fields) = &prop.value else {
        return None;
    };
    let fields = Fields(fields);
    let mut out = Writer {
        bytes: Vec::new(),
        order,
    };
    match record {
        Layout::Oecf => table_to_exif(&fields, true, &mut out)?,
        Layout::Sfr => table_to_exif(&fields, false, &mut out)?,
        Layout::Cfa => cfa_to_exif(&fields, &mut out)?,
        Layout::DeviceSettings => settings_to_exif(&fields, &mut out)?,
        Layout::CompositeTimes => composite_to_exif(&fields, &mut out)?,
    }
    Some(Value::Undefined(out.bytes))
}

/// The namespace of a record's structure fields: `exif:` for DC-010's Exif 2.2 types, `exifEX:`
/// for `SourceExposureTimesOfCompositeImage`.
fn field_ns(record: Layout) -> &'static str {
    match record {
        Layout::CompositeTimes => WellKnownNs::ExifEx.uri(),
        Layout::Oecf | Layout::Sfr | Layout::Cfa | Layout::DeviceSettings => {
            WellKnownNs::Exif.uri()
        }
    }
}

/// Reads a record front to back.
struct Cursor<'a> {
    bytes: &'a [u8],
    order: ByteOrder,
}

impl<'a> Cursor<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.bytes.split_first_chunk::<N>()?;
        self.bytes = tail;
        Some(*head)
    }

    fn u16(&mut self) -> Option<u16> {
        let bytes = self.take::<2>()?;
        Some(match self.order {
            ByteOrder::LittleEndian => u16::from_le_bytes(bytes),
            ByteOrder::BigEndian => u16::from_be_bytes(bytes),
        })
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.take::<4>()?;
        Some(match self.order {
            ByteOrder::LittleEndian => u32::from_le_bytes(bytes),
            ByteOrder::BigEndian => u32::from_be_bytes(bytes),
        })
    }

    /// A `RATIONAL` (or, `signed`, an `SRATIONAL`) as XMP's `num/den` text (DC-010 A.2.4.6).
    fn rational(&mut self, signed: bool) -> Option<String> {
        let (n, d) = (self.u32()?, self.u32()?);
        Some(if signed {
            format!("{}/{}", n.cast_signed(), d.cast_signed())
        } else {
            format!("{n}/{d}")
        })
    }

    /// A NUL-terminated ASCII string, without its NUL.
    fn ascii(&mut self) -> Option<&'a str> {
        let end = self.bytes.iter().position(|&b| b == 0)?;
        let text = str::from_utf8(&self.bytes[..end]).ok()?;
        self.bytes = &self.bytes[end + 1..];
        text.is_ascii().then_some(text)
    }
}

/// Builds a record front to back.
struct Writer {
    bytes: Vec<u8>,
    order: ByteOrder,
}

impl Writer {
    fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&match self.order {
            ByteOrder::LittleEndian => value.to_le_bytes(),
            ByteOrder::BigEndian => value.to_be_bytes(),
        });
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&match self.order {
            ByteOrder::LittleEndian => value.to_le_bytes(),
            ByteOrder::BigEndian => value.to_be_bytes(),
        });
    }

    /// A `num/den` token as a `RATIONAL` (or, `signed`, an `SRATIONAL`).
    fn rational(&mut self, token: &str, signed: bool) -> Option<()> {
        let (n, d) = if signed {
            let (n, d) = parse_srational(token)?;
            (n.cast_unsigned(), d.cast_unsigned())
        } else {
            parse_rational(token)?
        };
        self.u32(n);
        self.u32(d);
        Some(())
    }
}

/// A structure's fields.
struct Fields<'a>(&'a [XmpProperty]);

impl Fields<'_> {
    fn get(&self, ns: &str, name: &str) -> Option<&XmpProperty> {
        self.0.iter().find(|f| f.namespace == ns && f.name == name)
    }

    /// An `Integer` field that fits a `SHORT`.
    fn short(&self, ns: &str, name: &str) -> Option<u16> {
        self.get(ns, name)?.text()?.trim().parse().ok()
    }

    /// The entries of an ordered-array field, each a simple text.
    fn texts(&self, ns: &str, name: &str) -> Option<Vec<&str>> {
        match &self.get(ns, name)?.value {
            XmpValue::Array(XmpArray::Seq(items)) => items.iter().map(XmpItem::text).collect(),
            _ => None,
        }
    }
}

/// A simple-valued structure field.
fn simple(ns: &str, name: &str, text: String) -> XmpProperty {
    XmpProperty::new(ns, name, XmpValue::Simple(text))
}

/// An ordered-array structure field.
fn seq(ns: &str, name: &str, entries: Vec<String>) -> XmpProperty {
    let items = entries.into_iter().map(XmpItem::simple).collect();
    XmpProperty::new(ns, name, XmpValue::Array(XmpArray::Seq(items)))
}

/// The number of cells in a `columns` × `rows` table.
fn cells(columns: u16, rows: u16) -> usize {
    usize::from(columns) * usize::from(rows)
}

/// Whether `bytes` is exactly `count` eight-byte rationals. Checked: a hostile count times eight
/// overflows a 32-bit `usize` (wasm32).
fn holds_rationals(bytes: &[u8], count: usize) -> bool {
    count.checked_mul(8) == Some(bytes.len())
}

/// OECF/SFR (Figure 16 / Figure 20): columns, rows, the column names, then the values row by
/// row → `Columns`, `Names`, `Rows`, `Values` (A.2.4.5's field order).
fn table_to_xmp(cursor: &mut Cursor<'_>, signed: bool) -> Option<Vec<XmpProperty>> {
    let ns = field_ns(Layout::Oecf);
    let (columns, rows) = (cursor.u16()?, cursor.u16()?);
    let names = (0..columns)
        .map(|_| cursor.ascii().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    if !holds_rationals(cursor.bytes, cells(columns, rows)) {
        return None;
    }
    let values = (0..cells(columns, rows))
        .map(|_| cursor.rational(signed))
        .collect::<Option<Vec<_>>>()?;
    Some(vec![
        simple(ns, "Columns", columns.to_string()),
        seq(ns, "Names", names),
        simple(ns, "Rows", rows.to_string()),
        seq(ns, "Values", values),
    ])
}

/// The OECF/SFR structure → its record. DC-010-2026 Table A.4 spells the column count
/// `exif:Columus`, a slip for the `Columns` its Tables A.1 and A.2 and the field's own
/// description ("Number of columns") use: `Columns` is what is written, and `Columus` is read where
/// `Columns` is absent, so a writer that copied the table's spelling keeps its structure.
fn table_to_exif(fields: &Fields<'_>, signed: bool, out: &mut Writer) -> Option<()> {
    let ns = field_ns(Layout::Oecf);
    let columns = fields
        .short(ns, "Columns")
        .or_else(|| fields.short(ns, "Columus"))?;
    let rows = fields.short(ns, "Rows")?;
    let names = fields.texts(ns, "Names")?;
    let values = fields.texts(ns, "Values")?;
    if names.len() != usize::from(columns) || values.len() != cells(columns, rows) {
        return None;
    }
    out.u16(columns);
    out.u16(rows);
    for name in names {
        if !name.is_ascii() || name.contains('\0') {
            return None;
        }
        out.bytes.extend_from_slice(name.as_bytes());
        out.bytes.push(0);
    }
    for value in values {
        out.rational(value, signed)?;
    }
    Some(())
}

/// CFAPattern (Figure 21): the horizontal and vertical repeat (columns, rows), then one filter
/// value per cell, row by row → `Columns`, `Rows`, `Values`. Dimensions in the opposite byte
/// order are taken where only they fit the record (see the module docs).
fn cfa_to_xmp(bytes: &[u8], order: ByteOrder) -> Option<Vec<XmpProperty>> {
    let ns = field_ns(Layout::Cfa);
    let swapped = match order {
        ByteOrder::LittleEndian => ByteOrder::BigEndian,
        ByteOrder::BigEndian => ByteOrder::LittleEndian,
    };
    let (columns, rows, values) = [order, swapped].into_iter().find_map(|order| {
        let mut cursor = Cursor { bytes, order };
        let (columns, rows) = (cursor.u16()?, cursor.u16()?);
        (cursor.bytes.len() == cells(columns, rows)).then_some((columns, rows, cursor.bytes))
    })?;
    Some(vec![
        simple(ns, "Columns", columns.to_string()),
        simple(ns, "Rows", rows.to_string()),
        seq(ns, "Values", values.iter().map(u8::to_string).collect()),
    ])
}

/// The CFAPattern structure → its record.
fn cfa_to_exif(fields: &Fields<'_>, out: &mut Writer) -> Option<()> {
    let ns = field_ns(Layout::Cfa);
    let (columns, rows) = (fields.short(ns, "Columns")?, fields.short(ns, "Rows")?);
    let values = fields.texts(ns, "Values")?;
    if values.len() != cells(columns, rows) {
        return None;
    }
    out.u16(columns);
    out.u16(rows);
    for value in values {
        out.bytes.push(value.trim().parse().ok()?);
    }
    Some(())
}

/// DeviceSettingDescription (Figure 23): display columns and rows, then the camera settings, each
/// a NUL-terminated UCS-2 string → `Columns`, `Rows`, `Values` (A.2.4.2). A byte-order mark
/// opening a string is dropped.
fn settings_to_xmp(cursor: &mut Cursor<'_>) -> Option<Vec<XmpProperty>> {
    let ns = field_ns(Layout::DeviceSettings);
    let (columns, rows) = (cursor.u16()?, cursor.u16()?);
    let (units, rest) = cursor.bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units: Vec<u16> = units
        .iter()
        .map(|&pair| match cursor.order {
            ByteOrder::LittleEndian => u16::from_le_bytes(pair),
            ByteOrder::BigEndian => u16::from_be_bytes(pair),
        })
        .collect();
    // Every string, the last included, ends in its NUL.
    let settings = match units.split_last() {
        None => Vec::new(),
        Some((&last, _)) if last != 0 => return None,
        Some((_, strings)) => strings
            .split(|&unit| unit == 0)
            .map(|string| {
                let text = char::decode_utf16(string.iter().copied())
                    .collect::<Result<String, _>>()
                    .ok()?;
                Some(text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned())
            })
            .collect::<Option<Vec<_>>>()?,
    };
    Some(vec![
        simple(ns, "Columns", columns.to_string()),
        simple(ns, "Rows", rows.to_string()),
        seq(ns, "Values", settings),
    ])
}

/// The DeviceSettings structure → its record. The settings are read from `Values` (DC-010
/// A.2.4.2), or from `Settings`, the name XMP Part 2 gives the same field.
fn settings_to_exif(fields: &Fields<'_>, out: &mut Writer) -> Option<()> {
    let ns = field_ns(Layout::DeviceSettings);
    let (columns, rows) = (fields.short(ns, "Columns")?, fields.short(ns, "Rows")?);
    let settings = fields
        .texts(ns, "Values")
        .or_else(|| fields.texts(ns, "Settings"))?;
    out.u16(columns);
    out.u16(rows);
    for setting in settings {
        if setting.contains('\0') {
            return None;
        }
        for unit in setting.encode_utf16().chain([0]) {
            out.u16(unit);
        }
    }
    Some(())
}

/// SourceExposureTimesOfCompositeImage (Figure 25): seven summary times, the number of
/// sequences m and — unless m is 0, which records nothing further — the number of images per
/// sequence n and the m × n exposure times → A.2.4.9's fields.
fn composite_to_xmp(cursor: &mut Cursor<'_>) -> Option<Vec<XmpProperty>> {
    let ns = field_ns(Layout::CompositeTimes);
    let mut fields = COMPOSITE_TIMES
        .into_iter()
        .map(|name| Some(simple(ns, name, cursor.rational(false)?)))
        .collect::<Option<Vec<_>>>()?;
    let sequences = cursor.u16()?;
    fields.push(simple(ns, "NumberOfSequences", sequences.to_string()));
    if sequences != 0 {
        let images = cursor.u16()?;
        if !holds_rationals(cursor.bytes, cells(sequences, images)) {
            return None;
        }
        let times = (0..cells(sequences, images))
            .map(|_| cursor.rational(false))
            .collect::<Option<Vec<_>>>()?;
        fields.push(simple(ns, "NumberOfImagesInSequences", images.to_string()));
        fields.push(seq(ns, "Values", times));
    }
    cursor.bytes.is_empty().then_some(fields)
}

/// The SourceExposureTimesOfCompositeImage structure → its record.
fn composite_to_exif(fields: &Fields<'_>, out: &mut Writer) -> Option<()> {
    let ns = field_ns(Layout::CompositeTimes);
    for name in COMPOSITE_TIMES {
        out.rational(fields.get(ns, name)?.text()?.trim(), false)?;
    }
    let sequences = fields.short(ns, "NumberOfSequences")?;
    out.u16(sequences);
    if sequences != 0 {
        let images = fields.short(ns, "NumberOfImagesInSequences")?;
        let times = fields.texts(ns, "Values")?;
        if times.len() != cells(sequences, images) {
            return None;
        }
        out.u16(images);
        for time in times {
            out.rational(time, false)?;
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LE: ByteOrder = ByteOrder::LittleEndian;
    const BE: ByteOrder = ByteOrder::BigEndian;

    fn exif_ns() -> &'static str {
        WellKnownNs::Exif.uri()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|&s| s.to_owned()).collect()
    }

    /// The structure `bytes` maps to under `layout`.
    fn to_xmp(bytes: &[u8], layout: Layout, order: ByteOrder) -> Option<Vec<XmpProperty>> {
        match record_to_xmp(&Value::Undefined(bytes.to_vec()), layout, order)? {
            XmpValue::Structured(fields) => Some(fields),
            other => panic!("not a structure: {other:?}"),
        }
    }

    /// The record `fields` maps back to under `layout`.
    fn to_exif(fields: Vec<XmpProperty>, layout: Layout, order: ByteOrder) -> Option<Vec<u8>> {
        let prop = XmpProperty::new(exif_ns(), "x", XmpValue::Structured(fields));
        match record_to_exif(&prop, layout, order)? {
            Value::Undefined(bytes) => Some(bytes),
            other => panic!("not UNDEFINED: {other:?}"),
        }
    }

    /// A field list with the field `name` replaced by `with`, or removed.
    fn edit(fields: &[XmpProperty], name: &str, with: Option<XmpProperty>) -> Vec<XmpProperty> {
        let mut out: Vec<_> = fields.iter().filter(|f| f.name != name).cloned().collect();
        out.extend(with);
        out
    }

    /// An OECF of two columns and one row, little-endian: `log`, `R` = -3/1, 51/5.
    const OECF_LE: &[u8] = &[
        2, 0, 1, 0, b'l', b'o', b'g', 0, b'R', 0, //
        0xFD, 0xFF, 0xFF, 0xFF, 1, 0, 0, 0, 51, 0, 0, 0, 5, 0, 0, 0,
    ];

    #[test]
    fn an_oecf_maps_to_its_structure_and_back_in_either_byte_order() {
        let ns = exif_ns();
        let expected = vec![
            simple(ns, "Columns", "2".into()),
            seq(ns, "Names", strings(&["log", "R"])),
            simple(ns, "Rows", "1".into()),
            seq(ns, "Values", strings(&["-3/1", "51/5"])),
        ];
        let fields = to_xmp(OECF_LE, Layout::Oecf, LE).unwrap();
        assert_eq!(fields, expected);
        assert_eq!(to_exif(fields, Layout::Oecf, LE).as_deref(), Some(OECF_LE));

        let be = [
            &[0, 2, 0, 1, b'l', b'o', b'g', 0, b'R', 0][..],
            &[0xFF, 0xFF, 0xFF, 0xFD, 0, 0, 0, 1, 0, 0, 0, 51, 0, 0, 0, 5],
        ]
        .concat();
        assert_eq!(to_xmp(&be, Layout::Oecf, BE).unwrap(), expected);
        assert_eq!(to_exif(expected, Layout::Oecf, BE), Some(be));
    }

    #[test]
    fn a_rational_count_that_overflows_holds_nothing() {
        assert!(holds_rationals(&[0; 16], 2));
        assert!(!holds_rationals(&[0; 16], 1));
        assert!(!holds_rationals(&[0; 16], usize::MAX / 4));
    }

    #[test]
    fn an_sfr_reads_its_values_unsigned() {
        let fields = to_xmp(OECF_LE, Layout::Sfr, LE).unwrap();
        assert_eq!(
            fields[3],
            seq(exif_ns(), "Values", strings(&["4294967293/1", "51/5"]))
        );
        assert_eq!(to_exif(fields, Layout::Sfr, LE).as_deref(), Some(OECF_LE));
    }

    #[test]
    fn a_table_record_converts_only_at_its_exact_length() {
        assert_eq!(to_xmp(&[OECF_LE, &[0]].concat(), Layout::Oecf, LE), None);
        assert_eq!(
            to_xmp(&OECF_LE[..OECF_LE.len() - 1], Layout::Oecf, LE),
            None
        );
        // A name without its NUL, a name that is not ASCII, and no counts at all.
        assert_eq!(to_xmp(&[1, 0, 0, 0, b'R'], Layout::Oecf, LE), None);
        assert_eq!(to_xmp(&[1, 0, 0, 0, 0xC3, 0xA9, 0], Layout::Oecf, LE), None);
        assert_eq!(to_xmp(&[1, 0, 0, 0, 0xFF, 0], Layout::Oecf, LE), None);
        assert_eq!(to_xmp(&[1, 0], Layout::Oecf, LE), None);
        assert_eq!(
            record_to_xmp(&Value::Byte(OECF_LE.to_vec()), Layout::Oecf, LE),
            None
        );
    }

    #[test]
    fn a_table_structure_converts_only_when_its_fields_agree() {
        let ns = exif_ns();
        let fields = to_xmp(OECF_LE, Layout::Oecf, LE).unwrap();
        let broken = [
            edit(&fields, "Names", Some(seq(ns, "Names", strings(&["log"])))),
            edit(
                &fields,
                "Values",
                Some(seq(ns, "Values", strings(&["1/1"]))),
            ),
            edit(
                &fields,
                "Names",
                Some(seq(ns, "Names", strings(&["lög", "R"]))),
            ),
            edit(
                &fields,
                "Names",
                Some(seq(ns, "Names", strings(&["l\0g", "R"]))),
            ),
            edit(
                &fields,
                "Values",
                Some(seq(ns, "Values", strings(&["-3/1", "x"]))),
            ),
            edit(&fields, "Values", Some(simple(ns, "Values", "-3/1".into()))),
            edit(&fields, "Rows", None),
            edit(&fields, "Columns", Some(simple(ns, "Columns", "-1".into()))),
        ];
        for fields in broken {
            assert_eq!(
                to_exif(fields.clone(), Layout::Oecf, LE),
                None,
                "{fields:?}"
            );
        }
        // The SFR's values are unsigned.
        assert_eq!(to_exif(fields, Layout::Sfr, LE), None);
        let flat = XmpProperty::new(ns, "OECF", XmpValue::Simple("2 0".into()));
        assert_eq!(record_to_exif(&flat, Layout::Oecf, LE), None);
    }

    #[test]
    fn a_table_structure_reads_table_a4s_columus_spelling() {
        let ns = exif_ns();
        let fields = to_xmp(OECF_LE, Layout::Oecf, LE).unwrap();
        let columus = edit(&fields, "Columns", Some(simple(ns, "Columus", "2".into())));
        assert_eq!(to_exif(columus, Layout::Oecf, LE).as_deref(), Some(OECF_LE));
        // `Columns` wins where both are present.
        let both = edit(&fields, "Columus", Some(simple(ns, "Columus", "3".into())));
        assert_eq!(to_exif(both, Layout::Oecf, LE).as_deref(), Some(OECF_LE));
    }

    #[test]
    fn a_cfa_pattern_maps_to_its_structure_and_back() {
        let ns = exif_ns();
        let record = [0, 2, 0, 2, 1, 0, 2, 1];
        let expected = vec![
            simple(ns, "Columns", "2".into()),
            simple(ns, "Rows", "2".into()),
            seq(ns, "Values", strings(&["1", "0", "2", "1"])),
        ];
        let fields = to_xmp(&record, Layout::Cfa, BE).unwrap();
        assert_eq!(fields, expected);
        assert_eq!(to_exif(fields, Layout::Cfa, BE), Some(record.to_vec()));
        // A 3 × 1 pattern, whose dimensions do not read the same in both orders.
        let wide = [3, 0, 1, 0, 0, 1, 2];
        let fields = to_xmp(&wide, Layout::Cfa, LE).unwrap();
        assert_eq!(fields[0], simple(ns, "Columns", "3".into()));
        assert_eq!(fields[1], simple(ns, "Rows", "1".into()));
        assert_eq!(to_exif(fields, Layout::Cfa, LE), Some(wide.to_vec()));
    }

    #[test]
    fn cfa_dimensions_in_the_other_byte_order_are_read_where_only_they_fit() {
        // exiv2-bug884c.jpg: a little-endian stream whose pattern is written big-endian.
        let fields = to_xmp(&[0, 3, 0, 1, 0, 1, 2], Layout::Cfa, LE).unwrap();
        assert_eq!(fields[0], simple(exif_ns(), "Columns", "3".into()));
        assert_eq!(fields[1], simple(exif_ns(), "Rows", "1".into()));
        // ...and back in the stream's own order.
        assert_eq!(
            to_exif(fields, Layout::Cfa, LE),
            Some(vec![3, 0, 1, 0, 0, 1, 2])
        );
        assert_eq!(to_xmp(&[0, 3, 0, 1, 0, 1], Layout::Cfa, LE), None);
        assert_eq!(to_xmp(&[0, 3], Layout::Cfa, LE), None);
    }

    #[test]
    fn a_cfa_structure_converts_only_when_its_fields_agree() {
        let ns = exif_ns();
        let fields = to_xmp(&[1, 0, 2, 0, 0, 1], Layout::Cfa, LE).unwrap();
        for broken in [
            edit(&fields, "Values", Some(seq(ns, "Values", strings(&["0"])))),
            edit(
                &fields,
                "Values",
                Some(seq(ns, "Values", strings(&["0", "256"]))),
            ),
            edit(&fields, "Rows", None),
        ] {
            assert_eq!(to_exif(broken, Layout::Cfa, LE), None);
        }
        let spaced = edit(
            &fields,
            "Values",
            Some(seq(ns, "Values", strings(&[" 0", "1 "]))),
        );
        assert_eq!(
            to_exif(spaced, Layout::Cfa, LE),
            Some(vec![1, 0, 2, 0, 0, 1])
        );
    }

    /// Device settings in `order`: 2 columns, 1 row, then `units`.
    fn settings(order: ByteOrder, units: &[u16]) -> Vec<u8> {
        let mut out = Writer {
            bytes: Vec::new(),
            order,
        };
        for &unit in [2, 1].iter().chain(units) {
            out.u16(unit);
        }
        out.bytes
    }

    #[test]
    fn device_settings_map_to_their_structure_and_back_in_either_byte_order() {
        let ns = exif_ns();
        let units = [u16::from(b'P'), 0, u16::from(b'C'), 0xE9, 0];
        let expected = vec![
            simple(ns, "Columns", "2".into()),
            simple(ns, "Rows", "1".into()),
            seq(ns, "Values", strings(&["P", "Cé"])),
        ];
        for order in [LE, BE] {
            let record = settings(order, &units);
            let fields = to_xmp(&record, Layout::DeviceSettings, order).unwrap();
            assert_eq!(fields, expected);
            assert_eq!(to_exif(fields, Layout::DeviceSettings, order), Some(record));
        }
        // No settings at all.
        let empty = to_xmp(&settings(LE, &[]), Layout::DeviceSettings, LE).unwrap();
        assert_eq!(empty[2], seq(ns, "Values", Vec::new()));
    }

    #[test]
    fn device_settings_drop_a_byte_order_mark_and_need_every_nul() {
        let fields = to_xmp(
            &settings(LE, &[0xFEFF, u16::from(b'A'), 0]),
            Layout::DeviceSettings,
            LE,
        )
        .unwrap();
        assert_eq!(fields[2], seq(exif_ns(), "Values", strings(&["A"])));
        // An unterminated last string, an odd byte, an unpaired surrogate.
        assert_eq!(
            to_xmp(
                &settings(LE, &[u16::from(b'A')]),
                Layout::DeviceSettings,
                LE
            ),
            None
        );
        assert_eq!(
            to_xmp(
                &[settings(LE, &[0]), vec![0]].concat(),
                Layout::DeviceSettings,
                LE
            ),
            None
        );
        assert_eq!(
            to_xmp(&settings(LE, &[0xD800, 0]), Layout::DeviceSettings, LE),
            None
        );
    }

    #[test]
    fn device_settings_read_back_from_values_or_xmp_part_2s_settings() {
        let ns = exif_ns();
        let fields = to_xmp(
            &settings(LE, &[u16::from(b'A'), 0]),
            Layout::DeviceSettings,
            LE,
        )
        .unwrap();
        let renamed = edit(
            &fields,
            "Values",
            Some(seq(ns, "Settings", strings(&["A"]))),
        );
        assert_eq!(
            to_exif(renamed, Layout::DeviceSettings, LE),
            Some(settings(LE, &[u16::from(b'A'), 0]))
        );
        let with_nul = edit(
            &fields,
            "Values",
            Some(seq(ns, "Values", strings(&["A\0"]))),
        );
        assert_eq!(to_exif(with_nul, Layout::DeviceSettings, LE), None);
        assert_eq!(
            to_exif(edit(&fields, "Values", None), Layout::DeviceSettings, LE),
            None
        );
    }

    /// A composite-times record: the seven summary times i/10 (i = 1..=7), then `tail`.
    fn composite(order: ByteOrder, tail: &[u16], times: &[u32]) -> Vec<u8> {
        let mut out = Writer {
            bytes: Vec::new(),
            order,
        };
        for i in 1..=7 {
            out.u32(i);
            out.u32(10);
        }
        for &unit in tail {
            out.u16(unit);
        }
        for &n in times {
            out.u32(n);
            out.u32(100);
        }
        out.bytes
    }

    #[test]
    fn composite_exposure_times_map_to_their_structure_and_back() {
        let ns = WellKnownNs::ExifEx.uri();
        let mut expected: Vec<_> = COMPOSITE_TIMES
            .iter()
            .zip(1..)
            .map(|(name, i)| simple(ns, name, format!("{i}/10")))
            .collect();
        expected.extend([
            simple(ns, "NumberOfSequences", "2".into()),
            simple(ns, "NumberOfImagesInSequences", "2".into()),
            seq(ns, "Values", strings(&["1/100", "2/100", "3/100", "4/100"])),
        ]);
        for order in [LE, BE] {
            let record = composite(order, &[2, 2], &[1, 2, 3, 4]);
            let fields = to_xmp(&record, Layout::CompositeTimes, order).unwrap();
            assert_eq!(fields, expected);
            assert_eq!(to_exif(fields, Layout::CompositeTimes, order), Some(record));
        }
    }

    #[test]
    fn no_sequences_record_nothing_after_their_count() {
        let record = composite(LE, &[0], &[]);
        let fields = to_xmp(&record, Layout::CompositeTimes, LE).unwrap();
        assert_eq!(fields.len(), 8);
        assert_eq!(
            fields[7],
            simple(WellKnownNs::ExifEx.uri(), "NumberOfSequences", "0".into())
        );
        assert_eq!(to_exif(fields, Layout::CompositeTimes, LE), Some(record));
        // Anything after a zero count, a count of times that does not match, or no count.
        for bad in [
            composite(LE, &[0, 1], &[]),
            composite(LE, &[1, 2], &[1]),
            composite(LE, &[1, 1], &[1, 2]),
            composite(LE, &[], &[]),
            composite(LE, &[1], &[]),
        ] {
            assert_eq!(to_xmp(&bad, Layout::CompositeTimes, LE), None, "{bad:?}");
        }
    }

    #[test]
    fn a_composite_structure_converts_only_when_its_fields_agree() {
        let ns = WellKnownNs::ExifEx.uri();
        let fields = to_xmp(&composite(LE, &[1, 2], &[5, 6]), Layout::CompositeTimes, LE).unwrap();
        for broken in [
            edit(&fields, "TotalExposurePeriod", None),
            edit(
                &fields,
                "MinExposureTimesOfUsed",
                Some(simple(ns, "MinExposureTimesOfUsed", "x".into())),
            ),
            edit(&fields, "NumberOfSequences", None),
            edit(&fields, "NumberOfImagesInSequences", None),
            edit(
                &fields,
                "Values",
                Some(seq(ns, "Values", strings(&["5/100"]))),
            ),
            edit(
                &fields,
                "Values",
                Some(seq(ns, "Values", strings(&["5/100", "-6/100"]))),
            ),
        ] {
            assert_eq!(to_exif(broken, Layout::CompositeTimes, LE), None);
        }
        // The summary times may carry surrounding whitespace.
        let spaced = edit(
            &fields,
            "TotalExposurePeriod",
            Some(simple(ns, "TotalExposurePeriod", " 1/10 ".into())),
        );
        assert_eq!(
            to_exif(spaced, Layout::CompositeTimes, LE),
            Some(composite(LE, &[1, 2], &[5, 6]))
        );
    }
}
