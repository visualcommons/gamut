//! exiv2 differential for the EXIF ↔ XMP mapping (`exif_to_xmp` / `xmp_to_exif`, issue #1247).
//!
//! The oracle is exiv2 0.28's own conversion table — `copyExifToXmp` / `copyXmpToExif` — reached
//! through the vendored `exiv2-oracle`. The corpus is real camera and editor files from exiv2's own
//! test data (`third_party/exiv2/test/data`): exiv2 reads each file's EXIF (and XMP, where it has
//! one), and both converters run over the same bytes.
//!
//! The comparison is over whole graphs, not a list of spot checks, so a row gamut maps that exiv2
//! does not — or the reverse — fails. What differs on purpose is stated once, below, and applied
//! as a narrow normalisation of exiv2's side:
//!
//! - **Records** ([`RECORDS`]): exiv2 writes `OECF`, `SpatialFrequencyResponse`, `CFAPattern` and
//!   `DeviceSettingDescription` as the record's bytes in decimal, gamut as CIPA DC-010's structure;
//!   gamut's structure must map back to exactly exiv2's bytes. Reading XMP, gamut accepts exiv2's
//!   form too, so those tags are compared directly.
//! - **GPS text** ([`CODED`]): exiv2 writes `charset=Ascii ` in front of the text, gamut the text
//!   alone (DC-010 §8.3); exiv2's prefix is dropped before comparing. Reading XMP, text with no
//!   prefix becomes `ASCII`-coded where exiv2 writes the undefined code ([`same_value`]).
//! - **The DC-010 rows beyond exiv2's table** ([`beyond_exiv2`], issue #1249): where one stands
//!   beside an exiv2 row for the same tag ([`TWINS`]) its value is checked against that row's;
//!   reading XMP, the full packet must write every tag the packet without them writes, unchanged.
//! - **Multi-valued arrays** ([`numeric_seq`]): CIPA DC-010 §4 maps a tag with more than one value
//!   to an ordered array with one entry per value; exiv2 writes one entry holding the values
//!   space-separated. exiv2's entries are split before comparing, so every value is still checked.
//! - **`SHORT` or `LONG`** ([`same_value`]): where DC-008 permits either type for a tag, gamut picks
//!   the smaller that holds the value and exiv2 always writes `LONG`; the values are compared as
//!   numbers.
//!
//! Requires the `third_party/exiv2` + `third_party/expat` submodules and a C++ toolchain.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gamut_metadata::exif::{ByteOrder, Exif, ExifTag, ExifWriter, FieldType, Ifd, IfdKind, Value};
use gamut_metadata::xmp::{XmpArray, XmpItem, XmpMeta, XmpProperty, XmpValue};
use gamut_metadata::{ExifConflictPolicy, exif_to_xmp, xmp_to_exif};

/// Files from exiv2's test data that carry EXIF: one per camera maker exiv2 ships a sample of,
/// files with GPS, a rating, and files whose own XMP holds `tiff:`/`exif:` properties.
const CORPUS: &[&str] = &[
    "exiv2-canon-eos-20d.jpg",
    "exiv2-canon-eos-300d.jpg",
    "exiv2-canon-eos-d30.jpg",
    "exiv2-canon-powershot-a520.jpg",
    "exiv2-canon-powershot-s40.jpg",
    "exiv2-fujifilm-finepix-s2pro.jpg",
    "exiv2-gc.jpg",
    "exiv2-kodak-dc210.jpg",
    "exiv2-nikon-d70.jpg",
    "exiv2-nikon-e950.jpg",
    "exiv2-nikon-e990.jpg",
    "exiv2-olympus-c8080wz.jpg",
    "exiv2-panasonic-dmc-fz5.jpg",
    "exiv2-sigma-d10.jpg",
    "exiv2-sony-dsc-w7.jpg",
    "exiv2-bug884a.jpg",
    "exiv2-bug884c.jpg",
    "exiv2-bug937.jpg",
    "exiv2-bug1062.jpg",
    "exiv2-bug922.png",
    "DSC_3079.jpg",
    "FurnaceCreekInn.jpg",
    "FurnaceCreekInn2.jpg",
    "FujiTagsDRangeAutoRating1.jpg",
    "IMGP0006-min.jpg",
    "imagemagick.png",
    "Reagan.tiff",
];

/// The four exiv2 rows whose tag holds a binary record: exiv2 writes the record's bytes in decimal,
/// gamut the DC-010 Annex A structure (see the `exif_xmp` module docs).
const RECORDS: &[&str] = &[
    "OECF",
    "SpatialFrequencyResponse",
    "CFAPattern",
    "DeviceSettingDescription",
];

/// The two GPS text rows, whose text exiv2 writes after its character code's name
/// (`charset=Ascii HYBRID-FIX`) and gamut writes alone (DC-010 §8.3).
const CODED: &[&str] = &["GPSProcessingMethod", "GPSAreaInformation"];

const TIFF: &str = "http://ns.adobe.com/tiff/1.0/";
const EXIF: &str = "http://ns.adobe.com/exif/1.0/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const EXIF_EX: &str = "http://cipa.jp/exif/1.0/";

/// The XMP namespaces the mapping writes.
const NAMESPACES: &[&str] = &[
    TIFF,
    EXIF,
    XMP,
    "http://purl.org/dc/elements/1.1/",
    PHOTOSHOP,
    EXIF_EX,
];

/// A property: (namespace URI, name).
type Prop = (&'static str, &'static str);

/// The CIPA DC-010 properties beyond exiv2's table that carry a tag one of exiv2's rows also
/// maps, each beside that row's property: gamut writes both, with the same value (for
/// `exifEX:PhotographicSensitivity`, the first entry of `exif:ISOSpeedRatings`, DC-010 §4).
const TWINS: &[(Prop, Prop)] = &[
    ((XMP, "CreatorTool"), (TIFF, "Software")),
    ((EXIF, "DateTimeOriginal"), (PHOTOSHOP, "DateCreated")),
    ((EXIF, "DateTimeDigitized"), (XMP, "CreateDate")),
    (
        (EXIF_EX, "PhotographicSensitivity"),
        (EXIF, "ISOSpeedRatings"),
    ),
    ((EXIF_EX, "LightSource"), (EXIF, "LightSource")),
    ((EXIF_EX, "ImageUniqueID"), (EXIF, "ImageUniqueID")),
    ((EXIF_EX, "GPSAltitudeRef"), (EXIF, "GPSAltitudeRef")),
];

/// Whether a property is one of the DC-010 rows beyond exiv2's table: every `exifEX:` property,
/// the [`TWINS`] gamut adds beside exiv2's, and `exif:GPSHPositioningError`. exiv2 neither writes
/// nor reads these; `tests/exif_xmp_dc010.rs` pins their DC-010 forms.
fn beyond_exiv2(namespace: &str, name: &str) -> bool {
    namespace == EXIF_EX
        || (namespace, name) == (EXIF, "GPSHPositioningError")
        || TWINS.iter().any(|&(ours, _)| ours == (namespace, name))
}

/// Reads a corpus file from exiv2's test data.
fn read(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/exiv2/test/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The file's EXIF as exiv2 reads it (a bare TIFF stream).
fn exif_of(name: &str) -> Vec<u8> {
    exiv2_oracle::image_exif(&read(name))
        .unwrap()
        .unwrap_or_else(|| panic!("{name} carries no EXIF"))
}

/// Whether a property is one the comparison covers: in a mapped namespace.
fn covered(prop: &XmpProperty) -> bool {
    NAMESPACES.contains(&prop.namespace.as_str())
}

/// The record a structure-valued `exif:` property maps back to, in the stream's byte order.
fn record_of(prop: &XmpProperty, order: ByteOrder) -> Option<Vec<u8>> {
    let tag = ExifTag::ALL.iter().find(|t| t.name() == prop.name)?;
    let mut xmp = XmpMeta::new();
    xmp.set(prop.clone());
    let mut exif = Exif::new(order);
    xmp_to_exif(&xmp, &mut exif, ExifConflictPolicy::XmpWins);
    match exif.get_tag(*tag)? {
        Value::Undefined(bytes) => Some(bytes.clone()),
        _ => None,
    }
}

/// exiv2's form of a record: its bytes in decimal.
fn flat_record(prop: &XmpProperty) -> Option<Vec<u8>> {
    prop.text()?
        .split_whitespace()
        .map(|t| t.parse().ok())
        .collect()
}

/// A `CFAPattern` record with its two `SHORT` dimensions byte-swapped.
fn swap_dimensions(record: &[u8]) -> Vec<u8> {
    let mut out = record.to_vec();
    out[..4].copy_from_slice(&[record[1], record[0], record[3], record[2]]);
    out
}

/// The numeric ordered arrays, whose exiv2 form is one space-separated entry.
fn numeric_seq(prop: &XmpProperty) -> bool {
    prop.namespace != "http://purl.org/dc/elements/1.1/"
        && matches!(prop.value, XmpValue::Array(XmpArray::Seq(_)))
}

/// exiv2's property with each numeric array entry split into one entry per value.
fn split_entries(mut prop: XmpProperty) -> XmpProperty {
    if numeric_seq(&prop)
        && let XmpValue::Array(XmpArray::Seq(items)) = &prop.value
    {
        let split = items
            .iter()
            .filter_map(XmpItem::text)
            .flat_map(str::split_whitespace)
            .map(XmpItem::simple)
            .collect();
        prop.value = XmpValue::Array(XmpArray::Seq(split));
    }
    prop
}

/// The covered properties of a graph, keyed by (namespace, name).
fn covered_props(xmp: XmpMeta) -> BTreeMap<(String, String), XmpProperty> {
    xmp.properties
        .into_iter()
        .filter(covered)
        .map(|p| ((p.namespace.clone(), p.name.clone()), p))
        .collect()
}

/// Runs both converters over one TIFF stream and compares the XMP they write; returns how many
/// properties were compared, and how many of them were [`RECORDS`] or [`CODED`] rows.
fn compare_exif_to_xmp(label: &str, tiff: &[u8]) -> (usize, usize) {
    let packet = exiv2_oracle::copy_exif_to_xmp(tiff).unwrap();
    let theirs = XmpMeta::parse(&packet).unwrap();
    let mut theirs: BTreeMap<_, _> = covered_props(theirs)
        .into_iter()
        .map(|(k, p)| (k, split_entries(p)))
        .collect();

    let source = Exif::parse(tiff).unwrap();
    let mut ours = XmpMeta::new();
    exif_to_xmp(&source, &mut ours, ExifConflictPolicy::ExifWins);
    let mut ours = covered_props(ours);
    assert!(
        theirs.keys().all(|(ns, name)| !beyond_exiv2(ns, name)),
        "{label}: exiv2 wrote a DC-010 property beyond its table"
    );
    for &((ns, prop), (twin_ns, twin)) in TWINS {
        let Some(ours) = ours.remove(&(ns.to_owned(), prop.to_owned())) else {
            continue;
        };
        let theirs = &theirs[&(twin_ns.to_owned(), twin.to_owned())].value;
        let theirs = match theirs {
            XmpValue::Array(XmpArray::Seq(items)) => {
                XmpValue::Simple(items.first().and_then(XmpItem::text).unwrap().to_owned())
            }
            other => other.clone(),
        };
        assert_eq!(ours.value, theirs, "{label}: {prop} beside {twin}");
    }
    ours.retain(|(ns, prop), _| !beyond_exiv2(ns, prop));

    // The records: gamut's structure must carry exactly the bytes exiv2 lists — save that
    // `CFAPattern` dimensions a camera wrote in the opposite byte order come back in the
    // stream's (see the `exif_xmp` module docs).
    let mut reached = 0;
    for name in RECORDS {
        let key = (EXIF.to_owned(), (*name).to_owned());
        let (Some(o), Some(t)) = (ours.get(&key), theirs.get(&key)) else {
            continue;
        };
        let ours_record = record_of(o, source.byte_order()).unwrap();
        let theirs_record = flat_record(t).unwrap();
        assert!(
            ours_record == theirs_record
                || (*name == "CFAPattern" && swap_dimensions(&ours_record) == theirs_record),
            "{label}: {name}: ours {o:?} is {ours_record:?}, exiv2 lists {theirs_record:?}"
        );
        theirs.insert(key, o.clone());
        reached += 1;
    }
    // The GPS text: exiv2's text after its `charset=Name ` prefix.
    for name in CODED {
        let key = (EXIF.to_owned(), (*name).to_owned());
        if let Some(t) = theirs.get_mut(&key)
            && let XmpValue::Simple(text) = &mut t.value
            && let Some((_, rest)) = text
                .strip_prefix("charset=")
                .and_then(|r| r.split_once(' '))
        {
            *text = rest.to_owned();
            reached += 1;
        }
    }

    assert_eq!(
        ours.keys().collect::<Vec<_>>(),
        theirs.keys().collect::<Vec<_>>(),
        "{label}: the mapped property sets differ"
    );
    for (key, prop) in &ours {
        assert_eq!(prop.value, theirs[key].value, "{label}: {key:?}");
    }
    (ours.len(), reached)
}

#[test]
fn exif_to_xmp_matches_exiv2_copy_exif_to_xmp_over_the_corpus() {
    let (mut compared, mut reached) = (0, 0);
    for name in CORPUS {
        let (c, r) = compare_exif_to_xmp(name, &exif_of(name));
        compared += c;
        reached += r;
    }
    assert!(compared > 500, "only {compared} properties compared");
    assert!(
        reached > 0,
        "no corpus file reached a record or GPS text row"
    );
}

/// The tags of the three directories the mapping writes, keyed by (directory, tag).
fn tags(exif: &Exif) -> BTreeMap<(u8, u16), Value> {
    let dirs = [
        (0, Some(exif.image())),
        (1, exif.exif_ifd()),
        (2, exif.gps_ifd()),
    ];
    dirs.into_iter()
        .filter_map(|(i, ifd)| ifd.map(|ifd: &Ifd| (i, ifd)))
        .flat_map(|(i, ifd)| {
            ifd.fields()
                .iter()
                .map(move |f| ((i, f.tag), f.value.clone()))
        })
        .collect()
}

/// The directory a [`tags`] key names.
fn kind(dir: u8) -> IfdKind {
    [IfdKind::Image, IfdKind::Exif, IfdKind::Gps][usize::from(dir)]
}

/// Equal values, or — where DC-008 lets the tag be `SHORT` or `LONG` — equal numbers.
fn same_value(dir: u8, tag: u16, ours: &Value, theirs: &Value) -> bool {
    let either = ExifTag::from_id(kind(dir), tag).is_some_and(|t| {
        t.field_types().contains(&FieldType::Short) && t.field_types().contains(&FieldType::Long)
    });
    match (ours, theirs) {
        (Value::Short(a), Value::Long(b)) if either => {
            a.iter().map(|&x| u32::from(x)).eq(b.iter().copied())
        }
        // Non-ASCII text: gamut writes Exif 3.0's `UTF8` type where the tag allows it, exiv2
        // writes the same UTF-8 bytes under `ASCII`.
        (Value::Utf8(a), Value::Ascii(b)) => a == b,
        // `SubSecTime*` from a fraction with leading zeros: exiv2 writes the nanosecond count as
        // a bare integer (`.06` → `60000000`, which reads back as .6 s); gamut keeps the zeros
        // (`060000000`).
        (Value::Ascii(a), Value::Ascii(b)) if dir == 1 && (0x9290..=0x9292).contains(&tag) => {
            a.trim_start_matches('0') == b
        }
        // GPS text with no `charset=` name (what exiv2 writes for the undefined code): gamut
        // writes the `ASCII` code DC-008 Table 9 gives ASCII text, exiv2 the undefined one.
        (Value::Undefined(a), Value::Undefined(b)) if dir == 2 && (0x1B..=0x1C).contains(&tag) => {
            a == b || (a.starts_with(b"ASCII\0\0\0") && b.starts_with(&[0; 8]) && a[8..] == b[8..])
        }
        _ => ours == theirs,
    }
}

/// A [`tags`] key: (directory, tag).
type Key = (u8, u16);

/// The date rows exiv2 has: (namespace, property) → the date tag, its `SubSecTime*` tag and its
/// `OffsetTime*` tag.
const DATES: &[(&str, &str, [Key; 3])] = &[
    (XMP, "ModifyDate", [(0, 0x0132), (1, 0x9290), (1, 0x9010)]),
    (
        PHOTOSHOP,
        "DateCreated",
        [(1, 0x9003), (1, 0x9291), (1, 0x9011)],
    ),
    (XMP, "CreateDate", [(1, 0x9004), (1, 0x9292), (1, 0x9012)]),
];

/// The tag a `tiff:`/`exif:` property maps to: the tag of the same name (`exif:ISOSpeedRatings`
/// is `PhotographicSensitivity`, the tag's Exif 2.3 name).
fn tag_of(prop: &XmpProperty) -> Option<(u8, u16)> {
    if !matches!(
        prop.namespace.as_str(),
        "http://ns.adobe.com/tiff/1.0/" | "http://ns.adobe.com/exif/1.0/"
    ) {
        return None;
    }
    let name = match prop.name.as_str() {
        "ISOSpeedRatings" => "PhotographicSensitivity",
        name => name,
    };
    let tag = ExifTag::ALL.iter().find(|t| t.name() == name)?;
    let dir = match tag.ifd() {
        IfdKind::Exif => 1,
        IfdKind::Gps => 2,
        _ => 0,
    };
    Some((dir, tag.tag_id()))
}

/// Whether an XMP date names a zone (`Z` or `±hh:mm` after the time).
fn has_zone(date: &str) -> bool {
    date.split_once('T')
        .is_some_and(|(_, time)| time.contains(['Z', '+', '-']))
}

/// Runs both converters over one packet and compares the EXIF they write.
///
/// A date property that names a zone is left out on both sides: exiv2 moves it into the zone of
/// the machine running it (`SXMPUtils::ConvertToLocalTime`), so its answer is not a property of
/// the input, while gamut keeps the wall-clock time the value states and writes the zone to the
/// date's `OffsetTime*` tag, which exiv2 never writes (see the module docs of `exif_xmp`); that
/// module's own tests pin both.
fn compare_xmp_to_exif(label: &str, packet: &[u8]) -> usize {
    let full = XmpMeta::parse(packet).unwrap();
    // exiv2 encodes an EXIF set with no tag as no bytes at all.
    let stream = exiv2_oracle::copy_xmp_to_exif(packet).unwrap();
    let mut theirs = if stream.is_empty() {
        BTreeMap::new()
    } else {
        tags(&Exif::parse(&stream).unwrap())
    };
    // exiv2 reads none of the DC-010 rows beyond its table, so the comparison runs over the
    // packet without them; the full packet must then write every tag the same and only add
    // tags: a DC-010 row fills a tag exiv2's rows leave unwritten and never overrides one.
    let mut xmp = full.clone();
    xmp.properties
        .retain(|p| !beyond_exiv2(&p.namespace, &p.name));
    let mut ours = Exif::new(ByteOrder::LittleEndian);
    xmp_to_exif(&xmp, &mut ours, ExifConflictPolicy::XmpWins);
    let mut ours = tags(&ours);
    let mut with_dc010 = Exif::new(ByteOrder::LittleEndian);
    xmp_to_exif(&full, &mut with_dc010, ExifConflictPolicy::XmpWins);
    let with_dc010 = tags(&with_dc010);
    for (key, value) in &ours {
        assert_eq!(with_dc010.get(key), Some(value), "{label}: {key:?}");
    }
    // exiv2's `ExifParser::encode` drops IFD0 `PhotometricInterpretation` from every stream it
    // writes (its `filteredIfd0Tags`), so the oracle cannot report that tag.
    ours.remove(&(0, 0x0106));
    // A multi-entry array (DC-010's form) reaches exiv2's numeric parser as `8, 8, 8`, which
    // stops at the first comma: exiv2 writes nothing. gamut reads one value per entry, which the
    // `exif_xmp` module's tests pin. `ComponentsConfiguration` is the exception on exiv2's side:
    // its row joins the entries with spaces, so it stays compared.
    for prop in &xmp.properties {
        if let XmpValue::Array(XmpArray::Seq(items)) = &prop.value
            && items.len() > 1
            && prop.name != "ComponentsConfiguration"
            && let Some(key) = tag_of(prop)
        {
            assert_eq!(theirs.get(&key), None, "{label}: exiv2 read {}", prop.name);
            ours.remove(&key);
        }
    }
    for (ns, name, keys) in DATES {
        if xmp.get_text(ns, name).is_some_and(has_zone) {
            for key in keys {
                theirs.remove(key);
                ours.remove(key);
            }
        }
    }
    assert_eq!(
        ours.keys().collect::<Vec<_>>(),
        theirs.keys().collect::<Vec<_>>(),
        "{label}: the written tag sets differ"
    );
    for (&(dir, tag), value) in &ours {
        assert!(
            same_value(dir, tag, value, &theirs[&(dir, tag)]),
            "{label}: tag {tag:#06x} in {:?}: ours {value:?}, exiv2 {:?}",
            kind(dir),
            theirs[&(dir, tag)]
        );
    }
    ours.len()
}

#[test]
fn xmp_to_exif_matches_exiv2_copy_xmp_to_exif_over_exiv2s_own_xmp() {
    // exiv2's XMP for every corpus file: the full mapped vocabulary, in exiv2's value forms.
    let mut compared = 0;
    for name in CORPUS {
        let packet = exiv2_oracle::copy_exif_to_xmp(&exif_of(name)).unwrap();
        compared += compare_xmp_to_exif(name, &packet);
    }
    assert!(compared > 500, "only {compared} tags compared");
}

#[test]
fn xmp_to_exif_matches_exiv2_copy_xmp_to_exif_over_the_files_own_xmp() {
    // The XMP other software wrote: DC-010's one-entry-per-value arrays, language alternatives
    // in several languages, dates with zones.
    let mut compared = 0;
    for name in CORPUS {
        if let Some(packet) = exiv2_oracle::image_xmp_packet(&read(name)).unwrap() {
            compared += compare_xmp_to_exif(name, &packet);
        }
    }
    assert!(compared > 0, "no file's own XMP mapped to a tag");
}

/// UCS-2 text in `order`.
fn ucs2(text: &str, order: ByteOrder) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|unit| match order {
            ByteOrder::LittleEndian => unit.to_le_bytes(),
            ByteOrder::BigEndian => unit.to_be_bytes(),
        })
        .collect()
}

/// A stream holding every [`RECORDS`] and [`CODED`] row, laid out as DC-008 gives them (no
/// corpus file carries `OECF`, `SpatialFrequencyResponse` or `DeviceSettingDescription`).
fn records_stream(order: ByteOrder) -> Vec<u8> {
    let short = |v: u16| match order {
        ByteOrder::LittleEndian => v.to_le_bytes(),
        ByteOrder::BigEndian => v.to_be_bytes(),
    };
    let long = |v: u32| match order {
        ByteOrder::LittleEndian => v.to_le_bytes(),
        ByteOrder::BigEndian => v.to_be_bytes(),
    };
    let table = |names: &[&str], rows: u16, values: &[(u32, u32)]| {
        let mut out = [short(u16::try_from(names.len()).unwrap()), short(rows)].concat();
        for name in names {
            out.extend_from_slice(name.as_bytes());
            out.push(0);
        }
        for &(n, d) in values {
            out.extend_from_slice(&long(n));
            out.extend_from_slice(&long(d));
        }
        out
    };
    let mut exif = Exif::new(order);
    let minus_three = (-3i32).cast_unsigned();
    let oecf = table(
        &["log exposure", "R", "G"],
        2,
        &[
            (minus_three, 1),
            (102, 10),
            (124, 10),
            (minus_three, 2),
            (481, 10),
            (475, 10),
        ],
    );
    exif.set_tag(ExifTag::Oecf, Value::Undefined(oecf));
    let sfr = table(&["lw/ph", "width"], 2, &[(1, 10), (1, 1), (2, 10), (9, 10)]);
    exif.set_tag(ExifTag::SpatialFrequencyResponse, Value::Undefined(sfr));
    let cfa = [short(2), short(2)]
        .concat()
        .into_iter()
        .chain([1, 0, 2, 1]);
    exif.set_tag(ExifTag::CfaPattern, Value::Undefined(cfa.collect()));
    let mut settings = [short(2), short(1)].concat();
    for setting in ["Mode: P", "Café"] {
        settings.extend(ucs2(setting, order));
        settings.extend([0, 0]);
    }
    exif.set_tag(
        ExifTag::DeviceSettingDescription,
        Value::Undefined(settings),
    );
    exif.set_tag(
        ExifTag::GpsProcessingMethod,
        Value::Undefined(b"ASCII\0\0\0HYBRID-FIX".to_vec()),
    );
    // No `UNICODE` text: the vendored exiv2 is built without iconv, so its `copyExifToXmp`
    // fails on one; the `exif_xmp` module's tests pin that code.
    let area = match order {
        ByteOrder::LittleEndian => b"JIS\0\0\0\0\0Tokyo".to_vec(),
        ByteOrder::BigEndian => [&[0; 8][..], b"Surrey, England"].concat(),
    };
    exif.set_tag(ExifTag::GpsAreaInformation, Value::Undefined(area));
    ExifWriter::new().with_marker(false).write(&exif).unwrap()
}

#[test]
fn the_record_and_gps_text_rows_match_exiv2_in_either_byte_order() {
    for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
        let label = format!("{order:?} records");
        let tiff = records_stream(order);
        let (_, reached) = compare_exif_to_xmp(&label, &tiff);
        // Four records and the `charset=`-named text; the undefined-code text has no prefix.
        let named = if order == ByteOrder::LittleEndian {
            2
        } else {
            1
        };
        assert_eq!(reached, RECORDS.len() + named, "{label}");
        let packet = exiv2_oracle::copy_exif_to_xmp(&tiff).unwrap();
        assert_eq!(compare_xmp_to_exif(&label, &packet), 6, "{label}");
    }
}
