//! Item payload resolution: `iloc` entries to bytes, each distinct extent list copied and charged
//! once.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::sync::Arc;

use gamut_core::{Error, Result};

use super::IlocEntry;

/// Resolves `iloc` entries to item payloads, giving entries that name the same bytes one shared
/// allocation and charging it once (#1431).
pub(super) struct Payloads<'a> {
    /// The whole file: the source of `construction_method` 0.
    data: &'a [u8],
    /// The `idat` body, if `meta` has one: the source of `construction_method` 1.
    idat: Option<&'a [u8]>,
    /// The bytes that distinct payloads may still allocate, initially the input size.
    budget: usize,
    /// The payload of each `iloc` entry already resolved, by item id. `infe` entries repeating one
    /// id share that id's entry, so each entry's extents are walked once however often it is named.
    by_id: HashMap<u32, Arc<[u8]>>,
    /// The payload already built for each distinct extent list.
    by_extents: HashMap<ExtentList, Arc<[u8]>>,
}

/// What an `iloc` entry names, independent of how the box spells it (a base offset folded into the
/// extents or not, a length stored or running to the end of the source).
#[derive(PartialEq, Eq, Hash)]
struct ExtentList {
    construction_method: u8,
    /// Every extent as a range of the source, in order.
    ranges: Vec<Range<usize>>,
    /// How many times each extent is repeated (see [`IlocEntry::copies`]).
    copies: u16,
}

impl<'a> Payloads<'a> {
    pub(super) fn new(data: &'a [u8], idat: Option<&'a [u8]>) -> Self {
        Self {
            data,
            idat,
            budget: data.len(),
            by_id: HashMap::new(),
            by_extents: HashMap::new(),
        }
    }

    /// One item's payload: its extents concatenated in order.
    pub(super) fn resolve(&mut self, entry: &IlocEntry) -> Result<Arc<[u8]>> {
        if let Some(payload) = self.by_id.get(&entry.id) {
            return Ok(Arc::clone(payload));
        }
        let source = match entry.construction_method {
            0 => self.data,
            _ => self.idat.ok_or_else(|| {
                Error::invalid_input(
                    env!("CARGO_PKG_NAME"),
                    "ISOBMFF: iloc references idat but meta has none",
                )
            })?,
        };
        let payload = self.share(
            source,
            ExtentList {
                construction_method: entry.construction_method,
                ranges: Self::ranges(entry, source.len())?,
                copies: entry.copies,
            },
        )?;
        self.by_id.insert(entry.id, Arc::clone(&payload));
        Ok(payload)
    }

    /// The payload `extents` name in `source`: the one already built for an identical list, or a
    /// new one charged to the budget before it is allocated. Lists that overlap without being
    /// identical share nothing and are each charged in full.
    fn share(&mut self, source: &[u8], extents: ExtentList) -> Result<Arc<[u8]>> {
        let vacant = match self.by_extents.entry(extents) {
            Entry::Occupied(built) => return Ok(Arc::clone(built.get())),
            Entry::Vacant(vacant) => vacant,
        };
        let ExtentList { ranges, copies, .. } = vacant.key();
        let copies = usize::from(*copies);
        // One multiplication charges every repeat, so a repeated extent costs no iterations.
        for range in ranges {
            self.budget = range
                .len()
                .checked_mul(copies)
                .and_then(|charge| self.budget.checked_sub(charge))
                .ok_or_else(|| {
                    Error::invalid_input(
                        env!("CARGO_PKG_NAME"),
                        "ISOBMFF: extents exceed the file size",
                    )
                })?;
        }
        let payload = match &ranges[..] {
            // The usual single extent is copied straight into the shared allocation.
            [range] if copies == 1 => Arc::from(&source[range.clone()]),
            ranges => {
                let mut payload = Vec::new();
                for range in ranges {
                    payload.extend_from_slice(&source[range.clone()].repeat(copies));
                }
                Arc::from(payload)
            }
        };
        Ok(Arc::clone(vacant.insert(payload)))
    }

    /// The entry's extents as ranges of its source, each checked to lie within `source_len`.
    ///
    /// An `extent_length` of 0, whether stored or implied by `length_size` 0, runs from the extent's
    /// start to the end of the source. ISO/IEC 14496-12 §8.11.3.3: "If the value is 0, then length of
    /// the extent is the length of the entire referenced container". Read with the extent's own
    /// offset, that is the rest of the container: the file for `construction_method` 0, the `idat`
    /// body for 1. At offset 0 it is the whole container; at any other offset the literal "whole
    /// container" length could never lie inside it, so "to the end" is the one reading that keeps such
    /// an extent addressable.
    ///
    /// This narrows what the reader accepts (#1313). It read a zero length as an empty extent, so an
    /// item written that way resolved to an empty payload. Now the extent copies the rest of the
    /// container, charged against the budget like any other extent (once per repeat), so a file that
    /// relied on the old reading and has more than one such extent, or one beside other items whose
    /// payloads together exceed the input size, is refused as "extents exceed the file size"; one that
    /// fits now resolves to a different, non-empty payload. An item with no data stays readable by
    /// carrying no `iloc` entry, an entry with `extent_count` 0, or a zero-length extent whose offset
    /// is the end of its container (what the writer emits).
    ///
    /// libheif skips a zero `read_len` (`third_party/libheif/libheif/box.cc:1859-1867`), so a file it
    /// decodes with an empty item whose extent starts before its container's end reads here as the
    /// rest of the container, or is refused. libavif refuses any item of total size 0
    /// (`third_party/libavif/src/read.c:1462-1463`), so the AVIF gamut-avif wrote before #1313 for an
    /// empty XMP packet never decoded there; here it reads as whatever follows `mdat` (nothing, unless
    /// the file carries trailing top-level boxes).
    fn ranges(entry: &IlocEntry, source_len: usize) -> Result<Vec<Range<usize>>> {
        let overflow =
            || Error::invalid_input(env!("CARGO_PKG_NAME"), "ISOBMFF: iloc extent overflow");
        let out_of_bounds =
            || Error::invalid_input(env!("CARGO_PKG_NAME"), "ISOBMFF: iloc extent out of bounds");
        let mut ranges = Vec::with_capacity(entry.extents.len());
        for &(offset, length) in &entry.extents {
            let start = entry.base_offset.checked_add(offset).ok_or_else(overflow)?;
            let end = match length {
                0 => source_len as u64,
                _ => start.checked_add(length).ok_or_else(overflow)?,
            };
            let range = usize::try_from(start)
                .ok()
                .zip(usize::try_from(end).ok())
                .map(|(start, end)| start..end)
                .filter(|range| range.start <= range.end && range.end <= source_len)
                .ok_or_else(out_of_bounds)?;
            ranges.push(range);
        }
        Ok(ranges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file-sourced entry with no repeats.
    fn entry(id: u32, base_offset: u64, extents: &[(u64, u64)]) -> IlocEntry {
        IlocEntry {
            id,
            construction_method: 0,
            base_offset,
            extents: extents.to_vec(),
            copies: 1,
        }
    }

    const DATA: [u8; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

    #[test]
    fn identical_extents_share_one_allocation_however_they_are_spelled() {
        // Bytes 2..8 as a plain offset, through a base offset, and as a length running to the end.
        let mut payloads = Payloads::new(&DATA, None);
        let first = payloads.resolve(&entry(1, 0, &[(2, 6)])).unwrap();
        assert_eq!(first[..], DATA[2..]);
        for other in [entry(2, 1, &[(1, 6)]), entry(3, 0, &[(2, 0)])] {
            assert!(Arc::ptr_eq(&first, &payloads.resolve(&other).unwrap()));
        }
        assert_eq!(payloads.budget, 2, "six of eight bytes, charged once");
    }

    #[test]
    fn overlapping_but_not_identical_extents_are_charged_in_full() {
        let mut payloads = Payloads::new(&DATA, None);
        payloads.resolve(&entry(1, 0, &[(0, 5)])).unwrap();
        let err = payloads.resolve(&entry(2, 0, &[(0, 4)])).unwrap_err();
        assert!(
            err.to_string().contains("extents exceed the file size"),
            "{err}"
        );
    }

    #[test]
    fn equal_ranges_of_different_sources_are_not_shared() {
        // Offset 0, length 2 of the file and of the `idat` body are different bytes.
        let mut payloads = Payloads::new(&DATA, Some(&[8, 9]));
        let from_idat = IlocEntry {
            construction_method: 1,
            ..entry(2, 0, &[(0, 2)])
        };
        assert_eq!(
            payloads.resolve(&entry(1, 0, &[(0, 2)])).unwrap()[..],
            [0, 1]
        );
        assert_eq!(payloads.resolve(&from_idat).unwrap()[..], [8, 9]);
    }

    #[test]
    fn a_different_repeat_count_is_a_different_payload() {
        // `copies` is part of the identity: the same whole-file extent once, then twice.
        let mut payloads = Payloads::new(&DATA, None);
        payloads.budget = 24;
        let twice = IlocEntry {
            copies: 2,
            ..entry(2, 0, &[(0, 0)])
        };
        assert_eq!(payloads.resolve(&entry(1, 0, &[(0, 0)])).unwrap()[..], DATA);
        assert_eq!(payloads.resolve(&twice).unwrap()[..], [DATA, DATA].concat());
        assert_eq!(payloads.budget, 0);
    }
}
