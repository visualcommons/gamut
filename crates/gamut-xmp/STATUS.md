# gamut-xmp — XMP implementation status

**v1 stabilization: GitHub issue #189** (grown out of the image metadata primitives campaign,
issue #34). Implements XMP (`references/xmp`, Adobe XMP Parts 1–3 = ISO 16684) as an RDF/XML
parser + canonical serializer.

**Keystone:** **canonical RDF/XML serialization** (Adobe XMP Part 1 §7). RDF admits many
serializations of the same graph; the canonical form fixes element-vs-attribute encoding, namespace
placement, and array/struct nesting so output is stable, diffable, and round-trippable. Parsing the
(more permissive) input is comparatively routine.

## Settled decisions

- **XML reader — `quick-xml`.** RDF/XML lexing uses `quick-xml` (a `[workspace.dependencies]` entry),
  kept an internal detail: no quick-xml type appears in the public API (parse failures surface as
  `XmpError`), so the backend can change without a breaking change. The serializer is hand-written to
  pin the canonical byte form. Since #1278 the reader lexes with quick-xml's plain `Reader` and
  resolves namespaces and checks attribute uniqueness itself (see the linear-cost decision below).
- **What quick-xml 0.43 stops accepting (issue #1380).** Moving from 0.40 narrows the reader in two
  places, both input that XML 1.0 already excludes: a character reference to U+FFFE or U+FFFF, which
  §2.2's `Char` leaves out, and an attribute whose name begins with `=` (`<a =x="1"/>`), which §2.3's
  `Name` does not allow. It also limits an attribute value with an entity reference to 10 MB; gamut
  lifts that (`reader/tree.rs`), since only the predefined entities are resolved and none grows. Its own namespace resolver also became stricter, capping the bindings in
  scope at 128. gamut does not use it: `from_sidecar` resolves its document element with the
  reader's scopes, so it accepts the declarations `parse` does.
- **Encoding — UTF-8, no BOM.** Packets are read and written as UTF-8; a leading BOM is tolerated on
  read but never emitted. Part 1 §7.1 also allows UTF-16/32, reported as `XmpError::Encoding`.
- **Conformance oracle — exiv2.** exiv2 bundles Adobe's XMPCore, so it backs both the "Adobe-SDK"
  and "exiv2" checks. The differential gate is `tests/oracle.rs`, against a vendored, statically
  linked exiv2 + expat (`tooling/exiv2-oracle`, built from the `third_party/exiv2` + `third_party/
  expat` submodules). Byte-exact correctness is pinned independently by golden vectors transcribed
  from the Part 1 examples (`tests/golden.rs`).
- **The schema registry is open — `WellKnownNs` is `#[non_exhaustive]`** (issue #449, a 2.0
  change). It was exhaustively matchable through 1.x, so every schema the format and metadata crates
  need would have been a major bump; the attribute pays that once. The first non-Adobe entry is
  `dcterms` (`http://purl.org/dc/terms/`, DCMI Metadata Terms), registered because C2PA 2.4 §11.5 /
  §15.5.3.1 point at an *external* manifest store through `dcterms:provenance`. This crate registers
  the namespace only — what the property *means* is read by `gamut-metadata`, consistent with the
  registry-not-validator posture below — and `tests/oracle.rs` pins that XMPCore reads the property
  back under the `Xmp.dcterms.provenance` key its own registry defines.
- **Schema breadth = the issue #421 set of exiv2's documented schemas.** `WellKnownNs` holds 30
  entries: the Adobe Parts 1–2 schemas and structure types, `dcterms`, and the twelve further
  schemas issue #421 selected from those exiv2 documents (<https://exiv2.org/metadata.html>):
  `exifEX`, `aux`, `plus`, `mwg-rs`, `mwg-kw`, `GPano`, `lr`, `MicrosoftPhoto`, `digiKam`,
  `acdsee`, `crss`, `dwc`. exiv2 documents six more that are **not** registered — `kipi`,
  `mediapro`, `expressionmedia`, `MP`, `MPRI`, `MPReg` (its `doc/templates/tags-xmp-*.html.in` pages) — so their
  properties serialize under a synthesized `ns<N>` prefix unless the graph declares a namespace
  for them; registering one is an additive change for a later issue. Each URI is taken from the
  schema owner's specification where one is published and cited on the variant; the vendored
  reference for all twelve is exiv2's own registry (`third_party/exiv2/src/properties.cpp`,
  `xmpNsInfo`), and `tests/oracle.rs` reads a documented property of each back from XMPCore by its
  `Xmp.<prefix>.<name>` key, which fails for a wrong URI *or* a wrong prefix. The registry stays a
  registry: nothing about a value is interpreted. `exifEX` is the exception to the oracle-only
  sourcing: its URI `http://cipa.jp/exif/1.0/` is cited from the vendored CIPA DC-010-2026
  (`references/exif/exif-xmp-dc-010-2026.pdf`, Tables 1/6/20), which also retires
  `…/exif/2.32/` — the URI the Exif 3.0 text's annotation examples (Annex J.2–J.3) still show — so
  that URI is deliberately not registered (issue #516). One divergence is recorded rather than
  hidden: exiv2 appends `/` to a URI ending in neither `/` nor `#` when registering it with XMPCore
  (`XmpProperties::registerNs`), so the engine re-serializes `dwc` as `…/index.htm/` while gamut
  writes the `…/index.htm` exiv2 documents — pinned in `tests/oracle.rs` as an oracle
  normalization. Because that normalization is what exiv2 *emits*, `WellKnownNs::from_uri` also
  recognises `http://rs.tdwg.org/dwc/index.htm/` as a read-only alias (`DWC_URI_TRAILING_SLASH`),
  so a graph parsed from an exiv2-written packet or sidecar re-serializes under `dwc` rather than a
  synthesized prefix; `uri()` still emits the unslashed URI, so gamut's own bytes are unchanged and
  the alias is not an `ALL` entry. The alias buys a **prefix**, not a URI: reading does not
  canonicalize, so such a graph keeps the slashed URI its packet declared and a caller must look the
  property up under `DWC_URI_TRAILING_SLASH` — `get_text(WellKnownNs::DarwinCore.uri(), …)` returns
  `None` for it. `from_uri(u).map(uri) == Some(u)` therefore holds for every registry entry and not
  for the alias, pinned as such in `namespace.rs`.
- **Decided: reading does not canonicalize a well-known namespace URI (issue #547).** Of the two
  properties a `dwc` packet written by exiv2/XMPCore cannot have at once, **byte fidelity is
  kept** — the graph is a faithful record of the namespace URI the packet declared, and writing it
  back emits that same `…/index.htm/` — and **lookup by `WellKnownNs::DarwinCore.uri()` is given
  up** for such a graph: a caller resolves its properties by `DWC_URI_TRAILING_SLASH`, the URI the
  packet carries. Rewriting the declared URI to `uri()` on read would close that asymmetry at the
  cost of changing bytes exiv2 wrote for the one schema affected, and no consumer needs it. Pinned
  against the oracle by `tests/oracle.rs::an_xmpcore_written_dwc_graph_keeps_the_slashed_uri_it_declared`.
  **Deferred:** an opt-in canonicalization knob (a `ConvertPolicy`-style setting on the reader,
  never a silent rewrite) is the shape a consumer that needs `uri()` lookup would add; it is not
  planned until one asks.
- **Sidecars require `x:xmpmeta` (issue #421).** `XmpMeta::from_sidecar` accepts everything
  `XmpMeta::parse` does — XML declaration, BOM, wrapper or bare — but rejects a document
  whose element is not `x:xmpmeta` with `XmpError::MissingXmpMeta` naming the element found. **This
  is stricter than the specification, not derived from it.** The vendored Part 1 §7.3.3 reads "An
  optional x:xmpmeta element **may** be placed around the rdf:RDF element" and "An XMP processor
  **should tolerate** an x:xmpmeta element in any input" — permission and tolerance, never a
  requirement; the vendored Part 3's "External storage of metadata" bullets (a complete, well-formed
  XML document with the leading XML declaration, the `.xmp` extension, `application/rdf+xml`,
  written "as though it were embedded and then had the XMP packets extracted and catenated by a
  postprocessor") never mention the element, and the string `xmpmeta` occurs in Part 3 exactly
  once, inside an SVG example. So `from_sidecar` rejects a sidecar the specification permits. What
  §7.3.3 supplies is the element's *purpose* — identifying XMP inside general XML text — and a
  standalone
  `.xmp` file is that text, so gamut takes the element as the marker rather than reading any RDF
  document beside an image as XMP; exiv2 draws its own, different line (`isXmpType` keys on
  `<?xpacket` **or** `<x:xmpmeta`). `XmpMeta::to_sidecar` emits the XML declaration Part 3 asks for,
  then a read-only (`end="r"`), unpadded packet wrapping the canonical body in `x:xmpmeta` —
  byte-stable per graph. No filesystem API and no enforced file name: the `.xmp`-beside-the-image
  convention is documented for the caller. The missing wrapper has its own error,
  `XmpError::MissingXmpMeta`, naming the element found: the wrapper-less form is *permitted* by
  §7.3.3 and is what `XmpWriter::with_xmpmeta_wrapper(false)` emits, so reporting it as a prohibited
  construct would assert a prohibition the spec does not make. exiv2 is more permissive still — its
  sniffer (`isXmpType`) accepts a `.xmp` file starting with `<?xpacket` **or** `<x:xmpmeta` — so a
  file exiv2 reads as a sidecar and gamut rejects is expected; the caller reads those bytes with
  `XmpMeta::parse`.
- **A catenated packet is refused, not truncated (issue #562 — option 1 of 3, "reject").** Part 3's
  bullet asks that external metadata be written "as though it were embedded and then had the XMP
  packets extracted and catenated by a postprocessor", so a conforming producer may emit a `.xmp`
  file holding several `<?xpacket?>` packets end to end. `XmpPacket::scan` refuses any input in
  which another `<?xpacket` instruction follows the first packet's trailer, with
  `XmpError::MultiplePackets` carrying the byte offset (into the input as passed, a leading BOM
  included) at which that instruction begins. **Why reject:** *merging* every packet (option 2)
  needs a rule for a property two packets both set, and no part of the specification supplies one —
  first-wins, last-wins and error are all inventions; *keeping the truncation* (option 3, the
  behaviour before #562) read the first packet and silently dropped the rest, so a caller merging a
  sidecar into an image could lose properties with no signal. Rejecting cannot lose data, matches
  the reference engine — Adobe XMPCore rejects two `XmpMeta::to_sidecar` outputs concatenated
  (`tests/oracle.rs::xmpcore_rejects_the_catenated_sidecar_gamut_rejects`) — and the offset leaves
  the merge to the caller who knows its rule: `bytes[..offset]` reads as the first packet and
  `bytes[offset..]` as the rest. **`XmpMeta::parse` gets the same rejection**, because it is
  `scan` + `to_meta`: a container (JPEG `APP1`, PNG `iTXt`, WebP `XMP `, an AVIF/HEIF `mime` item)
  hands over one packet, so a catenation there is malformed input, and refusing it in `scan` keeps
  one rule for both entry points. **What this stops accepting**, named because it narrows a
  reader: any input holding a second `<?xpacket` instruction after the first trailer — a catenated
  sidecar, or an embedded payload with a stray packet appended — which previously parsed as its
  first packet. Bytes after the trailer that are not an `<?xpacket` instruction (whitespace, NUL
  padding, an XML declaration) are still ignored. `XmpMeta::to_sidecar` emits exactly one packet, so
  gamut never produces the refused shape. `XmpError` is `#[non_exhaustive]`, so the new variant is
  additive; the behaviour change is filed as a fix, since the input it now refuses was mis-read.
- **Element nesting is bounded at 256 (issue #1260).** The reader refuses a packet that has more
  than 256 elements open at once — the outermost `x:xmpmeta` or `rdf:RDF` counting as one — with
  `XmpError::NestingTooDeep(256)`, raised in phase 1 as the 257th nested start tag is read.
  **Why:** XMP Part 1 sets no depth limit, and the input controls two resources the crate cannot
  otherwise protect: the native stack the recursive interpretation walk (and the drop of the
  element tree) uses, one frame set per level, so a 180 KB packet nesting 5 000
  `rdf:parseType="Resource"` structures aborted the process with a stack overflow (an abort, which
  no caller can catch — not the typed error this `forbid(unsafe_code)` crate promises on hostile
  input); and `quick-xml`'s `u16` nesting counter, which a packet with more than 65 535 open
  elements overflowed (a panic under overflow checks, silently wrong namespace scoping without)
  until #1278 replaced quick-xml's namespace resolver, the counter's owner.
  **Why 256:** the deepest structures the registered schemas define stay near a dozen levels — an
  MWG region's `stArea:x` sits at nine with `rdf:parseType="Resource"` and about twelve with
  explicit `rdf:Description` nodes — so 256 leaves twentyfold headroom while staying far inside
  both resources. **What this stops accepting**, named because it narrows a reader: any packet
  with more than 256 elements open at once, which previously parsed when the stack allowed. Every
  entry point is covered — `XmpMeta::parse`, `XmpPacket::to_meta`, `XmpMeta::from_sidecar`, and so
  every format crate's XMP carrier. The writer emits whatever depth the graph holds, so a graph
  built in code more than 256 levels deep serializes to bytes this reader refuses; no standard
  schema comes near it. Pinned by `tests/depth.rs` at the bound and one past it. `XmpError` is
  `#[non_exhaustive]`, so the variant is additive.
- **The reader's cost is linear in the packet (issue #1278).** Four reader paths compared each new
  name with every earlier one, so a packet of `n` names cost `n²`: merging top-level properties
  (`XmpMeta::set`'s scan), checking an `rdf:Alt`'s languages unique, quick-xml 0.40's duplicate-
  attribute check, and its namespace resolver, which scans every binding in scope per name. At
  40 000 names (0.4–1.1 MB) they took 2.5 s, 1.1 s, 3.8 s (with the merge) and 2.2 s. The reader
  now hashes each: the public `XmpMeta::merge` (issue #1321: `set`'s semantics, one index per
  call), a set of languages, a set of a tag's attribute names, and its own namespace scopes
  (`reader/scope.rs`), which keep quick-xml 0.40's resolution exactly (raw namespace names, `xmlns:p=""` unbinding, `xmlns:` declaring the
  default namespace) so the swap changes no graph. Two messages changed: a duplicate attribute's
  now reads ``duplicate attribute `name` ``, and a reserved binding's now reads ``xmlns:prefix
  cannot be bound to `name` `` in every case, where quick-xml's wording varied by case:
  `xmlns:xml` to another name read "the namespace prefix 'xml' cannot be bound to 'name'",
  `xmlns:xmlns` to any name "the namespace prefix 'xmlns' cannot be bound to 'name'", another
  prefix to the `xml` name "the namespace prefix 'prefix' cannot be bound to
  'http://www.w3.org/XML/1998/namespace'", and another prefix to the `xmlns` name "the namespace
  prefix 'prefix' cannot be bound to 'http://www.w3.org/2000/xmlns/'".
  Nothing is refused that was accepted before, except the namespace-qualified duplicate below.
  Pinned by `tests/amplification.rs` at 200 000 names each, under a ten-second bound.
- **Two attributes with one expanded name are refused (issue #1278).** Namespaces in XML 1.0 §6.3
  forbids a tag two attributes whose prefixes are bound to one namespace name and whose local parts
  are identical, which XML 1.0 §3.1's raw-name check cannot see: `a:x` and `b:x` with `a` and `b`
  both bound to one URI. The reader now compares a tag's resolved `(namespace, local name)` pairs in
  a hash set, one lookup per attribute, and refuses the repeat with ``attribute `local` in
  namespace `uri` appears twice``. quick-xml 0.40 accepted it too, and the graph kept the later
  attribute. **What it stops accepting**, named because it narrows a reader: a tag carrying two
  such attributes, which is not namespace-well-formed XML, while Part 1 §7.1 has an XMP reader
  "conform to the rules of XML and RDF given in their respective specifications".
  Pinned by `reader.rs`'s `two_prefixes_bound_to_one_namespace_name_one_local_name`.
- **Namespace copies are bounded at 32 times the packet body (issue #1278).** Every resolved name
  copies its namespace name into the element tree and from there into the graph, whose
  `XmpProperty::namespace` is an owned `String`, so one long declaration named many times
  amplified: a 112 KB packet naming one 100 000-byte namespace 2 000 times peaked at 395 MB. The
  reader charges each copy against 32 times the body's length and refuses the one past it with
  `XmpError::NamespaceCopiesTooLarge`. XMP Part 1 §6.2 sets no length on a namespace URI or on how
  often it is named, so this narrows the reader. **What it stops accepting:** a packet whose names
  copy more than 32 times its body's length in namespace names. A packet naming each declared
  namespace once copies at most its own declarations, plus 36 bytes per `xml:` name (the pre-bound
  `xml` namespace is never declared, and an `xml:` name takes at least 5 bytes of the body, so
  36 < 32 × 5), and is never refused; real names cost a few times their
  namespace at most (`crs:Tint="0"`, 13 bytes, names a 44-byte namespace), so only a namespace of
  hundreds of bytes named on most of a packet's names reaches it. A fixed bound, like the nesting
  cap, while the limits convention stays open. Sharing the namespace strings in the graph would
  lift it, but changes the public model. Pinned by `reader/scope.rs` at the budget and one byte
  past it, and by `tests/amplification.rs`.

## Phases

| Phase | Spec § | Scope | Status |
| ----- | ------ | ----- | ------ |
| P1 | — | Scaffold: crate, workspace wiring, docs, region-free data-model skeleton | ✅ done |
| P2 | Part 1 §7 | `xpacket` wrapper + namespace registry + parse simple (literal) properties | ✅ done |
| P3 | Part 1 §6 | Structured values, `Bag`/`Seq`/`Alt` arrays, qualifiers, language alternatives | ✅ done |
| P4 | Part 2 | Standard schema coverage (dc/xmp/xmpRights/xmpMM/photoshop/exif/tiff/…) | ✅ done |
| P5 | Part 1 §7 | **Keystone** — canonical RDF/XML serialization + packet emit (writable padding) | ✅ done |
| P6 | — | exiv2 differential conformance gate | ✅ done |
| P7 | Parts 1–3 | **v1 stabilization** (issue #189) — API finalization (`XmpPacket` scan/parse composition, since renamed `XmpPacket::to_meta` by issue #1072; `XmpWriter::with_namespace` prefix registration, model conveniences), conformance audit (control-character escaping fix, trailer `end=` matching, edge-case pins), gamut-iptc dogfood migration, docs | ✅ done |
| P8 | Part 2; Part 3 "External storage" | **Breadth** (issue #421) — registry gains the twelve exiv2-documented schemas the issue selected (18 → 30 entries; exiv2's `kipi`, `mediapro`, `expressionmedia`, `MP`, `MPRI`, `MPReg` stay unregistered), `.xmp` sidecar read/write, per-schema and sidecar oracle tests | ✅ done |

## Intentional skips (audited for v1)

Each item was re-verified against the spec during the v1 audit (issue #189) and skipped
deliberately:

- **Default `xml:lang` scoping (Part 1 §7.8 / XML 1.0):** an `xml:lang` on `rdf:Description` is
  not propagated to the properties it scopes. Adobe XMPCore does not materialize it either —
  parity is pinned by `tests/oracle.rs::default_xml_lang_on_description_matches_reference`.
  Per-property and per-item `xml:lang` are fully supported.
- **UTF-16/32 packets (Part 1 §7.1):** rejected with a typed `XmpError::Encoding` (see the
  encoding decision above). Read support would be purely additive later.
- **`rdf:ID` / `rdf:nodeID` / `xml:base`, and `rdf:about` values (Part 1 §7.9):** ignored on read
  — RDF reification/base machinery XMP does not use; pinned by reader tests.
- **xpacket `begin` attribute:** written empty (`begin=""`), one of the two forms §7.3.2 allows;
  the reader accepts Adobe's U+FEFF form.
- **Part 3 per-container embedding and JPEG ExtendedXMP:** owned by the format crates; this crate
  supplies wrapper-optional parse, bare-body serialization, and the writable/padding envelope.
- **Per-schema value validation (Part 2):** values are uninterpreted text; `WellKnownNs` is a
  namespace registry, not a validator — still true after the issue #421 additions.
- **Sidecar file naming and I/O (Part 3):** `XmpMeta::from_sidecar` / `to_sidecar` are bytes-in /
  bytes-out; locating `photo.xmp` beside `photo.dng` is the caller's, as embedding is the format
  crates'.
- **Decode limits (crate-wide, not sidecar-specific):** `XmpMeta::from_sidecar` takes an unbounded
  `&[u8]` and parses the document before checking for the wrapper. `XmpMeta::parse` has
  identical exposure on the same bytes, so the sidecar API (issue #421) adds no hostile-input class
  the crate did not already have; whether gamut-xmp should grow a decode-limit convention like
  `gamut-png`'s is a question for the crate as a whole and is deliberately left open.
- **Deferred additive API** (post-1.0, no consumer today): an opt-in `XmpMeta::validate()`, and
  nested-structure field lookup.
