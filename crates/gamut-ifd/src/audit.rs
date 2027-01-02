//! The shared structural byte-completeness auditor (issue #263).
//!
//! [`audit`] walks a whole TIFF-family stream — header, the top-level IFD chain, every sub-IFD
//! reached through the spec's pointer tags, and every data extent the spec's tags locate — over
//! a [`Tracked`] source, collecting typed claims into a [`SegmentMap`] and finishing with the
//! dual-ledger cross-check. The result classifies **every byte** of the file, or reports
//! precisely what could not be classified.
//!
//! The walk is **lenient where the file is at fault** (an unparseable or cyclic sub-IFD becomes
//! an [`AuditFinding`], its bytes simply stay unclassified) and **strict where the parser is at
//! fault** (the dual-ledger invariants). It errors only where [`read`](crate::read) would: an
//! unreadable header or top-level chain — or on a transport failure.
//!
//! Codecs supply tag knowledge through [`AuditSpec`]; the [`StandardAuditSpec`] covers the
//! structural tags every TIFF-family file shares (strips, tiles, free ranges, embedded JPEG).
//! A codec reports what its own tag knowledge finds on top of an audit in the shared
//! [`DeconstructReport`] vocabulary.

mod report;
mod walk;

use gamut_core::Result;
pub use report::{Anomaly, DeconstructReport, Severity, UnknownFieldType, UnknownTag};

use self::walk::{embedded_chain, walk_tree};
use crate::segment::{Claim, DataLabel, SegmentMap, SegmentReport, SpanKind};
use crate::source::ReadAt;
use crate::stream::IfdReader;
use crate::track::Tracked;
use crate::{Ifd, TiffFile, tags};

/// The codec-supplied tag knowledge an [`audit`] walk needs. Everything has a default, so a
/// plain-TIFF audit is [`StandardAuditSpec`]; a codec overrides to add its own pointer tags or
/// data carriers.
pub trait AuditSpec {
    /// The pointer tags followed as sub-IFD graphs (default:
    /// [`tags::STANDARD_POINTER_TAGS`]).
    fn pointer_tags(&self) -> &[u16] {
        tags::STANDARD_POINTER_TAGS
    }

    /// Reports every data extent `ifd`'s tag values locate, as `sink(offset, len, label)`
    /// calls. The default reports the standard structural carriers via
    /// [`standard_data_extents`]; an override that still wants those should call it too.
    fn data_extents(&self, ifd: &Ifd, sink: &mut dyn FnMut(u64, u64, DataLabel)) {
        standard_data_extents(ifd, sink);
    }
}

/// The default [`AuditSpec`]: standard pointer tags, standard data extents.
#[derive(Debug, Clone, Copy, Default)]
pub struct StandardAuditSpec;

impl AuditSpec for StandardAuditSpec {}

/// Reports the data extents the **structural** tag pairs locate — strips, tiles, free ranges,
/// and the embedded-JPEG range — as `sink(offset, len, label)` calls, u64-native (BigTIFF
/// extents past 4 GiB coerce losslessly).
///
/// Offset/count arrays are paired index-wise; a length mismatch leaves the unpaired tail
/// unclaimed (so its bytes surface as unclassified — the codec's audit layer reports the
/// mismatch itself).
pub fn standard_data_extents(ifd: &Ifd, sink: &mut dyn FnMut(u64, u64, DataLabel)) {
    let pairs = [
        (
            tags::STRIP_OFFSETS,
            tags::STRIP_BYTE_COUNTS,
            DataLabel::Strip,
        ),
        (tags::TILE_OFFSETS, tags::TILE_BYTE_COUNTS, DataLabel::Tile),
        (
            tags::JPEG_INTERCHANGE_FORMAT,
            tags::JPEG_INTERCHANGE_FORMAT_LENGTH,
            DataLabel::JpegInterchange,
        ),
        (tags::FREE_OFFSETS, tags::FREE_BYTE_COUNTS, DataLabel::Free),
    ];
    for (off_tag, len_tag, label) in pairs {
        let (Some(offsets), Some(lens)) = (ifd.get_u64_vec(off_tag), ifd.get_u64_vec(len_tag))
        else {
            continue;
        };
        for (&offset, &len) in offsets.iter().zip(&lens) {
            sink(offset, len, label);
        }
    }
}

/// Why a sub-IFD pointer target was skipped.
///
/// `#[non_exhaustive]`: further reasons can be added without a breaking change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SkipReason {
    /// The target could not be parsed as a directory.
    Unparseable,
    /// The target offset was already visited — a pointer cycle.
    Cycle,
    /// The target lies beyond the nesting depth guard.
    TooDeep,
    /// The walk had already parsed its whole sub-IFD budget — 65,536 directories across every
    /// page, the bound [`read_tree`](crate::IfdReader::read_tree) also refuses past — so this target and
    /// every later one is skipped rather than parsed.
    OverBudget,
}

/// A lenient observation the audit walk made about the *file* (as opposed to the byte-level
/// verdicts in the [`SegmentReport`]).
///
/// `#[non_exhaustive]`: further findings can be added without a breaking change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuditFinding {
    /// A sub-IFD pointer target that could not be followed; its bytes stay unclassified.
    SkippedSubIfd {
        /// The top-level page the pointer was reached from.
        page: usize,
        /// The pointer tag that named the target.
        tag: u16,
        /// The target offset.
        offset: u64,
        /// Why the target was skipped.
        reason: SkipReason,
    },
    /// A followed sub-IFD carried a non-zero next-IFD link — out of spec for the standard
    /// pointer tags. The chained directory was followed, accounted, and appended to the same
    /// pointer group.
    ChainedSubIfd {
        /// The top-level page the pointer was reached from.
        page: usize,
        /// The pointer tag whose target carried the chain.
        tag: u16,
        /// The directory whose next-IFD link was non-zero.
        offset: u64,
    },
    /// A directory carried more than one entry under `tag`, and this entry is one the decoded
    /// [`Ifd`] does **not** hold: a duplicate tag keeps its *last* occurrence (see
    /// [`IfdReader::decode_ifd`]), so every earlier one is shadowed — one finding per shadowed
    /// entry, so a tag written three times yields two.
    ///
    /// TIFF 6.0 §2 gives a directory one entry per tag, so the file is out of spec, and which
    /// entry survives is a property of the reader rather than of the file (libtiff keeps the
    /// first). Only the *field* is lost: an out-of-line value the shadowed entry pointed at was
    /// still read and claimed as a [`SpanKind::Value`] of its directory, so its bytes stay
    /// classified.
    ///
    /// **Round trip.** The [`Ifd`] holds one value per tag by construction, so writing it back
    /// emits only the survivor: `write(read(x))` drops every shadowed entry, and this finding is
    /// the only record that it existed. Nothing re-emits a duplicate — the writer cannot.
    ShadowedEntry {
        /// The offset of the directory carrying the duplicate — the identity
        /// [`SpanKind::IfdBody`] uses, so a finding in a metadata sub-IFD several levels below a
        /// page is named exactly.
        ifd: u64,
        /// The repeated tag.
        tag: u16,
        /// The offset of the shadowed entry's own record within that directory
        /// ([`RawEntry::offset`](crate::RawEntry::offset)).
        offset: u64,
    },
    /// A directory entry whose value could not be read — its count overflows, its value offset
    /// or span lies outside the source, or its bytes do not decode as its field type (a `UTF8`
    /// field that is not UTF-8) — so a recovering decode skipped it and kept the rest of the
    /// directory.
    ///
    /// Emitted only by [`IfdReader::decode_ifd_lenient`](crate::IfdReader::decode_ifd_lenient);
    /// every other decode fails the whole directory on such an entry, and the [`audit`] walk
    /// never records one. The finding names the entry and not the precise defect: calling
    /// [`IfdReader::value`](crate::IfdReader::value) on the same [`RawEntry`](crate::RawEntry)
    /// reproduces the exact error.
    ///
    /// **Round trip.** The decoded [`Ifd`] simply lacks the field, so writing it back emits the
    /// directory without it: `write` never re-emits a value nobody could read, and this finding is
    /// the only record that the entry existed.
    UnreadableEntry {
        /// The offset of the directory carrying the entry — the identity
        /// [`SpanKind::IfdBody`] uses.
        ifd: u64,
        /// The entry's tag.
        tag: u16,
        /// The offset of the entry's own record within that directory
        /// ([`RawEntry::offset`](crate::RawEntry::offset)).
        offset: u64,
    },
    /// An `ASCII` field of a decoded directory whose bytes are not UTF-8. TIFF 6.0 §2 allows only
    /// 7-bit codes there, so the file is out of spec; the field is kept verbatim, as
    /// [`Value::NonUtf8Ascii`](crate::Value::NonUtf8Ascii), and the walk goes on.
    ///
    /// Recorded only by the [`audit`] walks. A plain decode says the same through the value itself,
    /// and [`DecodedIfd::findings`](crate::DecodedIfd::findings) names only entries the directory
    /// does *not* hold. An entry that a later duplicate shadows is a
    /// [`ShadowedEntry`](Self::ShadowedEntry) alone.
    ///
    /// **Round trip.** Nothing is lost: writing the [`Ifd`] back emits the field byte for byte.
    NonUtf8Ascii {
        /// The offset of the directory carrying the field — the identity [`SpanKind::IfdBody`]
        /// uses.
        ifd: u64,
        /// The field's tag.
        tag: u16,
        /// The offset of the entry's own record within that directory
        /// ([`RawEntry::offset`](crate::RawEntry::offset)).
        offset: u64,
    },
}

/// A completed structural audit: the parsed tree, the byte-level report, and the walk's
/// lenient findings.
///
/// `#[non_exhaustive]` so the audit can report more; only [`audit`] builds one.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Audit {
    /// The parsed stream, with the spec's pointer tags resolved into sub-IFD groups (like
    /// [`read_tree`](crate::IfdReader::read_tree); a skipped target leaves its group incomplete — see
    /// [`AuditFinding::SkippedSubIfd`]).
    pub file: TiffFile,
    /// The byte-level verdict: every byte classified, or precisely what was not.
    pub report: SegmentReport,
    /// Lenient file-level observations made during the walk.
    pub findings: Vec<AuditFinding>,
}

/// Audits `source` for byte completeness: parses the whole tree under a [`Tracked`] read
/// ledger, claims every structure and declared data extent, classifies padding from the actual
/// bytes, and cross-checks the dual-ledger invariants.
///
/// This is the one-shot form of [`Auditor`] — use the latter when a codec must also account
/// structures the generic walk cannot know (embedded IFD streams, codec-private blocks).
///
/// # Errors
///
/// Returns an [`ErrorKind::InvalidInput`] error only when the container is unreadable (bad header,
/// unreadable top-level chain) — the same conditions as [`read`](crate::read) — or an
/// [`ErrorKind::Io`] error on a transport failure. File defects inside sub-IFDs are findings, not
/// errors.
///
/// [`ErrorKind::InvalidInput`]: gamut_core::ErrorKind::InvalidInput
/// [`ErrorKind::Io`]: gamut_core::ErrorKind::Io
pub fn audit<S: ReadAt>(source: S, spec: &dyn AuditSpec) -> Result<Audit> {
    let mut auditor = Auditor::new(source)?;
    let file = auditor.walk(spec)?;
    let AuditOutcome { report, findings } = auditor.finish()?;
    Ok(Audit {
        file,
        report,
        findings,
    })
}

/// What [`Auditor::finish`] returns: an [`Audit`] without the tree, which the codec driving the
/// [`Auditor`] already holds from [`walk`](Auditor::walk).
///
/// `#[non_exhaustive]` so the outcome can report more; only [`Auditor::finish`] builds one.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AuditOutcome {
    /// The byte-level verdict: every byte classified, or precisely what was not.
    pub report: SegmentReport,
    /// Lenient file-level observations made during the walk, with any the codec
    /// [`record`](Auditor::record)ed.
    pub findings: Vec<AuditFinding>,
}

/// An in-progress byte-completeness audit, for codecs that must account structures the generic
/// walk cannot know.
///
/// The one-shot [`audit`] covers TIFF-family structure; a codec with **embedded IFD streams**
/// (a DNG camera profile, a vendor maker note) or private binary blocks drives the pieces
/// itself: [`walk`](Self::walk) the main structure, [`claim`](Self::claim) extra ranges or
/// [`walk_embedded`](Self::walk_embedded) rebased directory chains, then
/// [`finish`](Self::finish) into the dual-ledger-checked report.
#[derive(Debug)]
pub struct Auditor<S> {
    tracked: Tracked<S>,
    map: SegmentMap,
    findings: Vec<AuditFinding>,
    /// The source's length: the copy budget every walk of this audit shares.
    file_len: u64,
    /// The bytes of that budget the walks so far have charged (see
    /// [`IfdReader`]'s copy budget). One budget for the whole audit, so a codec that walks many
    /// embedded chains — a DNG naming one camera profile again and again — cannot multiply the
    /// copies by the number of walks.
    spent: u64,
}

impl<S: ReadAt> Auditor<S> {
    /// Starts an audit over `source`, wrapping it in a [`Tracked`] read ledger.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Io`] error if the source's length cannot be determined.
    ///
    /// [`ErrorKind::Io`]: gamut_core::ErrorKind::Io
    pub fn new(source: S) -> Result<Self> {
        let mut tracked = Tracked::new(source);
        let file_len = tracked.len()?;
        Ok(Self {
            tracked,
            map: SegmentMap::new(file_len),
            findings: Vec::new(),
            file_len,
            spent: 0,
        })
    }

    /// Walks the main structure — header, top-level chain, the spec's sub-IFD graph, and its
    /// declared data extents — returning the resolved tree. Every directory it decodes reports
    /// its shadowed duplicate-tag entries as [`AuditFinding::ShadowedEntry`], and its `ASCII`
    /// fields that are not UTF-8 as [`AuditFinding::NonUtf8Ascii`].
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`] error when the container is unreadable, like
    /// [`read`](crate::read); sub-IFD defects become findings.
    ///
    /// [`ErrorKind::InvalidInput`]: gamut_core::ErrorKind::InvalidInput
    pub fn walk(&mut self, spec: &dyn AuditSpec) -> Result<TiffFile> {
        let mut reader = IfdReader::open(&mut self.tracked)?.with_budget(self.spent, self.file_len);
        let walked = walk_tree(&mut reader, &mut self.map, &mut self.findings, spec);
        self.spent = reader.spent();
        walked
    }

    /// Reads bytes through the tracked source — how a codec sniffs an embedded structure's
    /// header. The read lands in the ledger, so it must be matched by a [`claim`](Self::claim).
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`] error if the range lies outside the source, or an
    /// [`ErrorKind::Io`] error on a transport failure.
    ///
    /// [`ErrorKind::InvalidInput`]: gamut_core::ErrorKind::InvalidInput
    /// [`ErrorKind::Io`]: gamut_core::ErrorKind::Io
    pub fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.tracked.read_exact_at(offset, buf)
    }

    /// Claims an extra byte range the codec knows structurally (a private header, a
    /// codec-specific block).
    pub fn claim(&mut self, start: u64, len: u64, kind: SpanKind, provenance: Claim) {
        self.map.claim(start, len, kind, provenance);
    }

    /// Records a lenient file-level finding alongside the walk's own.
    pub fn record(&mut self, finding: AuditFinding) {
        self.findings.push(finding);
    }

    /// Walks a **bare directory chain embedded at `base`** — a stream whose internal offsets
    /// are relative to its own start (a DNG camera profile after its 8-byte header, a vendor
    /// maker-note mini-IFD) — claiming every directory body and value at its physical position.
    /// `first_ifd` is the chain's first directory offset *within* the stream. The chain's
    /// [`AuditFinding::ShadowedEntry`] and [`AuditFinding::NonUtf8Ascii`] findings are recorded at
    /// physical positions too, and — like its claims — only when the whole chain parses.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::InvalidInput`] error if the embedded chain is unreadable, loops, or
    /// runs away — the caller decides whether that is a finding or an error.
    ///
    /// [`ErrorKind::InvalidInput`]: gamut_core::ErrorKind::InvalidInput
    pub fn walk_embedded(
        &mut self,
        base: u64,
        first_ifd: u64,
        order: crate::ByteOrder,
        variant: crate::Variant,
    ) -> Result<Vec<Ifd>> {
        let mut view = (&mut self.tracked).rebased(base);
        let logical_len = view.len()?;
        let mut sub = SegmentMap::new(logical_len);
        // The whole file's budget, not the view's: the chain's bytes are the file's bytes.
        let mut reader = IfdReader::with_layout(&mut view, order, variant)
            .with_budget(self.spent, self.file_len);
        let walked = embedded_chain(&mut reader, first_ifd, &mut sub, base);
        self.spent = reader.spent();
        let (ifds, mut found) = walked?;
        // Like the claims, the chain's findings land only once the whole chain parsed — and they
        // were recorded at physical offsets, since a stream-relative offset names nothing in the
        // file being audited.
        self.map.merge_shifted(sub, base);
        self.findings.append(&mut found);
        Ok(ifds)
    }

    /// Finishes the audit: cross-checks the read ledger against the claims, classifies padding
    /// from the actual bytes, names whatever bytes the file's own structures still do not
    /// account for by position, and returns the report with the accumulated findings.
    ///
    /// The two classification passes run in that order so all-zero word padding keeps its
    /// specific kind and only the genuinely unaccounted remainder becomes a preamble,
    /// interstitial or trailer — see [`SegmentReport::classify_unclaimed`]. Real camera files
    /// routinely carry all three; the dual-ledger invariants still fail the verdict on an actual
    /// parser defect.
    ///
    /// The naming pass is **skipped entirely** when the walk recorded an
    /// [`AuditFinding::SkippedSubIfd`]: bytes the walker admits it never reached are the
    /// walker's failure, not the file's, and must stay unclassified so the verdict says so.
    ///
    /// # Errors
    ///
    /// Returns an [`ErrorKind::Io`] error if the source fails while padding candidates are
    /// inspected.
    ///
    /// [`ErrorKind::Io`]: gamut_core::ErrorKind::Io
    pub fn finish(mut self) -> Result<AuditOutcome> {
        let mut report = self.map.finish(Some(self.tracked.ledger()));
        report.classify_padding(&mut self.tracked)?;
        let walked_everything = !self
            .findings
            .iter()
            .any(|f| matches!(f, AuditFinding::SkippedSubIfd { .. }));
        if walked_everything {
            report.classify_unclaimed();
        }
        Ok(AuditOutcome {
            report,
            findings: self.findings,
        })
    }
}

#[cfg(test)]
mod tests {
    use gamut_core::ErrorKind;

    use super::*;
    use crate::{ByteOrder, IfdReader, Value, Variant, align_word, write};

    /// The sub-IFD tree walk the audit's tree is compared against.
    fn read_tree(data: &[u8], pointer_tags: &[u16]) -> Result<TiffFile> {
        IfdReader::open(data)?.read_tree(pointer_tags)
    }

    fn classic_le(ifds: Vec<Ifd>) -> Vec<u8> {
        write(&TiffFile {
            order: ByteOrder::LittleEndian,
            variant: Variant::Classic,
            ifds,
        })
        .expect("write")
    }

    /// A written tree with appended strip data audits to full classification: structure via
    /// Parsed claims, strips via Declared extents, alignment via padding classification.
    #[test]
    fn audit_classifies_a_tree_with_strip_data() {
        let strip = [9u8, 8, 7, 6, 5];
        let build = |strip_at: u64| {
            let mut exif = Ifd::new();
            exif.set(33434, Value::Rational(vec![(1, 200)]));
            let mut root = Ifd::new();
            root.set(256, Value::Short(vec![640]));
            root.set(270, Value::Ascii("odd".to_owned())); // odd length: forces padding
            root.set(273, Value::Long(vec![strip_at as u32]));
            root.set(279, Value::Long(vec![strip.len() as u32]));
            root.set_sub_ifd(tags::EXIF_IFD, vec![exif]);
            root
        };
        // Structural determinism: measure with a placeholder, then write the real offset.
        let probe = classic_le(vec![build(0)]);
        let strip_at = align_word(probe.len() as u64);
        let mut bytes = classic_le(vec![build(strip_at)]);
        bytes.resize(strip_at as usize, 0);
        bytes.extend_from_slice(&strip);

        let out = audit(&bytes[..], &StandardAuditSpec).expect("audit");
        assert!(out.findings.is_empty(), "findings: {:?}", out.findings);
        assert!(out.report.is_fully_classified(), "report: {:?}", out.report);
        // The tree matches read_tree, and the strip extent is a Declared Data segment.
        assert_eq!(
            out.file,
            read_tree(&bytes, &[tags::EXIF_IFD]).expect("tree")
        );
        assert!(out.report.segments.iter().any(|s| {
            s.kind == SpanKind::Data(DataLabel::Strip)
                && s.range == (strip_at..strip_at + strip.len() as u64)
        }));
    }

    /// An unparseable sub-IFD target is a lenient finding — the audit completes and the
    /// target's bytes stay unclassified.
    #[test]
    fn unparseable_subifd_is_a_finding_not_an_error() {
        let mut root = Ifd::new();
        root.set(256, Value::Short(vec![640]));
        // A pointer aimed just past the end of the file.
        root.set(tags::SUB_IFDS, Value::Long(vec![0xFFFF]));
        let bytes = classic_le(vec![root]);
        let out = audit(&bytes[..], &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::SkippedSubIfd {
                page: 0,
                tag: tags::SUB_IFDS,
                offset: 0xFFFF,
                reason: SkipReason::Unparseable,
            }]
        );
        // The stale pointer stays in place as a field (nothing was resolved).
        assert!(out.file.ifds[0].get(tags::SUB_IFDS).is_some());
        assert!(
            out.report.is_fully_classified(),
            "the file bytes themselves are all classified"
        );
    }

    #[test]
    fn subifd_transport_failure_is_propagated() {
        struct FailsAt {
            bytes: Vec<u8>,
            offset: u64,
        }

        impl ReadAt for FailsAt {
            fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
                if offset == self.offset {
                    return Err(gamut_core::Error::from(std::io::Error::other(
                        "injected transport failure",
                    )));
                }
                let mut bytes = self.bytes.as_slice();
                bytes.read_exact_at(offset, buf)
            }

            fn len(&mut self) -> Result<u64> {
                Ok(self.bytes.len() as u64)
            }
        }

        let bytes = vec![
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // SubIFDs -> 26
            0x00, 0x00, 0x00, 0x00, // next = 0
            0x01, 0x00, 0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
            0x00, // child ImageWidth = 1
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let error = audit(FailsAt { bytes, offset: 26 }, &StandardAuditSpec)
            .expect_err("transport failure");
        assert_eq!(error.kind(), ErrorKind::Io);
    }

    /// A self-pointing sub-IFD terminates as a cycle finding, not a hang.
    #[test]
    fn cyclic_subifd_is_a_finding() {
        // Root @8 points at the child @26, whose own pointer aims back at 26.
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, //
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, //
            0x01, 0x00, 0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ];
        let out = audit(data, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::SkippedSubIfd {
                page: 0,
                tag: tags::SUB_IFDS,
                offset: 26,
                reason: SkipReason::Cycle,
            }]
        );
        // The child itself was parsed and accounted before the cycle was refused.
        assert_eq!(out.file.ifds[0].sub_ifds().len(), 1);
        assert!(out.report.is_fully_classified(), "report: {:?}", out.report);
    }

    /// Adversarial: a `SubIFDs` array one directory wider than the walk's budget. The audit
    /// parses the budget's worth and records the one target past it as an over-budget finding
    /// rather than failing.
    #[test]
    fn subifd_past_the_budget_is_an_over_budget_finding() {
        let width = crate::reader::MAX_SUBIFDS + 1;
        let count = u32::try_from(width).expect("fits");
        // Header, then IFD0 @ 8 holding one entry: SubIFDs (330), LONG × `width`, array @ 26.
        let mut data = vec![b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00];
        data.extend_from_slice(&[0x4a, 0x01, 0x04, 0x00]);
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(&26u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0
        // The array, then `width` empty six-byte directories (count 0, next 0) laid end to end.
        let first = 26 + 4 * count;
        for i in 0..count {
            data.extend_from_slice(&(first + 6 * i).to_le_bytes());
        }
        data.resize(data.len() + 6 * width, 0);
        let out = audit(&data[..], &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::SkippedSubIfd {
                page: 0,
                tag: tags::SUB_IFDS,
                offset: u64::from(first + 6 * (count - 1)),
                reason: SkipReason::OverBudget,
            }]
        );
        assert_eq!(
            out.file.ifds[0].sub_ifds()[0].ifds.len(),
            crate::reader::MAX_SUBIFDS
        );
    }

    /// A sub-IFD carrying an out-of-spec next-IFD chain link: the chained directory is
    /// followed, accounted, and appended to the same group, with a finding.
    #[test]
    fn chained_subifd_is_followed_and_flagged() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, // IFD0: 1 entry
            0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // 330 -> 26
            0x00, 0x00, 0x00, 0x00, // next = 0
            0x01, 0x00, // child A @ 26: 1 entry
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, // 256 = 1
            0x2c, 0x00, 0x00, 0x00, // next = 44 (out of spec for SubIFDs)
            0x01, 0x00, // child B @ 44: 1 entry
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, // 256 = 2
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let out = audit(data, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::ChainedSubIfd {
                page: 0,
                tag: tags::SUB_IFDS,
                offset: 26,
            }]
        );
        let group = &out.file.ifds[0].sub_ifds()[0];
        assert_eq!(group.ifds.len(), 2, "the chained directory joins the group");
        assert_eq!(group.ifds[0].get_u32(256), Some(1));
        assert_eq!(group.ifds[1].get_u32(256), Some(2));
        assert!(out.report.is_fully_classified(), "report: {:?}", out.report);
    }

    /// A directory with two entries under one tag, as a bare classic stream: header, then the
    /// directory @ 8 with entry records @ 10 (`256 = 1`, shadowed) and @ 22 (`256 = 2`).
    const SHADOWING_STREAM: &[u8] = &[
        b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
        0x02, 0x00, // 2 entries
        0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, // 256 = 1
        0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, // 256 = 2
        0x00, 0x00, 0x00, 0x00, // next = 0
    ];

    /// A top-level directory's shadowed duplicate is a finding; the bytes stay classified.
    #[test]
    fn shadowed_top_level_entry_is_a_finding() {
        let out = audit(SHADOWING_STREAM, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::ShadowedEntry {
                ifd: 8,
                tag: 256,
                offset: 10,
            }]
        );
        assert_eq!(
            out.file.ifds[0].get_u32(256),
            Some(2),
            "last occurrence wins"
        );
        assert!(out.report.is_fully_classified(), "report: {:?}", out.report);
    }

    /// A followed sub-IFD's shadowed duplicate is named by the sub-IFD's own offset.
    #[test]
    fn shadowed_subifd_entry_is_a_finding() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, // IFD0: 1 entry
            0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // 330 -> 26
            0x00, 0x00, 0x00, 0x00, // next = 0
            0x02, 0x00, // child @ 26: 2 entries
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, // @28
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, // @40
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let out = audit(data, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::ShadowedEntry {
                ifd: 26,
                tag: 256,
                offset: 28,
            }]
        );
        assert!(out.report.is_fully_classified(), "report: {:?}", out.report);
    }

    /// A pointer tag naming a top-level directory decodes it a second time as a sub-IFD; its
    /// shadowed duplicate is still reported once, not once per decode.
    #[test]
    fn shadowed_entry_of_a_top_level_directory_reached_as_a_subifd_is_reported_once() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, // IFD0: 1 entry
            0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // 330 -> 26
            0x1a, 0x00, 0x00, 0x00, // next = 26: IFD1 is also top-level
            0x02, 0x00, // IFD1 @ 26: 2 entries
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, // @28
            0x00, 0x01, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, // @40
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let out = audit(data, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::ShadowedEntry {
                ifd: 26,
                tag: 256,
                offset: 28,
            }]
        );
    }

    /// An embedded chain's shadowed duplicate is reported at its **physical** offsets.
    #[test]
    fn walk_embedded_reports_shadowed_entries_at_physical_offsets() {
        let base = 1000u64;
        let mut outer = vec![0u8; base as usize];
        outer.extend_from_slice(SHADOWING_STREAM);
        let mut auditor = Auditor::new(&outer[..]).expect("new");
        auditor
            .walk_embedded(base, 8, ByteOrder::LittleEndian, Variant::Classic)
            .expect("walk_embedded");
        let findings = auditor.finish().expect("finish").findings;
        assert_eq!(
            findings,
            vec![AuditFinding::ShadowedEntry {
                ifd: base + 8,
                tag: 256,
                offset: base + 10,
            }]
        );
    }

    /// A directory with one `ASCII` field (`Artist`, 315) holding the inline Latin-1 bytes `É` and a
    /// NUL, as a bare classic stream: header, then the directory @ 8 with its entry record @ 10.
    const LATIN1_STREAM: &[u8] = &[
        b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
        0x01, 0x00, // 1 entry
        0x3b, 0x01, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00, 0xC9, 0x00, 0x00, 0x00, // 315
        0x00, 0x00, 0x00, 0x00, // next = 0
    ];

    /// A non-UTF-8 `ASCII` field is a finding and not a failure: the walk returns it verbatim, and
    /// its bytes stay classified.
    #[test]
    fn a_non_utf8_ascii_field_is_a_finding() {
        let out = audit(LATIN1_STREAM, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::NonUtf8Ascii {
                ifd: 8,
                tag: 315,
                offset: 10,
            }]
        );
        assert_eq!(
            out.file.ifds[0].get(315),
            Some(&Value::NonUtf8Ascii(vec![0xC9, 0]))
        );
        assert!(out.report.is_fully_classified(), "report: {:?}", out.report);
    }

    /// Only the entry the directory holds is named as non-UTF-8: the one a later duplicate shadows
    /// is a shadowed entry and nothing else, whichever of the two is not UTF-8.
    #[test]
    fn a_shadowed_non_utf8_ascii_entry_is_only_shadowed() {
        let stream = |first: u8, second: u8| {
            let mut data = vec![b'I', b'I', 0x2a, 0, 8, 0, 0, 0, 2, 0];
            for byte in [first, second] {
                data.extend_from_slice(&[0x3b, 1, 2, 0, 2, 0, 0, 0, byte, 0, 0, 0]);
            }
            data.extend_from_slice(&[0; 4]);
            audit(&data[..], &StandardAuditSpec)
                .expect("audit")
                .findings
        };
        let shadowed = AuditFinding::ShadowedEntry {
            ifd: 8,
            tag: 315,
            offset: 10,
        };
        let non_utf8 = AuditFinding::NonUtf8Ascii {
            ifd: 8,
            tag: 315,
            offset: 22,
        };
        assert_eq!(stream(0xC9, b'E'), vec![shadowed]);
        assert_eq!(stream(b'E', 0xC9), vec![shadowed, non_utf8]);
    }

    /// A top-level directory that a pointer tag names too is decoded twice, and its non-UTF-8 field
    /// is reported once.
    #[test]
    fn a_non_utf8_field_of_a_top_level_directory_reached_as_a_subifd_is_reported_once() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, // IFD0: 1 entry
            0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // 330 -> 26
            0x1a, 0x00, 0x00, 0x00, // next = 26: IFD1 is also top-level
            0x01, 0x00, // IFD1 @ 26: 1 entry
            0x3b, 0x01, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00, 0xC9, 0x00, 0x00, 0x00, // @28
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let out = audit(data, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::NonUtf8Ascii {
                ifd: 26,
                tag: 315,
                offset: 28,
            }]
        );
    }

    /// An embedded chain's non-UTF-8 field is reported at its **physical** offsets.
    #[test]
    fn walk_embedded_reports_a_non_utf8_field_at_physical_offsets() {
        let base = 1000u64;
        let mut outer = vec![0u8; base as usize];
        outer.extend_from_slice(LATIN1_STREAM);
        let mut auditor = Auditor::new(&outer[..]).expect("new");
        auditor
            .walk_embedded(base, 8, ByteOrder::LittleEndian, Variant::Classic)
            .expect("walk_embedded");
        let findings = auditor.finish().expect("finish").findings;
        assert_eq!(
            findings,
            vec![AuditFinding::NonUtf8Ascii {
                ifd: base + 8,
                tag: 315,
                offset: base + 10,
            }]
        );
    }

    /// Nesting past the depth guard terminates with skip findings, not a stack overflow.
    #[test]
    fn depth_bomb_is_skipped_leniently() {
        let mut ifd = Ifd::new();
        ifd.set(256, Value::Short(vec![1]));
        for _ in 0..20 {
            let mut parent = Ifd::new();
            parent.set_sub_ifd(tags::SUB_IFDS, vec![ifd]);
            ifd = parent;
        }
        let bytes = classic_le(vec![ifd]);
        let out = audit(&bytes[..], &StandardAuditSpec).expect("audit");
        assert!(
            out.findings
                .iter()
                .any(|f| matches!(f, AuditFinding::SkippedSubIfd { .. })),
            "the too-deep tail is skipped"
        );
        // The skipped tail's directory bytes are unclassified — the honest verdict.
        assert!(!out.report.is_fully_classified());
    }

    /// An unreadable header is still a hard error, exactly like `read`.
    #[test]
    fn unreadable_container_errors() {
        assert!(audit(&b"not a tiff"[..], &StandardAuditSpec).is_err());
        assert!(audit(&b""[..], &StandardAuditSpec).is_err());
    }

    /// The composable pieces: `read_at` returns the real bytes (and its read must be matched by
    /// a claim), `claim` classifies a codec-private block, and `record` lands in the findings.
    #[test]
    fn auditor_pieces_compose_for_codec_known_structures() {
        let mut ifd = Ifd::new();
        ifd.set(256, Value::Short(vec![640]));
        let mut bytes = classic_le(vec![ifd]);
        let block_at = bytes.len() as u64;
        bytes.extend_from_slice(&[0xAB; 6]);

        let mut auditor = Auditor::new(&bytes[..]).expect("new");
        auditor.walk(&StandardAuditSpec).expect("walk");
        let mut buf = [0u8; 6];
        auditor.read_at(block_at, &mut buf).expect("read_at");
        assert_eq!(buf, [0xAB; 6], "read_at returns the physical bytes");
        auditor.claim(
            block_at,
            6,
            SpanKind::Data(DataLabel::Other("private block")),
            crate::Claim::Parsed,
        );
        let noted = AuditFinding::ChainedSubIfd {
            page: 0,
            tag: 1,
            offset: 2,
        };
        auditor.record(noted);
        let AuditOutcome { report, findings } = auditor.finish().expect("finish");
        assert!(report.is_fully_classified(), "report: {report:?}");
        assert_eq!(findings, vec![noted]);
    }

    /// Every walk of one audit spends one budget, the file's length (#1316): a chain walked once
    /// fits it, the same chain walked again — as a codec naming one embedded stream twice would
    /// — does not, and neither does a main walk followed by an embedded walk of its own bytes.
    #[test]
    fn the_walks_of_one_audit_share_the_copy_budget() {
        let mut outer = vec![0u8; 8];
        outer.extend_from_slice(SHADOWING_STREAM);
        let mut auditor = Auditor::new(&outer[..]).expect("new");
        let walk = |auditor: &mut Auditor<&[u8]>| {
            auditor.walk_embedded(8, 8, ByteOrder::LittleEndian, Variant::Classic)
        };
        walk(&mut auditor).expect("the first walk fits");
        let error = walk(&mut auditor).expect_err("the second passes the file's length");
        assert_eq!(error.static_message(), Some(crate::stream::OVER_BUDGET));

        let mut auditor = Auditor::new(SHADOWING_STREAM).expect("new");
        auditor.walk(&StandardAuditSpec).expect("walk");
        let error = auditor
            .walk_embedded(0, 8, ByteOrder::LittleEndian, Variant::Classic)
            .expect_err("the main walk spent the budget");
        assert_eq!(error.static_message(), Some(crate::stream::OVER_BUDGET));
    }

    /// `walk_embedded` parses a rebased chain (both directories, real values) and its claims
    /// land at **physical** offsets in the shared map.
    #[test]
    fn walk_embedded_claims_at_physical_offsets() {
        let mut a = Ifd::new();
        a.set(256, Value::Short(vec![7]));
        a.set(270, Value::Ascii("vendor mode".to_owned())); // out of line within the stream
        let mut b = Ifd::new();
        b.set(256, Value::Short(vec![9]));
        let note = write(&TiffFile {
            order: ByteOrder::LittleEndian,
            variant: Variant::Classic,
            ifds: vec![a, b],
        })
        .expect("write note");
        let base = 1000u64;
        let mut outer = vec![0u8; base as usize];
        outer.extend_from_slice(&note);

        let mut auditor = Auditor::new(&outer[..]).expect("new");
        let ifds = auditor
            .walk_embedded(base, 8, ByteOrder::LittleEndian, Variant::Classic)
            .expect("walk_embedded");
        assert_eq!(ifds.len(), 2, "the whole chain is walked");
        assert_eq!(ifds[0].get_u32(256), Some(7));
        assert_eq!(ifds[1].get_u32(256), Some(9));
        // Cover the wrapper bytes so the classification verdict isolates the embedded claims.
        auditor.claim(
            0,
            base,
            SpanKind::Data(DataLabel::Other("prefix")),
            crate::Claim::Declared,
        );
        auditor.claim(
            base,
            8,
            SpanKind::Data(DataLabel::Other("embedded header")),
            crate::Claim::Declared,
        );
        let report = auditor.finish().expect("finish").report;
        assert!(report.is_fully_classified(), "report: {report:?}");
        // The embedded directory bodies sit at base + 8 (and chained after), physically —
        // and the out-of-line value claim is shifted the same way, its owning-IFD diagnostic
        // included.
        assert!(
            report
                .segments
                .iter()
                .any(|s| s.kind == SpanKind::IfdBody { ifd: base + 8 }
                    && s.range.start == base + 8),
            "physical claim positions: {report:?}"
        );
        assert!(
            report.segments.iter().any(|s| s.kind
                == SpanKind::Value {
                    ifd: base + 8,
                    tag: 270,
                }
                && s.range.start > base),
            "physical value claim: {report:?}"
        );
    }

    /// The sub-IFD depth guard's boundary is exact: a 16-level tree walks clean, a 17-level
    /// tree skips exactly its deepest directory.
    #[test]
    fn depth_guard_boundary_is_exact() {
        let nested = |levels: usize| {
            let mut ifd = Ifd::new();
            ifd.set(256, Value::Short(vec![1]));
            for _ in 0..levels - 1 {
                let mut parent = Ifd::new();
                parent.set_sub_ifd(tags::SUB_IFDS, vec![ifd]);
                ifd = parent;
            }
            classic_le(vec![ifd])
        };
        let at_cap = audit(&nested(16)[..], &StandardAuditSpec).expect("audit");
        assert!(at_cap.findings.is_empty(), "{:?}", at_cap.findings);
        assert!(at_cap.report.is_fully_classified());

        let over = audit(&nested(17)[..], &StandardAuditSpec).expect("audit");
        assert_eq!(over.findings.len(), 1, "{:?}", over.findings);
        assert!(matches!(
            over.findings[0],
            AuditFinding::SkippedSubIfd {
                reason: SkipReason::TooDeep,
                ..
            }
        ));
    }
}
