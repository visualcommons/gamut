//! The reader's cost stays linear in the packet (issue #1278). Each of the four paths below compared
//! every new name with every earlier one, so a packet of `n` names cost `n²` comparisons: at 40 000
//! names, 0.4–1.1 MB, they took 1.1–3.8 s, so the 200 000 used here would take 25 times that. Each
//! test parses 200 000 names, which the linear reader does in well under a second, and fails past a
//! ten-second bound that leaves an order of magnitude and more for a slow or loaded host.

use std::time::{Duration, Instant};

use gamut_xmp::{XmpArray, XmpError, XmpMeta, XmpValue};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// The number of names each hostile packet repeats.
const N: usize = 200_000;

/// The bound each parse must finish within.
const BOUND: Duration = Duration::from_secs(10);

/// Parses `xml` within [`BOUND`].
fn parse_within_bound(xml: &str) -> XmpMeta {
    let start = Instant::now();
    let meta = XmpMeta::parse(xml.as_bytes()).expect("parse");
    let elapsed = start.elapsed();
    assert!(elapsed < BOUND, "{} bytes took {elapsed:?}", xml.len());
    meta
}

/// `body` inside one `rdf:Description`, with `decls` on `rdf:RDF` after the `rdf` and `a` prefixes.
fn packet(decls: &str, body: &str) -> String {
    format!(
        "<rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:a=\"urn:a\"{decls}>\
         <rdf:Description>{body}</rdf:Description></rdf:RDF>"
    )
}

/// The fields of the structure `a:s`.
fn fields(meta: &XmpMeta) -> &[gamut_xmp::XmpProperty] {
    match &meta.get("urn:a", "s").expect("a:s").value {
        XmpValue::Structured(fields) => fields,
        other => panic!("expected a structure, got {other:?}"),
    }
}

#[test]
fn many_distinct_properties_merge_in_linear_time() {
    // `XmpMeta::set` scanned every property already read for each one merged.
    let body: String = (0..N).map(|i| format!("<a:p{i}/>")).collect();
    assert_eq!(parse_within_bound(&packet("", &body)).properties.len(), N);
}

#[test]
fn many_attributes_on_one_tag_are_checked_for_duplicates_in_linear_time() {
    // quick-xml 0.40 compared each attribute's name with every earlier one on the tag.
    let attrs: String = (0..N).map(|i| format!(" a:f{i}=\"\"")).collect();
    let meta = parse_within_bound(&packet("", &format!("<a:s{attrs}/>")));
    assert_eq!(fields(&meta).len(), N);
}

#[test]
fn many_alternatives_are_checked_for_unique_languages_in_linear_time() {
    // `check_unique_langs` scanned every language already seen for each item.
    let items: String = (0..N)
        .map(|i| format!("<rdf:li xml:lang=\"l{i}\">t</rdf:li>"))
        .collect();
    let meta = parse_within_bound(&packet(
        "",
        &format!("<a:t><rdf:Alt>{items}</rdf:Alt></a:t>"),
    ));
    let Some(XmpArray::Alt(items)) = meta.get_array("urn:a", "t") else {
        panic!("expected an rdf:Alt");
    };
    assert_eq!(items.len(), N);
}

#[test]
fn names_under_many_declarations_resolve_in_linear_time() {
    // quick-xml 0.40's resolver scanned every binding in scope, innermost first, for each name: `a`
    // is declared before the `N` others, so each `a:q` passed all of them.
    let decls: String = (0..N).map(|i| format!(" xmlns:n{i}=\"u\"")).collect();
    let uses = "<a:q/>".repeat(N);
    let body = format!("<a:s rdf:parseType=\"Resource\">{uses}</a:s>");
    let meta = parse_within_bound(&packet(&decls, &body));
    assert_eq!(fields(&meta).len(), N);
}

#[test]
fn one_long_namespace_named_many_times_is_refused() {
    // A 112 KB packet naming one 100 000-byte namespace 2 000 times copied 200 MB of namespace
    // names into its element tree, and as much again into the graph (395 MB peak); the reader now
    // refuses it at 32 times the body's length.
    let uri = "u".repeat(100_000);
    let uses = "<a:q/>".repeat(2_000);
    let xml = format!(
        "<rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:a=\"{uri}\">\
         <rdf:Description><a:s rdf:parseType=\"Resource\">{uses}</a:s></rdf:Description></rdf:RDF>"
    );
    assert_eq!(
        XmpMeta::parse(xml.as_bytes()),
        Err(XmpError::NamespaceCopiesTooLarge(32 * xml.len()))
    );
}

#[test]
fn a_long_namespace_named_on_every_attribute_of_a_compact_packet_parses() {
    // A dense shape: a 100-byte namespace on each 10-byte ` a:p000=""` attribute, 10 bytes copied
    // per byte of the attribute run, within the budget's 32.
    let uri = "u".repeat(100);
    let attrs: String = (0..1_000).map(|i| format!(" a:p{i:03}=\"\"")).collect();
    let xml = format!(
        "<rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:a=\"{uri}\"><rdf:Description{attrs}/></rdf:RDF>"
    );
    assert_eq!(
        XmpMeta::parse(xml.as_bytes()).map(|m| m.properties.len()),
        Ok(1_000)
    );
}

#[test]
fn a_repeated_attribute_is_refused() {
    // XML 1.0 §3.1 "Unique Att Spec", now checked by the reader rather than quick-xml.
    let xml = packet("", "<a:s a:f=\"1\" a:g=\"2\" a:f=\"3\"/>");
    assert_eq!(
        XmpMeta::parse(xml.as_bytes()),
        Err(XmpError::Xml("duplicate attribute `a:f`".into()))
    );
}

#[test]
fn a_repeated_namespace_declaration_is_refused() {
    let xml = format!("<rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:rdf=\"{RDF}\"/>");
    assert_eq!(
        XmpMeta::parse(xml.as_bytes()),
        Err(XmpError::Xml("duplicate attribute `xmlns:rdf`".into()))
    );
}

#[test]
fn a_repeated_property_replaces_the_first_in_its_place() {
    // The merge `XmpMeta::set` defines, kept by the reader's indexed one: the later value wins, in
    // the position the property first took.
    let body = "<a:x>1</a:x><a:y>2</a:y><a:x>3</a:x><a:z>4</a:z>";
    let meta = XmpMeta::parse(packet("", body).as_bytes()).expect("parse");
    let names: Vec<_> = meta.properties.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["x", "y", "z"]);
    assert_eq!(meta.get_text("urn:a", "x"), Some("3"));
}

#[test]
fn a_property_repeated_across_descriptions_replaces_the_first() {
    let xml = format!(
        "<rdf:RDF xmlns:rdf=\"{RDF}\" xmlns:a=\"urn:a\">\
         <rdf:Description a:x=\"1\" a:y=\"2\"/><rdf:Description><a:x>3</a:x></rdf:Description>\
         </rdf:RDF>"
    );
    let meta = XmpMeta::parse(xml.as_bytes()).expect("parse");
    let names: Vec<_> = meta.properties.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["x", "y"]);
    assert_eq!(meta.get_text("urn:a", "x"), Some("3"));
}
