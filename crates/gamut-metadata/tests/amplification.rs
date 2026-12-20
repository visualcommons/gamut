//! #1280: work that grows faster than the input on `MetadataExtractor::extract`.
//!
//! Merging the reconciled IPTC view back into the XMP graph called `XmpMeta::set` once per
//! property, and each call scans the graph: n²/2 name comparisons. The view holds every IPTC
//! property of the packet, so 40 000 `dc:` attributes beside a one-dataset IIM block took 2.6 s;
//! the 200 000 here would take over a minute. `extract` now merges through `XmpMeta::merge`, one
//! hash index, and this input extracts in well under a second. gamut-xmp's counting test holds
//! `merge` itself linear; this one holds `extract` to calling it rather than a `set` loop. The
//! bound is ten seconds so a loaded host cannot fail it, while the quadratic merge cannot pass it.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use gamut_metadata::xmp::WellKnownNs;
use gamut_metadata::{MetadataBlock, MetadataExtractor};

/// An `rdf:Description` holding `count` distinct simple `dc:` attributes.
fn packet(count: usize) -> String {
    let mut packet = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
         xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description \
         rdf:about=\"\" xmlns:dc=\"{}\"",
        WellKnownNs::DublinCore.uri()
    );
    for i in 0..count {
        write!(packet, " dc:p{i}=\"v\"").expect("writing to a String cannot fail");
    }
    packet.push_str("/></rdf:RDF></x:xmpmeta>");
    packet
}

#[test]
fn many_iptc_properties_beside_an_iim_block_extract_in_linear_time() {
    const COUNT: usize = 200_000;
    let packet = packet(COUNT);
    // IIM 2:05 ObjectName = "a".
    let iim = [0x1C, 2, 5, 0, 1, b'a'];
    let start = Instant::now();
    let meta = MetadataExtractor::new()
        .extract(&[
            MetadataBlock::Xmp(packet.as_bytes()),
            MetadataBlock::IptcIim(&iim),
        ])
        .expect("the packet and the IIM block are well formed");
    let elapsed = start.elapsed();
    // Every attribute survives, plus `dc:title` from the IIM ObjectName.
    let graph = meta.xmp.expect("the graph holds the packet's properties");
    assert_eq!(graph.properties.len(), COUNT + 1);
    assert!(
        elapsed < Duration::from_secs(10),
        "extract took {elapsed:?} for {COUNT} properties"
    );
}
