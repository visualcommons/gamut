//! The decode budget: how many bytes one parse may decode beyond the bytes it was given.
//!
//! ICC lets one piece of element data be named more than once: several tag-table rows may name
//! one element (ICC.1:2022 §7.3.1), several `mluc` records one string (§10.15), several `psid`
//! positions one structure (§10.20.1), and nothing stops `dict` or `rcs2` records naming one item.
//! The model decodes each name into its own copy (sharing the decoded data is #1318), so without a
//! bound a 980 140-byte profile whose 40 000 rows name one element decoded 20 GB.
//!
//! Each such *container* — the profile's tag table, or one element's record table — may name, for
//! free, as many bytes as it holds itself: the items a container names lie inside it, so items
//! named once each sum to at most its length, and **a profile in which nothing is named twice is
//! never charged**, whatever its size. Only the bytes a container names beyond its own length are
//! charged, against one [`DecodeBudget`] the whole parse shares, before the item is decoded. A
//! container decoded twice (a shared `psid` element, say) charges its own repeats again, because
//! its decoded copy repeats them again.

use crate::error::{IccError, Result};

/// The message of the refusal a parse gives past its decode budget.
pub(crate) const OVER_BUDGET: &str = "icc: shared element data exceeds the decode budget";

/// The default budget, as a multiple of the profile's length.
///
/// The largest family of registered tags that hold one element type and may name one element is
/// the 18 transform tags (`A2B0`–`A2B2`, `B2A0`–`B2A2`, `D2B0`–`D2B3`, `B2D0`–`B2D3`, `gamt`,
/// `pre0`–`pre2`). Tags naming one element repeat it once per name after the first, and the
/// distinct elements of a profile sum to at most its length, so a profile whose every group of
/// sharing tags is no larger than that family repeats under 17 times its length. 32 leaves the rest
/// for text and records named more than once inside those elements.
pub(crate) const DEFAULT_SHARED_FACTOR: u64 = 32;

/// The bytes one parse may decode more than once, shared by every decoder that parse reaches.
#[derive(Debug)]
pub(crate) struct DecodeBudget {
    /// Bytes that may still be charged.
    remaining: u64,
}

impl DecodeBudget {
    /// A budget of `bytes` repeated bytes.
    pub(crate) fn new(bytes: u64) -> Self {
        Self { remaining: bytes }
    }

    /// The default budget for a profile of `len` bytes: [`DEFAULT_SHARED_FACTOR`] times its length.
    pub(crate) fn for_input(len: usize) -> Self {
        Self::new((len as u64).saturating_mul(DEFAULT_SHARED_FACTOR))
    }

    /// Charges `bytes`, or refuses them if they pass what remains.
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(bytes as u64)
            .ok_or(IccError::Malformed(OVER_BUDGET))?;
        Ok(())
    }
}

/// The bytes one container may still name for free: at first, its own length.
#[derive(Debug)]
pub(crate) struct Allowance(usize);

impl Allowance {
    /// The allowance of a container whose bytes are `container`.
    pub(crate) fn of(container: &[u8]) -> Self {
        Self(container.len())
    }

    /// Accounts for the container naming `bytes` more: what the allowance still covers is free,
    /// and the rest is charged to `budget`.
    pub(crate) fn take(&mut self, bytes: usize, budget: &mut DecodeBudget) -> Result<()> {
        let free = bytes.min(self.0);
        self.0 -= free;
        budget.charge(bytes - free)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names within the container's own length are free, so a zero budget never refuses them.
    #[test]
    fn names_within_the_container_are_free() {
        let mut budget = DecodeBudget::new(0);
        let mut allowance = Allowance::of(&[0; 10]);
        allowance
            .take(4, &mut budget)
            .expect("inside the container");
        allowance
            .take(6, &mut budget)
            .expect("exactly the container");
        let err = allowance
            .take(1, &mut budget)
            .expect_err("one byte past it");
        assert_eq!(err.message(), OVER_BUDGET);
    }

    /// A name straddling the allowance charges only its part past it: 10 free bytes and a 5-byte
    /// budget admit exactly 15, and nothing more.
    #[test]
    fn a_name_straddling_the_allowance_charges_only_its_excess() {
        let mut budget = DecodeBudget::new(5);
        let mut allowance = Allowance::of(&[0; 10]);
        allowance.take(15, &mut budget).expect("exactly fits");
        assert_eq!(budget.remaining, 0);
        allowance
            .take(0, &mut budget)
            .expect("naming nothing is free");
        let err = allowance.take(1, &mut budget).expect_err("one byte over");
        assert_eq!(err.message(), OVER_BUDGET);
    }

    /// The default budget is the documented multiple of the input's length.
    #[test]
    fn the_default_budget_is_32_times_the_input() {
        assert_eq!(DecodeBudget::for_input(1000).remaining, 32_000);
    }
}
