//! Strict "deconstruct" decoding: walk the whole TIFF and prove every byte is classified.
//!
//! Ordinary decoding reads the strips/tiles and tags it needs and ignores the rest. For archival
//! / critical use [`deconstruct`] drives the shared structural auditor ([`gamut_ifd::audit`],
//! issue #263) over the entire container — the header, every page IFD and image sub-IFD, every
//! strip/tile/free/embedded-JPEG byte range, and the Exif/GPS metadata sub-IFDs — then layers
//! TIFF tag knowledge on top. The resulting [`DeconstructReport`] carries the byte-level
//! [`SegmentReport`](gamut_ifd::SegmentReport) (every byte typed, or precisely what was not — including the dual-ledger
//! parser cross-check) plus unknown field types, unknown/private tags, and out-of-spec codes.
//!
//! It is **collect-and-report, not fail-fast**: it errors only when the container itself is
//! unreadable (a malformed header or a truncated top-level chain), exactly as
//! [`gamut_ifd::read`] would.

use std::collections::BTreeMap;

use gamut_core::Result;
use gamut_ifd::{
    Anomaly, AuditFinding, DeconstructReport, Ifd, Severity, SkipReason, StandardAuditSpec,
    UnknownFieldType, UnknownTag, Value, audit as ifd_audit,
};

use crate::compression::tiff_compression;
use crate::ifd::{tiff_photometric, tiff_predictor};
use crate::tags;

/// Walks `data` and returns a [`DeconstructReport`] classifying every byte.
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`](gamut_core::ErrorKind::InvalidInput) error only when the
/// container is unreadable (bad header,
/// truncated/looping IFD chain) — the same conditions under which [`gamut_ifd::read`] fails.
/// Unknown tags, unknown field types, out-of-spec codes, and unclassified bytes are reported, not
/// errored.
pub fn deconstruct(data: &[u8]) -> Result<DeconstructReport> {
    // The standard audit spec covers everything TIFF 6.0 locates structurally: the pointer tags
    // (SubIFDs/Exif/GPS/Interop) and the data extents (strips, tiles, free ranges, embedded
    // JPEG) — all u64-native.
    let audit = ifd_audit(data, &StandardAuditSpec)?;
    let mut findings = Findings::default();
    for (page, ifd) in audit.file.ifds.iter().enumerate() {
        findings.check_image_ifd(ifd, page);
    }
    findings.map_audit_findings(&audit.findings);
    Ok(DeconstructReport::new(
        audit.report,
        findings.unknown_fields,
        findings.unknown_tags,
        findings.anomalies,
    ))
}

/// Accumulates the TIFF-level findings over the audited tree.
#[derive(Default)]
struct Findings {
    unknown_fields: Vec<UnknownFieldType>,
    unknown_tags: Vec<UnknownTag>,
    anomalies: Vec<Anomaly>,
}

impl Findings {
    /// Checks an image IFD (a page or an image sub-IFD): its tags, codes, and pixel-structure
    /// coherence, then its image sub-IFDs. Metadata sub-IFDs (Exif/GPS/Interop) belong to a
    /// separate tag namespace, so they are followed (their bytes are already classified by the
    /// audit) but not tag-checked.
    fn check_image_ifd(&mut self, ifd: &Ifd, page: usize) {
        self.check_tags(ifd, page);
        self.check_codes(ifd, page);
        self.check_pixel_structure(ifd, page);
        for group in ifd.sub_ifds() {
            if group.tag == tags::SUB_IFDS {
                for child in &group.ifds {
                    self.check_image_ifd(child, page);
                }
            }
        }
    }

    /// Flags unknown-type entries (preserved verbatim by the parse) and every field whose tag
    /// is not part of the recognised TIFF tag set.
    fn check_tags(&mut self, ifd: &Ifd, page: usize) {
        for field in ifd.fields() {
            if let Value::Unknown(u) = &field.value {
                self.unknown_fields.push(UnknownFieldType::new(
                    page,
                    field.tag,
                    u.type_code(),
                    u.count(),
                ));
            } else if !tags::is_known_tag(field.tag) {
                self.unknown_tags.push(UnknownTag::new(
                    page,
                    field.tag,
                    field.value.type_code(),
                    field.value.count(),
                ));
            }
        }
    }

    /// Flags `Compression`, `PhotometricInterpretation`, and `Predictor` values whose code this
    /// crate does not recognise — TIFF's own sets, so a code only DNG assigns is flagged too.
    fn check_codes(&mut self, ifd: &Ifd, page: usize) {
        if let Some(code) = ifd.get_u32(tags::COMPRESSION)
            && tiff_compression(code).is_err()
        {
            self.anomalies.push(Anomaly::unknown_code(
                page,
                tags::COMPRESSION,
                code,
                "TIFF: unrecognised Compression code",
            ));
        }
        if let Some(code) = ifd.get_u32(tags::PHOTOMETRIC_INTERPRETATION)
            && tiff_photometric(code).is_err()
        {
            self.anomalies.push(Anomaly::unknown_code(
                page,
                tags::PHOTOMETRIC_INTERPRETATION,
                code,
                "TIFF: unrecognised PhotometricInterpretation code",
            ));
        }
        if let Some(code) = ifd.get_u32(tags::PREDICTOR)
            && tiff_predictor(code).is_err()
        {
            self.anomalies.push(Anomaly::unknown_code(
                page,
                tags::PREDICTOR,
                code,
                "TIFF: unrecognised Predictor code",
            ));
        }
    }

    /// Checks the pixel-data structure: the strip/tile extents themselves are claimed by the
    /// audit; this validates their *coherence* (pair present, lengths matching) and flags an
    /// image IFD with no pixel data at all.
    fn check_pixel_structure(&mut self, ifd: &Ifd, page: usize) {
        if ifd.get(tags::TILE_WIDTH).is_some() || ifd.get(tags::TILE_OFFSETS).is_some() {
            self.check_pair(
                ifd,
                page,
                tags::TILE_OFFSETS,
                tags::TILE_BYTE_COUNTS,
                "TIFF: TileOffsets/TileByteCounts length mismatch",
                "TIFF: tiled image missing TileOffsets/TileByteCounts",
            );
        } else if ifd.get(tags::STRIP_OFFSETS).is_some() {
            self.check_pair(
                ifd,
                page,
                tags::STRIP_OFFSETS,
                tags::STRIP_BYTE_COUNTS,
                "TIFF: StripOffsets/StripByteCounts length mismatch",
                "TIFF: image missing StripOffsets/StripByteCounts",
            );
        } else if ifd.get_u32(tags::IMAGE_WIDTH).is_some() {
            self.anomalies.push(Anomaly::structure(
                page,
                "TIFF: image IFD has no strip or tile data",
                Severity::Warning,
            ));
        }
    }

    /// Validates an `(offsets, byte counts)` tag pair, u64-native.
    fn check_pair(
        &mut self,
        ifd: &Ifd,
        page: usize,
        off_tag: u16,
        cnt_tag: u16,
        mismatch: &'static str,
        missing: &'static str,
    ) {
        let (Some(offsets), Some(counts)) = (ifd.get_u64_vec(off_tag), ifd.get_u64_vec(cnt_tag))
        else {
            self.anomalies
                .push(Anomaly::structure(page, missing, Severity::Error));
            return;
        };
        if offsets.len() != counts.len() {
            self.anomalies
                .push(Anomaly::structure(page, mismatch, Severity::Error));
        }
    }

    /// Maps the audit walk's lenient findings onto this crate's anomaly taxonomy.
    ///
    /// A directory's [`AuditFinding::ShadowedEntry`] findings — one per entry its parsed [`Ifd`]
    /// lost to a later entry under the same tag — fold into one [`Anomaly::DuplicateTag`] per
    /// `(directory, tag)`, counting the survivor too, in directory-offset then tag order. The
    /// audit reports them for every directory it decoded; one it could **not** parse is claimed as
    /// no span at all and arrives instead as
    /// [`AuditFinding::SkippedSubIfd`](gamut_ifd::AuditFinding::SkippedSubIfd), an
    /// [`Anomaly::Structure`] of [`Severity::Error`] — so no file is graded
    /// [`is_fully_accounted`](DeconstructReport::is_fully_accounted) on the strength of a
    /// directory nobody read.
    fn map_audit_findings(&mut self, findings: &[AuditFinding]) {
        let mut shadowed: BTreeMap<(u64, u16), usize> = BTreeMap::new();
        for finding in findings {
            match *finding {
                AuditFinding::SkippedSubIfd { page, reason, .. } => {
                    let detail = match reason {
                        SkipReason::Cycle => "TIFF: sub-IFD offset revisited (possible cycle)",
                        SkipReason::TooDeep => "TIFF: sub-IFD nesting too deep",
                        SkipReason::OverBudget => "TIFF: sub-IFD budget exhausted",
                        _ => "TIFF: sub-IFD could not be parsed",
                    };
                    self.anomalies
                        .push(Anomaly::structure(page, detail, Severity::Error));
                }
                AuditFinding::ChainedSubIfd { page, .. } => {
                    self.anomalies.push(Anomaly::structure(
                        page,
                        "TIFF: sub-IFD carries a next-IFD chain",
                        Severity::Warning,
                    ));
                }
                AuditFinding::ShadowedEntry { ifd, tag, .. } => {
                    *shadowed.entry((ifd, tag)).or_default() += 1;
                }
                AuditFinding::NonUtf8Ascii { ifd, tag, .. } => {
                    self.anomalies.push(Anomaly::non_utf8_ascii(ifd, tag));
                }
                AuditFinding::InvalidUtf8 { ifd, tag, .. } => {
                    self.anomalies.push(Anomaly::invalid_utf8(ifd, tag));
                }
                // The finding taxonomy may grow; unrecognised findings are not anomalies.
                _ => {}
            }
        }
        for ((ifd, tag), lost) in shadowed {
            self.anomalies
                .push(Anomaly::duplicate_tag(ifd, tag, lost + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::{Dimensions, EncodeImage, Gray8, ImageRef};
    use gamut_ifd::{ByteOrder, Value, Variant};

    use super::*;
    use crate::encoder::TiffEncoder;
    use crate::writer::{write_image, write_multipage};

    /// Asserts the structural walk classified the whole file — zero tolerance: alignment
    /// padding must come back as typed `Padding` segments, not tolerated gaps.
    fn assert_clean_coverage(r: &DeconstructReport) {
        // Through the public wrapper, not `r.segments` directly. Reaching past it left
        // `DeconstructReport::is_fully_classified` asserted by nothing, so it could be replaced
        // with either constant and the suite stayed green (#110).
        assert!(r.is_fully_classified(), "not fully classified: {r:?}");
        assert!(r.unknown_fields.is_empty(), "unknown fields: {r:?}");
    }

    /// A minimal 2×2 8-bit BlackIsZero grayscale image IFD (the strip tags are filled in by the
    /// writer).
    fn image_ifd() -> Ifd {
        let mut ifd = Ifd::new();
        ifd.set(tags::IMAGE_WIDTH, Value::Short(vec![2]));
        ifd.set(tags::IMAGE_LENGTH, Value::Short(vec![2]));
        ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8]));
        ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![1]));
        ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![1]));
        ifd.set(tags::ROWS_PER_STRIP, Value::Short(vec![2]));
        ifd
    }

    #[test]
    fn encoded_gray_strip_image_is_accounted() {
        for order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
            let dims = Dimensions::new(5, 3).unwrap();
            let pixels: Vec<u8> = (0..15).collect();
            let mut tiff = Vec::new();
            TiffEncoder::new()
                .with_byte_order(order)
                .encode_image(ImageRef::<Gray8>::new(&pixels, dims).unwrap(), &mut tiff)
                .expect("encode");
            let report = deconstruct(&tiff).expect("deconstruct");
            assert_clean_coverage(&report);
            assert!(report.unknown_tags.is_empty(), "{report:?}");
            assert!(report.anomalies.is_empty(), "{report:?}");
            assert!(report.is_fully_accounted(), "{report:?}");
        }
    }

    #[test]
    fn flags_a_directory_that_repeats_a_tag() {
        // The report is this crate's own judge, and it graded a duplicated tag clean — which is
        // why a round trip could not see a writer that emitted a field and a sub-IFD group under
        // one tag. `Ifd` collapses a repeated tag to its last occurrence, so the defect exists
        // only in the raw entry records; libtiff keeps the *first* instead, so which entry
        // survives is a property of the reader rather than of the file.
        //
        // Both sides are asserted, because the anomaly must not fire on a conforming directory:
        // the same image without the extra entry is graded fully accounted.
        let mut child = Ifd::new();
        child.set(1, Value::Ascii("R98".into()));
        let mut plain = image_ifd();
        plain.set_sub_ifd(tags::SUB_IFDS, vec![child.clone()]);
        let clean = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &plain,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let report = deconstruct(&clean).expect("deconstruct");
        assert!(
            !report
                .anomalies
                .iter()
                .any(|a| matches!(a, Anomaly::DuplicateTag { .. })),
            "one entry per tag is a conforming directory: {report:?}"
        );

        // `gamut-ifd`'s setters keep a tag in one store (the later call wins, #601), so the
        // duplicate is built the one way still open: a group attached under a free tag and
        // retagged in place through `sub_ifds_mut`.
        let mut repeated = image_ifd();
        repeated.set(tags::SUB_IFDS, Value::Short(vec![7]));
        repeated.set_sub_ifd(u16::MAX, vec![child]);
        repeated.sub_ifds_mut()[0].tag = tags::SUB_IFDS;
        let duplicated = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &repeated,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let report = deconstruct(&duplicated).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::DuplicateTag { tag, entries, severity: Severity::Error, .. }
                    if *tag == tags::SUB_IFDS && *entries == 2
            )),
            "two entries under one tag must be graded: {report:?}"
        );
        assert!(!report.is_fully_accounted(), "{report:?}");
    }

    #[test]
    fn flags_unknown_private_tag() {
        let mut ifd = image_ifd();
        ifd.set(0x9999, Value::Long(vec![42])); // private/unknown tag, inline LONG
        let bytes = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &ifd,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert_clean_coverage(&report); // the unknown tag's bytes are still classified
        assert!(
            report
                .unknown_tags
                .iter()
                .any(|u| u.tag == 0x9999 && u.page == 0),
            "{report:?}"
        );
        // Unknown tags fail the strict verdict but not the byte-classification one.
        assert!(!report.is_fully_accounted());
    }

    #[test]
    fn flags_unknown_field_type_entry() {
        // An entry with an unrecognised field-type code (0xF0): preserved verbatim by the parse,
        // reported here — and, its (hypothetical) out-of-line payload being unsizable, the file
        // still classifies fully because this word is inline-plausible garbage pointing nowhere.
        let mut bytes = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &image_ifd(),
            &[vec![0u8; 4]],
        )
        .expect("write");
        // Patch the first entry's type code (bytes 10..12 hold IFD0's first entry tag; type at
        // +2). Locate the first entry: header(8) + count(2) => entry at 10, type at 12.
        bytes[12] = 0xF0;
        bytes[13] = 0x00;
        let report = deconstruct(&bytes).expect("deconstruct");
        assert_eq!(report.unknown_fields.len(), 1, "{report:?}");
        assert_eq!(report.unknown_fields[0].type_code, 0xF0);
        assert!(!report.is_fully_accounted());
    }

    #[test]
    fn flags_unknown_compression_code() {
        let mut ifd = image_ifd();
        ifd.set(tags::COMPRESSION, Value::Short(vec![999])); // not a recognised Compression code
        let bytes = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &ifd,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::UnknownCode { tag, code, .. }
                    if *tag == tags::COMPRESSION && *code == 999
            )),
            "{report:?}"
        );
    }

    /// An unknown `Predictor` (317) code is flagged; a recognised one is not. `gamut-dng`'s
    /// deconstruct does not check `Predictor` at all, and pins that difference on its side.
    #[test]
    fn check_codes_flags_an_unknown_predictor_only() {
        let mut ifd = Ifd::new();
        ifd.set(tags::PREDICTOR, Value::Short(vec![99]));
        let mut findings = Findings::default();
        findings.check_codes(&ifd, 3);
        assert_eq!(
            findings.anomalies,
            [Anomaly::unknown_code(
                3,
                tags::PREDICTOR,
                99,
                "TIFF: unrecognised Predictor code",
            )]
        );

        ifd.set(tags::PREDICTOR, Value::Short(vec![2]));
        let mut findings = Findings::default();
        findings.check_codes(&ifd, 3);
        assert_eq!(findings.anomalies, []);
    }

    /// An unknown `PhotometricInterpretation` (262) code is flagged; a recognised one is not.
    #[test]
    fn check_codes_flags_an_unknown_photometric_interpretation_only() {
        let mut ifd = Ifd::new();
        ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![99]));
        let mut findings = Findings::default();
        findings.check_codes(&ifd, 3);
        assert_eq!(
            findings.anomalies,
            [Anomaly::unknown_code(
                3,
                tags::PHOTOMETRIC_INTERPRETATION,
                99,
                "TIFF: unrecognised PhotometricInterpretation code",
            )]
        );

        ifd.set(tags::PHOTOMETRIC_INTERPRETATION, Value::Short(vec![1]));
        let mut findings = Findings::default();
        findings.check_codes(&ifd, 3);
        assert_eq!(findings.anomalies, []);
    }

    /// An IFD that claims to be tiled but carries no tile data is diagnosed *as tiled*.
    ///
    /// `check_pixel_structure` enters the tile branch on `TileWidth` **or** `TileOffsets`, and the
    /// `||` is the whole point: a half-present pair is exactly the malformation the audit exists to
    /// name. Mutated to `&&`, an IFD with only `TileWidth` falls through to the strip branch and
    /// then to the generic "no strip or tile data" warning -- a different, vaguer diagnosis of the
    /// same file, and a `Warning` where the truth is an `Error`.
    ///
    /// Every tile fixture in the suite was well-formed, so nothing distinguished the two (#110).
    #[test]
    fn flags_a_tiled_ifd_that_carries_no_tile_data() {
        let mut ifd = image_ifd();
        ifd.set(tags::TILE_WIDTH, Value::Short(vec![16]));
        // Deliberately no TileOffsets/TileByteCounts, and no strip offsets either: the IFD says
        // "tiled" and then provides nothing.
        let bytes = gamut_ifd::write(&gamut_ifd::TiffFile::new(
            ByteOrder::LittleEndian,
            Variant::Classic,
            vec![ifd],
        ))
        .expect("write");

        let report = deconstruct(&bytes).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure {
                    detail: "TIFF: tiled image missing TileOffsets/TileByteCounts",
                    severity: Severity::Error,
                    ..
                }
            )),
            "expected the tiled diagnosis, got {report:?}"
        );
    }

    /// A self-pointing sub-IFD is diagnosed as a cycle, not merely as unparseable.
    ///
    /// `map_audit_findings` translates the audit walk's findings into this crate's anomaly
    /// taxonomy, and until these three tests nothing produced an `AuditFinding` at all -- the
    /// whole function could be replaced with `()` and the suite stayed green (#110, #490). The
    /// detail string is asserted rather than the variant, because deleting the `Cycle` arm falls
    /// through to the generic "could not be parsed" and stays an `Anomaly::Structure` either way.
    #[test]
    fn diagnoses_a_sub_ifd_cycle() {
        // Root @8 points at the child @26, whose own SubIFDs pointer aims back at 26.
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, //
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, //
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ];
        let report = deconstruct(data).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure { detail, severity: Severity::Error, .. }
                    if detail.contains("possible cycle")
            )),
            "{report:?}"
        );
    }

    /// A sub-IFD carrying a next-IFD chain is out of spec, and only a warning.
    #[test]
    fn diagnoses_a_chained_sub_ifd() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, //
            0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // 330 -> 26
            0x00, 0x00, 0x00, 0x00, //
            0x01, 0x00, // child A @ 26
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, //
            0x2c, 0x00, 0x00, 0x00, // next = 44, out of spec for a sub-IFD
            0x01, 0x00, // child B @ 44
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, //
            0x00, 0x00, 0x00, 0x00,
        ];
        let report = deconstruct(data).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure { detail, severity: Severity::Warning, .. }
                    if detail.contains("next-IFD chain")
            )),
            "{report:?}"
        );
    }

    /// Nesting past the audit's depth guard is diagnosed as too deep, not as a parse failure.
    #[test]
    fn diagnoses_sub_ifd_nesting_that_is_too_deep() {
        let mut ifd = Ifd::new();
        ifd.set(tags::IMAGE_WIDTH, Value::Short(vec![1]));
        for _ in 0..20 {
            let mut parent = Ifd::new();
            parent.set_sub_ifd(tags::SUB_IFDS, vec![ifd]);
            ifd = parent;
        }
        let bytes = gamut_ifd::write(&gamut_ifd::TiffFile::new(
            ByteOrder::LittleEndian,
            Variant::Classic,
            vec![ifd],
        ))
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure { detail, severity: Severity::Error, .. }
                    if detail.contains("too deep")
            )),
            "{report:?}"
        );
    }

    /// A sub-IFD target the audit skipped because the walk had spent its directory budget is
    /// reported as budget exhaustion, not as a target that could not be parsed: it was never
    /// attempted.
    ///
    /// Driven through `map_audit_findings` directly rather than a file, because reaching the
    /// budget end to end takes 65,536 parsed sub-IFDs, and `gamut-ifd`'s own audit test already
    /// pins that the walk emits `SkipReason::OverBudget` there; what this crate owns is only the
    /// mapping. Deleting the `OverBudget` arm falls through to "could not be parsed".
    #[test]
    fn map_audit_findings_reports_an_over_budget_sub_ifd_as_budget_exhausted() {
        let mut findings = Findings::default();
        findings.map_audit_findings(&[AuditFinding::SkippedSubIfd {
            page: 0,
            tag: tags::SUB_IFDS,
            offset: 26,
            reason: SkipReason::OverBudget,
        }]);
        assert_eq!(
            findings.anomalies,
            [Anomaly::structure(
                0,
                "TIFF: sub-IFD budget exhausted",
                Severity::Error,
            )]
        );
    }

    /// A sub-IFD the audit could not parse is reported by the audit, not lost to the
    /// duplicate-tag findings, which only a decoded directory produces.
    #[test]
    fn an_unparsable_sub_ifd_is_reported_rather_than_silently_skipped() {
        // Duplicate tags arrive as `AuditFinding::ShadowedEntry`, which the audit records only for
        // a directory it decoded: a directory it could not parse yields none, and arrives as
        // `AuditFinding::SkippedSubIfd` instead. The cycle and depth guards have their own reasons (`SkipReason::Cycle`
        // and `TooDeep`); this is the plain unreadable target, the reason a truncated or hostile
        // file gives, and the file must not be graded fully accounted on the strength of a
        // directory nobody read.
        let mut ifd = image_ifd();
        ifd.set(tags::SUB_IFDS, Value::Long(vec![0xFFFF_FF00]));
        let bytes = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &ifd,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure { detail, severity: Severity::Error, .. }
                    if detail.contains("could not be parsed")
            )),
            "an unreadable sub-IFD target must be reported: {report:?}"
        );
        assert!(
            !report.is_fully_accounted(),
            "a file with a directory nobody read is not fully accounted: {report:?}"
        );
    }

    #[test]
    fn flags_strip_offset_count_mismatch() {
        // Two offsets but one byte count: a structural defect the deconstruct must surface.
        let mut ifd = image_ifd();
        ifd.set(tags::STRIP_OFFSETS, Value::Long(vec![1000, 2000]));
        ifd.set(tags::STRIP_BYTE_COUNTS, Value::Long(vec![4]));
        // Write with no real strips so the writer does not overwrite our deliberate mismatch.
        let bytes = gamut_ifd::write(&gamut_ifd::TiffFile::new(
            ByteOrder::LittleEndian,
            Variant::Classic,
            vec![ifd],
        ))
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure {
                    severity: Severity::Error,
                    ..
                }
            )),
            "{report:?}"
        );
        // The other half of the verdict, and the only fixture in the suite that reaches it: the
        // strips are declared at offset 1000 in a file far shorter than that, so the walk records
        // an out-of-bounds segment and the archival claim is false. Without this the *negative*
        // side of `is_fully_classified` was never observed at all.
        assert!(
            !report.is_fully_classified(),
            "a strip past EOF must fail the archival verdict: {report:?}"
        );
        assert_eq!(report.segments.out_of_bounds.len(), 1, "{report:?}");
    }

    /// Two entries legitimately sharing one out-of-line value (TIFF permits it) is informational
    /// sharing, not an overlap conflict.
    #[test]
    fn shared_out_of_line_value_is_not_a_conflict() {
        // Hand-build: two LONG[2] entries whose value offsets both point at the same 8 bytes.
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x02, 0x00, // 2 entries
            0x10, 0x27, 0x04, 0x00, 0x02, 0x00, 0x00, 0x00, 0x26, 0x00, 0x00,
            0x00, // tag 10000 LONG[2] @ 38
            0x11, 0x27, 0x04, 0x00, 0x02, 0x00, 0x00, 0x00, 0x26, 0x00, 0x00,
            0x00, // tag 10001 LONG[2] @ 38 (shared)
            0x00, 0x00, 0x00, 0x00, // next = 0
            0x2a, 0x00, 0x00, 0x00, 0x2b, 0x00, 0x00, 0x00, // the shared value @ 38
        ];
        let report = deconstruct(data).expect("deconstruct");
        assert!(report.segments.conflicts.is_empty(), "{report:?}");
        assert_eq!(report.segments.shared.len(), 1, "{report:?}");
        assert!(report.segments.is_fully_classified(), "{report:?}");
    }

    /// A Latin-1 field is a warning that names its directory, and not a failed deconstruct — in a
    /// metadata sub-IFD too, whose tags the codec does not check itself — and in both string types.
    #[test]
    fn flags_a_string_field_that_is_not_utf8_as_a_warning() {
        let mut exif = Ifd::new();
        exif.set(42032, Value::NonUtf8Ascii(b"Jos\xE9\0".to_vec())); // CameraOwnerName
        exif.set(42036, Value::InvalidUtf8(b"Jos\xE9\0".to_vec())); // LensModel
        let mut ifd = image_ifd();
        ifd.set(tags::ARTIST, Value::NonUtf8Ascii(b"Jos\xE9\0".to_vec()));
        ifd.set_sub_ifd(tags::EXIF_IFD, vec![exif]);
        let bytes = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &ifd,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let exif_at = gamut_ifd::read(&bytes).expect("read").ifds[0]
            .get_u32(tags::EXIF_IFD)
            .expect("the Exif pointer");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert_clean_coverage(&report);
        assert_eq!(
            report.anomalies,
            [
                Anomaly::non_utf8_ascii(8, tags::ARTIST),
                Anomaly::non_utf8_ascii(exif_at.into(), 42032),
                Anomaly::invalid_utf8(exif_at.into(), 42036),
            ]
        );
    }

    #[test]
    fn multipage_is_accounted() {
        let pages = [
            (image_ifd(), vec![vec![0u8; 4]]),
            (image_ifd(), vec![vec![1u8; 4]]),
        ];
        let bytes =
            write_multipage(ByteOrder::LittleEndian, Variant::Classic, &pages).expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert_clean_coverage(&report);
        assert!(report.unknown_tags.is_empty(), "{report:?}");
        assert!(report.anomalies.is_empty(), "{report:?}");
    }

    #[test]
    fn follows_and_accounts_an_exif_subifd() {
        // The writer lays out an Exif sub-IFD reached through the ExifIFD pointer; the deconstruct
        // must follow it and account its bytes, and must NOT mis-flag its EXIF-namespace tag
        // (ExposureTime, 33434) as an unknown TIFF tag.
        let mut exif = Ifd::new();
        exif.set(33434, Value::Rational(vec![(1, 100)])); // ExposureTime — EXIF namespace
        let mut ifd = image_ifd();
        ifd.set_sub_ifd(tags::EXIF_IFD, vec![exif]);
        let bytes = write_image(
            ByteOrder::LittleEndian,
            Variant::Classic,
            &ifd,
            &[vec![0u8; 4]],
        )
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert_clean_coverage(&report);
        assert!(report.unknown_tags.is_empty(), "{report:?}");
        assert!(report.anomalies.is_empty(), "{report:?}");
    }

    #[test]
    fn image_ifd_without_pixel_data_warns() {
        // An image IFD (has ImageWidth) with neither strips nor tiles is flagged as a warning.
        let mut ifd = Ifd::new();
        ifd.set(tags::IMAGE_WIDTH, Value::Short(vec![2]));
        ifd.set(tags::IMAGE_LENGTH, Value::Short(vec![2]));
        let bytes = gamut_ifd::write(&gamut_ifd::TiffFile::new(
            ByteOrder::LittleEndian,
            Variant::Classic,
            vec![ifd],
        ))
        .expect("write");
        let report = deconstruct(&bytes).expect("deconstruct");
        assert!(
            report.anomalies.iter().any(|a| matches!(
                a,
                Anomaly::Structure {
                    severity: Severity::Warning,
                    ..
                }
            )),
            "{report:?}"
        );
    }
}
