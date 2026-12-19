//! The parsed ICC profile: its header and decoded tags.

use crate::budget::{Allowance, DecodeBudget};
use crate::error::{IccError, Result};
use crate::header::ProfileHeader;
use crate::primitives::Signature;
use crate::tag_types::{TagData, decode_tag};
use crate::tags::{parse_tag_table, tag_table_end};

/// One row of a profile's tag table with its element decoded: the tag's [`Signature`] and the
/// [`TagData`] it points at.
///
/// The on-disk offset and size are not part of the model — the serializer lays them out afresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// The tag signature (ICC.1:2022 §9), e.g. `wtpt`; the key [`IccProfile::get`] looks up.
    pub signature: Signature,
    /// The tag's decoded element data.
    pub data: TagData,
}

impl Tag {
    /// A tag with the given signature — a [`crate::KnownTag`], four bytes, or a [`Signature`] —
    /// and decoded data.
    #[must_use]
    pub fn new(signature: impl Into<Signature>, data: TagData) -> Self {
        Self {
            signature: signature.into(),
            data,
        }
    }
}

/// A parsed ICC profile: the [`ProfileHeader`] plus its tags, decoded and in file order.
///
/// Parse with [`IccProfile::parse`]; look up a tag with [`IccProfile::get`]. The on-disk tag table
/// (byte offsets and sizes) is an encoding detail reconstructed by the serializer, so it is not part
/// of this model — callers manipulate decoded data, not offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IccProfile {
    /// The 128-byte profile header.
    pub header: ProfileHeader,
    /// The profile's tags in file order.
    pub tags: Vec<Tag>,
}

impl IccProfile {
    /// Parses a complete ICC profile from its bytes (lenient; see [`crate::IccReader`] for strict
    /// parsing).
    ///
    /// # Errors
    ///
    /// Returns [`IccError::MalformedAt`] if the header, the tag table, or any tag's element data is
    /// malformed or points outside the profile. The error's [`offset`](IccError::offset) is the
    /// failing header field, the tag count (128), the duplicated tag-table row, or the start its
    /// row declares for the failing tag's element data; [`tag`](IccError::tag) names that tag.
    /// It is also returned for a profile that names shared element data past the default decode
    /// budget, 32 times the profile's length (see
    /// [`IccReader`'s shared element data](crate::IccReader#shared-element-data)); a profile in
    /// which nothing is named twice is never refused for it.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        crate::IccReader::new().parse(bytes)
    }

    /// Serializes the profile to a fresh, spec-valid byte vector, preserving the header's stored
    /// profile ID. Use [`crate::IccWriter`] to recompute the ID instead.
    ///
    /// # Errors
    ///
    /// Returns [`IccError::Malformed`] if the model violates an invariant serialization relies on:
    /// a duplicate tag signature, LUT tables or curve sets whose lengths contradict their declared
    /// channel counts, an 8-bit CLUT sample over 255, a `cicp` code point over 255, an over-long
    /// fixed-width name field, or non-ASCII text in an ASCII element. These are only reachable with hand-built data — the
    /// decoder establishes every such invariant, so a profile produced by [`IccProfile::parse`]
    /// always serializes.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        crate::writer::write_profile(self, false)
    }

    /// The parse implementation shared by [`IccProfile::parse`] and [`crate::IccReader`]; `strict`
    /// adds conformance checks the lenient default skips, and `budget` bounds the element data the
    /// parse decodes more than once.
    pub(crate) fn parse_with(bytes: &[u8], strict: bool, mut budget: DecodeBudget) -> Result<Self> {
        let header = ProfileHeader::parse(bytes)?;
        if strict && header.reserved.iter().any(|&b| b != 0) {
            // The reserved field is the header's last 28 bytes (§7.2 Table 18).
            return Err(
                IccError::Malformed("icc: nonzero reserved header bytes (strict)")
                    .located(100, None),
            );
        }
        let entries = parse_tag_table(bytes)?;
        let data_start = tag_table_end(entries.len());
        let mut tags = Vec::with_capacity(entries.len());
        // The tag table may name the profile's own length for free; rows naming more are charged.
        let mut allowance = Allowance::of(bytes);
        for entry in entries {
            let start = entry.offset as usize;
            // Every failure from here on is this tag's: locate it at the element's declared start.
            let at_tag = |e: IccError| e.located(start, Some(entry.signature));
            if strict && start < data_start {
                return Err(at_tag(IccError::Malformed(
                    "icc: tag data overlaps the header or tag table (strict)",
                )));
            }
            let end = start
                .checked_add(entry.size as usize)
                .ok_or_else(|| at_tag(IccError::Malformed("icc: tag size overflow")))?;
            let element = bytes
                .get(start..end)
                .ok_or_else(|| at_tag(IccError::Malformed("icc: tag data out of bounds")))?;
            allowance.take(element.len(), &mut budget).map_err(at_tag)?;
            tags.push(Tag {
                signature: entry.signature,
                data: decode_tag(element, &mut budget).map_err(at_tag)?,
            });
        }
        Ok(Self { header, tags })
    }

    /// The decoded data of the tag with the given signature, if present.
    ///
    /// Accepts anything convertible to a [`Signature`] — a [`crate::KnownTag`], four bytes
    /// (`profile.get(*b"wtpt")`), or a `Signature` itself.
    #[must_use]
    pub fn get(&self, signature: impl Into<Signature>) -> Option<&TagData> {
        let signature = signature.into();
        self.tags
            .iter()
            .find(|tag| tag.signature == signature)
            .map(|tag| &tag.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal valid 128-byte header (the required closed-registry fields plus `acsp`); the rest
    /// is zero, which is a valid "unspecified" for every open field.
    fn header() -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[12..16].copy_from_slice(b"mntr"); // device class
        b[16..20].copy_from_slice(b"RGB "); // data colour space
        b[20..24].copy_from_slice(b"XYZ "); // PCS
        b[36..40].copy_from_slice(b"acsp"); // magic
        b // rendering intent at 64 is 0 (perceptual)
    }

    #[test]
    fn model_stays_eq() {
        // Compile-time guard: every TagData payload is integer-backed, so the whole model is `Eq`.
        // A future variant carrying an `f64` would silently strip `Eq` from `TagData`, `IccProfile`
        // and everything between; fail here instead so the loss is a deliberate decision.
        fn assert_eq_capable<T: Eq>() {}
        assert_eq_capable::<TagData>();
        assert_eq_capable::<IccProfile>();
    }

    #[test]
    fn parses_minimal_profile_and_looks_up_tags() {
        let mut b = header();
        b.extend_from_slice(&1u32.to_be_bytes()); // tag count
        let offset = 128 + 4 + 12; // first byte after the one-row table
        b.extend_from_slice(b"wtpt");
        b.extend_from_slice(&(offset as u32).to_be_bytes());
        b.extend_from_slice(&12u32.to_be_bytes());
        b.extend_from_slice(b"zzzz\x00\x00\x00\x00\x00\x00\x00\x00"); // unknown 12-byte element

        let profile = IccProfile::parse(&b).unwrap();
        assert_eq!(profile.tags.len(), 1);
        // An unmodelled element type is preserved as Raw and is still locatable by signature.
        assert!(matches!(
            profile.get(Signature(*b"wtpt")),
            Some(TagData::Raw { .. })
        ));
        assert!(profile.get(Signature(*b"abcd")).is_none());
    }

    #[test]
    fn rejects_tag_data_out_of_bounds() {
        let mut b = header();
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend_from_slice(b"wtpt");
        b.extend_from_slice(&10_000u32.to_be_bytes()); // offset past EOF
        b.extend_from_slice(&20u32.to_be_bytes());
        let err = IccProfile::parse(&b).unwrap_err();
        assert_eq!(err.message(), "icc: tag data out of bounds");
        assert_eq!(err.offset(), Some(10_000));
        assert_eq!(err.tag(), Some(Signature(*b"wtpt")));
    }

    #[test]
    fn element_decode_failure_is_located_at_its_tag() {
        let mut b = header();
        b.extend_from_slice(&2u32.to_be_bytes()); // two tags
        let first = 128 + 4 + 2 * 12;
        // An unmodelled element first, so the failing tag is not the first row.
        b.extend_from_slice(b"wtpt");
        b.extend_from_slice(&(first as u32).to_be_bytes());
        b.extend_from_slice(&8u32.to_be_bytes());
        b.extend_from_slice(b"targ");
        b.extend_from_slice(&(first as u32 + 8).to_be_bytes());
        b.extend_from_slice(&9u32.to_be_bytes());
        b.extend_from_slice(b"zzzz\x00\x00\x00\x00");
        b.extend_from_slice(b"text\x00\x00\x00\x00\x80"); // non-ASCII textType
        let err = IccProfile::parse(&b).unwrap_err();
        assert_eq!(err.message(), "icc: non-ASCII textType");
        assert_eq!(err.offset(), Some(first as u64 + 8));
        assert_eq!(err.tag(), Some(Signature(*b"targ")));
    }

    /// A profile whose `rows` tag-table rows all name one unmodelled `element_len`-byte element.
    fn profile_naming_one_element(rows: u16, element_len: usize) -> Vec<u8> {
        let mut b = header();
        b.extend_from_slice(&u32::from(rows).to_be_bytes());
        let offset = 128 + 4 + 12 * usize::from(rows);
        for row in 0..rows {
            let [hi, lo] = row.to_be_bytes();
            b.extend_from_slice(&[b'p', b'r', hi, lo]); // a private tag per row
            b.extend_from_slice(&(offset as u32).to_be_bytes());
            b.extend_from_slice(&(element_len as u32).to_be_bytes());
        }
        b.extend_from_slice(b"zzzz");
        b.resize(offset + element_len, 0);
        b
    }

    /// Rows naming one element past the profile's own length charge the excess, located at the
    /// row that passes the budget: 3 rows of a 100-byte element in a 268-byte profile name 300
    /// bytes, 32 past it.
    #[test]
    fn tag_rows_naming_one_element_are_charged_past_the_profile() {
        let b = profile_naming_one_element(3, 100);
        assert_eq!(b.len(), 268);
        let reader = |budget| crate::IccReader::new().with_max_shared_bytes(budget);
        let profile = reader(32).parse(&b).expect("exactly fits");
        assert_eq!(profile.tags.len(), 3);
        let err = reader(31).parse(&b).expect_err("one byte over");
        assert_eq!(err.message(), crate::budget::OVER_BUDGET);
        assert_eq!(err.offset(), Some(168));
        assert_eq!(err.tag(), Some(Signature([b'p', b'r', 0, 2])));
    }

    /// `IccProfile::parse` holds the default budget, 32 times the profile's length: 100 rows of a
    /// 1000-byte element in a 2332-byte profile name 97 668 bytes past it, over the 74 624 it
    /// allows, and lifting the budget admits them.
    #[test]
    fn parse_holds_the_default_budget() {
        let b = profile_naming_one_element(100, 1000);
        assert_eq!(b.len(), 2332);
        let err = IccProfile::parse(&b).expect_err("past the default budget");
        assert_eq!(err.message(), crate::budget::OVER_BUDGET);
        let lifted = crate::IccReader::new().with_max_shared_bytes(u64::MAX);
        assert_eq!(lifted.parse(&b).expect("unbounded").tags.len(), 100);
    }

    #[test]
    fn empty_tag_table_is_valid() {
        let mut b = header();
        b.extend_from_slice(&0u32.to_be_bytes()); // zero tags
        let profile = IccProfile::parse(&b).unwrap();
        assert!(profile.tags.is_empty());
    }

    #[test]
    fn strict_mode_rejects_nonzero_reserved_header_bytes() {
        let mut b = header();
        b.extend_from_slice(&0u32.to_be_bytes()); // empty tag table
        b[100] = 1; // a reserved header byte (100..128)
        assert!(IccProfile::parse(&b).is_ok()); // lenient tolerates it
        let err = crate::IccReader::new()
            .with_strict(true)
            .parse(&b)
            .unwrap_err(); // strict rejects it
        assert_eq!((err.offset(), err.tag()), (Some(100), None));
    }

    #[test]
    fn strict_mode_rejects_tag_overlapping_the_table() {
        let mut b = header();
        b.extend_from_slice(&1u32.to_be_bytes()); // one tag
        b.extend_from_slice(b"wtpt");
        b.extend_from_slice(&8u32.to_be_bytes()); // offset 8 — inside the header
        b.extend_from_slice(&12u32.to_be_bytes());
        assert!(IccProfile::parse(&b).is_ok()); // lenient allows odd offsets
        // Strict requires offsets past the table.
        let err = crate::IccReader::new()
            .with_strict(true)
            .parse(&b)
            .unwrap_err();
        assert_eq!(
            err.message(),
            "icc: tag data overlaps the header or tag table (strict)"
        );
        assert_eq!(
            (err.offset(), err.tag()),
            (Some(8), Some(Signature(*b"wtpt")))
        );
    }
}
