//! Phase 1 of the reader: the RDF/XML lexed by `quick-xml` into a small owned tree, its names
//! resolved to namespace URIs and its entity references folded into text.

use std::collections::HashSet;

use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};

use super::scope::Scopes;
use crate::error::{Result, XmpError};

/// An XML element with namespace-resolved names, owned so phase 2 needs no `quick-xml` lifetimes.
pub(super) struct Element {
    /// The element's namespace URI, or `None` if it is in no namespace.
    pub(super) ns: Option<String>,
    /// The element's local name.
    pub(super) local: String,
    /// Resolved attributes, excluding `xmlns` declarations.
    pub(super) attrs: Vec<Attr>,
    /// Child nodes in document order.
    pub(super) children: Vec<Node>,
}

/// A child of an [`Element`]: a nested element or a run of text.
pub(super) enum Node {
    /// A nested element.
    Element(Element),
    /// Character data (text, CDATA, and resolved entity references, concatenated).
    Text(String),
}

/// A namespace-resolved attribute.
pub(super) struct Attr {
    /// The attribute's namespace URI, or `None` for an unprefixed attribute.
    pub(super) ns: Option<String>,
    /// The attribute's local name.
    pub(super) local: String,
    /// The attribute's (unescaped) value.
    pub(super) value: String,
}

/// The most elements [`build_tree`] lets be open at once, the outermost counting as one; the
/// 257th nested start tag is refused with [`XmpError::NestingTooDeep`] (issue #1260).
///
/// XMP Part 1 sets no depth limit, so this narrows what the reader accepts. It bounds the native
/// stack the recursive phase-2 walk (and the drop of the [`Element`] tree) uses, one frame set per
/// level — a 5 000-level packet aborted the process with a stack overflow. (It also kept
/// `quick-xml`'s `u16` namespace nesting counter from overflowing past 65 535 open elements, until
/// #1278 replaced that resolver with [`Scopes`].) **What it stops accepting:** a packet with more than 256 elements open at once, which
/// previously parsed (up to the stack's limit). Standard-schema XMP stays near a dozen levels — an
/// MWG region's `stArea:x` sits at nine with `rdf:parseType="Resource"`, about twelve with explicit
/// `rdf:Description` nodes — so the bound leaves twentyfold headroom for real files.
const MAX_ELEMENT_DEPTH: usize = 256;

/// Lexes `xml` into the top-level [`Element`] (`x:xmpmeta` or `rdf:RDF`).
pub(super) fn build_tree(xml: &str) -> Result<Element> {
    let mut reader = Reader::from_str(xml);
    // `<x/>` and `<x></x>` then look the same to phase 2; whitespace is preserved (default config)
    // because it is significant inside a simple value (Part 1 §7.5).
    reader.config_mut().expand_empty_elements = true;

    let mut scopes = Scopes::new(xml.len());
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;

    loop {
        let event = reader.read_event().map_err(xml_error)?;
        if matches!(event, Event::Eof) {
            break;
        }
        match event {
            // The stack grows by exactly one per start tag, so it reaches the bound before it
            // can pass it.
            Event::Start(_) if stack.len() == MAX_ELEMENT_DEPTH => {
                return Err(XmpError::NestingTooDeep(MAX_ELEMENT_DEPTH));
            }
            Event::Start(e) => stack.push(start_element(&mut scopes, &e)?),
            Event::End(_) => {
                let done = stack
                    .pop()
                    .ok_or_else(|| XmpError::Xml("unbalanced end tag".into()))?;
                scopes.close();
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(done)),
                    None if root.is_some() => {
                        return Err(XmpError::Xml("multiple root elements".into()));
                    }
                    None => root = Some(done),
                }
            }
            Event::Text(t) => {
                let text = t.decode().map_err(|e| XmpError::Xml(e.to_string()))?;
                push_text(&mut stack, &text);
            }
            Event::CData(c) => {
                let text = c.decode().map_err(|e| XmpError::Xml(e.to_string()))?;
                push_text(&mut stack, &text);
            }
            Event::GeneralRef(r) => push_text(&mut stack, &resolve_entity(&r)?),
            // Declaration, processing instructions, comments, and DOCTYPE carry no XMP data
            // (Eof exited above).
            _ => {}
        }
    }

    root.ok_or(XmpError::MissingRdf)
}

/// Builds an owned [`Element`] from a start tag, resolving its name and attributes in the scope it
/// opens, since a tag's own declarations apply to them.
fn start_element(scopes: &mut Scopes, e: &BytesStart) -> Result<Element> {
    scopes.open();
    // XML 1.0 §3.1 "Unique Att Spec" by hash set: quick-xml 0.40's scan is quadratic (#1278).
    let mut seen = HashSet::new();
    let mut data = Vec::new();
    for attr in e.attributes().with_checks(false) {
        let attr = attr.map_err(|err| XmpError::Xml(err.to_string()))?;
        if !seen.insert(attr.key.0) {
            return Err(XmpError::Xml(format!(
                "duplicate attribute `{}`",
                decode(attr.key.0)
            )));
        }
        // `xmlns`/`xmlns:*` are namespace declarations, not data.
        match attr.key.as_namespace_binding() {
            Some(declaration) => scopes.declare(declaration, &attr.value)?,
            None => data.push(attr),
        }
    }
    let (ns, local) = scopes.resolve(e.name(), true)?;
    let mut attrs = Vec::new();
    for attr in data {
        let (ans, alocal) = scopes.resolve(attr.key, false)?;
        // XML normalizes attribute values (entities resolved, tab/CR/LF → space); XMP packets are
        // XML 1.0 with no explicit declaration.
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|err| XmpError::Xml(err.to_string()))?
            .into_owned();
        attrs.push(Attr {
            ns: ans,
            local: alocal,
            value,
        });
    }
    // Namespaces in XML 1.0 §6.3: no two attributes may share an expanded name, which the raw-name
    // check above misses when two prefixes are bound to one namespace name (`a:x`, `b:x`).
    let mut expanded = HashSet::new();
    for attr in &attrs {
        if !expanded.insert((attr.ns.as_deref(), attr.local.as_str())) {
            return Err(XmpError::Xml(format!(
                "attribute `{}` in namespace `{}` appears twice",
                attr.local,
                attr.ns.as_deref().unwrap_or_default()
            )));
        }
    }
    Ok(Element {
        ns,
        local,
        attrs,
        children: Vec::new(),
    })
}

/// Resolves a general/character entity reference (`&amp;`, `&#x41;`, …) to its text.
fn resolve_entity(reference: &BytesRef) -> Result<String> {
    let name = reference
        .decode()
        .map_err(|e| XmpError::Xml(e.to_string()))?;
    quick_xml::escape::unescape(&format!("&{name};"))
        .map(|cow| cow.into_owned())
        .map_err(|e| XmpError::Xml(e.to_string()))
}

/// Appends a text run to the innermost open element. Consecutive runs (split by entity references)
/// stay as separate nodes; phase 2's `text_content` concatenates them, so the split is invisible.
fn push_text(stack: &mut [Element], text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(elem) = stack.last_mut() {
        elem.children.push(Node::Text(text.to_owned()));
    }
}

/// UTF-8 bytes → `String`. The packet is validated as UTF-8 before lexing, so this never loses data.
pub(super) fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Maps a `quick-xml` lexing error into an [`XmpError`] without exposing the `quick-xml` type.
fn xml_error(err: quick_xml::Error) -> XmpError {
    XmpError::Xml(err.to_string())
}
