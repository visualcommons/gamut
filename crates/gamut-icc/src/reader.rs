//! The ICC profile reader.

use crate::budget::DecodeBudget;
use crate::error::Result;
use crate::profile::IccProfile;

/// Reader for an ICC profile, with parse options.
///
/// `IccReader::new().parse(bytes)` is equivalent to [`IccProfile::parse`]. Enable
/// [`with_strict`](IccReader::with_strict) to additionally reject non-conformant inputs that the lenient
/// default tolerates (nonzero reserved header bytes; tags whose data overlaps the header or tag
/// table).
///
/// # Shared element data
///
/// ICC lets one piece of element data be named more than once — several tag-table rows naming one
/// element (ICC.1:2022 §7.3.1), several `mluc` records one string (§10.15), several `psid`
/// positions one structure (§10.20.1), several `dict` or `rcs2` records one item. Each place named
/// is decoded once, and every name of it shares that one decode ([`Tag::shares_data_with`](crate::Tag::shares_data_with)),
/// so a repeat costs nothing however often it occurs.
///
/// What sharing cannot reach is *distinct* places that partially overlap, which §7.3.1 forbids of
/// tag elements and §10 leaves unsaid of record tables. A parse therefore holds a budget of bytes
/// it may decode more than once: each tag table or record table may name its own length for free
/// in distinct places, and only what those name beyond that — bytes some other distinct place also
/// names — is charged, before it is decoded. A profile in which no two distinct places overlap is
/// never charged, whatever its size. The default budget is 32 times the profile's length; what it
/// stops accepting is a profile whose overlapping elements or records name more than that, which
/// no conformant tag table does. Past the budget the parse fails with
/// [`IccError::MalformedAt`](crate::IccError::MalformedAt) located at the element whose name
/// passed it. Set your own with [`with_max_shared_bytes`](IccReader::with_max_shared_bytes).
#[derive(Debug, Clone, Default)]
pub struct IccReader {
    strict: bool,
    /// The decode budget in bytes; `None` is 32 times the profile's length.
    max_shared_bytes: Option<u64>,
}

impl IccReader {
    /// A reader with lenient parsing (the default).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets whether to reject non-conformant inputs in addition to malformed ones.
    #[must_use]
    pub fn with_strict(mut self, yes: bool) -> Self {
        self.strict = yes;
        self
    }

    /// Sets how many bytes the parse may decode more than once through partially overlapping names
    /// (see [Shared element data](IccReader#shared-element-data)), replacing the default of 32
    /// times the profile's length. `0` refuses every overlap (a repeat of one place is shared and
    /// never charged); `u64::MAX` lifts the bound.
    #[must_use]
    pub fn with_max_shared_bytes(mut self, bytes: u64) -> Self {
        self.max_shared_bytes = Some(bytes);
        self
    }

    /// Parses an ICC profile from its bytes.
    ///
    /// # Errors
    ///
    /// Returns [`IccError::MalformedAt`](crate::IccError::MalformedAt) if the profile is malformed,
    /// or — in strict mode — non-conformant, located as [`IccProfile::parse`] documents, or if it
    /// names overlapping element data past the reader's decode budget.
    pub fn parse(&self, bytes: &[u8]) -> Result<IccProfile> {
        let budget = self
            .max_shared_bytes
            .map_or_else(|| DecodeBudget::for_input(bytes.len()), DecodeBudget::new);
        IccProfile::parse_with(bytes, self.strict, budget)
    }
}
