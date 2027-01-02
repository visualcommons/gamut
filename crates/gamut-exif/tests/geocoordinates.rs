//! The `geocoordinates` bridge: each GPS tag reaches the field of the converted value it belongs to.
//!
//! What a value *means* once it arrives (units, ranges, datum spellings) is geocoordinates' own
//! contract. What is pinned here is the hand-over, tag by tag, and that both crates read the
//! altitude's surface by the same Exif edition.
#![cfg(feature = "geocoordinates")]

use std::time::{Duration, SystemTime};

use gamut_exif::{
    AltitudeRef, ByteOrder, Exif, ExifTag, GpsAltitude, GpsInfo, LatitudeRef, LongitudeRef,
    Rational, Value,
};
use geocoordinates::china::Wgs84;
use geocoordinates::exif::{
    AuxiliaryTag, AuxiliaryTagPolicy, CaptureGeo, ExifGps, ExifOptions, NorthBearing,
    NorthReference,
};
use geocoordinates::fix::{AccuracyKind, Fix};
use geocoordinates::{Coordinate, Crs, Error, Height, Length, ParseErrorKind};

/// 48°51'30" N, 2°21'36" E, written out and parsed back with `tags` added.
fn photo(tags: &[(ExifTag, Value)]) -> Exif {
    let mut exif = Exif::new(ByteOrder::BigEndian);
    exif.set_tag(ExifTag::GpsVersionId, Value::Byte(vec![2, 3, 0, 0]));
    exif.set_tag(ExifTag::GpsLatitudeRef, Value::Ascii("N".into()));
    exif.set_tag(ExifTag::GpsLatitude, dms(48, 51, 30));
    exif.set_tag(ExifTag::GpsLongitudeRef, Value::Ascii("E".into()));
    exif.set_tag(ExifTag::GpsLongitude, dms(2, 21, 36));
    for (tag, value) in tags {
        exif.set_tag(*tag, value.clone());
    }
    Exif::parse(&exif.to_bytes().expect("written")).expect("parsed back")
}

fn dms(degrees: u32, minutes: u32, seconds: u32) -> Value {
    Value::Rational(vec![(degrees, 1), (minutes, 1), (seconds, 1)])
}

fn ratio(num: u32, den: u32) -> Value {
    Value::Rational(vec![(num, den)])
}

fn text(value: &str) -> Value {
    Value::Ascii(value.into())
}

fn capture(tags: &[(ExifTag, Value)]) -> CaptureGeo {
    CaptureGeo::try_from(&photo(tags)).expect("a valid GPS sub-IFD")
}

/// The typed view of [`photo`], 35 m above sea level.
fn info() -> GpsInfo {
    photo(&[(ExifTag::GpsAltitude, ratio(35, 1))])
        .gps()
        .expect("gps")
}

#[test]
fn position_reaches_the_coordinate_with_its_hemispheres() {
    let north_east = capture(&[]).fix.coord;
    assert!((north_east.lat() - 48.858_333_333_333_33).abs() < 1e-12);
    assert!((north_east.lon() - 2.36).abs() < 1e-12);

    let south_west = capture(&[
        (ExifTag::GpsLatitudeRef, text("S")),
        (ExifTag::GpsLongitudeRef, text("W")),
    ])
    .fix
    .coord;
    assert_eq!(south_west.lat(), -north_east.lat());
    assert_eq!(south_west.lon(), -north_east.lon());
}

#[test]
fn height_is_measured_from_the_surface_the_file_means() {
    // Every GPSAltitudeRef code under an Exif 3.0, an older, an unreadable, and a missing
    // ExifVersion. A code the edition reserves leaves the height out and keeps the position; any
    // other is handed over as stored.
    use Height::{Ellipsoidal, Orthometric};
    for (code, exif3, before) in [
        (0, Some(Ellipsoidal(35.5)), Some(Orthometric(35.5))),
        (1, Some(Ellipsoidal(-35.5)), Some(Orthometric(-35.5))),
        (2, Some(Orthometric(35.5)), None),
        (3, Some(Orthometric(-35.5)), None),
    ] {
        for (version, expected) in [
            (Some(b"0300"), exif3),
            (Some(b"0232"), before),
            (Some(b"3.00"), before),
            (None, before),
        ] {
            let mut tags = vec![
                (ExifTag::GpsAltitude, ratio(71, 2)),
                (ExifTag::GpsAltitudeRef, Value::Byte(vec![code])),
            ];
            if let Some(version) = version {
                tags.push((ExifTag::ExifVersion, Value::Undefined(version.to_vec())));
            }
            assert_eq!(
                capture(&tags).fix.coord.height(),
                expected,
                "code {code} under {version:?}"
            );
            assert_eq!(
                ExifGps::from(&photo(&tags)).altitude_ref,
                expected.map(|_| code),
                "code {code} under {version:?}"
            );
        }
    }
}

#[test]
fn the_named_datum_becomes_the_crs() {
    let tokyo = photo(&[(ExifTag::GpsMapDatum, text("TOKYO"))]);
    assert_eq!(Coordinate::try_from(&tokyo).unwrap().crs(), Crs::Tokyo);
    // Named and assumed WGS-84 give the same CRS; the confidence tells them apart.
    let confidence = |fix: Fix| fix.source.expect("a source").confidence.value();
    let named = capture(&[(ExifTag::GpsMapDatum, text("WGS-84"))]).fix;
    let assumed = capture(&[]).fix;
    assert_eq!(named.coord.crs(), Crs::Wgs84);
    assert_eq!(assumed.coord.crs(), Crs::Wgs84);
    assert!(confidence(named) > confidence(assumed));
}

#[test]
fn a_datum_survives_stale_bytes_after_its_nul() {
    // Dropped for the bytes that are not UTF-8, it would leave the position assumed to be WGS-84.
    let datum = Value::NonUtf8Ascii(b"TOKYO\0\xFD\xFF".to_vec());
    let tags = ExifGps::from(&photo(&[(ExifTag::GpsMapDatum, datum)]));
    assert_eq!(tags.map_datum.as_deref(), Some("TOKYO"));
}

#[test]
fn the_positioning_error_becomes_the_accuracy() {
    let accuracy = capture(&[(ExifTag::GpsHPositioningError, ratio(19, 4))])
        .fix
        .accuracy
        .expect("an accuracy");
    assert_eq!(accuracy.kind(), AccuracyKind::Bound);
    assert_eq!(accuracy.horizontal(), Some(Length::from_meters(4.75)));
}

#[test]
fn the_date_and_time_stamps_become_the_timestamp() {
    let fix = capture(&[
        (ExifTag::GpsDateStamp, text("2024:02:29")),
        (
            ExifTag::GpsTimeStamp,
            Value::Rational(vec![(12, 1), (34, 1), (113, 2)]),
        ),
    ])
    .fix;
    // 2024-02-29T12:34:56.5Z
    let expected = SystemTime::UNIX_EPOCH + Duration::from_millis(1_709_210_096_500);
    assert_eq!(fix.timestamp, Some(expected));
}

#[test]
fn image_direction_and_track_keep_their_own_bearing_and_north() {
    let geo = capture(&[
        (ExifTag::GpsImgDirection, ratio(93, 4)),
        (ExifTag::GpsImgDirectionRef, text("M")),
        (ExifTag::GpsTrack, ratio(181, 2)),
        (ExifTag::GpsTrackRef, text("T")),
    ]);
    assert_eq!(
        geo.direction,
        Some(NorthBearing::new(23.25, Some(NorthReference::Magnetic)).unwrap())
    );
    assert_eq!(
        geo.track,
        Some(NorthBearing::new(90.5, Some(NorthReference::True)).unwrap())
    );
}

#[test]
fn speed_and_dop_reach_the_capture() {
    let geo = capture(&[
        (ExifTag::GpsSpeed, ratio(36, 1)),
        (ExifTag::GpsSpeedRef, text("K")),
        (ExifTag::GpsDop, ratio(3, 2)),
    ]);
    let speed = geo.speed_mps.expect("a speed");
    assert!((speed - 10.0).abs() < 1e-12, "{speed}");
    assert_eq!(geo.dop, Some(1.5));
}

#[test]
fn a_file_without_a_position_has_no_fix() {
    let blank = Exif::new(ByteOrder::LittleEndian);
    assert_eq!(ExifGps::from(&blank), ExifGps::default());
    let mut no_longitude = photo(&[]);
    no_longitude
        .gps_ifd_mut()
        .remove(ExifTag::GpsLongitude.tag_id());
    for exif in [blank, no_longitude] {
        assert!(matches!(
            Fix::try_from(&exif),
            Err(Error::Parse {
                kind: ParseErrorKind::NoFix,
                ..
            })
        ));
    }
}

#[test]
fn an_invalid_auxiliary_tag_fails_by_default_and_can_be_dropped() {
    let exif = photo(&[(ExifTag::GpsAltitude, ratio(0, 0))]);
    assert!(matches!(
        CaptureGeo::try_from(&exif),
        Err(Error::InvalidValue {
            field: "altitude",
            ..
        })
    ));

    let options = ExifOptions::default().with_invalid_auxiliary(AuxiliaryTagPolicy::Drop);
    let geo = CaptureGeo::from_exif_with(&ExifGps::from(&exif), options).expect("the position");
    assert_eq!(geo.fix.coord.height(), None);
    assert_eq!(geo.dropped[0].tag, AuxiliaryTag::Altitude);
}

#[test]
fn gps_info_converts_to_the_coordinate_its_file_does() {
    // Both hemispheres of both axes, since the view re-spells the reference letters.
    for (latitude, longitude) in [
        (LatitudeRef::North, LongitudeRef::East),
        (LatitudeRef::South, LongitudeRef::West),
    ] {
        let mut gps = info();
        gps.latitude.as_mut().unwrap().reference = latitude;
        gps.longitude.as_mut().unwrap().reference = longitude;
        let coordinate = Coordinate::try_from(gps).unwrap();
        assert_eq!(Some(coordinate.lat()), gps.latitude_deg());
        assert_eq!(Some(coordinate.lon()), gps.longitude_deg());
        assert_eq!(coordinate.height(), Some(Height::Orthometric(35.0)));
        assert_eq!(coordinate.crs(), Crs::Wgs84);
    }
}

#[test]
fn gps_info_keeps_the_surface_its_altitude_is_measured_from() {
    for (reference, height) in [
        (AltitudeRef::AboveEllipsoid, Height::Ellipsoidal(35.0)),
        (AltitudeRef::BelowEllipsoid, Height::Ellipsoidal(-35.0)),
        (AltitudeRef::AboveSeaLevel, Height::Orthometric(35.0)),
        (AltitudeRef::BelowSeaLevel, Height::Orthometric(-35.0)),
    ] {
        let mut gps = info();
        gps.altitude.as_mut().unwrap().reference = reference;
        let coordinate = Coordinate::try_from(gps).unwrap();
        assert_eq!(coordinate.height(), Some(height), "{reference:?}");
    }
}

#[test]
fn gps_info_without_either_coordinate_has_no_fix() {
    let mut no_latitude = info();
    no_latitude.latitude = None;
    let mut no_longitude = info();
    no_longitude.longitude = None;
    for gps in [no_latitude, no_longitude] {
        assert!(matches!(
            Coordinate::try_from(gps),
            Err(Error::Parse {
                kind: ParseErrorKind::NoFix,
                ..
            })
        ));
    }
}

#[test]
fn the_2d_conversion_ignores_even_an_invalid_altitude() {
    let mut gps = info();
    gps.altitude = Some(GpsAltitude {
        meters: Rational { num: 1, den: 0 },
        reference: AltitudeRef::BelowEllipsoid,
    });
    assert!(Coordinate::try_from(gps).is_err());

    let position = Wgs84::try_from(gps).unwrap();
    assert_eq!(Some(position.lat()), gps.latitude_deg());
    assert_eq!(Some(position.lon()), gps.longitude_deg());
}

#[test]
fn malformed_and_out_of_range_positions_are_refused() {
    let mut zero_denominator = info();
    zero_denominator.latitude.as_mut().unwrap().seconds.den = 0;
    let mut sixty_minutes = info();
    sixty_minutes.longitude.as_mut().unwrap().minutes.num = 60;
    let mut beyond_the_pole = info();
    beyond_the_pole.latitude.as_mut().unwrap().degrees.num = 90;

    assert!(matches!(
        Wgs84::try_from(zero_denominator),
        Err(Error::InvalidValue {
            field: "latitude",
            ..
        })
    ));
    assert!(matches!(
        Wgs84::try_from(sixty_minutes),
        Err(Error::InvalidValue {
            field: "longitude",
            ..
        })
    ));
    assert!(matches!(
        Wgs84::try_from(beyond_the_pole),
        Err(Error::OutOfRange { .. })
    ));
}
