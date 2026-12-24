//! The EXIF ↔ XMP mapping table: one [`Row`] per mapped tag, in exiv2's `conversion_` order.

use gamut_exif::ExifTag;
use gamut_xmp::WellKnownNs;

/// The XMP shape a plain row's value takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// A simple text value.
    Text,
    /// An ordered array: one entry per numeric value, or one entry holding a text value.
    Seq,
    /// A language alternative with one `x-default` entry.
    LangAlt,
    /// A simple value holding only the first of the tag's values (DC-010 §4's rule for
    /// `exifEX:PhotographicSensitivity`, whose tag's count is `ANY` for historical reasons).
    First,
}

/// How a row converts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Conv {
    /// The value's text form, in the given XMP shape.
    Plain(Shape),
    /// An EXIF `YYYY:MM:DD HH:MM:SS` date, plus its `SubSecTime*` tag (the fraction) and its
    /// `OffsetTime*` tag (the zone), ↔ an ISO 8601 date.
    Date(ExifTag, ExifTag),
    /// `ExifVersion`/`FlashpixVersion`: four ASCII digit bytes ↔ their text.
    Version,
    /// `GPSVersionID`: four bytes ↔ `a.b.c.d`.
    GpsVersion,
    /// `Flash` ↔ the `exif:Flash` structure.
    Flash,
    /// A GPS coordinate (plus its `…Ref` tag) ↔ `DDD,MM.mmmmmmmR`.
    GpsCoord(ExifTag),
    /// `UserComment` (character code + text) ↔ a language alternative.
    Comment,
    /// `GPSTimeStamp` (plus `GPSDateStamp`) ↔ an ISO 8601 date.
    GpsTime,
    /// A binary record ↔ its DC-010 Annex A structure (see [`super::records`]).
    Record(Layout),
    /// `GPSProcessingMethod`/`GPSAreaInformation` (character code + text) ↔ DC-010 §8.3's Text.
    CodedText,
}

/// One row of the mapping: an EXIF tag, its XMP property, and how the two convert.
#[derive(Debug, Clone, Copy)]
pub(super) struct Row {
    pub(super) tag: ExifTag,
    pub(super) ns: WellKnownNs,
    pub(super) name: &'static str,
    pub(super) conv: Conv,
}

/// Shorthand for a table row.
const fn row(tag: ExifTag, ns: WellKnownNs, name: &'static str, conv: Conv) -> Row {
    Row {
        tag,
        ns,
        name,
        conv,
    }
}

use Conv::{
    CodedText, Comment, Date, Flash, GpsCoord, GpsTime, GpsVersion, Plain, Record, Version,
};
use ExifTag as T;
use Shape::{First, LangAlt, Seq, Text};
use WellKnownNs::{DublinCore as Dc, Exif as ExifNs, ExifEx, Photoshop, Tiff, Xmp};

use super::records::Layout::{self, Cfa, CompositeTimes, DeviceSettings, Oecf, Sfr};

/// The mapping: exiv2's rows in its `conversion_` order, then the CIPA DC-010 rows exiv2's table
/// does not have. A tag may have more than one row (one property per row); a property has one.
pub(super) const ROWS: &[Row] = &[
    row(T::ImageWidth, Tiff, "ImageWidth", Plain(Text)),
    row(T::ImageLength, Tiff, "ImageLength", Plain(Text)),
    row(T::BitsPerSample, Tiff, "BitsPerSample", Plain(Seq)),
    row(T::Compression, Tiff, "Compression", Plain(Text)),
    row(
        T::PhotometricInterpretation,
        Tiff,
        "PhotometricInterpretation",
        Plain(Text),
    ),
    row(T::Orientation, Tiff, "Orientation", Plain(Text)),
    row(T::SamplesPerPixel, Tiff, "SamplesPerPixel", Plain(Text)),
    row(
        T::PlanarConfiguration,
        Tiff,
        "PlanarConfiguration",
        Plain(Text),
    ),
    row(T::YCbCrSubSampling, Tiff, "YCbCrSubSampling", Plain(Seq)),
    row(T::YCbCrPositioning, Tiff, "YCbCrPositioning", Plain(Text)),
    row(T::XResolution, Tiff, "XResolution", Plain(Text)),
    row(T::YResolution, Tiff, "YResolution", Plain(Text)),
    row(T::ResolutionUnit, Tiff, "ResolutionUnit", Plain(Text)),
    row(T::TransferFunction, Tiff, "TransferFunction", Plain(Seq)),
    row(T::WhitePoint, Tiff, "WhitePoint", Plain(Seq)),
    row(
        T::PrimaryChromaticities,
        Tiff,
        "PrimaryChromaticities",
        Plain(Seq),
    ),
    row(T::YCbCrCoefficients, Tiff, "YCbCrCoefficients", Plain(Seq)),
    row(
        T::ReferenceBlackWhite,
        Tiff,
        "ReferenceBlackWhite",
        Plain(Seq),
    ),
    row(
        T::DateTime,
        Xmp,
        "ModifyDate",
        Date(T::SubSecTime, T::OffsetTime),
    ),
    row(T::ImageDescription, Dc, "description", Plain(LangAlt)),
    row(T::Make, Tiff, "Make", Plain(Text)),
    row(T::Model, Tiff, "Model", Plain(Text)),
    row(T::Software, Tiff, "Software", Plain(Text)),
    row(T::Artist, Dc, "creator", Plain(Seq)),
    row(T::Rating, Xmp, "Rating", Plain(Text)),
    row(T::Copyright, Dc, "rights", Plain(LangAlt)),
    row(T::ExifVersion, ExifNs, "ExifVersion", Version),
    row(T::FlashpixVersion, ExifNs, "FlashpixVersion", Version),
    row(T::ColorSpace, ExifNs, "ColorSpace", Plain(Text)),
    row(
        T::ComponentsConfiguration,
        ExifNs,
        "ComponentsConfiguration",
        Plain(Seq),
    ),
    row(
        T::CompressedBitsPerPixel,
        ExifNs,
        "CompressedBitsPerPixel",
        Plain(Text),
    ),
    row(T::PixelXDimension, ExifNs, "PixelXDimension", Plain(Text)),
    row(T::PixelYDimension, ExifNs, "PixelYDimension", Plain(Text)),
    row(T::UserComment, ExifNs, "UserComment", Comment),
    row(T::RelatedSoundFile, ExifNs, "RelatedSoundFile", Plain(Text)),
    row(
        T::DateTimeOriginal,
        Photoshop,
        "DateCreated",
        Date(T::SubSecTimeOriginal, T::OffsetTimeOriginal),
    ),
    row(
        T::DateTimeDigitized,
        Xmp,
        "CreateDate",
        Date(T::SubSecTimeDigitized, T::OffsetTimeDigitized),
    ),
    row(T::ExposureTime, ExifNs, "ExposureTime", Plain(Text)),
    row(T::FNumber, ExifNs, "FNumber", Plain(Text)),
    row(T::ExposureProgram, ExifNs, "ExposureProgram", Plain(Text)),
    row(
        T::SpectralSensitivity,
        ExifNs,
        "SpectralSensitivity",
        Plain(Text),
    ),
    row(
        T::PhotographicSensitivity,
        ExifNs,
        "ISOSpeedRatings",
        Plain(Seq),
    ),
    row(T::Oecf, ExifNs, "OECF", Record(Oecf)),
    row(
        T::ShutterSpeedValue,
        ExifNs,
        "ShutterSpeedValue",
        Plain(Text),
    ),
    row(T::ApertureValue, ExifNs, "ApertureValue", Plain(Text)),
    row(T::BrightnessValue, ExifNs, "BrightnessValue", Plain(Text)),
    row(
        T::ExposureBiasValue,
        ExifNs,
        "ExposureBiasValue",
        Plain(Text),
    ),
    row(T::MaxApertureValue, ExifNs, "MaxApertureValue", Plain(Text)),
    row(T::SubjectDistance, ExifNs, "SubjectDistance", Plain(Text)),
    row(T::MeteringMode, ExifNs, "MeteringMode", Plain(Text)),
    row(T::LightSource, ExifNs, "LightSource", Plain(Text)),
    row(T::Flash, ExifNs, "Flash", Flash),
    row(T::FocalLength, ExifNs, "FocalLength", Plain(Text)),
    row(T::SubjectArea, ExifNs, "SubjectArea", Plain(Seq)),
    row(T::FlashEnergy, ExifNs, "FlashEnergy", Plain(Text)),
    row(
        T::SpatialFrequencyResponse,
        ExifNs,
        "SpatialFrequencyResponse",
        Record(Sfr),
    ),
    row(
        T::FocalPlaneXResolution,
        ExifNs,
        "FocalPlaneXResolution",
        Plain(Text),
    ),
    row(
        T::FocalPlaneYResolution,
        ExifNs,
        "FocalPlaneYResolution",
        Plain(Text),
    ),
    row(
        T::FocalPlaneResolutionUnit,
        ExifNs,
        "FocalPlaneResolutionUnit",
        Plain(Text),
    ),
    row(T::SubjectLocation, ExifNs, "SubjectLocation", Plain(Seq)),
    row(T::ExposureIndex, ExifNs, "ExposureIndex", Plain(Text)),
    row(T::SensingMethod, ExifNs, "SensingMethod", Plain(Text)),
    row(T::FileSource, ExifNs, "FileSource", Plain(Text)),
    row(T::SceneType, ExifNs, "SceneType", Plain(Text)),
    row(T::CfaPattern, ExifNs, "CFAPattern", Record(Cfa)),
    row(T::CustomRendered, ExifNs, "CustomRendered", Plain(Text)),
    row(T::ExposureMode, ExifNs, "ExposureMode", Plain(Text)),
    row(T::WhiteBalance, ExifNs, "WhiteBalance", Plain(Text)),
    row(T::DigitalZoomRatio, ExifNs, "DigitalZoomRatio", Plain(Text)),
    row(
        T::FocalLengthIn35mmFilm,
        ExifNs,
        "FocalLengthIn35mmFilm",
        Plain(Text),
    ),
    row(T::SceneCaptureType, ExifNs, "SceneCaptureType", Plain(Text)),
    row(T::GainControl, ExifNs, "GainControl", Plain(Text)),
    row(T::Contrast, ExifNs, "Contrast", Plain(Text)),
    row(T::Saturation, ExifNs, "Saturation", Plain(Text)),
    row(T::Sharpness, ExifNs, "Sharpness", Plain(Text)),
    row(
        T::DeviceSettingDescription,
        ExifNs,
        "DeviceSettingDescription",
        Record(DeviceSettings),
    ),
    row(
        T::SubjectDistanceRange,
        ExifNs,
        "SubjectDistanceRange",
        Plain(Text),
    ),
    row(T::ImageUniqueId, ExifNs, "ImageUniqueID", Plain(Text)),
    row(T::GpsVersionId, ExifNs, "GPSVersionID", GpsVersion),
    row(
        T::GpsLatitude,
        ExifNs,
        "GPSLatitude",
        GpsCoord(T::GpsLatitudeRef),
    ),
    row(
        T::GpsLongitude,
        ExifNs,
        "GPSLongitude",
        GpsCoord(T::GpsLongitudeRef),
    ),
    row(T::GpsAltitudeRef, ExifNs, "GPSAltitudeRef", Plain(Text)),
    row(T::GpsAltitude, ExifNs, "GPSAltitude", Plain(Text)),
    row(T::GpsTimeStamp, ExifNs, "GPSTimeStamp", GpsTime),
    row(T::GpsSatellites, ExifNs, "GPSSatellites", Plain(Text)),
    row(T::GpsStatus, ExifNs, "GPSStatus", Plain(Text)),
    row(T::GpsMeasureMode, ExifNs, "GPSMeasureMode", Plain(Text)),
    row(T::GpsDop, ExifNs, "GPSDOP", Plain(Text)),
    row(T::GpsSpeedRef, ExifNs, "GPSSpeedRef", Plain(Text)),
    row(T::GpsSpeed, ExifNs, "GPSSpeed", Plain(Text)),
    row(T::GpsTrackRef, ExifNs, "GPSTrackRef", Plain(Text)),
    row(T::GpsTrack, ExifNs, "GPSTrack", Plain(Text)),
    row(
        T::GpsImgDirectionRef,
        ExifNs,
        "GPSImgDirectionRef",
        Plain(Text),
    ),
    row(T::GpsImgDirection, ExifNs, "GPSImgDirection", Plain(Text)),
    row(T::GpsMapDatum, ExifNs, "GPSMapDatum", Plain(Text)),
    row(
        T::GpsDestLatitude,
        ExifNs,
        "GPSDestLatitude",
        GpsCoord(T::GpsDestLatitudeRef),
    ),
    row(
        T::GpsDestLongitude,
        ExifNs,
        "GPSDestLongitude",
        GpsCoord(T::GpsDestLongitudeRef),
    ),
    row(
        T::GpsDestBearingRef,
        ExifNs,
        "GPSDestBearingRef",
        Plain(Text),
    ),
    row(T::GpsDestBearing, ExifNs, "GPSDestBearing", Plain(Text)),
    row(
        T::GpsDestDistanceRef,
        ExifNs,
        "GPSDestDistanceRef",
        Plain(Text),
    ),
    row(T::GpsDestDistance, ExifNs, "GPSDestDistance", Plain(Text)),
    row(
        T::GpsProcessingMethod,
        ExifNs,
        "GPSProcessingMethod",
        CodedText,
    ),
    row(
        T::GpsAreaInformation,
        ExifNs,
        "GPSAreaInformation",
        CodedText,
    ),
    row(T::GpsDifferential, ExifNs, "GPSDifferential", Plain(Text)),
    // ---- Beyond exiv2's table: CIPA DC-010-2026 ----
    // Each row below comes after every exiv2 row, so where two rows share a tag the exiv2 row's
    // property is the one `xmp_to_exif` reads first (see `xmp_to_exif`).
    //
    // DC-010's own targets for three tags exiv2 maps after the MWG guidelines: Table 5 gives
    // `Software` to `xmp:CreatorTool`, Table 12 gives the capture dates to `exif:` (keeping
    // `xmp:CreateDate` only as obsolete). Both targets are written.
    row(T::Software, Xmp, "CreatorTool", Plain(Text)),
    row(
        T::DateTimeOriginal,
        ExifNs,
        "DateTimeOriginal",
        Date(T::SubSecTimeOriginal, T::OffsetTimeOriginal),
    ),
    row(
        T::DateTimeDigitized,
        ExifNs,
        "DateTimeDigitized",
        Date(T::SubSecTimeDigitized, T::OffsetTimeDigitized),
    ),
    // The `exifEX:` properties (Exif 2.21 and later) for the tags gamut-exif catalogues, in
    // DC-010's table order: Table 8, Table 13, Table 14, Table 15, Table 17 and Table 19.
    row(T::Gamma, ExifEx, "Gamma", Plain(Text)),
    row(
        T::PhotographicSensitivity,
        ExifEx,
        "PhotographicSensitivity",
        Plain(First),
    ),
    row(T::SensitivityType, ExifEx, "SensitivityType", Plain(Text)),
    row(
        T::StandardOutputSensitivity,
        ExifEx,
        "StandardOutputSensitivity",
        Plain(Text),
    ),
    row(
        T::RecommendedExposureIndex,
        ExifEx,
        "RecommendedExposureIndex",
        Plain(Text),
    ),
    row(T::IsoSpeed, ExifEx, "ISOSpeed", Plain(Text)),
    row(
        T::IsoSpeedLatitudeYyy,
        ExifEx,
        "ISOSpeedLatitudeyyy",
        Plain(Text),
    ),
    row(
        T::IsoSpeedLatitudeZzz,
        ExifEx,
        "ISOSpeedLatitudezzz",
        Plain(Text),
    ),
    // Exif 3.1 widened `LightSource`'s values; DC-010 keeps `exif:LightSource` as obsolete.
    row(T::LightSource, ExifEx, "LightSource", Plain(Text)),
    row(T::CompositeImage, ExifEx, "CompositeImage", Plain(Text)),
    row(
        T::SourceImageNumberOfCompositeImage,
        ExifEx,
        "SourceImageNumberOfCompositeImage",
        Plain(Seq),
    ),
    row(
        T::SourceExposureTimesOfCompositeImage,
        ExifEx,
        "SourceExposureTimesOfCompositeImage",
        Record(CompositeTimes),
    ),
    row(T::Temperature, ExifEx, "Temperature", Plain(Text)),
    row(T::Humidity, ExifEx, "Humidity", Plain(Text)),
    row(T::Pressure, ExifEx, "Pressure", Plain(Text)),
    row(T::WaterDepth, ExifEx, "WaterDepth", Plain(Text)),
    row(T::Acceleration, ExifEx, "Acceleration", Plain(Text)),
    row(
        T::CameraElevationAngle,
        ExifEx,
        "CameraElevationAngle",
        Plain(Text),
    ),
    // Exif 3.0 made the identifier an ISO/IEC 9834-8 UUID; DC-010 keeps `exif:ImageUniqueID` as
    // obsolete.
    row(T::ImageUniqueId, ExifEx, "ImageUniqueID", Plain(Text)),
    row(T::CameraOwnerName, ExifEx, "CameraOwnerName", Plain(Text)),
    row(T::BodySerialNumber, ExifEx, "BodySerialNumber", Plain(Text)),
    row(
        T::LensSpecification,
        ExifEx,
        "LensSpecification",
        Plain(Seq),
    ),
    row(T::LensMake, ExifEx, "LensMake", Plain(Text)),
    row(T::LensModel, ExifEx, "LensModel", Plain(Text)),
    row(T::LensSerialNumber, ExifEx, "LensSerialNumber", Plain(Text)),
    row(T::ImageTitle, ExifEx, "ImageTitle", Plain(Text)),
    row(T::Photographer, ExifEx, "Photographer", Plain(Text)),
    row(T::ImageEditor, ExifEx, "ImageEditor", Plain(Text)),
    row(T::CameraFirmware, ExifEx, "CameraFirmware", Plain(Text)),
    row(
        T::RawDevelopingSoftware,
        ExifEx,
        "RAWDevelopingSoftware",
        Plain(Text),
    ),
    row(
        T::ImageEditingSoftware,
        ExifEx,
        "ImageEditingSoftware",
        Plain(Text),
    ),
    row(
        T::MetadataEditingSoftware,
        ExifEx,
        "MetadataEditingSoftware",
        Plain(Text),
    ),
    // Exif 3.0 added ellipsoidal heights to `GPSAltitudeRef`; DC-010 keeps
    // `exif:GPSAltitudeRef` as obsolete.
    row(T::GpsAltitudeRef, ExifEx, "GPSAltitudeRef", Plain(Text)),
    row(
        T::GpsHPositioningError,
        ExifNs,
        "GPSHPositioningError",
        Plain(Text),
    ),
    // Table 19 spells the property `InteroprabilityIndex`, a slip for the tag's own name, which
    // is the spelling exiv2's `exifEX` schema (`properties.cpp`) and the earlier DC-010 editions
    // use.
    row(
        T::InteroperabilityIndex,
        ExifEx,
        "InteroperabilityIndex",
        Plain(Text),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_maps_a_distinct_property() {
        for (i, a) in ROWS.iter().enumerate() {
            for b in &ROWS[i + 1..] {
                assert_ne!((a.ns, a.name), (b.ns, b.name));
            }
        }
    }

    #[test]
    fn rows_sharing_a_tag_share_its_conversion_and_name_its_extra_properties_last() {
        // A tag's first row is exiv2's (or, for the `exifEX:`-only tags, DC-010's own); the
        // rows sharing it are DC-010 targets in the section after `GPSDifferential`.
        let tail = ROWS
            .iter()
            .position(|r| r.tag == T::GpsDifferential)
            .unwrap();
        for (i, a) in ROWS.iter().enumerate() {
            for b in ROWS[i + 1..].iter().filter(|b| b.tag == a.tag) {
                assert!(ROWS.iter().position(|r| std::ptr::eq(r, b)).unwrap() > tail);
                let plain = matches!((a.conv, b.conv), (Plain(_), Plain(_)));
                assert!(plain || a.conv == b.conv, "{}", b.name);
            }
        }
    }
}
