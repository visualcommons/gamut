//! CIPA DC-010-2026's forms for the EXIF ↔ XMP rows exiv2's table does not have (issue #1249).
//!
//! exiv2 — the oracle of `tests/oracle.rs` — maps none of these, so each row's DC-010 form is
//! pinned here instead: the exact XMP value [`exif_to_xmp`] writes, and the EXIF value
//! [`xmp_to_exif`] reads back from it.

use gamut_metadata::exif::{ByteOrder, Exif, ExifTag, IfdKind, Value};
use gamut_metadata::xmp::{WellKnownNs, XmpArray, XmpItem, XmpMeta, XmpValue};
use gamut_metadata::{ExifConflictPolicy, exif_to_xmp, xmp_to_exif};

const EXIF_EX: WellKnownNs = WellKnownNs::ExifEx;

fn exif() -> Exif {
    Exif::new(ByteOrder::LittleEndian)
}

fn ascii(text: &str) -> Value {
    Value::Ascii(text.to_owned())
}

fn simple(text: &str) -> XmpValue {
    XmpValue::Simple(text.to_owned())
}

fn seq(items: &[&str]) -> XmpValue {
    XmpValue::Array(XmpArray::Seq(
        items.iter().map(|&t| XmpItem::simple(t)).collect(),
    ))
}

/// The XMP `tag` = `value` maps to, at (`ns`, `name`).
fn to_xmp(tag: ExifTag, value: Value, ns: WellKnownNs, name: &str) -> Option<XmpValue> {
    let mut source = exif();
    source.set_tag(tag, value);
    let mut xmp = XmpMeta::new();
    exif_to_xmp(&source, &mut xmp, ExifConflictPolicy::ExifWins);
    xmp.get(ns.uri(), name).map(|p| p.value.clone())
}

/// The value of `tag` that `xmp` maps back to.
fn back(xmp: &XmpMeta, tag: ExifTag) -> Option<Value> {
    let mut target = exif();
    xmp_to_exif(xmp, &mut target, ExifConflictPolicy::XmpWins);
    target.get_tag(tag).cloned()
}

#[test]
fn each_exif_ex_row_writes_dc010s_form_and_reads_it_back() {
    let rational = |n, d| Value::Rational(vec![(n, d)]);
    let cases = [
        (ExifTag::Gamma, rational(22, 10), "Gamma", simple("22/10")),
        (
            ExifTag::PhotographicSensitivity,
            Value::Short(vec![200]),
            "PhotographicSensitivity",
            simple("200"),
        ),
        (
            ExifTag::SensitivityType,
            Value::Short(vec![2]),
            "SensitivityType",
            simple("2"),
        ),
        (
            ExifTag::StandardOutputSensitivity,
            Value::Long(vec![100]),
            "StandardOutputSensitivity",
            simple("100"),
        ),
        (
            ExifTag::RecommendedExposureIndex,
            Value::Long(vec![160]),
            "RecommendedExposureIndex",
            simple("160"),
        ),
        (
            ExifTag::IsoSpeed,
            Value::Long(vec![70_000]),
            "ISOSpeed",
            simple("70000"),
        ),
        (
            ExifTag::IsoSpeedLatitudeYyy,
            Value::Long(vec![1]),
            "ISOSpeedLatitudeyyy",
            simple("1"),
        ),
        (
            ExifTag::IsoSpeedLatitudeZzz,
            Value::Long(vec![2]),
            "ISOSpeedLatitudezzz",
            simple("2"),
        ),
        (
            ExifTag::LightSource,
            Value::Short(vec![25]),
            "LightSource",
            simple("25"),
        ),
        (
            ExifTag::CompositeImage,
            Value::Short(vec![3]),
            "CompositeImage",
            simple("3"),
        ),
        (
            ExifTag::SourceImageNumberOfCompositeImage,
            Value::Short(vec![8, 6]),
            "SourceImageNumberOfCompositeImage",
            seq(&["8", "6"]),
        ),
        (
            ExifTag::Temperature,
            Value::SRational(vec![(-55, 10)]),
            "Temperature",
            simple("-55/10"),
        ),
        (
            ExifTag::Humidity,
            rational(40, 1),
            "Humidity",
            simple("40/1"),
        ),
        (
            ExifTag::Pressure,
            rational(10_132, 10),
            "Pressure",
            simple("10132/10"),
        ),
        (
            ExifTag::WaterDepth,
            Value::SRational(vec![(-3, 1)]),
            "WaterDepth",
            simple("-3/1"),
        ),
        (
            ExifTag::Acceleration,
            rational(9, 1),
            "Acceleration",
            simple("9/1"),
        ),
        (
            ExifTag::CameraElevationAngle,
            Value::SRational(vec![(-45, 1)]),
            "CameraElevationAngle",
            simple("-45/1"),
        ),
        (
            ExifTag::ImageUniqueId,
            ascii("0123456789abcdef0123456789abcdef"),
            "ImageUniqueID",
            simple("0123456789abcdef0123456789abcdef"),
        ),
        (
            ExifTag::CameraOwnerName,
            ascii("Owner"),
            "CameraOwnerName",
            simple("Owner"),
        ),
        (
            ExifTag::BodySerialNumber,
            ascii("123"),
            "BodySerialNumber",
            simple("123"),
        ),
        (
            ExifTag::LensSpecification,
            Value::Rational(vec![(24, 1), (70, 1), (28, 10), (28, 10)]),
            "LensSpecification",
            seq(&["24/1", "70/1", "28/10", "28/10"]),
        ),
        (
            ExifTag::LensMake,
            ascii("Lens Co"),
            "LensMake",
            simple("Lens Co"),
        ),
        (
            ExifTag::LensModel,
            ascii("24-70mm"),
            "LensModel",
            simple("24-70mm"),
        ),
        (
            ExifTag::LensSerialNumber,
            ascii("L1"),
            "LensSerialNumber",
            simple("L1"),
        ),
        (
            ExifTag::ImageTitle,
            ascii("Title"),
            "ImageTitle",
            simple("Title"),
        ),
        (
            ExifTag::Photographer,
            Value::Utf8("Zoë".into()),
            "Photographer",
            simple("Zoë"),
        ),
        (
            ExifTag::ImageEditor,
            ascii("Ed"),
            "ImageEditor",
            simple("Ed"),
        ),
        (
            ExifTag::CameraFirmware,
            ascii("1.0"),
            "CameraFirmware",
            simple("1.0"),
        ),
        (
            ExifTag::RawDevelopingSoftware,
            ascii("raw 2"),
            "RAWDevelopingSoftware",
            simple("raw 2"),
        ),
        (
            ExifTag::ImageEditingSoftware,
            ascii("edit 3"),
            "ImageEditingSoftware",
            simple("edit 3"),
        ),
        (
            ExifTag::MetadataEditingSoftware,
            ascii("meta 4"),
            "MetadataEditingSoftware",
            simple("meta 4"),
        ),
        (
            ExifTag::GpsAltitudeRef,
            Value::Byte(vec![2]),
            "GPSAltitudeRef",
            simple("2"),
        ),
        (
            ExifTag::InteroperabilityIndex,
            ascii("R98"),
            "InteroperabilityIndex",
            simple("R98"),
        ),
    ];
    for (tag, value, name, form) in cases {
        let xmp_value = to_xmp(tag, value.clone(), EXIF_EX, name);
        assert_eq!(xmp_value.as_ref(), Some(&form), "{name}");
        let mut xmp = XmpMeta::new();
        xmp.set(gamut_metadata::xmp::XmpProperty::new(
            EXIF_EX.uri(),
            name,
            form,
        ));
        assert_eq!(back(&xmp, tag), Some(value), "{name}");
    }
}

#[test]
fn source_exposure_times_map_to_dc010s_exif_ex_structure() {
    // Figure 25 of DC-008, little-endian: seven summary times, one sequence of two images.
    let mut record = Vec::new();
    for (n, d) in [(3u32, 1u32), (2, 1), (2, 1), (1, 1), (1, 1), (1, 1), (1, 1)] {
        record.extend(n.to_le_bytes());
        record.extend(d.to_le_bytes());
    }
    record.extend([1, 0, 2, 0]);
    for (n, d) in [(1u32, 1u32), (1, 1)] {
        record.extend(n.to_le_bytes());
        record.extend(d.to_le_bytes());
    }
    let value = Value::Undefined(record);
    let name = "SourceExposureTimesOfCompositeImage";
    let tag = ExifTag::SourceExposureTimesOfCompositeImage;
    let Some(XmpValue::Structured(fields)) = to_xmp(tag, value.clone(), EXIF_EX, name) else {
        panic!("no structure");
    };
    let field = |name: &str| {
        fields
            .iter()
            .find(|f| f.namespace == EXIF_EX.uri() && f.name == name)
            .map(|f| f.value.clone())
    };
    assert_eq!(field("TotalExposurePeriod"), Some(simple("3/1")));
    assert_eq!(field("NumberOfSequences"), Some(simple("1")));
    assert_eq!(field("NumberOfImagesInSequences"), Some(simple("2")));
    assert_eq!(field("Values"), Some(seq(&["1/1", "1/1"])));
    let mut xmp = XmpMeta::new();
    xmp.set(gamut_metadata::xmp::XmpProperty::new(
        EXIF_EX.uri(),
        name,
        XmpValue::Structured(fields),
    ));
    assert_eq!(back(&xmp, tag), Some(value));
}

#[test]
fn gps_h_positioning_error_maps_to_the_exif_namespace() {
    let ns = WellKnownNs::Exif;
    let error = Value::Rational(vec![(5, 2)]);
    assert_eq!(
        to_xmp(
            ExifTag::GpsHPositioningError,
            error.clone(),
            ns,
            "GPSHPositioningError"
        ),
        Some(simple("5/2"))
    );
    let mut xmp = XmpMeta::new();
    xmp.set_text(ns.uri(), "GPSHPositioningError", "5/2");
    assert_eq!(back(&xmp, ExifTag::GpsHPositioningError), Some(error));
}

#[test]
fn interoperability_index_reads_back_into_the_interop_directory() {
    let mut xmp = XmpMeta::new();
    xmp.set_text(EXIF_EX.uri(), "InteroperabilityIndex", "THM");
    let mut target = exif();
    xmp_to_exif(&xmp, &mut target, ExifConflictPolicy::XmpWins);
    assert_eq!(target.get(IfdKind::Interop, 0x0001), Some(&ascii("THM")));
}

#[test]
fn exif_to_xmp_writes_the_mwg_and_the_dc010_targets_alike() {
    let mut source = exif();
    source.set_tag(ExifTag::Software, ascii("gamut 1.0"));
    source.set_tag(ExifTag::DateTimeOriginal, ascii("2024:05:06 07:08:09"));
    source.set_tag(ExifTag::SubSecTimeOriginal, ascii("5"));
    source.set_tag(ExifTag::DateTimeDigitized, ascii("2024:05:06 07:08:10"));
    source.set_tag(ExifTag::PhotographicSensitivity, Value::Short(vec![64]));
    let mut xmp = XmpMeta::new();
    exif_to_xmp(&source, &mut xmp, ExifConflictPolicy::ExifWins);
    let text = |ns: WellKnownNs, name| xmp.get_text(ns.uri(), name);
    assert_eq!(text(WellKnownNs::Tiff, "Software"), Some("gamut 1.0"));
    assert_eq!(text(WellKnownNs::Xmp, "CreatorTool"), Some("gamut 1.0"));
    for (ns, name) in [
        (WellKnownNs::Photoshop, "DateCreated"),
        (WellKnownNs::Exif, "DateTimeOriginal"),
    ] {
        assert_eq!(text(ns, name), Some("2024-05-06T07:08:09.5"), "{name}");
    }
    for (ns, name) in [
        (WellKnownNs::Xmp, "CreateDate"),
        (WellKnownNs::Exif, "DateTimeDigitized"),
    ] {
        assert_eq!(text(ns, name), Some("2024-05-06T07:08:10"), "{name}");
    }
    // The obsolete array beside the simple value DC-010 §4 gives the tag's first value.
    assert_eq!(
        xmp.get(WellKnownNs::Exif.uri(), "ISOSpeedRatings")
            .map(|p| &p.value),
        Some(&seq(&["64"]))
    );
}

#[test]
fn xmp_to_exif_reads_the_mwg_target_first_and_dc010s_where_it_is_missing() {
    let photoshop = WellKnownNs::Photoshop.uri();
    let exif_ns = WellKnownNs::Exif.uri();
    let mut xmp = XmpMeta::new();
    xmp.set_text(exif_ns, "DateTimeOriginal", "2001-02-03T04:05:06");
    let original = |xmp: &XmpMeta| back(xmp, ExifTag::DateTimeOriginal);
    assert_eq!(original(&xmp), Some(ascii("2001:02:03 04:05:06")));

    xmp.set_text(photoshop, "DateCreated", "2024-05-06T07:08:09");
    assert_eq!(original(&xmp), Some(ascii("2024:05:06 07:08:09")));

    // An MWG value that does not convert leaves the tag to DC-010's.
    xmp.set_text(photoshop, "DateCreated", "not a date");
    assert_eq!(original(&xmp), Some(ascii("2001:02:03 04:05:06")));

    let mut software = XmpMeta::new();
    software.set_text(WellKnownNs::Xmp.uri(), "CreatorTool", "dc010");
    assert_eq!(back(&software, ExifTag::Software), Some(ascii("dc010")));
    software.set_text(WellKnownNs::Tiff.uri(), "Software", "mwg");
    assert_eq!(back(&software, ExifTag::Software), Some(ascii("mwg")));
}

#[test]
fn exif_wins_keeps_a_tag_either_of_its_properties_would_overwrite() {
    let mut xmp = XmpMeta::new();
    xmp.set_text(WellKnownNs::Xmp.uri(), "CreatorTool", "xmp");
    let mut target = exif();
    target.set_tag(ExifTag::Software, ascii("exif"));
    xmp_to_exif(&xmp, &mut target, ExifConflictPolicy::ExifWins);
    assert_eq!(target.get_tag(ExifTag::Software), Some(&ascii("exif")));
}

#[test]
fn offset_time_travels_as_the_zone_designator_of_every_date() {
    let mut source = exif();
    source.set_tag(ExifTag::DateTime, ascii("2024:05:06 07:08:09"));
    source.set_tag(ExifTag::OffsetTime, ascii("+09:00"));
    source.set_tag(ExifTag::DateTimeOriginal, ascii("2024:05:06 07:08:10"));
    source.set_tag(ExifTag::OffsetTimeOriginal, ascii("-04:00"));
    source.set_tag(ExifTag::DateTimeDigitized, ascii("2024:05:06 07:08:11"));
    source.set_tag(ExifTag::OffsetTimeDigitized, ascii("+05:30"));
    let mut xmp = XmpMeta::new();
    exif_to_xmp(&source, &mut xmp, ExifConflictPolicy::ExifWins);
    let text = |ns: WellKnownNs, name| xmp.get_text(ns.uri(), name);
    assert_eq!(
        text(WellKnownNs::Xmp, "ModifyDate"),
        Some("2024-05-06T07:08:09+09:00")
    );
    for (ns, name) in [
        (WellKnownNs::Photoshop, "DateCreated"),
        (WellKnownNs::Exif, "DateTimeOriginal"),
    ] {
        assert_eq!(text(ns, name), Some("2024-05-06T07:08:10-04:00"), "{name}");
    }
    for (ns, name) in [
        (WellKnownNs::Xmp, "CreateDate"),
        (WellKnownNs::Exif, "DateTimeDigitized"),
    ] {
        assert_eq!(text(ns, name), Some("2024-05-06T07:08:11+05:30"), "{name}");
    }

    let mut target = exif();
    xmp_to_exif(&xmp, &mut target, ExifConflictPolicy::XmpWins);
    for tag in [
        ExifTag::DateTime,
        ExifTag::OffsetTime,
        ExifTag::DateTimeOriginal,
        ExifTag::OffsetTimeOriginal,
        ExifTag::DateTimeDigitized,
        ExifTag::OffsetTimeDigitized,
    ] {
        assert_eq!(target.get_tag(tag), source.get_tag(tag), "{tag:?}");
    }
}
