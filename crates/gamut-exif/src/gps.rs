//! A typed view over the GPS sub-IFD (Exif 3.0 §4.6.7).
//!
//! [`GpsInfo`] is a convenience projection of the positioning tags — latitude, longitude, and
//! altitude — not a lossless model of the whole GPS directory. The complete directory is always
//! available as the raw [`gamut_ifd::Ifd`] from [`Exif::gps_ifd`](crate::Exif::gps_ifd); this view
//! lifts the common fields into typed coordinates and decimal-degree accessors.

use gamut_ifd::{Ifd, Value};

use crate::exif::ExifEdition;
use crate::tag::ExifTag;
use crate::value::{Rational, as_text};

/// Errors converting EXIF GPS fields into `geocoordinates` types.
#[cfg(feature = "geocoordinates")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GpsConversionError {
    /// Latitude is required for a complete position.
    #[error("GPS latitude is missing")]
    MissingLatitude,
    /// Longitude is required for a complete position.
    #[error("GPS longitude is missing")]
    MissingLongitude,
    /// A rational component had a zero denominator.
    #[error("GPS {0} has a zero denominator")]
    ZeroDenominator(&'static str),
    /// A DMS coordinate used minutes or seconds outside `[0, 60)`.
    #[error("GPS {0} has invalid degrees/minutes/seconds components")]
    InvalidDms(&'static str),
    /// The resulting latitude or longitude is outside the WGS-84 angular domain.
    #[error("GPS position is outside the valid latitude/longitude range")]
    OutOfRange,
}

/// The positioning data from the GPS sub-IFD, as typed latitude/longitude/altitude.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpsInfo {
    /// Latitude with its N/S reference, if both are present and readable.
    pub latitude: Option<GpsLatitude>,
    /// Longitude with its E/W reference, if both are present and readable.
    pub longitude: Option<GpsLongitude>,
    /// Altitude with the surface it is measured from, if present and readable.
    pub altitude: Option<GpsAltitude>,
}

/// A latitude: degrees/minutes/seconds as rationals (`GPSLatitude`), plus its north/south
/// reference (`GPSLatitudeRef`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpsLatitude {
    /// Degrees.
    pub degrees: Rational,
    /// Minutes.
    pub minutes: Rational,
    /// Seconds.
    pub seconds: Rational,
    /// The hemisphere: `N` or `S`.
    pub reference: LatitudeRef,
}

/// A longitude: degrees/minutes/seconds as rationals (`GPSLongitude`), plus its east/west
/// reference (`GPSLongitudeRef`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpsLongitude {
    /// Degrees.
    pub degrees: Rational,
    /// Minutes.
    pub minutes: Rational,
    /// Seconds.
    pub seconds: Rational,
    /// The hemisphere: `E` or `W`.
    pub reference: LongitudeRef,
}

/// An altitude: an unsigned magnitude in metres (`GPSAltitude`), plus the surface it is measured
/// from and the side of it (`GPSAltitudeRef`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpsAltitude {
    /// The magnitude in metres.
    pub meters: Rational,
    /// The surface, and whether the altitude is above or below it.
    pub reference: AltitudeRef,
}

/// The surface an altitude is measured from, and the side of it the altitude lies on
/// (`GPSAltitudeRef`, Exif 3.0 §4.6.7.1.6).
///
/// The tag's codes changed meaning in Exif 3.0, so a code names a surface only together with the
/// [`ExifEdition`] the file declares:
///
/// | `GPSAltitudeRef` | [`ExifEdition::Exif3`] | [`ExifEdition::Exif2`] |
/// | --- | --- | --- |
/// | 0 (also when the tag is absent) | [`AboveEllipsoid`](Self::AboveEllipsoid) | [`AboveSeaLevel`](Self::AboveSeaLevel) |
/// | 1 | [`BelowEllipsoid`](Self::BelowEllipsoid) | [`BelowSeaLevel`](Self::BelowSeaLevel) |
/// | 2 | [`AboveSeaLevel`](Self::AboveSeaLevel) | reserved |
/// | 3 | [`BelowSeaLevel`](Self::BelowSeaLevel) | reserved |
///
/// `#[repr(u8)]` with permanent discriminants, so the value crosses a C boundary unchanged. They
/// are the Exif 3.0 codes.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AltitudeRef {
    /// At or above the ellipsoidal surface.
    AboveEllipsoid = 0,
    /// Below the ellipsoidal surface.
    BelowEllipsoid = 1,
    /// At or above sea level.
    AboveSeaLevel = 2,
    /// Below sea level.
    BelowSeaLevel = 3,
}

/// The hemisphere of a latitude (`GPSLatitudeRef`, Exif 3.0 §4.6.7.1.2).
///
/// `#[repr(u8)]` with permanent discriminants, so the value crosses a C boundary unchanged. They
/// are gamut's own ordering, not the tag's ASCII letter.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatitudeRef {
    /// `N` — northern latitude.
    North = 0,
    /// `S` — southern latitude.
    South = 1,
}

/// The hemisphere of a longitude (`GPSLongitudeRef`, Exif 3.0 §4.6.7.1.4).
///
/// `#[repr(u8)]` with permanent discriminants, so the value crosses a C boundary unchanged. They
/// are gamut's own ordering, not the tag's ASCII letter.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LongitudeRef {
    /// `E` — eastern longitude.
    East = 0,
    /// `W` — western longitude.
    West = 1,
}

impl LatitudeRef {
    /// Parses the single-letter reference string (`"N"`/`"S"`, either case). Any other letter —
    /// an `E`/`W` written into `GPSLatitudeRef` included — is no latitude reference.
    fn parse(s: &str) -> Option<Self> {
        match s.trim_end_matches('\0').chars().next()? {
            'N' | 'n' => Some(LatitudeRef::North),
            'S' | 's' => Some(LatitudeRef::South),
            _ => None,
        }
    }

    /// The single-letter reference string.
    fn as_str(self) -> &'static str {
        match self {
            LatitudeRef::North => "N",
            LatitudeRef::South => "S",
        }
    }

    /// `-1.0` for the southern hemisphere, `+1.0` for the northern.
    fn sign(self) -> f64 {
        match self {
            LatitudeRef::North => 1.0,
            LatitudeRef::South => -1.0,
        }
    }
}

impl LongitudeRef {
    /// Parses the single-letter reference string (`"E"`/`"W"`, either case). Any other letter —
    /// an `N`/`S` written into `GPSLongitudeRef` included — is no longitude reference.
    fn parse(s: &str) -> Option<Self> {
        match s.trim_end_matches('\0').chars().next()? {
            'E' | 'e' => Some(LongitudeRef::East),
            'W' | 'w' => Some(LongitudeRef::West),
            _ => None,
        }
    }

    /// The single-letter reference string.
    fn as_str(self) -> &'static str {
        match self {
            LongitudeRef::East => "E",
            LongitudeRef::West => "W",
        }
    }

    /// `-1.0` for the western hemisphere, `+1.0` for the eastern.
    fn sign(self) -> f64 {
        match self {
            LongitudeRef::East => 1.0,
            LongitudeRef::West => -1.0,
        }
    }
}

impl AltitudeRef {
    /// The surface `code` names in `edition`, or `None` for a code that edition reserves.
    fn from_code(code: u32, edition: ExifEdition) -> Option<Self> {
        match (edition, code) {
            (ExifEdition::Exif3, 0) => Some(AltitudeRef::AboveEllipsoid),
            (ExifEdition::Exif3, 1) => Some(AltitudeRef::BelowEllipsoid),
            (ExifEdition::Exif3, 2) | (ExifEdition::Exif2, 0) => Some(AltitudeRef::AboveSeaLevel),
            (ExifEdition::Exif3, 3) | (ExifEdition::Exif2, 1) => Some(AltitudeRef::BelowSeaLevel),
            _ => None,
        }
    }

    /// The code that names this surface in `edition`, or `None` if it has none: before Exif 3.0
    /// an ellipsoidal height could not be recorded.
    fn code(self, edition: ExifEdition) -> Option<u8> {
        match (edition, self) {
            (ExifEdition::Exif3, _) => Some(self as u8),
            (ExifEdition::Exif2, AltitudeRef::AboveSeaLevel) => Some(0),
            (ExifEdition::Exif2, AltitudeRef::BelowSeaLevel) => Some(1),
            (ExifEdition::Exif2, _) => None,
        }
    }

    /// `-1.0` below the surface, `+1.0` at or above it.
    fn sign(self) -> f64 {
        match self {
            AltitudeRef::AboveEllipsoid | AltitudeRef::AboveSeaLevel => 1.0,
            AltitudeRef::BelowEllipsoid | AltitudeRef::BelowSeaLevel => -1.0,
        }
    }
}

impl GpsLatitude {
    /// The latitude as signed decimal degrees (negative south), or `None` if any rational has a
    /// zero denominator.
    #[must_use]
    pub fn to_degrees(self) -> Option<f64> {
        Some(self.reference.sign() * unsigned_degrees(self.degrees, self.minutes, self.seconds)?)
    }
}

impl GpsLongitude {
    /// The longitude as signed decimal degrees (negative west), or `None` if any rational has a
    /// zero denominator.
    #[must_use]
    pub fn to_degrees(self) -> Option<f64> {
        Some(self.reference.sign() * unsigned_degrees(self.degrees, self.minutes, self.seconds)?)
    }
}

/// `d + m/60 + s/3600`, or `None` if any rational has a zero denominator.
fn unsigned_degrees(degrees: Rational, minutes: Rational, seconds: Rational) -> Option<f64> {
    Some(degrees.to_f64()? + minutes.to_f64()? / 60.0 + seconds.to_f64()? / 3600.0)
}

impl GpsInfo {
    /// Lifts the positioning tags out of a GPS sub-IFD, or `None` if none are present.
    ///
    /// `edition` is the one the file declares, [`Exif::edition`](crate::Exif::edition); it decides
    /// what `GPSAltitudeRef` means (see [`AltitudeRef`]). An altitude whose reference is a code
    /// that edition reserves, or is not an integer, is left out rather than guessed at.
    #[must_use]
    pub fn from_ifd(ifd: &Ifd, edition: ExifEdition) -> Option<GpsInfo> {
        let latitude = latitude(ifd);
        let longitude = longitude(ifd);
        let altitude = altitude(ifd, edition);
        if latitude.is_none() && longitude.is_none() && altitude.is_none() {
            None
        } else {
            Some(GpsInfo {
                latitude,
                longitude,
                altitude,
            })
        }
    }

    /// Builds a minimal, spec-valid GPS sub-IFD from this view, for a file that declares `edition`.
    ///
    /// Returns `None` if the altitude is ellipsoidal and `edition` is [`ExifEdition::Exif2`],
    /// which has no `GPSAltitudeRef` code for it. Write it into a file whose `ExifVersion` is
    /// `"0300"` or later, or clear [`altitude`](Self::altitude) first.
    ///
    /// This carries only the latitude/longitude/altitude tags plus the mandatory `GPSVersionID`
    /// (2.4.0.0 for [`ExifEdition::Exif3`], else 2.3.0.0); it is not the inverse of
    /// [`from_ifd`](Self::from_ifd) for a directory that held other GPS tags (use the raw
    /// [`Exif::gps_ifd`](crate::Exif::gps_ifd) to preserve those).
    #[must_use]
    pub fn to_ifd(&self, edition: ExifEdition) -> Option<Ifd> {
        let mut ifd = Ifd::new();
        let version = match edition {
            ExifEdition::Exif2 => [2, 3, 0, 0],
            ExifEdition::Exif3 => [2, 4, 0, 0],
        };
        ifd.set(
            ExifTag::GpsVersionId.tag_id(),
            Value::Byte(version.to_vec()),
        );
        if let Some(lat) = self.latitude {
            set_coordinate(
                &mut ifd,
                [lat.degrees, lat.minutes, lat.seconds],
                ExifTag::GpsLatitude,
                lat.reference.as_str(),
                ExifTag::GpsLatitudeRef,
            );
        }
        if let Some(lon) = self.longitude {
            set_coordinate(
                &mut ifd,
                [lon.degrees, lon.minutes, lon.seconds],
                ExifTag::GpsLongitude,
                lon.reference.as_str(),
                ExifTag::GpsLongitudeRef,
            );
        }
        if let Some(alt) = self.altitude {
            ifd.set(
                ExifTag::GpsAltitudeRef.tag_id(),
                Value::Byte(vec![alt.reference.code(edition)?]),
            );
            ifd.set(
                ExifTag::GpsAltitude.tag_id(),
                Value::Rational(vec![alt.meters.into()]),
            );
        }
        Some(ifd)
    }

    /// Latitude in signed decimal degrees (negative for the southern hemisphere).
    #[must_use]
    pub fn latitude_deg(&self) -> Option<f64> {
        self.latitude.and_then(GpsLatitude::to_degrees)
    }

    /// Longitude in signed decimal degrees (negative for the western hemisphere).
    #[must_use]
    pub fn longitude_deg(&self) -> Option<f64> {
        self.longitude.and_then(GpsLongitude::to_degrees)
    }

    /// Altitude in signed metres, negative below the surface it is measured from.
    ///
    /// That surface is sea level or the ellipsoid, up to about 100 m apart: read it from the
    /// [`reference`](GpsAltitude::reference) of [`altitude`](Self::altitude).
    #[must_use]
    pub fn altitude_m(&self) -> Option<f64> {
        let altitude = self.altitude?;
        Some(altitude.reference.sign() * altitude.meters.to_f64()?)
    }
}

#[cfg(feature = "geocoordinates")]
impl TryFrom<GpsInfo> for geocoordinates::Wgs84 {
    type Error = GpsConversionError;

    /// Converts a complete, valid EXIF GPS position to decimal-degree WGS-84.
    ///
    /// EXIF altitude is intentionally omitted because [`geocoordinates::Wgs84`] is a 2D datum
    /// newtype. Convert to [`geocoordinates::Coordinate`] to preserve it.
    fn try_from(value: GpsInfo) -> Result<Self, Self::Error> {
        let coordinate = coordinate_without_height(&value)?;
        Ok(geocoordinates::Wgs84::new(coordinate.lat, coordinate.lon))
    }
}

#[cfg(feature = "geocoordinates")]
impl TryFrom<GpsInfo> for geocoordinates::Coordinate {
    type Error = GpsConversionError;

    /// Converts a complete, valid EXIF GPS position to a WGS-84 coordinate, preserving an EXIF
    /// altitude as an orthometric (sea-level) or ellipsoidal height when present.
    fn try_from(value: GpsInfo) -> Result<Self, Self::Error> {
        let mut coordinate = coordinate_without_height(&value)?;
        if let Some(altitude) = value.altitude {
            let meters = altitude
                .meters
                .to_f64()
                .ok_or(GpsConversionError::ZeroDenominator("altitude"))?;
            let signed = altitude.reference.sign() * meters;
            coordinate = coordinate.with_height(match altitude.reference {
                AltitudeRef::AboveEllipsoid | AltitudeRef::BelowEllipsoid => {
                    geocoordinates::Height::Ellipsoidal(signed)
                }
                AltitudeRef::AboveSeaLevel | AltitudeRef::BelowSeaLevel => {
                    geocoordinates::Height::Orthometric(signed)
                }
            });
        }
        coordinate
            .validate()
            .map_err(|_| GpsConversionError::OutOfRange)?;
        Ok(coordinate)
    }
}

#[cfg(feature = "geocoordinates")]
fn coordinate_without_height(
    value: &GpsInfo,
) -> Result<geocoordinates::Coordinate, GpsConversionError> {
    let latitude = value.latitude.ok_or(GpsConversionError::MissingLatitude)?;
    let longitude = value
        .longitude
        .ok_or(GpsConversionError::MissingLongitude)?;
    let lat = coordinate_degrees(
        [latitude.degrees, latitude.minutes, latitude.seconds],
        latitude.reference.sign(),
        "latitude",
    )?;
    let lon = coordinate_degrees(
        [longitude.degrees, longitude.minutes, longitude.seconds],
        longitude.reference.sign(),
        "longitude",
    )?;
    let coordinate = geocoordinates::Coordinate::wgs84(lat, lon);
    coordinate
        .validate()
        .map_err(|_| GpsConversionError::OutOfRange)?;
    Ok(coordinate)
}

/// Signed decimal degrees of one DMS triple, refusing a zero denominator or a minutes/seconds
/// component outside `[0, 60)`. `axis` names the coordinate in the error.
#[cfg(feature = "geocoordinates")]
fn coordinate_degrees(
    [degrees, minutes, seconds]: [Rational; 3],
    sign: f64,
    axis: &'static str,
) -> Result<f64, GpsConversionError> {
    let degrees = degrees
        .to_f64()
        .ok_or(GpsConversionError::ZeroDenominator(axis))?;
    let minutes = minutes
        .to_f64()
        .ok_or(GpsConversionError::ZeroDenominator(axis))?;
    let seconds = seconds
        .to_f64()
        .ok_or(GpsConversionError::ZeroDenominator(axis))?;
    if minutes >= 60.0 || seconds >= 60.0 {
        return Err(GpsConversionError::InvalidDms(axis));
    }
    Ok(sign * (degrees + minutes / 60.0 + seconds / 3600.0))
}

/// Reads the latitude and its N/S reference from `ifd`.
fn latitude(ifd: &Ifd) -> Option<GpsLatitude> {
    let [degrees, minutes, seconds] = dms(ifd, ExifTag::GpsLatitude)?;
    let reference = LatitudeRef::parse(as_text(ifd.get(ExifTag::GpsLatitudeRef.tag_id())?)?)?;
    Some(GpsLatitude {
        degrees,
        minutes,
        seconds,
        reference,
    })
}

/// Reads the longitude and its E/W reference from `ifd`.
fn longitude(ifd: &Ifd) -> Option<GpsLongitude> {
    let [degrees, minutes, seconds] = dms(ifd, ExifTag::GpsLongitude)?;
    let reference = LongitudeRef::parse(as_text(ifd.get(ExifTag::GpsLongitudeRef.tag_id())?)?)?;
    Some(GpsLongitude {
        degrees,
        minutes,
        seconds,
        reference,
    })
}

/// Reads a degrees/minutes/seconds triple of RATIONALs from `tag`; `None` unless it holds at
/// least three.
fn dms(ifd: &Ifd, tag: ExifTag) -> Option<[Rational; 3]> {
    match ifd.get(tag.tag_id())? {
        Value::Rational(r) if r.len() >= 3 => Some([r[0].into(), r[1].into(), r[2].into()]),
        _ => None,
    }
}

/// Writes a coordinate's reference letter and its three DMS rationals into `ifd`.
fn set_coordinate(
    ifd: &mut Ifd,
    [degrees, minutes, seconds]: [Rational; 3],
    value_tag: ExifTag,
    reference: &str,
    ref_tag: ExifTag,
) {
    ifd.set(ref_tag.tag_id(), Value::Ascii(reference.to_owned()));
    ifd.set(
        value_tag.tag_id(),
        Value::Rational(vec![degrees.into(), minutes.into(), seconds.into()]),
    );
}

/// Reads the altitude from `ifd`, and its reference as `edition` defines it.
fn altitude(ifd: &Ifd, edition: ExifEdition) -> Option<GpsAltitude> {
    let meters = match ifd.get(ExifTag::GpsAltitude.tag_id())? {
        Value::Rational(r) => (*r.first()?).into(),
        _ => return None,
    };
    let code = match ifd.get(ExifTag::GpsAltitudeRef.tag_id()) {
        Some(value) => value.as_u32()?,
        // The default in every edition (Exif 2.32 §4.6.6, Exif 3.0 §4.6.7.1.6).
        None => 0,
    };
    Some(GpsAltitude {
        meters,
        reference: AltitudeRef::from_code(code, edition)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hemisphere_discriminants_are_the_frozen_c_abi_values() {
        assert_eq!(LatitudeRef::North as u8, 0);
        assert_eq!(LatitudeRef::South as u8, 1);
        assert_eq!(LongitudeRef::East as u8, 0);
        assert_eq!(LongitudeRef::West as u8, 1);
    }

    #[test]
    fn altitude_discriminants_are_the_exif_3_codes() {
        assert_eq!(AltitudeRef::AboveEllipsoid as u8, 0);
        assert_eq!(AltitudeRef::BelowEllipsoid as u8, 1);
        assert_eq!(AltitudeRef::AboveSeaLevel as u8, 2);
        assert_eq!(AltitudeRef::BelowSeaLevel as u8, 3);
    }

    /// The altitude `GpsInfo` lifts from 35 m under `reference`, or under no `GPSAltitudeRef`.
    fn altitude_under(reference: Option<Value>, edition: ExifEdition) -> Option<GpsAltitude> {
        let mut ifd = sample_ifd();
        ifd.remove(ExifTag::GpsAltitudeRef.tag_id());
        if let Some(reference) = reference {
            ifd.set(ExifTag::GpsAltitudeRef.tag_id(), reference);
        }
        GpsInfo::from_ifd(&ifd, edition)
            .expect("the position survives whatever the altitude does")
            .altitude
    }

    #[test]
    fn an_altitude_code_means_what_the_declared_edition_says() {
        // Exif 3.0 §4.6.7.1.6 and Exif 2.32's GPSAltitudeRef, code by code. A reserved code
        // leaves the altitude out.
        use AltitudeRef::{AboveEllipsoid, AboveSeaLevel, BelowEllipsoid, BelowSeaLevel};
        for (code, exif3, exif2) in [
            (None, Some(AboveEllipsoid), Some(AboveSeaLevel)),
            (Some(0), Some(AboveEllipsoid), Some(AboveSeaLevel)),
            (Some(1), Some(BelowEllipsoid), Some(BelowSeaLevel)),
            (Some(2), Some(AboveSeaLevel), None),
            (Some(3), Some(BelowSeaLevel), None),
            (Some(4), None, None),
        ] {
            for (edition, expected) in [(ExifEdition::Exif3, exif3), (ExifEdition::Exif2, exif2)] {
                let reference = code.map(|code| Value::Byte(vec![code]));
                assert_eq!(
                    altitude_under(reference, edition).map(|a| a.reference),
                    expected,
                    "{code:?} under {edition:?}"
                );
            }
        }
    }

    #[test]
    fn an_altitude_reference_that_is_no_integer_leaves_the_altitude_out() {
        // It is present, so the default for an absent tag does not apply.
        let text = Some(Value::Ascii("1".into()));
        assert_eq!(altitude_under(text, ExifEdition::Exif3), None);
    }

    #[test]
    fn altitudes_below_either_surface_are_negative() {
        for (reference, meters) in [
            (AltitudeRef::AboveEllipsoid, 35.0),
            (AltitudeRef::BelowEllipsoid, -35.0),
            (AltitudeRef::AboveSeaLevel, 35.0),
            (AltitudeRef::BelowSeaLevel, -35.0),
        ] {
            let gps = GpsInfo {
                latitude: None,
                longitude: None,
                altitude: Some(GpsAltitude {
                    meters: Rational { num: 35, den: 1 },
                    reference,
                }),
            };
            assert_eq!(gps.altitude_m(), Some(meters), "{reference:?}");
        }
    }

    #[test]
    fn an_altitude_writes_back_as_its_code_in_each_edition() {
        // Before Exif 3.0 an ellipsoidal height has no code, so there is no directory to write.
        for (reference, exif3, exif2) in [
            (AltitudeRef::AboveEllipsoid, 0, None),
            (AltitudeRef::BelowEllipsoid, 1, None),
            (AltitudeRef::AboveSeaLevel, 2, Some(0)),
            (AltitudeRef::BelowSeaLevel, 3, Some(1)),
        ] {
            let mut gps = GpsInfo::from_ifd(&sample_ifd(), ExifEdition::Exif2).expect("gps");
            gps.altitude.as_mut().unwrap().reference = reference;
            let code = |edition| {
                let ifd = gps.to_ifd(edition)?;
                ifd.get_u32(ExifTag::GpsAltitudeRef.tag_id())
            };
            assert_eq!(code(ExifEdition::Exif3), Some(exif3), "{reference:?}");
            assert_eq!(code(ExifEdition::Exif2), exif2, "{reference:?}");
        }
    }

    #[test]
    fn the_gps_version_follows_the_edition() {
        let gps = GpsInfo::from_ifd(&sample_ifd(), ExifEdition::Exif2).expect("gps");
        let ifd = gps.to_ifd(ExifEdition::Exif3).expect("written");
        assert_eq!(
            ifd.get(ExifTag::GpsVersionId.tag_id()),
            Some(&Value::Byte(vec![2, 4, 0, 0])),
            "Exif 3.0 §4.6.7.1.1"
        );
    }

    fn sample_ifd() -> Ifd {
        let mut ifd = Ifd::new();
        // 48°51'29.6" N, 2°21'02.4" E, 35 m above sea level (approx. Paris).
        ifd.set(ExifTag::GpsLatitudeRef.tag_id(), Value::Ascii("N".into()));
        ifd.set(
            ExifTag::GpsLatitude.tag_id(),
            Value::Rational(vec![(48, 1), (51, 1), (296, 10)]),
        );
        ifd.set(ExifTag::GpsLongitudeRef.tag_id(), Value::Ascii("E".into()));
        ifd.set(
            ExifTag::GpsLongitude.tag_id(),
            Value::Rational(vec![(2, 1), (21, 1), (24, 10)]),
        );
        ifd.set(ExifTag::GpsAltitudeRef.tag_id(), Value::Byte(vec![0]));
        ifd.set(
            ExifTag::GpsAltitude.tag_id(),
            Value::Rational(vec![(35, 1)]),
        );
        ifd
    }

    #[test]
    fn parses_coordinates_and_altitude() {
        let gps = GpsInfo::from_ifd(&sample_ifd(), ExifEdition::Exif2).expect("gps present");
        assert_eq!(gps.latitude.unwrap().reference, LatitudeRef::North);
        assert_eq!(gps.longitude.unwrap().reference, LongitudeRef::East);
        assert!((gps.latitude_deg().unwrap() - 48.858_222).abs() < 1e-5);
        assert!((gps.longitude_deg().unwrap() - 2.350_666).abs() < 1e-5);
        assert_eq!(gps.altitude_m(), Some(35.0));
    }

    #[test]
    fn southern_and_below_sea_level_are_negative() {
        let mut ifd = sample_ifd();
        ifd.set(ExifTag::GpsLatitudeRef.tag_id(), Value::Ascii("S".into()));
        ifd.set(ExifTag::GpsAltitudeRef.tag_id(), Value::Byte(vec![1]));
        let gps = GpsInfo::from_ifd(&ifd, ExifEdition::Exif2).expect("gps");
        assert!(gps.latitude_deg().unwrap() < 0.0);
        assert_eq!(gps.altitude_m(), Some(-35.0));
    }

    #[test]
    fn western_longitude_is_negative() {
        // The sibling test above covers South, so the *latitude* axis was pinned; longitude is
        // East in every fixture, so `'W' | 'w' => West` in `LongitudeRef::parse` had no test at
        // all -- deleting that arm entirely left the suite green (#110). Without it a western
        // longitude parses as `None` and the coordinate silently disappears, which is every
        // photograph taken in the Americas.
        let mut ifd = sample_ifd();
        ifd.set(ExifTag::GpsLongitudeRef.tag_id(), Value::Ascii("W".into()));
        let gps = GpsInfo::from_ifd(&ifd, ExifEdition::Exif2).expect("gps");

        assert_eq!(gps.longitude.unwrap().reference, LongitudeRef::West);
        assert!(
            gps.longitude_deg().unwrap() < 0.0,
            "a western longitude is negative"
        );
        // The magnitude is unchanged -- only the sign flips.
        assert!((gps.longitude_deg().unwrap() + 2.350_666).abs() < 1e-5);
    }

    #[test]
    fn lowercase_references_parse_too() {
        // `parse` accepts either case for every hemisphere. Each letter is asserted on its own,
        // because the mutation gate cannot delete one alternative of an or-pattern.
        for (lat_text, lon_text, lat, lon) in [
            ("s", "w", LatitudeRef::South, LongitudeRef::West),
            ("n", "e", LatitudeRef::North, LongitudeRef::East),
        ] {
            let mut ifd = sample_ifd();
            ifd.set(
                ExifTag::GpsLatitudeRef.tag_id(),
                Value::Ascii(lat_text.into()),
            );
            ifd.set(
                ExifTag::GpsLongitudeRef.tag_id(),
                Value::Ascii(lon_text.into()),
            );
            let gps = GpsInfo::from_ifd(&ifd, ExifEdition::Exif2).expect("gps");

            assert_eq!(gps.latitude.unwrap().reference, lat, "{lat_text}");
            assert_eq!(gps.longitude.unwrap().reference, lon, "{lon_text}");
        }
    }

    #[test]
    fn a_reference_from_the_other_axis_is_no_reference() {
        // `GPSLatitudeRef` is `N` or `S` and `GPSLongitudeRef` is `E` or `W` (Exif 3.0
        // §4.6.7.1.2, §4.6.7.1.4). A letter from the other axis names no hemisphere of this one,
        // so the coordinate is dropped exactly as an unknown letter is, and the other axis
        // survives.
        for crossed in ["E", "e", "W", "w"] {
            let mut ifd = sample_ifd();
            ifd.set(
                ExifTag::GpsLatitudeRef.tag_id(),
                Value::Ascii(crossed.into()),
            );
            let gps = GpsInfo::from_ifd(&ifd, ExifEdition::Exif2)
                .expect("longitude and altitude survive");
            assert_eq!(gps.latitude, None, "{crossed} is not a latitude reference");
            assert!(gps.longitude.is_some());
        }
        for crossed in ["N", "n", "S", "s"] {
            let mut ifd = sample_ifd();
            ifd.set(
                ExifTag::GpsLongitudeRef.tag_id(),
                Value::Ascii(crossed.into()),
            );
            let gps =
                GpsInfo::from_ifd(&ifd, ExifEdition::Exif2).expect("latitude and altitude survive");
            assert_eq!(
                gps.longitude, None,
                "{crossed} is not a longitude reference"
            );
            assert!(gps.latitude.is_some());
        }
    }

    #[test]
    fn references_write_back_as_their_letters() {
        // `to_ifd` writes each reference through `as_str`; every hemisphere round-trips.
        for (lat, lon, lat_text, lon_text) in [
            (LatitudeRef::North, LongitudeRef::East, "N", "E"),
            (LatitudeRef::South, LongitudeRef::West, "S", "W"),
        ] {
            let mut gps = GpsInfo::from_ifd(&sample_ifd(), ExifEdition::Exif2).expect("gps");
            gps.latitude.as_mut().unwrap().reference = lat;
            gps.longitude.as_mut().unwrap().reference = lon;
            let ifd = gps
                .to_ifd(ExifEdition::Exif2)
                .expect("sea level has a code");
            assert_eq!(
                ifd.get(ExifTag::GpsLatitudeRef.tag_id()),
                Some(&Value::Ascii(lat_text.into()))
            );
            assert_eq!(
                ifd.get(ExifTag::GpsLongitudeRef.tag_id()),
                Some(&Value::Ascii(lon_text.into()))
            );
        }
    }

    #[test]
    fn a_latitude_alone_is_still_gps_info() {
        // `from_ifd` returns None only when *all three* of latitude, longitude and altitude are
        // absent. Every fixture had either all three or none, so the conjunction was never
        // evaluated with a mixture and `&&` could be `||` unnoticed -- which would discard a
        // partial fix rather than reporting what it has.
        let mut ifd = Ifd::new();
        ifd.set(ExifTag::GpsLatitudeRef.tag_id(), Value::Ascii("N".into()));
        ifd.set(
            ExifTag::GpsLatitude.tag_id(),
            Value::Rational(vec![(48, 1), (51, 1), (296, 10)]),
        );

        let gps = GpsInfo::from_ifd(&ifd, ExifEdition::Exif2)
            .expect("a latitude alone is a GPS fix worth reporting");
        assert!(gps.latitude_deg().is_some());
        assert!(gps.longitude_deg().is_none());
        assert_eq!(gps.altitude_m(), None);
    }

    #[test]
    fn an_altitude_alone_is_still_gps_info() {
        // The other end of the same conjunction: altitude present, both coordinates absent.
        let mut ifd = Ifd::new();
        ifd.set(ExifTag::GpsAltitudeRef.tag_id(), Value::Byte(vec![0]));
        ifd.set(
            ExifTag::GpsAltitude.tag_id(),
            Value::Rational(vec![(35, 1)]),
        );

        let gps = GpsInfo::from_ifd(&ifd, ExifEdition::Exif2)
            .expect("an altitude alone is still a reading");
        assert_eq!(gps.altitude_m(), Some(35.0));
        assert!(gps.latitude_deg().is_none());
        assert!(gps.longitude_deg().is_none());
    }

    #[test]
    fn a_truncated_dms_array_is_refused() {
        // `coordinate` guards on `r.len() >= 3` before indexing `dms[0..=2]`. Nothing tested a
        // shorter array, so the guard could be `true` unnoticed (#110) -- and then the very next
        // lines index out of bounds and PANIC on a malformed file. This is a decode path fed
        // untrusted input, so refusing is the contract and panicking is not.
        for short in [vec![(48, 1)], vec![(48, 1), (51, 1)], vec![]] {
            let mut ifd = Ifd::new();
            ifd.set(ExifTag::GpsLatitudeRef.tag_id(), Value::Ascii("N".into()));
            ifd.set(
                ExifTag::GpsLatitude.tag_id(),
                Value::Rational(short.clone()),
            );

            assert_eq!(
                GpsInfo::from_ifd(&ifd, ExifEdition::Exif2),
                None,
                "a {}-element DMS array is not a coordinate",
                short.len()
            );
        }

        // And exactly three is accepted, so the guard is not simply refusing everything.
        let mut ifd = Ifd::new();
        ifd.set(ExifTag::GpsLatitudeRef.tag_id(), Value::Ascii("N".into()));
        ifd.set(
            ExifTag::GpsLatitude.tag_id(),
            Value::Rational(vec![(48, 1), (51, 1), (296, 10)]),
        );
        assert!(GpsInfo::from_ifd(&ifd, ExifEdition::Exif2).is_some());
    }

    #[test]
    fn empty_ifd_has_no_gps_info() {
        assert_eq!(GpsInfo::from_ifd(&Ifd::new(), ExifEdition::Exif2), None);
    }

    #[test]
    fn to_ifd_round_trips_the_typed_view() {
        let original = GpsInfo::from_ifd(&sample_ifd(), ExifEdition::Exif2).expect("gps");
        let rebuilt = GpsInfo::from_ifd(
            &original.to_ifd(ExifEdition::Exif2).expect("written"),
            ExifEdition::Exif2,
        )
        .expect("rebuilt gps");
        assert_eq!(rebuilt, original);
        // The rebuilt directory carries the mandatory version tag.
        assert_eq!(
            original
                .to_ifd(ExifEdition::Exif2)
                .expect("written")
                .get(ExifTag::GpsVersionId.tag_id()),
            Some(&Value::Byte(vec![2, 3, 0, 0]))
        );
    }

    #[test]
    fn zero_denominator_yields_no_degrees() {
        let zero = Rational { num: 1, den: 0 };
        let one = Rational { num: 0, den: 1 };
        // A zero denominator in any of the three components leaves no degrees, on either axis.
        for [degrees, minutes, seconds] in [[zero, one, one], [one, zero, one], [one, one, zero]] {
            let latitude = GpsLatitude {
                degrees,
                minutes,
                seconds,
                reference: LatitudeRef::North,
            };
            assert_eq!(latitude.to_degrees(), None);
            let longitude = GpsLongitude {
                degrees,
                minutes,
                seconds,
                reference: LongitudeRef::East,
            };
            assert_eq!(longitude.to_degrees(), None);
        }
    }

    #[cfg(feature = "geocoordinates")]
    mod geocoordinates_conversion {
        use geocoordinates::{Coordinate, Crs, Height, Wgs84};

        use super::*;

        fn whole(num: u32) -> Rational {
            Rational { num, den: 1 }
        }

        fn lat(degrees: u32, minutes: u32, seconds: u32, reference: LatitudeRef) -> GpsLatitude {
            GpsLatitude {
                degrees: whole(degrees),
                minutes: whole(minutes),
                seconds: whole(seconds),
                reference,
            }
        }

        fn lon(degrees: u32, minutes: u32, seconds: u32, reference: LongitudeRef) -> GpsLongitude {
            GpsLongitude {
                degrees: whole(degrees),
                minutes: whole(minutes),
                seconds: whole(seconds),
                reference,
            }
        }

        fn position() -> GpsInfo {
            GpsInfo {
                latitude: Some(lat(48, 51, 30, LatitudeRef::North)),
                longitude: Some(lon(2, 21, 2, LongitudeRef::East)),
                altitude: Some(GpsAltitude {
                    meters: Rational { num: 35, den: 1 },
                    reference: AltitudeRef::AboveSeaLevel,
                }),
            }
        }

        #[test]
        fn wgs84_conversion_uses_axis_signs_and_drops_altitude() {
            let north_east = Wgs84::try_from(position()).unwrap();
            assert!((north_east.lat - 48.858_333_333_333_334).abs() < 1e-12);
            assert!((north_east.lon - 2.350_555_555_555_555_4).abs() < 1e-12);

            let mut south_west = position();
            south_west.latitude.as_mut().unwrap().reference = LatitudeRef::South;
            south_west.longitude.as_mut().unwrap().reference = LongitudeRef::West;
            let converted = Wgs84::try_from(south_west).unwrap();
            assert_eq!(converted.lat, -north_east.lat);
            assert_eq!(converted.lon, -north_east.lon);
        }

        #[test]
        fn coordinate_conversion_preserves_the_altitude_and_its_surface() {
            let above = Coordinate::try_from(position()).unwrap();
            assert_eq!(above.crs, Crs::Wgs84);
            assert_eq!(above.height, Some(Height::Orthometric(35.0)));
            above.validate().unwrap();

            let mut below = position();
            below.altitude.as_mut().unwrap().reference = AltitudeRef::BelowSeaLevel;
            assert_eq!(
                Coordinate::try_from(below).unwrap().height,
                Some(Height::Orthometric(-35.0))
            );

            for (reference, height) in [
                (AltitudeRef::AboveEllipsoid, Height::Ellipsoidal(35.0)),
                (AltitudeRef::BelowEllipsoid, Height::Ellipsoidal(-35.0)),
            ] {
                let mut ellipsoidal = position();
                ellipsoidal.altitude.as_mut().unwrap().reference = reference;
                assert_eq!(
                    Coordinate::try_from(ellipsoidal).unwrap().height,
                    Some(height)
                );
            }

            let mut no_altitude = position();
            no_altitude.altitude = None;
            assert_eq!(Coordinate::try_from(no_altitude).unwrap().height, None);
        }

        #[test]
        fn complete_coordinates_are_required() {
            // A reference from the wrong axis is no longer representable (`LatitudeRef` has no
            // East, `LongitudeRef` no North), so only a missing coordinate is left to refuse.
            let mut missing_latitude = position();
            missing_latitude.latitude = None;
            assert_eq!(
                Wgs84::try_from(missing_latitude),
                Err(GpsConversionError::MissingLatitude)
            );

            let mut missing_longitude = position();
            missing_longitude.longitude = None;
            assert_eq!(
                Wgs84::try_from(missing_longitude),
                Err(GpsConversionError::MissingLongitude)
            );
        }

        #[test]
        fn malformed_rationals_and_dms_are_rejected() {
            let mut zero_denominator = position();
            zero_denominator.latitude.as_mut().unwrap().seconds.den = 0;
            assert_eq!(
                Wgs84::try_from(zero_denominator),
                Err(GpsConversionError::ZeroDenominator("latitude"))
            );

            let mut invalid_dms = position();
            invalid_dms.longitude.as_mut().unwrap().minutes.num = 60;
            assert_eq!(
                Wgs84::try_from(invalid_dms),
                Err(GpsConversionError::InvalidDms("longitude"))
            );

            let mut invalid_altitude = position();
            invalid_altitude.altitude.as_mut().unwrap().meters.den = 0;
            assert_eq!(
                Coordinate::try_from(invalid_altitude),
                Err(GpsConversionError::ZeroDenominator("altitude"))
            );
            assert!(
                Wgs84::try_from(invalid_altitude).is_ok(),
                "the 2D conversion deliberately ignores altitude"
            );
        }

        #[test]
        fn angular_boundaries_are_valid_and_excess_is_rejected() {
            let boundary = GpsInfo {
                latitude: Some(lat(90, 0, 0, LatitudeRef::South)),
                longitude: Some(lon(180, 0, 0, LongitudeRef::West)),
                altitude: None,
            };
            assert_eq!(Wgs84::try_from(boundary), Ok(Wgs84::new(-90.0, -180.0)));

            let mut beyond_pole = boundary;
            beyond_pole.latitude = Some(lat(90, 0, 1, LatitudeRef::North));
            assert_eq!(
                Coordinate::try_from(beyond_pole),
                Err(GpsConversionError::OutOfRange)
            );
        }
    }
}
