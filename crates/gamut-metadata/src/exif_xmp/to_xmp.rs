//! EXIF → XMP: each row's converter from an EXIF tag's value to its XMP property value.

use ExifTag as T;
use WellKnownNs::Exif as ExifNs;
use gamut_exif::{ByteOrder, Exif, ExifTag, Value};
use gamut_xmp::{WellKnownNs, XmpArray, XmpItem, XmpProperty, XmpValue};

use super::records::record_to_xmp;
use super::table::Conv::{
    CodedText, Comment, Date, Flash, GpsCoord, GpsTime, GpsVersion, Plain, Record, Version,
};
use super::table::Row;
use super::table::Shape::{self, First, LangAlt, Seq, Text};

/// The XMP value of `row`'s tag in `exif`, or `None` when it is absent or does not convert.
pub(super) fn to_xmp(exif: &Exif, row: &Row) -> Option<XmpValue> {
    let value = exif.get_tag(row.tag)?;
    match row.conv {
        Plain(shape) => plain_to_xmp(value, shape),
        Date(subsec, offset) => date_to_xmp(exif, value, subsec, offset).map(XmpValue::Simple),
        Version => version_to_xmp(value).map(XmpValue::Simple),
        GpsVersion => Some(XmpValue::Simple(join(&numbers(value)?, "."))),
        Flash => flash_to_xmp(value),
        GpsCoord(reference) => coord_to_xmp(value, exif.get_tag(reference)?).map(XmpValue::Simple),
        // An empty comment (the all-NUL field cameras reserve) is no comment: exiv2 writes none.
        Comment => comment_to_xmp(value, exif.byte_order())
            .filter(|text| !text.is_empty())
            .map(|text| lang_alt(&text)),
        GpsTime => gps_time_to_xmp(exif, value).map(XmpValue::Simple),
        Record(layout) => record_to_xmp(value, layout, exif.byte_order()),
        // DC-010 §8.3 Text: the decoded text alone. exiv2 writes `charset=Ascii …` into it.
        CodedText => comment_to_xmp(value, exif.byte_order())
            .filter(|text| !text.is_empty())
            .map(XmpValue::Simple),
    }
}

/// A plain value in `shape`: its text, its per-value entries, or an `x-default` alternative.
fn plain_to_xmp(value: &Value, shape: Shape) -> Option<XmpValue> {
    let parts = match value.first_str() {
        // Text ends at the first NUL: what follows is padding a writer reserved (`Software` of
        // a fixed width), not text, and need not be UTF-8. Text that is itself not UTF-8 converts
        // to nothing: XMP is Unicode, and the file does not name the code page.
        Some(text) => vec![text.to_owned()],
        None => numbers(value)?,
    };
    Some(match shape {
        Text => XmpValue::Simple(join(&parts, " ")),
        First => XmpValue::Simple(parts.into_iter().next()?),
        // An empty description or copyright notice says nothing; XMP has no empty alternative.
        LangAlt => Some(join(&parts, " "))
            .filter(|text| !text.is_empty())
            .map(|text| lang_alt(&text))?,
        Seq => XmpValue::Array(XmpArray::Seq(
            parts
                .into_iter()
                .filter(|part| !part.is_empty())
                .map(XmpItem::simple)
                .collect(),
        )),
    })
}

/// A one-entry `x-default` language alternative.
fn lang_alt(text: &str) -> XmpValue {
    XmpValue::Array(XmpArray::Alt(vec![XmpItem::lang_text("x-default", text)]))
}

/// Joins `parts` with `sep`.
fn join(parts: &[String], sep: &str) -> String {
    parts.join(sep)
}

/// Each component of a numeric (or byte) value as exiv2 writes it: integers in decimal, rationals
/// as `num/den`. `None` for text and for the value kinds no mapped tag holds.
fn numbers(value: &Value) -> Option<Vec<String>> {
    fn each<V: ToString>(values: &[V]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }
    Some(match value {
        Value::Byte(v) | Value::Undefined(v) => each(v),
        Value::Short(v) => each(v),
        Value::Long(v) => each(v),
        Value::SByte(v) => each(v),
        Value::SShort(v) => each(v),
        Value::SLong(v) => each(v),
        Value::Rational(v) => v.iter().map(|(n, d)| format!("{n}/{d}")).collect(),
        Value::SRational(v) => v.iter().map(|(n, d)| format!("{n}/{d}")).collect(),
        _ => return None,
    })
}

/// The first component of an integer value, widened.
fn first_integer(value: &Value) -> Option<i64> {
    match value {
        Value::Byte(v) | Value::Undefined(v) => v.first().map(|&x| i64::from(x)),
        Value::Short(v) => v.first().map(|&x| i64::from(x)),
        Value::Long(v) => v.first().map(|&x| i64::from(x)),
        Value::SShort(v) => v.first().map(|&x| i64::from(x)),
        Value::SLong(v) => v.first().map(|&x| i64::from(x)),
        _ => None,
    }
}

/// `ExifVersion`/`FlashpixVersion`: each byte as a character (`0x30 0x32 0x33 0x32` → `0232`).
fn version_to_xmp(value: &Value) -> Option<String> {
    match value {
        Value::Undefined(bytes) | Value::Byte(bytes) => {
            Some(bytes.iter().map(|&b| char::from(b)).collect())
        }
        _ => None,
    }
}

/// `Flash` → the `exif:Flash` structure (DC-010 §7.9 / XMP Part 2): `Fired`, `Return`, `Mode`,
/// `Function` and `RedEyeMode` unpacked from the bit field.
fn flash_to_xmp(value: &Value) -> Option<XmpValue> {
    let bits = first_integer(value)?;
    let ns = ExifNs.uri();
    let field = |name: &str, text: String| XmpProperty::new(ns, name, XmpValue::Simple(text));
    let flag = |bit: i64| {
        if bits >> bit & 1 == 1 {
            "True"
        } else {
            "False"
        }
        .to_owned()
    };
    Some(XmpValue::Structured(vec![
        field("Fired", flag(0)),
        field("Return", (bits >> 1 & 3).to_string()),
        field("Mode", (bits >> 3 & 3).to_string()),
        field("Function", flag(5)),
        field("RedEyeMode", flag(6)),
    ]))
}

/// A GPS coordinate (three rationals: degrees, minutes, seconds) and its reference → the XMP
/// `GPSCoordinate` form `DDD,MM.mmmmmmmR` (XMP Part 2 / DC-010 §8.3): whole degrees, decimal
/// minutes to seven places, and the reference letter.
fn coord_to_xmp(value: &Value, reference: &Value) -> Option<String> {
    let Value::Rational(parts) = value else {
        return None;
    };
    let [deg, min, sec] = parts.as_slice() else {
        return None;
    };
    let quotient = |&(n, d): &(u32, u32)| (d != 0).then(|| f64::from(n) / f64::from(d));
    let mut minutes = quotient(deg)? * 60.0 + quotient(min)? + quotient(sec)? / 60.0;
    // Truncating toward zero, as exiv2's `static_cast<int>` does.
    let degrees = (minutes / 60.0) as i64;
    minutes -= (degrees * 60) as f64;
    let letter = reference.first_str()?.chars().next()?;
    Some(format!("{degrees},{minutes:.7}{letter}"))
}

/// `UserComment`: the eight-byte character code, then the text (Exif 3.0 §4.6.5 Table 9 / DC-008
/// `UserComment`). `UNICODE` text is UCS-2 in the stream's byte order unless a byte-order mark
/// says otherwise; `ASCII` and undefined text end at the first NUL; `JIS` text is passed through
/// as bytes, which decode only when they happen to be valid UTF-8.
fn comment_to_xmp(value: &Value, order: ByteOrder) -> Option<String> {
    let Value::Undefined(bytes) = value else {
        return None;
    };
    let (code, body) = bytes.split_at_checked(8)?;
    if code == b"UNICODE\0" {
        return utf16_to_string(body, order);
    }
    let body = if code == b"ASCII\0\0\0" || code == [0; 8] {
        body.split(|&b| b == 0).next().unwrap_or_default()
    } else {
        body
    };
    String::from_utf8(body.to_vec()).ok()
}

/// Decodes UCS-2/UTF-16 text, honouring a leading byte-order mark (and dropping it), else `order`.
fn utf16_to_string(body: &[u8], order: ByteOrder) -> Option<String> {
    if let Some(rest) = body.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8(rest.to_vec()).ok();
    }
    let (body, little) = match body {
        [0xFF, 0xFE, rest @ ..] => (rest, true),
        [0xFE, 0xFF, rest @ ..] => (rest, false),
        _ => (body, order == ByteOrder::LittleEndian),
    };
    let units = body.as_chunks::<2>().0.iter().map(|&pair| {
        if little {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

/// An EXIF date (`YYYY:MM:DD HH:MM:SS`) → ISO 8601 (`YYYY-MM-DDTHH:MM:SS`), with the companion
/// `SubSecTime*` digits appended as the fraction when they are a number, and the companion
/// `OffsetTime*` appended as the zone designator when it reads `±hh:mm` (DC-010 Table 12 note c).
fn date_to_xmp(exif: &Exif, value: &Value, subsec: ExifTag, offset: ExifTag) -> Option<String> {
    let [year, month, day, hour, min, sec] = scan_ints(value.first_str()?, b":: ::")?;
    let fraction = exif
        .get_tag(subsec)
        .and_then(subsec_fraction)
        .unwrap_or_default();
    let zone = exif.get_tag(offset).and_then(zone).unwrap_or_default();
    Some(iso_date(
        [year, month, day, hour, min, sec],
        truncate_fraction(fraction) + zone,
    ))
}

/// An `OffsetTime*` value as the zone designator it names: exactly `±HH:MM` (Exif 3.0
/// §4.6.6.6.3), the text before any NUL. The blanks of an unknown offset, or anything else, name
/// none.
fn zone(value: &Value) -> Option<&str> {
    let text = value.first_str()?;
    let [sign, h1, h2, b':', m1, m2] = *text.as_bytes() else {
        return None;
    };
    (matches!(sign, b'+' | b'-') && [h1, h2, m1, m2].iter().all(u8::is_ascii_digit)).then_some(text)
}

/// A `SubSecTime*` value as the `.digits` fraction exiv2 appends: only an ASCII value that reads
/// as a whole number qualifies.
fn subsec_fraction(value: &Value) -> Option<String> {
    let Value::Ascii(text) = value else {
        return None;
    };
    parse_long(text)?;
    Some(format!(".{text}"))
}

/// Caps a fraction (with its leading `.`) at nine digits, as exiv2 does, cutting at the last
/// character boundary at or before the tenth byte. A `SubSecTime*` value is checked only to read
/// as a whole number, which lets Unicode whitespace (`U+0085` is two bytes) surround the digits,
/// and an EXIF `ASCII` field may hold any UTF-8 (gamut-ifd decodes it as such): the tenth byte can
/// then fall inside a character, where a plain `truncate(10)` panics.
fn truncate_fraction(mut fraction: String) -> String {
    fraction.truncate(fraction.floor_char_boundary(10));
    fraction
}

/// `YYYY-MM-DDTHH:MM:SS` followed by `fraction` (empty, or `.digits`).
fn iso_date([year, month, day, hour, min, sec]: [i64; 6], fraction: String) -> String {
    format!("{year:4}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}{fraction}")
}

/// `GPSTimeStamp` (hours, minutes, seconds as rationals, UTC) on the date of `GPSDateStamp` —
/// or, failing that, of `DateTimeOriginal` or `DateTimeDigitized` — → ISO 8601, with the
/// fractional second always written to nine places (exiv2's form).
fn gps_time_to_xmp(exif: &Exif, value: &Value) -> Option<String> {
    let Value::Rational(parts) = value else {
        return None;
    };
    let [hour, min, sec] = parts.as_slice() else {
        return None;
    };
    if parts.iter().any(|&(_, d)| d == 0) {
        return None;
    }
    // exiv2 reads hours and minutes through `float` and the seconds through `double`; the same
    // widths keep the rounding of a fractional second identical.
    let single = |&(n, d): &(u32, u32)| f64::from(n as f32 / d as f32);
    let mut seconds =
        single(hour) * 3600.0 + single(min) * 60.0 + f64::from(sec.0) / f64::from(sec.1);
    // Whole hours, then minutes, then seconds, each truncated toward zero as exiv2's
    // `static_cast<int>` does.
    let mut take = |unit: f64| {
        let whole = (seconds / unit) as i64;
        seconds -= (whole as f64) * unit;
        whole
    };
    let (h, m, s) = (take(3600.0), take(60.0), take(1.0));
    let fraction = format!("{seconds:.9}");
    let fraction = fraction.get(1..).unwrap_or_default().to_owned();
    let date = [T::GpsDateStamp, T::DateTimeOriginal, T::DateTimeDigitized]
        .into_iter()
        .find_map(|tag| exif.get_tag(tag))?;
    let [year, month, day] = scan_ints(date.first_str()?, b"::")?;
    Some(iso_date(
        [year, month, day, h, m, s],
        truncate_fraction(fraction),
    ))
}

/// Reads `N` integers separated by `seps` (`N - 1` bytes) the way C's `sscanf("%d:%d…")` does:
/// each integer may have leading whitespace and a sign, a `' '` separator matches any run of
/// whitespace (including none), any other separator must match exactly, and whatever follows the
/// last integer is ignored.
fn scan_ints<const N: usize>(text: &str, seps: &[u8]) -> Option<[i64; N]> {
    let mut out = [0; N];
    let mut rest = text;
    for (i, slot) in out.iter_mut().enumerate() {
        let (value, tail) = scan_int(rest)?;
        *slot = value;
        rest = tail;
        if let Some(&sep) = seps.get(i) {
            rest = if sep == b' ' {
                rest.trim_start()
            } else {
                rest.strip_prefix(char::from(sep))?
            };
        }
    }
    Some(out)
}

/// One `%d`: optional leading whitespace, an optional sign, then at least one digit.
fn scan_int(text: &str) -> Option<(i64, &str)> {
    let text = text.trim_start();
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let digits = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    let end = text.len() - unsigned.len() + digits;
    if digits == 0 {
        return None;
    }
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// A whole number the way C++ `istream >> long` reads one when nothing but whitespace may follow.
pub(super) fn parse_long(text: &str) -> Option<i64> {
    let (value, rest) = scan_int(text)?;
    rest.trim().is_empty().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{ascii, exif, row_for};
    use super::super::to_exif::flash_to_exif;
    use super::*;

    #[test]
    fn a_multi_valued_tag_maps_to_one_seq_entry_per_value() {
        let value = plain_to_xmp(&Value::Short(vec![8, 8, 8]), Seq).unwrap();
        let XmpValue::Array(XmpArray::Seq(items)) = value else {
            panic!("not a Seq: {value:?}")
        };
        assert_eq!(
            items.iter().filter_map(XmpItem::text).collect::<Vec<_>>(),
            ["8", "8", "8"]
        );
    }

    #[test]
    fn a_string_value_that_is_not_utf8_maps_only_when_its_text_is() {
        // Stale bytes after the NUL are padding; Latin-1 text has no XMP form without its code page.
        for not_utf8 in [Value::NonUtf8Ascii, Value::InvalidUtf8] {
            let padded = not_utf8(b"Ada\0\xFF\xFE".to_vec());
            assert_eq!(
                plain_to_xmp(&padded, Text),
                Some(XmpValue::Simple("Ada".into()))
            );
            let latin1 = not_utf8(b"Jos\xE9\0".to_vec());
            assert_eq!(plain_to_xmp(&latin1, Text), None);
        }
    }

    /// `text` and its NUL, then stale bytes that are not UTF-8.
    fn stale(text: &str) -> Value {
        Value::NonUtf8Ascii([text.as_bytes(), b"\0\xFD\xFF"].concat())
    }

    #[test]
    fn a_coordinate_letter_survives_stale_bytes_after_its_nul() {
        let coord = Value::Rational(vec![(40, 1), (26, 1), (0, 1)]);
        assert_eq!(
            coord_to_xmp(&coord, &stale("S")).as_deref(),
            Some("40,26.0000000S")
        );
    }

    #[test]
    fn a_date_survives_stale_bytes_after_its_nul() {
        assert_eq!(
            date_to_xmp(
                &exif(),
                &stale("2020:01:02 03:04:05"),
                T::SubSecTime,
                T::OffsetTime
            )
            .as_deref(),
            Some("2020-01-02T03:04:05")
        );
    }

    #[test]
    fn a_zone_survives_stale_bytes_after_its_nul() {
        assert_eq!(zone(&stale("+09:00")), Some("+09:00"));
    }

    #[test]
    fn a_gps_date_survives_stale_bytes_after_its_nul() {
        let mut source = exif();
        source.set_tag(T::GpsDateStamp, stale("2008:07:19"));
        let time = Value::Rational(vec![(13, 1), (58, 1), (15, 1)]);
        assert_eq!(
            gps_time_to_xmp(&source, &time).as_deref(),
            Some("2008-07-19T13:58:15.000000000")
        );
    }

    #[test]
    fn the_first_shape_keeps_only_the_first_value() {
        assert_eq!(
            plain_to_xmp(&Value::Short(vec![100, 200]), First),
            Some(XmpValue::Simple("100".into()))
        );
        assert_eq!(plain_to_xmp(&Value::Short(Vec::new()), First), None);
    }

    #[test]
    fn a_text_tag_maps_to_one_seq_entry_and_rationals_to_num_over_den() {
        let creator = plain_to_xmp(&ascii("A, B"), Seq).unwrap();
        assert_eq!(
            creator,
            XmpValue::Array(XmpArray::Seq(vec![XmpItem::simple("A, B")]))
        );
        let text = plain_to_xmp(&Value::SRational(vec![(-1, 3), (2, 5)]), Text).unwrap();
        assert_eq!(text, XmpValue::Simple("-1/3 2/5".into()));
        assert_eq!(plain_to_xmp(&Value::Float(vec![1.0]), Text), None);
    }

    #[test]
    fn text_ends_at_the_first_nul_and_empty_text_maps_to_no_entry() {
        assert_eq!(
            plain_to_xmp(&ascii("DC-4300\0\0junk"), Text),
            Some(XmpValue::Simple("DC-4300".into()))
        );
        assert_eq!(plain_to_xmp(&ascii(""), LangAlt), None);
        assert_eq!(
            plain_to_xmp(&ascii("\0"), Seq),
            Some(XmpValue::Array(XmpArray::Seq(Vec::new())))
        );
        assert_eq!(
            plain_to_xmp(&ascii(""), Text),
            Some(XmpValue::Simple(String::new()))
        );
    }

    #[test]
    fn numbers_renders_every_integer_kind_in_decimal() {
        let cases = [
            (Value::Byte(vec![1, 255]), "1 255"),
            (Value::Undefined(vec![3]), "3"),
            (Value::Long(vec![70_000]), "70000"),
            (Value::SByte(vec![-1]), "-1"),
            (Value::SShort(vec![-2]), "-2"),
            (Value::SLong(vec![-3]), "-3"),
            (Value::Rational(vec![(72, 1)]), "72/1"),
        ];
        for (value, text) in cases {
            assert_eq!(numbers(&value).unwrap().join(" "), text, "{value:?}");
        }
    }

    #[test]
    fn version_bytes_become_characters() {
        assert_eq!(
            version_to_xmp(&Value::Undefined(b"0232".to_vec())).as_deref(),
            Some("0232")
        );
        assert_eq!(
            version_to_xmp(&Value::Byte(b"0100".to_vec())).as_deref(),
            Some("0100")
        );
        assert_eq!(version_to_xmp(&ascii("0232")), None);
    }

    #[test]
    fn flash_unpacks_each_field_of_the_bit_field() {
        // Fired, return 2 (bits 1-2 = 10), mode 3 (bits 3-4 = 11), no function, red-eye.
        let bits = 0b100_1101 | 0b0001_1000;
        let XmpValue::Structured(fields) = flash_to_xmp(&Value::Short(vec![bits])).unwrap() else {
            panic!("not a structure")
        };
        let get = |name: &str| {
            fields
                .iter()
                .find(|f| f.name == name)
                .and_then(XmpProperty::text)
        };
        assert_eq!(get("Fired"), Some("True"));
        assert_eq!(get("Return"), Some("2"));
        assert_eq!(get("Mode"), Some("3"));
        assert_eq!(get("Function"), Some("False"));
        assert_eq!(get("RedEyeMode"), Some("True"));
        // ...and back.
        let prop = XmpProperty::new(ExifNs.uri(), "Flash", XmpValue::Structured(fields));
        assert_eq!(flash_to_exif(&prop), Some(Value::Short(vec![bits])));
    }

    #[test]
    fn a_coordinate_maps_to_degrees_and_decimal_minutes_with_its_letter() {
        let coord = Value::Rational(vec![(40, 1), (26, 1), (4602, 100)]);
        assert_eq!(
            coord_to_xmp(&coord, &ascii("N")).as_deref(),
            Some("40,26.7670000N")
        );
        // Minutes past 60 carry into the degrees.
        let carry = Value::Rational(vec![(1, 1), (90, 1), (0, 1)]);
        assert_eq!(
            coord_to_xmp(&carry, &ascii("W")).as_deref(),
            Some("2,30.0000000W")
        );
        assert_eq!(
            coord_to_xmp(&Value::Rational(vec![(1, 0), (0, 1), (0, 1)]), &ascii("N")),
            None
        );
        assert_eq!(
            coord_to_xmp(&Value::Rational(vec![(1, 1)]), &ascii("N")),
            None
        );
        assert_eq!(coord_to_xmp(&coord, &ascii("")), None);
    }

    #[test]
    fn user_comment_decodes_each_character_code() {
        let le = ByteOrder::LittleEndian;
        let with = |code: &[u8], body: &[u8]| Value::Undefined([code, body].concat());
        assert_eq!(
            comment_to_xmp(&with(b"ASCII\0\0\0", b"hi\0pad"), le).as_deref(),
            Some("hi")
        );
        assert_eq!(
            comment_to_xmp(&with(&[0; 8], b"x\0"), le).as_deref(),
            Some("x")
        );
        assert_eq!(
            comment_to_xmp(&with(b"JIS\0\0\0\0\0", b"a\0b"), le).as_deref(),
            Some("a\0b")
        );
        assert_eq!(
            comment_to_xmp(&with(b"UNICODE\0", b"h\0i\0"), le).as_deref(),
            Some("hi")
        );
        assert_eq!(
            comment_to_xmp(&with(b"UNICODE\0", b"\0h\0i"), ByteOrder::BigEndian).as_deref(),
            Some("hi")
        );
        assert_eq!(
            comment_to_xmp(&with(b"UNICODE\0", b"\xFE\xFF\0h"), le).as_deref(),
            Some("h")
        );
        assert_eq!(
            comment_to_xmp(&with(b"UNICODE\0", b"\xFF\xFEh\0"), ByteOrder::BigEndian).as_deref(),
            Some("h")
        );
        assert_eq!(
            comment_to_xmp(&with(b"UNICODE\0", b"\xEF\xBB\xBFok"), le).as_deref(),
            Some("ok")
        );
        assert_eq!(comment_to_xmp(&with(b"UNICODE\0", b"\x00\xD8"), le), None);
        assert_eq!(
            comment_to_xmp(&Value::Undefined(b"short".to_vec()), le),
            None
        );
        assert_eq!(comment_to_xmp(&ascii("ASCII\0\0\0text"), le), None);
    }

    #[test]
    fn gps_text_maps_to_its_decoded_text_alone() {
        let row = row_for(T::GpsProcessingMethod);
        let mut source = exif();
        let text = |source: &Exif| to_xmp(source, row);
        source.set_tag(
            T::GpsProcessingMethod,
            Value::Undefined(b"ASCII\0\0\0GPS\0".to_vec()),
        );
        assert_eq!(text(&source), Some(XmpValue::Simple("GPS".into())));
        source.set_tag(
            T::GpsProcessingMethod,
            Value::Undefined(b"UNICODE\0Z\0\xFC\0".to_vec()),
        );
        assert_eq!(text(&source), Some(XmpValue::Simple("Zü".into())));
        source.set_tag(T::GpsProcessingMethod, Value::Undefined(vec![0; 8]));
        assert_eq!(text(&source), None);
    }

    #[test]
    fn a_record_maps_in_the_streams_byte_order() {
        let row = row_for(T::CfaPattern);
        let mut source = Exif::new(ByteOrder::BigEndian);
        // 1 × 2 in big-endian; read little-endian it would be 256 × 512.
        source.set_tag(T::CfaPattern, Value::Undefined(vec![0, 1, 0, 2, 0, 1]));
        let Some(XmpValue::Structured(fields)) = to_xmp(&source, row) else {
            panic!("no structure")
        };
        assert_eq!(fields[0].text(), Some("1"));
        assert_eq!(fields[1].text(), Some("2"));
    }

    /// #1280: `U+0085` (two bytes) after eight digits straddles the fraction's tenth byte, where
    /// `String::truncate(10)` panicked; it is now cut whole, through the public mapping.
    #[test]
    fn a_fraction_is_capped_at_a_character_boundary() {
        assert_eq!(truncate_fraction(".12345678\u{85}".into()), ".12345678");
        let mut source = exif();
        source.set_tag(T::DateTimeOriginal, ascii("2020:01:02 03:04:05"));
        source.set_tag(T::SubSecTimeOriginal, ascii("12345678\u{85}"));
        let mut xmp = gamut_xmp::XmpMeta::new();
        super::super::exif_to_xmp(
            &source,
            &mut xmp,
            super::super::ExifConflictPolicy::ExifWins,
        );
        assert_eq!(
            xmp.get_text(WellKnownNs::Photoshop.uri(), "DateCreated"),
            Some("2020-01-02T03:04:05.12345678")
        );
    }

    #[test]
    fn a_date_takes_its_subsec_digits_as_the_fraction() {
        let mut source = exif();
        source.set_tag(T::DateTimeOriginal, ascii("2020:01:02 03:04:05"));
        fn date(source: &Exif) -> Option<String> {
            let value = source.get_tag(T::DateTimeOriginal).unwrap();
            date_to_xmp(source, value, T::SubSecTimeOriginal, T::OffsetTimeOriginal)
        }
        assert_eq!(date(&source).as_deref(), Some("2020-01-02T03:04:05"));
        source.set_tag(T::SubSecTimeOriginal, ascii("52"));
        assert_eq!(date(&source).as_deref(), Some("2020-01-02T03:04:05.52"));
        source.set_tag(T::SubSecTimeOriginal, ascii("1234567890123"));
        assert_eq!(
            date(&source).as_deref(),
            Some("2020-01-02T03:04:05.123456789")
        );
        source.set_tag(T::SubSecTimeOriginal, ascii("   "));
        assert_eq!(date(&source).as_deref(), Some("2020-01-02T03:04:05"));
        source.set_tag(T::SubSecTimeOriginal, Value::Short(vec![5]));
        assert_eq!(date(&source).as_deref(), Some("2020-01-02T03:04:05"));
        assert_eq!(
            date_to_xmp(
                &source,
                &ascii("    :  :     :  :  "),
                T::SubSecTime,
                T::OffsetTime
            ),
            None
        );
    }

    #[test]
    fn a_date_takes_its_offset_as_the_zone_designator() {
        let mut source = exif();
        source.set_tag(T::DateTime, ascii("2020:01:02 03:04:05"));
        source.set_tag(T::SubSecTime, ascii("5"));
        let date = |source: &Exif| {
            let value = source.get_tag(T::DateTime).unwrap();
            date_to_xmp(source, value, T::SubSecTime, T::OffsetTime)
        };
        source.set_tag(T::OffsetTime, ascii("+09:00"));
        assert_eq!(
            date(&source).as_deref(),
            Some("2020-01-02T03:04:05.5+09:00")
        );
        source.set_tag(T::OffsetTime, ascii("-05:30\0"));
        assert_eq!(
            date(&source).as_deref(),
            Some("2020-01-02T03:04:05.5-05:30")
        );
        // Another date's offset is not this one's.
        source.set_tag(T::OffsetTimeOriginal, ascii("+01:00"));
        source.exif_ifd_mut().remove(T::OffsetTime.tag_id());
        assert_eq!(date(&source).as_deref(), Some("2020-01-02T03:04:05.5"));
    }

    #[test]
    fn only_a_signed_hh_mm_offset_names_a_zone() {
        assert_eq!(zone(&ascii("+00:00")), Some("+00:00"));
        assert_eq!(zone(&ascii("-12:45\0\0")), Some("-12:45"));
        for bad in [
            "   :  ",
            "",
            "09:00",
            "+9:00",
            "+09:00:00",
            "+0a:00",
            "+09:0x",
            "+09-00",
            "*09:00",
        ] {
            assert_eq!(zone(&ascii(bad)), None, "{bad:?}");
        }
        assert_eq!(zone(&Value::Short(vec![9])), None);
    }

    #[test]
    fn scan_ints_follows_sscanf() {
        assert_eq!(
            scan_ints::<3>(" 2020: -1:+2 trailing", b"::"),
            Some([2020, -1, 2])
        );
        assert_eq!(scan_ints::<2>("1 2", b" "), Some([1, 2]));
        assert_eq!(scan_ints::<2>("12", b" "), None);
        assert_eq!(scan_ints::<2>("1-2", b":"), None);
        assert_eq!(scan_ints::<1>("x", b""), None);
        assert_eq!(parse_long(" 42 "), Some(42));
        assert_eq!(parse_long("4 2"), None);
    }

    #[test]
    fn gps_time_combines_the_date_stamp_and_a_nine_place_fraction() {
        let mut source = exif();
        let stamp = Value::Rational(vec![(13, 1), (58, 1), (155, 10)]);
        assert_eq!(
            gps_time_to_xmp(&source, &stamp),
            None,
            "no date to put it on"
        );
        source.set_tag(T::DateTimeDigitized, ascii("2001:02:03 00:00:00"));
        assert_eq!(
            gps_time_to_xmp(&source, &stamp).as_deref(),
            Some("2001-02-03T13:58:15.500000000")
        );
        source.set_tag(T::GpsDateStamp, ascii("2008:07:19"));
        assert_eq!(
            gps_time_to_xmp(&source, &stamp).as_deref(),
            Some("2008-07-19T13:58:15.500000000")
        );
        assert_eq!(
            gps_time_to_xmp(&source, &Value::Rational(vec![(1, 0), (0, 1), (0, 1)])),
            None
        );
        assert_eq!(
            gps_time_to_xmp(&source, &Value::Rational(vec![(1, 1)])),
            None
        );
    }
}
