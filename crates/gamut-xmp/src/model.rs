//! The XMP property graph data model (Adobe XMP Part 1 §6).
//!
//! XMP describes one resource as a set of *properties*. Each [`XmpProperty`] is a namespaced name
//! with an [`XmpValue`] — a simple literal, a nested structure, or an array — and an optional list
//! of qualifiers (Part 1 §6.4). Arrays hold [`XmpItem`]s so an item can carry its own qualifiers
//! (notably the `xml:lang` of a language alternative, Part 1 §8.2.2.4).
//!
//! The accessors on [`XmpMeta`] (`get_text`, `set_text`, `get_lang_alt`, `set_lang_alt`, …) cover
//! the common cases without walking the tree by hand; the public fields stay available for the rest.
//!
//! # Invariant contract
//!
//! The graph is transparent data — every field is public, nothing is enforced by construction.
//! Three invariants make a graph *canonical*:
//!
//! - at most one top-level property per (namespace, name) — maintained by [`XmpMeta::set`];
//! - unique `xml:lang` per `rdf:Alt` (Part 1 §8.2.2.4) — rejected on parse
//!   ([`crate::XmpError::DuplicateLang`]) and maintained by [`XmpMeta::set_lang_alt`];
//! - the `"x-default"` alternative first — maintained by [`XmpMeta::set_lang_alt`].
//!
//! Mutating the public fields directly can build a non-canonical graph; the writer is infallible
//! and serializes such a graph as-is — well-formed XML of exactly what the graph says — without
//! validating or silently repairing it.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use crate::namespace::XML_NAMESPACE;

/// A parsed XMP packet's metadata: a set of top-level properties.
///
/// XMP is, at heart, a set of (namespace, name) → value triples describing one resource. Nested
/// structure and ordering are carried in the [`XmpValue`] tree, not here. Property order is
/// preserved (it is the document order on read, and the order the serializer emits).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct XmpMeta {
    /// The top-level properties, each qualified by its namespace.
    pub properties: Vec<XmpProperty>,
}

/// One XMP property: a namespaced name, its value, and any qualifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmpProperty {
    /// The XML namespace URI the property name lives in (e.g. the Dublin Core URI for `dc:title`).
    pub namespace: String,
    /// The local property name (e.g. `title`).
    pub name: String,
    /// The property's value.
    pub value: XmpValue,
    /// Qualifiers attached to the value (e.g. `xml:lang` on a language alternative, or an
    /// arbitrary RDF qualifier). Empty for a plain property.
    pub qualifiers: Vec<XmpProperty>,
}

/// An XMP value: a simple literal, a URI, a nested structure, or an array (Adobe XMP Part 1 §6.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmpValue {
    /// A simple literal value (text; typed values like dates/integers are text in the model,
    /// Part 1 §8.2).
    Simple(String),
    /// A simple *URI* value — serialized with `rdf:resource` rather than as element text
    /// (Part 1 §6.3.2 / §7.5). Kept distinct from [`XmpValue::Simple`] so the distinction
    /// round-trips.
    Uri(String),
    /// A structured value — an unordered set of named fields, themselves properties
    /// (Part 1 §6.3.3).
    Structured(Vec<XmpProperty>),
    /// An array value — see [`XmpArray`] for the RDF container kind.
    Array(XmpArray),
}

impl Default for XmpValue {
    /// An empty simple value — the neutral default for a freshly-declared property.
    fn default() -> Self {
        XmpValue::Simple(String::new())
    }
}

/// The three RDF array kinds XMP uses (Adobe XMP Part 1 §6.3.4). Items are 1-based and should share
/// a value type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmpArray {
    /// `rdf:Bag` — an unordered array.
    Bag(Vec<XmpItem>),
    /// `rdf:Seq` — an ordered array.
    Seq(Vec<XmpItem>),
    /// `rdf:Alt` — an array of alternatives; the common case is language alternatives selected by
    /// the `xml:lang` qualifier, with the `"x-default"` item first (Part 1 §8.2.2.4).
    Alt(Vec<XmpItem>),
}

impl XmpArray {
    /// The array's items, regardless of kind.
    #[must_use]
    pub fn items(&self) -> &[XmpItem] {
        match self {
            XmpArray::Bag(i) | XmpArray::Seq(i) | XmpArray::Alt(i) => i,
        }
    }

    /// A mutable reference to the array's items, regardless of kind.
    #[must_use]
    pub fn items_mut(&mut self) -> &mut Vec<XmpItem> {
        match self {
            XmpArray::Bag(i) | XmpArray::Seq(i) | XmpArray::Alt(i) => i,
        }
    }

    /// The simple text of each item in order, skipping items whose value is not simple — the
    /// common read for a `Bag`/`Seq` of keywords or creators.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.items().iter().filter_map(XmpItem::text)
    }
}

/// One item of an [`XmpArray`]: a value plus any qualifiers on that item.
///
/// An `rdf:li` may carry qualifiers — most importantly the `xml:lang` of a language alternative
/// (Part 1 §7.7, §8.2.2.4) — so array items are richer than a bare [`XmpValue`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmpItem {
    /// The item's value.
    pub value: XmpValue,
    /// Qualifiers on the item (e.g. `xml:lang`). Empty for a plain item.
    pub qualifiers: Vec<XmpProperty>,
}

impl XmpProperty {
    /// Creates a property with no qualifiers.
    #[must_use]
    pub fn new(namespace: impl Into<String>, name: impl Into<String>, value: XmpValue) -> Self {
        Self {
            namespace: namespace.into(),
            name: name.into(),
            value,
            qualifiers: Vec::new(),
        }
    }

    /// The text of this property's value if it is simple ([`XmpValue::Simple`] or
    /// [`XmpValue::Uri`]), otherwise `None`.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.value.text()
    }

    /// The value of this property's `xml:lang` qualifier, if any (Part 1 §6.4).
    #[must_use]
    pub fn lang(&self) -> Option<&str> {
        lang_of(&self.qualifiers)
    }
}

impl XmpItem {
    /// Creates an array item with no qualifiers.
    #[must_use]
    pub fn new(value: XmpValue) -> Self {
        Self {
            value,
            qualifiers: Vec::new(),
        }
    }

    /// Creates a plain text item — the shape of an `rdf:Bag`/`rdf:Seq` entry.
    #[must_use]
    pub fn simple(text: impl Into<String>) -> Self {
        Self::new(XmpValue::Simple(text.into()))
    }

    /// Creates a text item tagged with an `xml:lang` qualifier — the shape of a language
    /// alternative entry (Part 1 §8.2.2.4).
    #[must_use]
    pub fn lang_text(lang: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            value: XmpValue::Simple(text.into()),
            qualifiers: vec![XmpProperty::new(
                XML_NAMESPACE,
                "lang",
                XmpValue::Simple(lang.into()),
            )],
        }
    }

    /// The value of this item's `xml:lang` qualifier, if any.
    #[must_use]
    pub fn lang(&self) -> Option<&str> {
        lang_of(&self.qualifiers)
    }

    /// The text of this item's value if it is simple ([`XmpValue::Simple`] or [`XmpValue::Uri`]),
    /// otherwise `None`.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.value.text()
    }
}

impl XmpValue {
    /// The text of this value if it is simple ([`XmpValue::Simple`] or [`XmpValue::Uri`]),
    /// otherwise `None`.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            XmpValue::Simple(s) | XmpValue::Uri(s) => Some(s),
            _ => None,
        }
    }
}

/// The `xml:lang` qualifier value within a qualifier list, if present.
fn lang_of(qualifiers: &[XmpProperty]) -> Option<&str> {
    qualifiers
        .iter()
        .find(|q| q.namespace == XML_NAMESPACE && q.name == "lang")
        .and_then(XmpProperty::text)
}

impl XmpMeta {
    /// An empty metadata set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The top-level property with the given namespace URI and local name, if present.
    #[must_use]
    pub fn get(&self, namespace: &str, name: &str) -> Option<&XmpProperty> {
        self.properties
            .iter()
            .find(|p| p.namespace == namespace && p.name == name)
    }

    /// A mutable reference to the top-level property with the given namespace URI and local name.
    #[must_use]
    pub fn get_mut(&mut self, namespace: &str, name: &str) -> Option<&mut XmpProperty> {
        self.properties
            .iter_mut()
            .find(|p| p.namespace == namespace && p.name == name)
    }

    /// The text of a simple property (Part 1 §8.2), or `None` if it is absent or not simple.
    #[must_use]
    pub fn get_text(&self, namespace: &str, name: &str) -> Option<&str> {
        self.get(namespace, name)?.text()
    }

    /// The array value of a top-level property, or `None` if it is absent or not an array.
    #[must_use]
    pub fn get_array(&self, namespace: &str, name: &str) -> Option<&XmpArray> {
        match &self.get(namespace, name)?.value {
            XmpValue::Array(array) => Some(array),
            _ => None,
        }
    }

    /// The text of a language alternative (a `dc:title`-style `rdf:Alt`, Part 1 §8.2.2.4) for the
    /// given language tag, or `None` if the property is absent, not a language alternative, or has
    /// no matching item.
    ///
    /// Language matching is case-insensitive (Part 1 §8.2.2.4 / RFC 3066). Pass `"x-default"` for
    /// the default item.
    #[must_use]
    pub fn get_lang_alt(&self, namespace: &str, name: &str, lang: &str) -> Option<&str> {
        let XmpValue::Array(XmpArray::Alt(items)) = &self.get(namespace, name)?.value else {
            return None;
        };
        items
            .iter()
            .find(|item| item.lang().is_some_and(|l| l.eq_ignore_ascii_case(lang)))
            .and_then(XmpItem::text)?
            .into()
    }

    /// Inserts a property, replacing any existing top-level property with the same namespace URI
    /// and local name (so a name maps to at most one value).
    pub fn set(&mut self, property: XmpProperty) {
        if let Some(existing) = self.get_mut(&property.namespace, &property.name) {
            *existing = property;
        } else {
            self.properties.push(property);
        }
    }

    /// Merges many properties at once: exactly [`set`](Self::set) called on each in iteration order,
    /// in time linear in the graph plus the batch.
    ///
    /// A property whose namespace URI and local name match a top-level property already in the
    /// graph — present before the call, or merged earlier in this same call — replaces the
    /// **first** such property in its place; any other is appended. A graph that already holds two
    /// properties with one name (built through the public fields) therefore keeps the second
    /// untouched, as `set` would.
    ///
    /// Where a loop of `set` calls scans the graph once per property (`n²/2` comparisons for `n`
    /// properties: 40 000 took 2.5 s, #1278), this indexes the graph's names once per call and
    /// then costs one hash lookup per merged property. The index is dropped when the call returns,
    /// so batch properties into one call rather than calling it per property.
    ///
    /// # Examples
    ///
    /// ```
    /// use gamut_xmp::{WellKnownNs, XmpMeta, XmpProperty, XmpValue};
    ///
    /// let dc = WellKnownNs::DublinCore.uri();
    /// let mut meta = XmpMeta::new();
    /// meta.set_text(dc, "format", "image/png");
    /// meta.merge([
    ///     XmpProperty::new(dc, "source", XmpValue::Simple("scan".into())),
    ///     XmpProperty::new(dc, "format", XmpValue::Simple("image/jpeg".into())),
    /// ]);
    /// assert_eq!(meta.get_text(dc, "format"), Some("image/jpeg"));
    /// assert_eq!(meta.properties[1].name, "source");
    /// ```
    pub fn merge(&mut self, properties: impl IntoIterator<Item = XmpProperty>) {
        self.merge_probing(properties, &mut || {});
    }

    /// [`merge`](Self::merge), calling `probe` once per index operation — each name of the graph
    /// indexed, and each merged property looked up — so a test can count them. The count covers
    /// those index operations only, not any other work the loop might do.
    fn merge_probing(
        &mut self,
        properties: impl IntoIterator<Item = XmpProperty>,
        probe: &mut impl FnMut(),
    ) {
        let mut index: HashMap<(String, String), usize> = HashMap::new();
        for (at, property) in self.properties.iter().enumerate() {
            probe();
            // The first of a repeated name is the one `set` would find.
            index
                .entry((property.namespace.clone(), property.name.clone()))
                .or_insert(at);
        }
        for property in properties {
            probe();
            match index.entry((property.namespace.clone(), property.name.clone())) {
                Entry::Occupied(at) => {
                    if let Some(slot) = self.properties.get_mut(*at.get()) {
                        *slot = property;
                    }
                }
                Entry::Vacant(at) => {
                    at.insert(self.properties.len());
                    self.properties.push(property);
                }
            }
        }
    }

    /// Removes the top-level property with the given namespace URI and local name, returning it
    /// if it was present.
    pub fn remove(&mut self, namespace: &str, name: &str) -> Option<XmpProperty> {
        let index = self
            .properties
            .iter()
            .position(|p| p.namespace == namespace && p.name == name)?;
        Some(self.properties.remove(index))
    }

    /// Sets a simple text property, replacing any existing property of the same name.
    pub fn set_text(
        &mut self,
        namespace: impl Into<String>,
        name: impl Into<String>,
        value: impl Into<String>,
    ) {
        self.set(XmpProperty::new(
            namespace,
            name,
            XmpValue::Simple(value.into()),
        ));
    }

    /// Sets one entry of a language alternative (`rdf:Alt`, Part 1 §8.2.2.4), creating the property
    /// if needed.
    ///
    /// An existing entry for the same language (case-insensitive) is updated in place; otherwise a
    /// new entry is added. The `"x-default"` entry is kept first, as the spec requires. If the
    /// property exists but is not a language alternative it is replaced by one.
    pub fn set_lang_alt(
        &mut self,
        namespace: impl Into<String>,
        name: impl Into<String>,
        lang: impl Into<String>,
        value: impl Into<String>,
    ) {
        let namespace = namespace.into();
        let name = name.into();
        let lang = lang.into();
        let value = value.into();

        let items = match self.get_mut(&namespace, &name).map(|p| &mut p.value) {
            Some(XmpValue::Array(XmpArray::Alt(items))) => items,
            _ => {
                self.set(XmpProperty::new(
                    &namespace,
                    &name,
                    XmpValue::Array(XmpArray::Alt(Vec::new())),
                ));
                let Some(XmpValue::Array(XmpArray::Alt(items))) =
                    self.get_mut(&namespace, &name).map(|p| &mut p.value)
                else {
                    return; // unreachable: just set it
                };
                items
            }
        };

        if let Some(item) = items
            .iter_mut()
            .find(|item| item.lang().is_some_and(|l| l.eq_ignore_ascii_case(&lang)))
        {
            item.value = XmpValue::Simple(value);
        } else if lang.eq_ignore_ascii_case("x-default") {
            items.insert(0, XmpItem::lang_text(lang, value));
        } else {
            items.push(XmpItem::lang_text(lang, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DC: &str = "http://purl.org/dc/elements/1.1/";
    const XMP: &str = "http://ns.adobe.com/xap/1.0/";

    #[test]
    fn get_matches_both_namespace_and_name() {
        // Lookups must match the namespace AND the local name, not either alone.
        let mut meta = XmpMeta::new();
        meta.set_text(DC, "title", "t");
        meta.set_text(XMP, "creator", "c");
        assert_eq!(meta.get_text(DC, "title"), Some("t"));
        assert_eq!(meta.get_text(XMP, "creator"), Some("c"));
        // Right namespace, wrong name (and vice versa) → no match.
        assert!(meta.get(DC, "creator").is_none());
        assert!(meta.get(XMP, "title").is_none());
    }

    /// `n` properties with distinct names, numbered from `from`, valued `value`.
    fn numbered(from: usize, n: usize, value: &str) -> Vec<XmpProperty> {
        (from..from + n)
            .map(|i| XmpProperty::new(DC, format!("p{i}"), XmpValue::Simple(value.into())))
            .collect()
    }

    /// The index operations [`XmpMeta::merge`] spends merging `batch` into `meta`.
    fn merge_operations(meta: &mut XmpMeta, batch: Vec<XmpProperty>) -> usize {
        let mut operations = 0;
        meta.merge_probing(batch, &mut || operations += 1);
        operations
    }

    #[test]
    fn merge_index_operations_are_linear() {
        // E names indexed plus n lookups, so doubling both doubles the count. This counts only the
        // index inserts and lookups `merge_probing` probes; it cannot see any other scan.
        for (existing, n) in [(1_000, 2_000), (2_000, 4_000)] {
            let mut meta = XmpMeta {
                properties: numbered(0, existing, "old"),
            };
            let operations = merge_operations(&mut meta, numbered(existing, n, "new"));
            assert_eq!(operations, existing + n);
            assert_eq!(meta.properties.len(), existing + n);
        }
    }

    /// The graph a loop of [`XmpMeta::set`] leaves, merging `batch` into `meta`.
    fn set_loop(mut meta: XmpMeta, batch: &[XmpProperty]) -> XmpMeta {
        for property in batch {
            meta.set(property.clone());
        }
        meta
    }

    #[test]
    fn merge_leaves_the_graph_a_set_loop_leaves() {
        let text = |ns: &str, name: &str, value: &str| {
            XmpProperty::new(ns, name, XmpValue::Simple(value.into()))
        };
        // A name already repeated in the graph (only its first is replaced), a name present under
        // another namespace (not a match), repeats within the batch (the last wins, in the first's
        // place), and new names (appended in batch order).
        let before = XmpMeta {
            properties: vec![
                text(DC, "title", "old-1"),
                text(XMP, "title", "other-ns"),
                text(DC, "title", "old-2"),
                text(DC, "format", "image/png"),
            ],
        };
        let batch = vec![
            text(DC, "source", "a"),
            text(DC, "title", "new-1"),
            text(DC, "source", "b"),
            text(DC, "title", "new-2"),
            text(XMP, "rating", "5"),
        ];
        for start in [before, XmpMeta::new()] {
            let want = set_loop(start.clone(), &batch);
            let mut got = start;
            got.merge(batch.clone());
            assert_eq!(got, want);
        }
    }

    #[test]
    fn set_replaces_only_the_exact_property() {
        // set() finds the existing property by namespace AND name; a partial match must not be
        // overwritten.
        let mut meta = XmpMeta::new();
        meta.set_text(DC, "title", "t");
        meta.set_text(XMP, "creator", "c");
        meta.set_text(DC, "creator", "x"); // shares ns with title, name with creator: neither
        assert_eq!(
            meta.properties.len(),
            3,
            "must add, not overwrite a partial match"
        );
        assert_eq!(meta.get_text(DC, "title"), Some("t"));
        assert_eq!(meta.get_text(DC, "creator"), Some("x"));
    }

    #[test]
    fn set_text_is_readable_by_get_text() {
        let mut meta = XmpMeta::new();

        // Absent reads as None rather than as an empty string, so "unset" and "set to nothing"
        // stay distinguishable.
        assert_eq!(meta.get_text(DC, "creator"), None);

        meta.set_text(DC, "creator", "Ada");
        assert_eq!(meta.get_text(DC, "creator"), Some("Ada"));
    }

    #[test]
    fn set_text_replaces_rather_than_duplicating() {
        let mut meta = XmpMeta::new();
        meta.set_text(DC, "creator", "Ada");
        meta.set_text(DC, "creator", "Grace");

        assert_eq!(meta.get_text(DC, "creator"), Some("Grace"));
        // The property count is what separates replacement from an append that merely happens to
        // be read back in the right order.
        assert_eq!(meta.properties.len(), 1);
    }

    #[test]
    fn get_text_rejects_non_simple_values() {
        let mut meta = XmpMeta::new();
        meta.set(XmpProperty::new(
            DC,
            "subject",
            XmpValue::Array(XmpArray::Bag(vec![XmpItem::new(XmpValue::Simple(
                "x".into(),
            ))])),
        ));
        assert_eq!(meta.get_text(DC, "subject"), None);
    }

    #[test]
    fn uri_value_is_simple_text_too() {
        let mut meta = XmpMeta::new();
        meta.set(XmpProperty::new(
            "http://ns.adobe.com/xap/1.0/",
            "BaseURL",
            XmpValue::Uri("http://example.com/".into()),
        ));
        assert_eq!(
            meta.get_text("http://ns.adobe.com/xap/1.0/", "BaseURL"),
            Some("http://example.com/")
        );
    }

    #[test]
    fn lang_alt_keeps_x_default_first_and_matches_case_insensitively() {
        let mut meta = XmpMeta::new();
        meta.set_lang_alt(DC, "title", "en-US", "Hello");
        meta.set_lang_alt(DC, "title", "fr-FR", "Bonjour");
        meta.set_lang_alt(DC, "title", "x-default", "Hello");

        // x-default inserted first despite being added last.
        let XmpValue::Array(XmpArray::Alt(items)) = &meta.get(DC, "title").unwrap().value else {
            panic!("expected Alt");
        };
        assert_eq!(items[0].lang(), Some("x-default"));
        assert_eq!(items.len(), 3);

        // case-insensitive lookup (RFC 3066).
        assert_eq!(meta.get_lang_alt(DC, "title", "EN-us"), Some("Hello"));
        assert_eq!(meta.get_lang_alt(DC, "title", "fr-fr"), Some("Bonjour"));
        assert_eq!(meta.get_lang_alt(DC, "title", "de"), None);
    }

    #[test]
    fn set_lang_alt_updates_existing_entry_in_place() {
        let mut meta = XmpMeta::new();
        meta.set_lang_alt(DC, "title", "en", "first");
        meta.set_lang_alt(DC, "title", "EN", "second");
        assert_eq!(meta.get_lang_alt(DC, "title", "en"), Some("second"));
        let XmpValue::Array(XmpArray::Alt(items)) = &meta.get(DC, "title").unwrap().value else {
            panic!("expected Alt");
        };
        assert_eq!(items.len(), 1, "same language must not duplicate");
    }

    #[test]
    fn get_lang_alt_returns_none_for_non_alt() {
        let mut meta = XmpMeta::new();
        meta.set_text(DC, "title", "plain");
        assert_eq!(meta.get_lang_alt(DC, "title", "x-default"), None);
    }

    #[test]
    fn lang_requires_both_xml_namespace_and_lang_name() {
        let xml_ns = "http://www.w3.org/XML/1998/namespace";
        // The real xml:lang qualifier is recognized.
        let tagged = XmpProperty {
            namespace: DC.into(),
            name: "x".into(),
            value: XmpValue::Simple("v".into()),
            qualifiers: vec![XmpProperty::new(
                xml_ns,
                "lang",
                XmpValue::Simple("en".into()),
            )],
        };
        assert_eq!(tagged.lang(), Some("en"));

        // An XML-namespace qualifier with a different name is NOT a language tag.
        let xml_space = XmpProperty {
            namespace: DC.into(),
            name: "x".into(),
            value: XmpValue::Simple("v".into()),
            qualifiers: vec![XmpProperty::new(
                xml_ns,
                "space",
                XmpValue::Simple("preserve".into()),
            )],
        };
        assert_eq!(xml_space.lang(), None);

        // A `lang`-named qualifier in a different namespace is NOT a language tag either.
        let other_lang = XmpProperty {
            namespace: DC.into(),
            name: "x".into(),
            value: XmpValue::Simple("v".into()),
            qualifiers: vec![XmpProperty::new(
                DC,
                "lang",
                XmpValue::Simple("nope".into()),
            )],
        };
        assert_eq!(other_lang.lang(), None);
    }

    #[test]
    fn default_value_is_empty_simple() {
        assert_eq!(XmpValue::default(), XmpValue::Simple(String::new()));
    }

    #[test]
    fn get_array_matches_only_arrays() {
        let mut meta = XmpMeta::new();
        meta.set(XmpProperty::new(
            DC,
            "subject",
            XmpValue::Array(XmpArray::Bag(vec![XmpItem::simple("kw")])),
        ));
        meta.set_text(DC, "format", "text/plain");
        assert!(matches!(
            meta.get_array(DC, "subject"),
            Some(XmpArray::Bag(_))
        ));
        assert_eq!(
            meta.get_array(DC, "format"),
            None,
            "simple value is not an array"
        );
        assert_eq!(meta.get_array(DC, "absent"), None);
    }

    #[test]
    fn remove_takes_out_only_the_exact_property() {
        let mut meta = XmpMeta::new();
        meta.set_text(DC, "title", "t");
        meta.set_text(DC, "creator", "c");
        meta.set_text(XMP, "title", "x");

        // Partial matches (same ns, other name / same name, other ns) must survive.
        let removed = meta.remove(DC, "title").expect("present");
        assert_eq!(removed.text(), Some("t"));
        assert_eq!(meta.properties.len(), 2);
        assert_eq!(meta.get_text(DC, "creator"), Some("c"));
        assert_eq!(meta.get_text(XMP, "title"), Some("x"));

        // A second removal finds nothing.
        assert!(meta.remove(DC, "title").is_none());
    }

    #[test]
    fn texts_skips_non_simple_items_in_order() {
        let array = XmpArray::Seq(vec![
            XmpItem::simple("a"),
            XmpItem::new(XmpValue::Structured(vec![])),
            XmpItem::simple("b"),
        ]);
        assert_eq!(array.texts().collect::<Vec<_>>(), ["a", "b"]);
    }

    #[test]
    fn items_mut_covers_every_kind_and_preserves_it() {
        for (mut array, want) in [
            (XmpArray::Bag(vec![]), "Bag"),
            (XmpArray::Seq(vec![]), "Seq"),
            (XmpArray::Alt(vec![]), "Alt"),
        ] {
            array.items_mut().push(XmpItem::simple("x"));
            assert_eq!(array.items().len(), 1);
            let kind = match array {
                XmpArray::Bag(_) => "Bag",
                XmpArray::Seq(_) => "Seq",
                XmpArray::Alt(_) => "Alt",
            };
            assert_eq!(kind, want, "mutation must not change the array kind");
        }
    }

    #[test]
    fn simple_item_is_plain_and_unqualified() {
        let item = XmpItem::simple("kw");
        assert_eq!(item.value, XmpValue::Simple("kw".into()));
        assert!(item.qualifiers.is_empty());
        assert_eq!(item.lang(), None);
    }

    #[test]
    fn array_items_accessor_covers_every_kind() {
        let one = vec![XmpItem::new(XmpValue::Simple("a".into()))];
        assert_eq!(XmpArray::Bag(one.clone()).items().len(), 1);
        assert_eq!(XmpArray::Seq(one.clone()).items().len(), 1);
        assert_eq!(XmpArray::Alt(one).items().len(), 1);
    }
}
