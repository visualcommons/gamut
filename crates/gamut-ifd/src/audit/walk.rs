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

/// The directories `findings` already holds entry findings for: [`AuditFinding::ShadowedEntry`] or
/// [`AuditFinding::NonUtf8Ascii`].
fn reported_directories(findings: &[AuditFinding]) -> BTreeSet<u64> {
    findings
        .iter()
        .filter_map(|finding| match finding {
            AuditFinding::ShadowedEntry { ifd, .. } | AuditFinding::NonUtf8Ascii { ifd, .. } => {
                Some(*ifd)
            }
            _ => None,
        })
        .collect()
}

/// Follows `ifd`'s pointer tags leniently: each parseable target becomes a sub-IFD child
/// (its extents declared, its own pointers followed recursively); an unparseable, cyclic,
/// too-deep, or over-budget target becomes a [`AuditFinding::SkippedSubIfd`]; a non-zero next-IFD link on a
/// target is followed as [`AuditFinding::ChainedSubIfd`]. A target's
/// [`AuditFinding::ShadowedEntry`] and [`AuditFinding::NonUtf8Ascii`] findings are recorded unless
/// `reported` says the directory's were recorded already, so each directory reports its entries
/// once.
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
