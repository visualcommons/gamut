//! `dictType` (ICC.1:2022 §10.9): a dictionary of name→value pairs, each optionally carrying
//! localized display strings.
//!
//! Names and values are UTF-16BE strings (not NUL-terminated); the optional display name/value are
//! `multiLocalizedUnicodeType` elements. All four items are addressed by `(offset, size)` pairs in a
//! fixed-size record, with the string/mluc storage packed 4-byte-aligned after the record table.
//!
//! The on-disk record size (16/24/32 bytes) selects how many items a record can carry; it is
//! recomputed on write from which display elements are present. A display item marked "present but
//! not for display" (a nonzero offset with a zero size, §10.9) is decoded as absent — the one dict
//! nuance gamut-icc does not round-trip distinctly.
//!
//! §10.9 requires unique *name* strings but nothing stops two records naming one value string or
//! display element, so every item a record names is decoded once per place and shared by each record
//! naming it, and written shared again.

use std::collections::HashMap;
use std::sync::Arc;

use crate::budget::{Allowance, DecodeBudget, Shared};
use crate::bytes::{ByteReader, pad_to_4};
use crate::error::{IccError, Result};
use crate::mluc::{Mluc, decode_mluc, encode_mluc};

/// One name→value record of a [`Dict`] (§10.9 Table 39).
///
/// Build one with [`DictEntry::new`] and the `with_display_*` methods; read it through its
/// accessors. Records naming one item share its decoded value rather than holding a copy each, and
/// a cloned entry shares its items too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictEntry {
    /// The name string (required, non-empty).
    name: Arc<str>,
    /// The value string, if present (`None` when the value offset is zero).
    value: Option<Arc<str>>,
    /// The localized display form of the name, if present.
    display_name: Option<Arc<Mluc>>,
    /// The localized display form of the value, if present.
    display_value: Option<Arc<Mluc>>,
}

impl DictEntry {
    /// An entry of `name` and, if present, `value`, with no display forms. A present but empty
    /// value (`Some("")`) stays distinct from an absent one.
    #[must_use]
    pub fn new(name: &str, value: Option<&str>) -> Self {
        Self {
            name: Arc::from(name),
            value: value.map(Arc::from),
            display_name: None,
            display_value: None,
        }
    }

    /// This entry with `display` as the localized display form of its name.
    #[must_use]
    pub fn with_display_name(mut self, display: Mluc) -> Self {
        self.display_name = Some(Arc::new(display));
        self
    }

    /// This entry with `display` as the localized display form of its value.
    #[must_use]
    pub fn with_display_value(mut self, display: Mluc) -> Self {
        self.display_value = Some(Arc::new(display));
        self
    }

    /// The name string.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The value string, if present.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    /// The localized display form of the name, if present.
    #[must_use]
    pub fn display_name(&self) -> Option<&Mluc> {
        self.display_name.as_deref()
    }

    /// The localized display form of the value, if present.
    #[must_use]
    pub fn display_value(&self) -> Option<&Mluc> {
        self.display_value.as_deref()
    }
}

/// A `dictType` element (§10.9): a metadata dictionary of unique-named records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dict {
    /// The name→value records.
    pub entries: Vec<DictEntry>,
}

/// Decodes a `dictType` element. Records naming one item share its one decode; distinct items
/// naming more bytes than the element holds — they overlap — charge the excess to `budget`.
pub(crate) fn decode_dict(element: &[u8], budget: &mut DecodeBudget) -> Result<Dict> {
    let mut r = ByteReader::at(element, 8)?;
    let count = r.u32()? as usize;
    let record_size = r.u32()? as usize;
    if !matches!(record_size, 16 | 24 | 32) {
        return Err(IccError::Malformed(
            "icc: dict record size not 16, 24, or 32",
        ));
    }
    // Bound the record table (starts at byte 16) against the element before iterating.
    if count
        .checked_mul(record_size)
        .and_then(|n| n.checked_add(16))
        .is_none_or(|end| end > element.len())
    {
        return Err(IccError::Malformed(
            "icc: dict record table exceeds element",
        ));
    }
    let mut entries = Vec::with_capacity(count);
    let mut items = Items {
        element,
        strings: Shared::new(),
        displays: Shared::new(),
        allowance: Allowance::of(element),
        budget,
    };
    for i in 0..count {
        let mut rr = ByteReader::at(element, 16 + i * record_size)?;
        let name = decode_string(&mut items, rr.u32()? as usize, rr.u32()? as usize)?.ok_or(
            IccError::Malformed("icc: dict record without a name string"),
        )?;
        let value = decode_string(&mut items, rr.u32()? as usize, rr.u32()? as usize)?;
        let display_name = if record_size >= 24 {
            decode_display(&mut items, rr.u32()? as usize, rr.u32()? as usize)?
        } else {
            None
        };
        let display_value = if record_size == 32 {
            decode_display(&mut items, rr.u32()? as usize, rr.u32()? as usize)?
        } else {
            None
        };
        entries.push(DictEntry {
            name,
            value,
            display_name,
            display_value,
        });
    }
    Ok(Dict { entries })
}

/// The item storage a `dict`'s records name, what it has decoded, and what naming it costs: each
/// place is decoded once and shared, and distinct places naming more bytes than the element holds
/// charge the excess to the budget.
struct Items<'e, 'b> {
    element: &'e [u8],
    /// Name and value strings, by `(offset, size)`.
    strings: Shared<(usize, usize), Arc<str>>,
    /// Display `mluc` elements, by `(offset, size)`.
    displays: Shared<(usize, usize), Arc<Mluc>>,
    allowance: Allowance,
    budget: &'b mut DecodeBudget,
}

/// Decodes a UTF-16BE string item; a zero offset means the item is absent.
fn decode_string(items: &mut Items, offset: usize, size: usize) -> Result<Option<Arc<str>>> {
    if offset == 0 {
        return Ok(None);
    }
    let end = offset
        .checked_add(size)
        .ok_or(IccError::Malformed("icc: dict string overflow"))?;
    let bytes = items
        .element
        .get(offset..end)
        .ok_or(IccError::Malformed("icc: dict string out of bounds"))?;
    let (allowance, budget) = (&mut items.allowance, &mut *items.budget);
    let text = items.strings.get_or_decode((offset, size), || {
        allowance.take(size, budget)?;
        decode_utf16be(bytes).map(Arc::from)
    })?;
    Ok(Some(text))
}

/// Decodes an optional `multiLocalizedUnicodeType` display item; a zero offset or size means absent
/// (the latter folds the rare "present but not for display" marker into absence).
fn decode_display(items: &mut Items, offset: usize, size: usize) -> Result<Option<Arc<Mluc>>> {
    if offset == 0 || size == 0 {
        return Ok(None);
    }
    let end = offset
        .checked_add(size)
        .ok_or(IccError::Malformed("icc: dict display element overflow"))?;
    let bytes = items.element.get(offset..end).ok_or(IccError::Malformed(
        "icc: dict display element out of bounds",
    ))?;
    let (allowance, budget) = (&mut items.allowance, &mut *items.budget);
    let display = items.displays.get_or_decode((offset, size), || {
        allowance.take(size, budget)?;
        decode_mluc(bytes, budget).map(Arc::new)
    })?;
    Ok(Some(display))
}

/// Decodes UTF-16BE bytes into a `String` (dict strings are not NUL-terminated, so nothing is
/// trimmed).
fn decode_utf16be(bytes: &[u8]) -> Result<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(IccError::Malformed("icc: odd-length UTF-16 dict string"));
    }
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes([c[0], c[1]]));
    let mut text = String::new();
    for unit in char::decode_utf16(units) {
        text.push(unit.map_err(|_| IccError::Malformed("icc: invalid UTF-16 dict string"))?);
    }
    Ok(text)
}

/// Serializes a `dictType` element (the inverse of [`decode_dict`]). The record size is chosen as
/// the smallest of 16/24/32 that can carry the display items actually present. Records sharing one
/// decoded item share its storage again, so the element written is bounded by the model's distinct
/// items, not by its records.
pub(crate) fn encode_dict(dict: &Dict, out: &mut Vec<u8>) {
    let has_display_value = dict.entries.iter().any(|e| e.display_value.is_some());
    let has_display_name = dict.entries.iter().any(|e| e.display_name.is_some());
    let record_size = if has_display_value {
        32
    } else if has_display_name {
        24
    } else {
        16
    };

    out.extend_from_slice(b"dict");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(dict.entries.len() as u32).to_be_bytes());
    out.extend_from_slice(&(record_size as u32).to_be_bytes());

    let mut storage = Storage {
        start: 16 + dict.entries.len() * record_size,
        bytes: Vec::new(),
        stored: HashMap::new(),
    };
    let mut records = Vec::new();
    for entry in &dict.entries {
        let name = storage.string(Some(&entry.name));
        let value = storage.string(entry.value.as_ref());
        let display_name = storage.mluc(entry.display_name.as_ref());
        let display_value = storage.mluc(entry.display_value.as_ref());
        records.push((name, value, display_name, display_value));
    }

    for (name, value, display_name, display_value) in records {
        push_range(out, name);
        push_range(out, value);
        if record_size >= 24 {
            push_range(out, display_name);
        }
        if record_size == 32 {
            push_range(out, display_value);
        }
    }
    out.extend_from_slice(&storage.bytes);
}

/// The 4-byte-aligned storage area of a `dict` being written: where it starts in the element, its
/// bytes so far, and the `(offset, size)` of each shared item already in it, keyed by where that
/// item's one decoded value lives.
struct Storage {
    start: usize,
    bytes: Vec<u8>,
    stored: HashMap<*const u8, (u32, u32)>,
}

impl Storage {
    /// The `(offset, size)` of `item` relative to the element start, appending it by `write` unless
    /// it is already stored. `None` yields the absent marker `(0, 0)`.
    fn place<T: ?Sized>(
        &mut self,
        item: Option<&Arc<T>>,
        write: impl FnOnce(&T, &mut Vec<u8>),
    ) -> (u32, u32) {
        let Some(item) = item else {
            return (0, 0);
        };
        let bytes = &mut self.bytes;
        let start = self.start;
        *self
            .stored
            .entry(Arc::as_ptr(item).cast::<u8>())
            .or_insert_with(|| {
                pad_to_4(bytes);
                let at = bytes.len();
                write(item, bytes);
                ((start + at) as u32, (bytes.len() - at) as u32)
            })
    }

    /// Places a UTF-16BE string.
    fn string(&mut self, text: Option<&Arc<str>>) -> (u32, u32) {
        self.place(text, |text, bytes| {
            bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        })
    }

    /// Places a `multiLocalizedUnicodeType` display element.
    fn mluc(&mut self, mluc: Option<&Arc<Mluc>>) -> (u32, u32) {
        self.place(mluc, encode_mluc)
    }
}

/// Appends an `(offset, size)` pair as two big-endian `uInt32`.
fn push_range(out: &mut Vec<u8>, (offset, size): (u32, u32)) {
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(&size.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::OVER_BUDGET;
    use crate::mluc::MlucRecord;

    /// [`super::decode_dict`] under an unbounded budget, for the tests about the element itself.
    fn decode_dict(element: &[u8]) -> Result<Dict> {
        super::decode_dict(element, &mut DecodeBudget::new(u64::MAX))
    }

    /// A `dict` of `count` records of `record_size` bytes. Record `k` names a `name_len`-byte
    /// string `k · name_stride` bytes past the first as both its name and its value, and — for a
    /// 24-byte record — the `display` element stored after the strings, `k · display_growth` bytes
    /// longer than the first record's.
    fn dict_naming(
        count: usize,
        record_size: usize,
        (name_len, name_stride): (usize, usize),
        display: &[u8],
        display_growth: usize,
    ) -> Vec<u8> {
        let mut e = b"dict\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&(count as u32).to_be_bytes());
        e.extend_from_slice(&(record_size as u32).to_be_bytes());
        let name_at = 16 + count * record_size;
        let strings_len = name_len + (count - 1) * name_stride;
        let display_at = name_at + strings_len;
        for k in 0..count {
            for _ in 0..2 {
                // the name, then the value, naming the same string
                e.extend_from_slice(&((name_at + k * name_stride) as u32).to_be_bytes());
                e.extend_from_slice(&(name_len as u32).to_be_bytes());
            }
            if record_size == 24 {
                e.extend_from_slice(&(display_at as u32).to_be_bytes());
                e.extend_from_slice(&((display.len() + k * display_growth) as u32).to_be_bytes());
            }
        }
        e.extend_from_slice(&[0, b'a'].repeat(strings_len / 2));
        e.extend_from_slice(display);
        e.resize(e.len() + (count - 1) * display_growth, 0);
        e
    }

    /// A 128-byte display `mluc`.
    fn display() -> Vec<u8> {
        let mut display = Vec::new();
        encode_mluc(&en_us(&"a".repeat(50)), &mut display);
        assert_eq!(display.len(), 128);
        display
    }

    /// Records naming one string and one display element decode each once and share them, names
    /// and values alike, so a zero budget admits them: 3 records name 3 × (40 + 40 + 128) bytes of
    /// a 256-byte element.
    #[test]
    fn dict_records_naming_one_item_share_its_one_decode() {
        let e = dict_naming(3, 24, (40, 0), &display(), 0);
        assert_eq!(e.len(), 256);
        let dict = super::decode_dict(&e, &mut DecodeBudget::new(0)).expect("sharing is free");
        let first = &dict.entries[0];
        for entry in &dict.entries {
            assert!(Arc::ptr_eq(&entry.name, &first.name));
            assert!(Arc::ptr_eq(entry.value.as_ref().unwrap(), &first.name));
            let display = entry.display_name.as_ref().unwrap();
            assert!(Arc::ptr_eq(display, first.display_name.as_ref().unwrap()));
        }
        assert_eq!(first.display_name(), Some(&en_us(&"a".repeat(50))));
    }

    /// Records naming distinct, overlapping strings charge what they name past the element's own
    /// length: 3 records of 40-byte strings two bytes apart in a 108-byte element name 120 bytes,
    /// 12 past it (each value shares its record's name, so it adds nothing).
    #[test]
    fn dict_records_naming_overlapping_strings_are_charged_past_the_element() {
        let e = dict_naming(3, 16, (40, 2), &[], 0);
        assert_eq!(e.len(), 108);
        let dict = super::decode_dict(&e, &mut DecodeBudget::new(12)).expect("exactly fits");
        assert_eq!(dict.entries.len(), 3);
        let err = super::decode_dict(&e, &mut DecodeBudget::new(11)).expect_err("one byte over");
        assert_eq!(err.message(), OVER_BUDGET);
    }

    /// Records naming distinct, overlapping display elements charge them too: 3 records of a
    /// 2-byte name and display elements of 128, 129 and 130 bytes at one offset, in a 220-byte
    /// element, name 389 bytes, 169 past it.
    #[test]
    fn dict_records_naming_overlapping_display_elements_are_charged_past_the_element() {
        let e = dict_naming(3, 24, (2, 0), &display(), 1);
        assert_eq!(e.len(), 220);
        let dict = super::decode_dict(&e, &mut DecodeBudget::new(169)).expect("exactly fits");
        assert_eq!(
            dict.entries[2].display_name(),
            Some(&en_us(&"a".repeat(50)))
        );
        let err = super::decode_dict(&e, &mut DecodeBudget::new(168)).expect_err("one byte over");
        assert_eq!(err.message(), OVER_BUDGET);
    }

    /// Records sharing decoded items are written sharing their storage, so the element they
    /// re-encode to is the element they came from.
    #[test]
    fn encode_dict_writes_a_shared_item_once() {
        let e = dict_naming(3, 24, (40, 0), &display(), 0);
        let mut out = Vec::new();
        encode_dict(&decode_dict(&e).unwrap(), &mut out);
        assert_eq!(out, e);
    }

    #[test]
    fn dict_with_exactly_sized_record_table_decodes() {
        // One 16-byte record filling the element exactly (the name offset points back into the
        // reserved header bytes): the table bound rejects only a table *exceeding* the element,
        // so an exact fit is valid.
        let mut e = b"dict\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&1u32.to_be_bytes()); // record count
        e.extend_from_slice(&16u32.to_be_bytes()); // record size
        e.extend_from_slice(&4u32.to_be_bytes()); // name offset → the reserved bytes
        e.extend_from_slice(&2u32.to_be_bytes()); // name size (one UTF-16 unit)
        e.extend_from_slice(&0u32.to_be_bytes()); // value offset: absent
        e.extend_from_slice(&0u32.to_be_bytes()); // value size
        assert_eq!(e.len(), 32); // 16 + 1 × 16 == element length
        let dict = decode_dict(&e).unwrap();
        assert_eq!(dict.entries.len(), 1);
        assert_eq!(dict.entries[0].value(), None);
    }

    #[test]
    fn dict_display_marker_decodes_as_absent() {
        // §10.9: a display item with a nonzero offset and zero size marks "present but not for
        // display"; gamut-icc folds it to absent (the documented leniency) instead of erroring.
        let mut e = b"dict\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&1u32.to_be_bytes()); // record count
        e.extend_from_slice(&24u32.to_be_bytes()); // record size (with display names)
        e.extend_from_slice(&40u32.to_be_bytes()); // name offset → storage after the table
        e.extend_from_slice(&2u32.to_be_bytes()); // name size
        e.extend_from_slice(&0u32.to_be_bytes()); // value offset: absent
        e.extend_from_slice(&0u32.to_be_bytes()); // value size
        e.extend_from_slice(&40u32.to_be_bytes()); // display-name offset: nonzero…
        e.extend_from_slice(&0u32.to_be_bytes()); // …with zero size: the marker
        e.extend_from_slice(&[0x00, 0x6B]); // "k"
        let dict = decode_dict(&e).unwrap();
        assert_eq!(dict.entries[0].name(), "k");
        assert_eq!(dict.entries[0].display_name(), None);
    }

    fn en_us(text: &str) -> Mluc {
        Mluc {
            records: vec![MlucRecord::new(*b"en", *b"US", text)],
        }
    }

    #[test]
    fn round_trips_names_and_values_only() {
        // No display elements → a 16-byte record layout.
        let dict = Dict {
            entries: vec![
                DictEntry::new("Author", Some("Ada")),
                // present-but-empty, distinct from absent
                DictEntry::new("Empty", Some("")),
                DictEntry::new("NoValue", None),
            ],
        };
        let mut out = Vec::new();
        encode_dict(&dict, &mut out);
        // 16-byte records: header (16) + 3×16 record table = 64, then storage.
        assert_eq!(&out[12..16], &16u32.to_be_bytes());
        assert_eq!(decode_dict(&out).unwrap(), dict);
    }

    #[test]
    fn round_trips_with_display_elements() {
        // A display_value forces the 32-byte record layout.
        let dict = Dict {
            entries: vec![
                DictEntry::new("Key", Some("Value"))
                    .with_display_name(en_us("The Key"))
                    .with_display_value(en_us("The Value")),
            ],
        };
        let mut out = Vec::new();
        encode_dict(&dict, &mut out);
        assert_eq!(&out[12..16], &32u32.to_be_bytes());
        assert_eq!(decode_dict(&out).unwrap(), dict);
    }

    /// The accessors read the items an entry was built from, present or absent.
    #[test]
    fn accessors_read_each_item() {
        let full = DictEntry::new("Key", Some("Value"))
            .with_display_name(en_us("The Key"))
            .with_display_value(en_us("The Value"));
        assert_eq!(full.name(), "Key");
        assert_eq!(full.value(), Some("Value"));
        assert_eq!(full.display_name(), Some(&en_us("The Key")));
        assert_eq!(full.display_value(), Some(&en_us("The Value")));
        let bare = DictEntry::new("Key", None);
        assert_eq!((bare.value(), bare.display_value()), (None, None));
    }

    #[test]
    fn display_name_only_uses_24_byte_records() {
        let dict = Dict {
            entries: vec![DictEntry::new("Key", None).with_display_name(en_us("The Key"))],
        };
        let mut out = Vec::new();
        encode_dict(&dict, &mut out);
        assert_eq!(&out[12..16], &24u32.to_be_bytes());
        assert_eq!(decode_dict(&out).unwrap(), dict);
    }

    #[test]
    fn rejects_invalid_record_size() {
        let mut e = b"dict\x00\x00\x00\x00".to_vec();
        e.extend_from_slice(&1u32.to_be_bytes()); // one record
        e.extend_from_slice(&20u32.to_be_bytes()); // record size 20 — not 16/24/32
        e.extend_from_slice(&[0u8; 20]);
        assert!(decode_dict(&e).is_err());
    }
}
