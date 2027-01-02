//! The directory walks behind [`Auditor`](super::Auditor): the main tree and an embedded chain,
//! each run over a reader the auditor opened, so that the auditor takes back the copy budget the
//! reader spent however the walk ends.

use std::collections::BTreeSet;

use gamut_core::{ErrorKind, Result};

use super::{AuditFinding, AuditSpec, SkipReason};
use crate::reader::{SubIfdRefusal, admit_subifd, pointer_offsets};
use crate::segment::{Claim, SegmentMap, SpanKind};
use crate::source::ReadAt;
use crate::stream::IfdReader;
use crate::{Ifd, TiffFile};

/// An upper bound on sub-IFD nesting, guarding the recursive walk against hostile trees. The
/// deepest legitimate trees (a DNG raw sub-IFD, EXIF's Exif → Interop chain) are three levels.
const MAX_SUBIFD_DEPTH: usize = 16;

/// The chain [`Auditor::walk_embedded`](super::Auditor::walk_embedded) reads from `first_ifd`,
/// its claims into `sub`, and the entry findings of its directories, at `base` plus their offset.
pub(super) fn embedded_chain<S: ReadAt>(
    reader: &mut IfdReader<S>,
    first_ifd: u64,
    sub: &mut SegmentMap,
    base: u64,
) -> Result<(Vec<Ifd>, Vec<AuditFinding>)> {
    let mut guard = crate::reader::ChainGuard::new();
    let mut ifds = Vec::new();
    let mut found = Vec::new();
    let mut offset = first_ifd;
    while offset != 0 {
        guard.admit(offset)?;
        let chained = reader.read_ifd_at_reporting(offset, sub, &mut found, base)?;
        ifds.push(chained.ifd);
        offset = chained.next;
    }
    Ok((ifds, found))
}

/// The tree [`Auditor::walk`](super::Auditor::walk) reads: the top-level chain, then every page's
/// sub-IFD graph, with its extents declared.
pub(super) fn walk_tree<S: ReadAt>(
    reader: &mut IfdReader<S>,
    map: &mut SegmentMap,
    findings: &mut Vec<AuditFinding>,
    spec: &dyn AuditSpec,
) -> Result<TiffFile> {
    let mut file = reader.read_chain(Some(map), Some(findings))?;
    // A pointer tag may name a top-level directory, which the walk then decodes a second
    // time as a sub-IFD (`visited` holds only sub-IFD targets). The directory's entry findings
    // were already recorded by the chain read, so that second decode records none.
    let reported = reported_directories(findings);
    let mut visited = BTreeSet::new();
    for (page, ifd) in file.ifds.iter_mut().enumerate() {
        declare_extents(spec, ifd, map);
        follow_subifds(
            reader,
            map,
            spec,
            ifd,
            &mut visited,
            &reported,
            page,
            1,
            findings,
        )?;
    }
    Ok(file)
}

/// Claims every data extent the spec locates in `ifd`, as [`Claim::Declared`].
fn declare_extents(spec: &dyn AuditSpec, ifd: &Ifd, map: &mut SegmentMap) {
    spec.data_extents(ifd, &mut |offset, len, label| {
        map.claim(offset, len, SpanKind::Data(label), Claim::Declared);
    });
}

/// The directories `findings` already holds entry findings for: [`AuditFinding::ShadowedEntry`],
/// [`AuditFinding::NonUtf8Ascii`] or [`AuditFinding::InvalidUtf8`].
fn reported_directories(findings: &[AuditFinding]) -> BTreeSet<u64> {
    findings
        .iter()
        .filter_map(|finding| match finding {
            AuditFinding::ShadowedEntry { ifd, .. }
            | AuditFinding::NonUtf8Ascii { ifd, .. }
            | AuditFinding::InvalidUtf8 { ifd, .. } => Some(*ifd),
            _ => None,
        })
        .collect()
}

/// Follows `ifd`'s pointer tags leniently: each parseable target becomes a sub-IFD child
/// (its extents declared, its own pointers followed recursively); an unparseable, cyclic,
/// too-deep, or over-budget target becomes a [`AuditFinding::SkippedSubIfd`]; a non-zero next-IFD link on a
/// target is followed as [`AuditFinding::ChainedSubIfd`]. A target's
/// [`AuditFinding::ShadowedEntry`], [`AuditFinding::NonUtf8Ascii`] and
/// [`AuditFinding::InvalidUtf8`] findings are recorded unless `reported` says the directory's were
/// recorded already, so each directory reports its entries once.
///
/// `visited` is a set for the reason `resolve_pointers_with` gives: a pointer array's breadth is
/// chosen by the file, so a linear membership scan would make the audit quadratic in it. It is
/// admitted through the same `admit_subifd` the strict walk uses, so the audit spends the same
/// whole-walk directory budget and records a target past it as [`SkipReason::OverBudget`].
#[expect(
    clippy::too_many_arguments,
    reason = "internal recursive walk threading its full context"
)]
fn follow_subifds<S: ReadAt>(
    reader: &mut IfdReader<S>,
    map: &mut SegmentMap,
    spec: &dyn AuditSpec,
    ifd: &mut Ifd,
    visited: &mut BTreeSet<u64>,
    reported: &BTreeSet<u64>,
    page: usize,
    depth: usize,
    findings: &mut Vec<AuditFinding>,
) -> Result<()> {
    for &tag in spec.pointer_tags() {
        let Some(offsets) = ifd.get(tag).and_then(pointer_offsets) else {
            continue;
        };
        let mut children: Vec<Ifd> = Vec::with_capacity(offsets.len());
        for head in offsets {
            let mut offset = head;
            while offset != 0 {
                let refusal = if depth + 1 > MAX_SUBIFD_DEPTH {
                    Some(SkipReason::TooDeep)
                } else {
                    match admit_subifd(visited, offset) {
                        Ok(()) => None,
                        Err(SubIfdRefusal::Revisited) => Some(SkipReason::Cycle),
                        Err(SubIfdRefusal::OverBudget) => Some(SkipReason::OverBudget),
                    }
                };
                if let Some(reason) = refusal {
                    findings.push(AuditFinding::SkippedSubIfd {
                        page,
                        tag,
                        offset,
                        reason,
                    });
                    break;
                }
                let mut found = Vec::new();
                let crate::ChainedIfd {
                    ifd: mut child,
                    next,
                } = match reader.read_ifd_at_reporting(offset, map, &mut found, 0) {
                    Ok(parsed) => parsed,
                    // Transport failures abort the audit; file defects are findings.
                    Err(error) if error.kind() == ErrorKind::Io => return Err(error),
                    Err(_) => {
                        findings.push(AuditFinding::SkippedSubIfd {
                            page,
                            tag,
                            offset,
                            reason: SkipReason::Unparseable,
                        });
                        break;
                    }
                };
                if !reported.contains(&offset) {
                    findings.append(&mut found);
                }
                declare_extents(spec, &child, map);
                follow_subifds(
                    reader,
                    map,
                    spec,
                    &mut child,
                    visited,
                    reported,
                    page,
                    depth + 1,
                    findings,
                )?;
                children.push(child);
                if next != 0 {
                    findings.push(AuditFinding::ChainedSubIfd { page, tag, offset });
                }
                offset = next;
            }
        }
        if !children.is_empty() {
            ifd.remove(tag);
            ifd.set_sub_ifd(tag, children);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::audit::{AuditFinding, Auditor, StandardAuditSpec, audit};
    use crate::{ByteOrder, Value, Variant};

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

    /// A `UTF8` field that is not UTF-8 is a finding of its own, beside an `ASCII` one, and is
    /// returned verbatim with its bytes classified.
    #[test]
    fn an_invalid_utf8_field_is_a_finding() {
        let data: &[u8] = &[
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x02, 0x00, // 2 entries
            0x3b, 0x01, 0x81, 0x00, 0x02, 0x00, 0x00, 0x00, 0xC9, 0x00, 0x00, 0x00, // 315
            0x3c, 0x01, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00, 0xC9, 0x00, 0x00, 0x00, // 316
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let out = audit(data, &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![
                AuditFinding::InvalidUtf8 {
                    ifd: 8,
                    tag: 315,
                    offset: 10,
                },
                AuditFinding::NonUtf8Ascii {
                    ifd: 8,
                    tag: 316,
                    offset: 22,
                },
            ]
        );
        assert_eq!(
            out.file.ifds[0].get(315),
            Some(&Value::InvalidUtf8(vec![0xC9, 0]))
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
    /// is reported once, whichever string type it has.
    #[test]
    fn a_non_utf8_field_of_a_top_level_directory_reached_as_a_subifd_is_reported_once() {
        let mut data = [
            b'I', b'I', 0x2a, 0x00, 0x08, 0x00, 0x00, 0x00, // header, IFD0 @ 8
            0x01, 0x00, // IFD0: 1 entry
            0x4a, 0x01, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00, 0x1a, 0x00, 0x00,
            0x00, // 330 -> 26
            0x1a, 0x00, 0x00, 0x00, // next = 26: IFD1 is also top-level
            0x01, 0x00, // IFD1 @ 26: 1 entry
            0x3b, 0x01, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00, 0xC9, 0x00, 0x00, 0x00, // @28
            0x00, 0x00, 0x00, 0x00, // next = 0
        ];
        let (ifd, tag, offset) = (26, 315, 28);
        let out = audit(&data[..], &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::NonUtf8Ascii { ifd, tag, offset }]
        );
        data[30] = 129; // the field's type
        let out = audit(&data[..], &StandardAuditSpec).expect("audit");
        assert_eq!(
            out.findings,
            vec![AuditFinding::InvalidUtf8 { ifd, tag, offset }]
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
}
