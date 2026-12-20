//! The reader's namespace scopes: XML namespace declarations in force at each open element, and the
//! resolution of a qualified name against them (Namespaces in XML 1.0 §§3, 5–6).

use std::collections::HashMap;

use quick_xml::name::{PrefixDeclaration, QName};

use super::tree::decode;
use crate::error::{Result, XmpError};
use crate::namespace::XML_NAMESPACE;

/// The `xmlns` prefix's namespace name, which no declaration may bind (Namespaces in XML 1.0 §3).
const XMLNS_NAMESPACE: &[u8] = b"http://www.w3.org/2000/xmlns/";

/// The namespace bindings in scope, one hash lookup per prefix resolved.
///
/// Replaces `quick-xml`'s `NsReader` resolver (#1278), which scans every binding in scope for each
/// name: a 909 KB packet declaring 40 000 prefixes and naming 40 000 elements took 2.2 s. It keeps
/// that resolver's semantics exactly, so the swap changes no graph: raw (unescaped) namespace names,
/// `xml` pre-bound, an empty name unbinding (a prefix then reads as undeclared, the default namespace
/// as none), and `xmlns:` with no prefix declaring the default namespace.
///
/// It also holds the namespace copy budget, [`NAMESPACE_COPY_FACTOR`] times the packet body.
pub(super) struct Scopes {
    /// Per prefix, its bindings, innermost last. The default namespace's key is `:`, which no prefix
    /// can equal, since a name's prefix ends at its first colon.
    bindings: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    /// Per open element, the keys it bound, unbound again when it closes.
    frames: Vec<Vec<Vec<u8>>>,
    /// The namespace bytes resolution may still copy.
    budget: usize,
    /// The budget the read started with, which the refusal reports.
    limit: usize,
}

/// How many times its own length a packet body may copy in namespace names (#1278).
///
/// Every resolved name copies its namespace name into the tree, and from there into the graph,
/// whose `XmpProperty::namespace` is an owned `String`. One declaration can be named any number of
/// times, so a 112 KB packet naming one 100 000-byte namespace 2 000 times peaked at 395 MB, and
/// the copies grow with the product of the two. XMP Part 1 §6.2 makes every name a namespace URI
/// and a local name and sets no length on the URI or on how often it is named; this bound is
/// gamut's. A packet that names each declared namespace once copies at most its own declarations'
/// bytes, plus 36 bytes per `xml:` name, since the pre-bound `xml` namespace is never declared; an
/// `xml:` name takes at least 5 bytes of the body (`xml:` and one character) and 36 < 32 × 5, so
/// such a packet is never refused. Real names
/// cost a few times their namespace's length at most: `crs:Tint="0"`, 13 bytes, names a 44-byte
/// namespace, and even a 6-byte `a:b=""` against a 100-byte namespace is 17 times. **What the bound
/// stops accepting:** a packet whose resolved names copy more than 32 times its body's length in
/// namespace names, which only a namespace of hundreds of bytes named on most of its names reaches.
pub(super) const NAMESPACE_COPY_FACTOR: usize = 32;

impl Scopes {
    /// The scope outside the document element, for a body of `body_len` bytes: just `xml` and
    /// `xmlns`, which are always bound.
    pub(super) fn new(body_len: usize) -> Self {
        let reserved = [
            (b"xml".as_slice(), XML_NAMESPACE.as_bytes()),
            (b"xmlns", XMLNS_NAMESPACE),
        ];
        let bindings = reserved.map(|(prefix, ns)| (prefix.to_vec(), vec![ns.to_vec()]));
        let limit = body_len.saturating_mul(NAMESPACE_COPY_FACTOR);
        Self {
            bindings: bindings.into_iter().collect(),
            frames: Vec::new(),
            budget: limit,
            limit,
        }
    }

    /// Opens the scope of a start tag.
    pub(super) fn open(&mut self) {
        self.frames.push(Vec::new());
    }

    /// Closes the innermost scope, dropping the bindings its start tag made.
    pub(super) fn close(&mut self) {
        for key in self.frames.pop().into_iter().flatten() {
            if let Some(stack) = self.bindings.get_mut(&key) {
                stack.pop();
            }
        }
    }

    /// Binds a declaration in the innermost scope, refusing the bindings Namespaces in XML 1.0 §3
    /// reserves: `xml` to any other name, `xmlns` at all, or another prefix to either's name.
    pub(super) fn declare(&mut self, declaration: PrefixDeclaration, ns: &[u8]) -> Result<()> {
        let key = match declaration {
            PrefixDeclaration::Named(b"xml") if ns == XML_NAMESPACE.as_bytes() => return Ok(()),
            PrefixDeclaration::Named(prefix @ (b"xml" | b"xmlns")) => {
                return Err(reserved_binding(prefix, ns));
            }
            PrefixDeclaration::Named(prefix)
                if ns == XML_NAMESPACE.as_bytes() || ns == XMLNS_NAMESPACE =>
            {
                return Err(reserved_binding(prefix, ns));
            }
            PrefixDeclaration::Default | PrefixDeclaration::Named(b"") => b":".as_slice(),
            PrefixDeclaration::Named(prefix) => prefix,
        };
        self.bindings
            .entry(key.to_vec())
            .or_default()
            .push(ns.to_vec());
        if let Some(frame) = self.frames.last_mut() {
            frame.push(key.to_vec());
        }
        Ok(())
    }

    /// Resolves a qualified name to `(namespace URI, local name)`, surfacing an undeclared prefix as
    /// a typed error. The default namespace applies to an unprefixed element (`use_default`) but
    /// never to an unprefixed attribute. The namespace copied is charged to the budget first.
    pub(super) fn resolve(
        &mut self,
        name: QName,
        use_default: bool,
    ) -> Result<(Option<String>, String)> {
        let (local, prefix) = name.decompose();
        let ns = match prefix {
            None if use_default => self.innermost(b":"),
            None => None,
            Some(prefix) => Some(
                self.innermost(prefix.as_ref())
                    .ok_or_else(|| XmpError::UnknownPrefix(decode(prefix.as_ref())))?,
            ),
        };
        let ns = ns.map(decode);
        if let Some(ns) = &ns {
            self.budget = self
                .budget
                .checked_sub(ns.len())
                .ok_or(XmpError::NamespaceCopiesTooLarge(self.limit))?;
        }
        Ok((ns, decode(local.as_ref())))
    }

    /// The innermost name bound to `key`, unless there is none or an empty name unbound it.
    fn innermost(&self, key: &[u8]) -> Option<&[u8]> {
        let ns = self.bindings.get(key)?.last()?;
        (!ns.is_empty()).then_some(ns.as_slice())
    }
}

/// The error for a declaration binding a reserved prefix or namespace name.
fn reserved_binding(prefix: &[u8], ns: &[u8]) -> XmpError {
    XmpError::Xml(format!(
        "xmlns:{} cannot be bound to `{}`",
        decode(prefix),
        decode(ns)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const XMLNS: &str = "http://www.w3.org/2000/xmlns/";

    /// The `(namespace, local)` an element named `name` resolves to.
    fn element(scopes: &mut Scopes, name: &str) -> Result<(Option<String>, String)> {
        scopes.resolve(QName(name.as_bytes()), true)
    }

    /// Scopes for a 64 KiB body, whose copy budget no test but the budget's own comes near.
    fn roomy() -> Scopes {
        Scopes::new(1 << 16)
    }

    /// Opens a scope declaring `prefix` (`None` for the default namespace) as `ns`.
    fn open_with(scopes: &mut Scopes, prefix: Option<&str>, ns: &str) -> Result<()> {
        scopes.open();
        let declaration = prefix.map_or(PrefixDeclaration::Default, |p| {
            PrefixDeclaration::Named(p.as_bytes())
        });
        scopes.declare(declaration, ns.as_bytes())
    }

    fn bound(ns: &str, local: &str) -> Result<(Option<String>, String)> {
        Ok((Some(ns.into()), local.into()))
    }

    #[test]
    fn xml_is_bound_before_any_declaration() {
        let mut scopes = roomy();
        assert_eq!(
            element(&mut scopes, "xml:lang"),
            bound(XML_NAMESPACE, "lang")
        );
    }

    #[test]
    fn an_undeclared_prefix_is_unknown() {
        let mut scopes = roomy();
        assert_eq!(
            element(&mut scopes, "a:p"),
            Err(XmpError::UnknownPrefix("a".into()))
        );
    }

    #[test]
    fn the_default_namespace_applies_to_elements_but_not_attributes() {
        let mut scopes = roomy();
        open_with(&mut scopes, None, "urn:d").unwrap();
        assert_eq!(element(&mut scopes, "p"), bound("urn:d", "p"));
        assert_eq!(scopes.resolve(QName(b"p"), false), Ok((None, "p".into())));
    }

    #[test]
    fn a_prefix_resolves_at_its_first_colon() {
        let mut scopes = roomy();
        open_with(&mut scopes, Some("a"), "urn:a").unwrap();
        assert_eq!(element(&mut scopes, "a:b:c"), bound("urn:a", "b:c"));
    }

    #[test]
    fn an_empty_prefix_never_resolves_to_the_default_namespace() {
        let mut scopes = roomy();
        open_with(&mut scopes, None, "urn:d").unwrap();
        assert_eq!(
            element(&mut scopes, ":p"),
            Err(XmpError::UnknownPrefix(String::new()))
        );
    }

    #[test]
    fn xmlns_colon_without_a_prefix_declares_the_default_namespace() {
        // quick-xml 0.40's reading of `xmlns:="…"`, kept so the resolver swap changes no graph.
        let mut scopes = roomy();
        open_with(&mut scopes, Some(""), "urn:d").unwrap();
        assert_eq!(element(&mut scopes, "p"), bound("urn:d", "p"));
    }

    #[test]
    fn an_inner_declaration_shadows_until_its_element_closes() {
        let mut scopes = roomy();
        open_with(&mut scopes, Some("a"), "urn:outer").unwrap();
        open_with(&mut scopes, Some("a"), "urn:inner").unwrap();
        assert_eq!(element(&mut scopes, "a:p"), bound("urn:inner", "p"));
        scopes.close();
        assert_eq!(element(&mut scopes, "a:p"), bound("urn:outer", "p"));
        scopes.close();
        assert_eq!(
            element(&mut scopes, "a:p"),
            Err(XmpError::UnknownPrefix("a".into()))
        );
    }

    #[test]
    fn closing_an_element_keeps_its_ancestors_bindings() {
        let mut scopes = roomy();
        open_with(&mut scopes, Some("a"), "urn:a").unwrap();
        scopes.open();
        scopes.close();
        assert_eq!(element(&mut scopes, "a:p"), bound("urn:a", "p"));
    }

    #[test]
    fn an_empty_name_unbinds_a_prefix() {
        let mut scopes = roomy();
        open_with(&mut scopes, Some("a"), "urn:a").unwrap();
        open_with(&mut scopes, Some("a"), "").unwrap();
        assert_eq!(
            element(&mut scopes, "a:p"),
            Err(XmpError::UnknownPrefix("a".into()))
        );
    }

    #[test]
    fn an_empty_name_unbinds_the_default_namespace() {
        let mut scopes = roomy();
        open_with(&mut scopes, None, "urn:d").unwrap();
        open_with(&mut scopes, None, "").unwrap();
        assert_eq!(element(&mut scopes, "p"), Ok((None, "p".into())));
    }

    #[test]
    fn xml_may_be_redeclared_to_its_own_name() {
        let mut scopes = roomy();
        assert_eq!(open_with(&mut scopes, Some("xml"), XML_NAMESPACE), Ok(()));
        assert_eq!(
            element(&mut scopes, "xml:lang"),
            bound(XML_NAMESPACE, "lang")
        );
    }

    #[test]
    fn xml_bound_to_another_name_is_refused() {
        let mut scopes = roomy();
        assert_eq!(
            open_with(&mut scopes, Some("xml"), "urn:x"),
            Err(XmpError::Xml("xmlns:xml cannot be bound to `urn:x`".into()))
        );
    }

    #[test]
    fn xmlns_bound_at_all_is_refused() {
        let mut scopes = roomy();
        assert_eq!(
            open_with(&mut scopes, Some("xmlns"), XMLNS),
            Err(XmpError::Xml(format!(
                "xmlns:xmlns cannot be bound to `{XMLNS}`"
            )))
        );
    }

    #[test]
    fn another_prefix_bound_to_the_xml_name_is_refused() {
        let mut scopes = roomy();
        assert_eq!(
            open_with(&mut scopes, Some("a"), XML_NAMESPACE),
            Err(XmpError::Xml(format!(
                "xmlns:a cannot be bound to `{XML_NAMESPACE}`"
            )))
        );
    }

    #[test]
    fn another_prefix_bound_to_the_xmlns_name_is_refused() {
        let mut scopes = roomy();
        assert_eq!(
            open_with(&mut scopes, Some("a"), XMLNS),
            Err(XmpError::Xml(format!(
                "xmlns:a cannot be bound to `{XMLNS}`"
            )))
        );
    }

    #[test]
    fn namespace_copies_fit_the_budget_exactly() {
        // A 1-byte body may copy 32 bytes: four of an 8-byte name.
        let mut scopes = Scopes::new(1);
        open_with(&mut scopes, Some("a"), "urn:aaaa").unwrap();
        for _ in 0..4 {
            assert_eq!(element(&mut scopes, "a:p"), bound("urn:aaaa", "p"));
        }
    }

    #[test]
    fn a_namespace_copy_past_the_budget_is_refused() {
        // Three 8-byte copies, then a 9-byte one: 33 bytes, one past the 32.
        let mut scopes = Scopes::new(1);
        open_with(&mut scopes, Some("a"), "urn:aaaa").unwrap();
        open_with(&mut scopes, Some("b"), "urn:bbbbb").unwrap();
        for _ in 0..3 {
            element(&mut scopes, "a:p").unwrap();
        }
        assert_eq!(
            element(&mut scopes, "b:p"),
            Err(XmpError::NamespaceCopiesTooLarge(32))
        );
    }

    #[test]
    fn names_in_no_namespace_copy_nothing() {
        // An exhausted budget still resolves an unprefixed attribute and an element outside any
        // default namespace, since neither copies a namespace name.
        let mut scopes = Scopes::new(0);
        assert_eq!(element(&mut scopes, "p"), Ok((None, "p".into())));
        assert_eq!(scopes.resolve(QName(b"q"), false), Ok((None, "q".into())));
    }

    #[test]
    fn the_default_namespace_may_take_a_reserved_name() {
        // quick-xml 0.40 checks only prefixed declarations; kept so the swap changes no graph.
        let mut scopes = roomy();
        assert_eq!(open_with(&mut scopes, None, XMLNS), Ok(()));
    }
}
