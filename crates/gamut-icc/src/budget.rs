//! Decoding what ICC names more than once: once per place, under a budget for overlap.
//!
//! ICC lets one piece of element data be named more than once: several tag-table rows may name one
//! element (ICC.1:2022 §7.3.1), several `mluc` records one string (§10.15), several `psid` positions
//! one structure (§10.20.1), and nothing stops `dict` or `rcs2` records naming one item. Decoding
//! each name into its own copy bounds the decoded model by the number of names times the input, not
//! by the input: a 980 140-byte profile whose 40 000 rows name one element decoded 20 GB.
//!
//! So each *container* — the profile's tag table, or one element's record table — decodes every
//! distinct place it names once, through a [`Shared`] table keyed by that place, and every name of
//! it holds the same decoded value: a repeat costs nothing, which is how lcms2 links tags
//! (`TagLinked`, `cmsio0.c`).
//!
//! What sharing cannot reach is two *distinct* places that overlap. A container may name, for free,
//! as many bytes as it holds itself: distinct items that do not overlap lie inside it, so they sum to
//! at most its length, and **a container whose items do not partially overlap is never charged**,
//! whatever its size. Only the bytes its distinct items name beyond its own length are charged,
//! against one [`DecodeBudget`] the whole parse shares, before the item is decoded. For tag
//! elements that excess is exactly what §7.3.1 forbids ("Tag data elements shall not partially
//! overlap"); the record tables of §10 do not say, so their overlap is charged the same way.

use std::collections::BTreeMap;

use crate::error::{IccError, Result};

/// The message of the refusal a parse gives past its decode budget.
pub(crate) const OVER_BUDGET: &str = "icc: overlapping element data exceeds the decode budget";

/// The default budget, as a multiple of the profile's length.
///
/// A conformant profile is never charged, so the budget bounds only overlap the specification
/// forbids (tag elements, §7.3.1) or leaves unsaid (record tables): it is how much of that a reader
/// still accepts, to carry the non-conformant files the world holds, before it refuses one. 32 times
/// the profile's length keeps the decoded model a constant multiple of the input.
pub(crate) const DEFAULT_SHARED_FACTOR: u64 = 32;

/// The bytes one parse may decode more than once, shared by every decoder that parse reaches.
#[derive(Debug)]
pub(crate) struct DecodeBudget {
    /// Bytes that may still be charged.
    remaining: u64,
}

impl DecodeBudget {
    /// A budget of `bytes` overlapping bytes.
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

/// The items one container has decoded, keyed by the place it names them at, so every later name
/// of that place shares the first decode. `V` is cheap to clone: an `Arc`, or a model type whose
/// payload sits behind one.
#[derive(Debug)]
pub(crate) struct Shared<K, V> {
    decoded: BTreeMap<K, V>,
}

impl<K: Ord, V: Clone> Shared<K, V> {
    /// An empty table.
    pub(crate) fn new() -> Self {
        Self {
            decoded: BTreeMap::new(),
        }
    }

    /// The item at `key`: the one decoded at its first name, or — at that first name — what
    /// `decode` returns. `decode` runs at most once per key, so the work of a repeat is a lookup.
    pub(crate) fn get_or_decode(
        &mut self,
        key: K,
        decode: impl FnOnce() -> Result<V>,
    ) -> Result<V> {
        if let Some(value) = self.decoded.get(&key) {
            return Ok(value.clone());
        }
        let value = decode()?;
        self.decoded.insert(key, value.clone());
        Ok(value)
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

    /// A key decodes once: its repeat returns the first value without running `decode`, a distinct
    /// key decodes afresh, and a failed decode stores nothing.
    #[test]
    fn shared_decodes_each_key_once() {
        let mut shared = Shared::new();
        let mut get =
            |key, decode: fn() -> Result<&'static str>| shared.get_or_decode(key, decode).ok();
        assert_eq!(get(1, || Ok("first")), Some("first"));
        assert_eq!(get(1, || panic!("a repeat must not decode")), Some("first"));
        assert_eq!(get(2, || Ok("second")), Some("second"));
        assert_eq!(get(3, || Err(IccError::Malformed("bad"))), None);
        assert_eq!(get(3, || Ok("third")), Some("third"));
    }
}
