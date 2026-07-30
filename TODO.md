# OxiXML — Production Implementation TODO

**Mission:** the definitive, self-contained **Pure-Rust** home for *all* XML and RDF/Semantic-Web
processing in COOLJAPAN — present and future. Natively: Apache **Xerces + Xalan + FOP** +
**Saxon** + **Oxigraph**, in one workspace. **Foundation-pure:** 0 external crates in default
features (serde/tokio only behind off-by-default features). Budget ~200–300k LOC.

**Key decisions:** bundle the Xerces/Xalan tier from the start · spec depth = 1.0→3.x staircase ·
lead the processing tier with DOM+XPath+c14n · OxiXML owns syntax/model/validation, execution
engines (SPARQL exec, SHACL, FO→PDF, reasoning) stay in oxirs-arq / oxirs-shacl / fop / oxirs.

**Conformance oracle:** the vendored Oxigraph testsuite + W3C suites (xmlts / XSTS / QT3 / XSLT3 /
RELAX-NG / Schematron / c14n / xmldsig). Harness discovers them via `OXIXML_TESTSUITE_DIR` /
`OXIXML_XML_SUITES_DIR` env vars — never hardcoded paths.

**Compatibility targets:** `oxixml-xml` mirrors **quick-xml 0.41**; `oxixml-quickxml-compat`
re-exports as `quick_xml::*`. `oxixml-iri` mirrors **oxiri**, `oxixml-langtag` mirrors
**oxilangtag**, `oxixml-xsd` mirrors **oxsdatatypes**, `oxixml-model` mirrors **oxrdf**,
`oxixml-turtle` mirrors **oxttl**, `oxixml-json` mirrors **json-event-parser**,
`oxixml-sparql-results` mirrors **sparesults**, `oxixml-sparql-syntax` mirrors **spargebra**.

---

## Phase 0 — Scaffold  ✅

- [x] Virtual workspace (resolver 3, edition 2024, rust-version 1.85), 45 crate skeletons.
- [x] Workspace package/deps/lints (`unsafe_code = "deny"`, `clippy::unwrap_used = "deny"`).
- [x] `deny.toml` bans (quick-xml + Oxigraph stack → oxixml-*); umbrella facade; CLI; testsuite.
- [x] All gates green (check / clippy / deny). LICENSE present.
- [x] Workspace deps for optional features: serde 1.0.229, tokio 1.53.1 (off by default).

## Phase 1 — Foundation primitives + atoms  ✅

- [x] `oxixml-support` — SWAR byte-scan, TextPosition, SplitMix64/Pcg32, SHA-1/2 + HMAC (FIPS/RFC vectors), BigUint modpow (for RSA verify).
- [x] `oxixml-unicode` — UCD-generated tables (gc/blocks/scripts/case-fold), XML 1.0/1.1 name classes, NFC/NFD/NFKC/NFKD + NFC quick-check, NormalizationTest subset gate.
- [x] `oxixml-encoding` — UTF-8/16LE/BE, Latin-1, windows-1252, ASCII; incremental chunk-safe Decoder; encoder path; BOM + XML Appendix-F sniffing.
- [x] `oxixml-text` — base64 (strict+forgiving), hex, percent-sets, ECMAScript number formatting, XSD canonical double/float, ws collapse.
- [x] `oxixml-regex` — XSD Appendix-G + XPath F&O 5.6 flavors; Pike VM + budgeted backtracker (backrefs); class subtraction; \p category/block; FORX error mapping.
- [x] `oxixml-iri` — RFC 3987/3986, oxiri-shaped API; §5.4 vectors; relativize/resolve round-trip.
- [x] `oxixml-langtag` — RFC 5646 well-formedness + case canonicalization, oxilangtag-shaped.
- [x] `oxixml-xsd` — all XSD 1.1 datatypes, canonical forms, partial orders, checked arithmetic (Appendix E), oxsdatatypes-shaped.
- [x] `oxixml-qname` — NCName/QName validation, ExpandedName, NamespaceStack (1.0/1.1 undeclare, reserved prefixes).
- [x] Fix pass + workspace gates (check/clippy/test/deny/doc -D warnings).

## Phase 2 — XML core (quick-xml 0.41 replacement)  ✅

- [x] `oxixml-xml` core: Event/BytesStart/BytesText/… , escape/unescape, Attributes iterator (dup detection), Config, errors.
- [x] Reader: `from_str`/`from_reader`, `read_event`/`read_event_into`, `read_to_end`, `read_text`, check_end_names, trim modes, position reporting.
- [x] NsReader: prefix resolution (`resolve_element`/`resolve_attribute`, `read_resolved_event`), Writer: `write_event`, `create_element` builder, indentation, `write_bom`.
- [x] `serialize` feature: serde Deserializer (`@attr`, `$text`, `$value`, enums, seqs, overlapping-element buffering) + Serializer (`with_root`, indent) — gate on the 5 ecosystem serde consumers' patterns.
- [x] `async-tokio` feature: `read_event_into_async`, async Writer.
- [x] `encoding` feature wiring to oxixml-encoding (non-UTF-8 input).
- [x] `oxixml-quickxml-compat`: `quick_xml::*` re-export shim + smoke tests replicating quick-xml doc examples.
- [x] Gate: W3C xmlts (not-wf 844/845, valid 413/413 applicable to a non-validating parser).

## Phase 3 — RDF base (parallel with Phase 2 where deps allow)  ✅ (rdfa → Phase 7)

- [x] `oxixml-model` — oxrdf-shaped: NamedNode/BlankNode/Literal/Variable, Triple/Quad + *Ref, RDF 1.2/star triple terms, Graph/Dataset with indexes, N-Triples Display, vocab consts.
- [x] `oxixml-json` — json-event-parser-shaped streaming JSON reader/writer (SAX-style events, position errors).
- [x] `oxixml-vocab` — rdf/rdfs/xsd/owl/skos/dcterms/foaf/geosparql/sh namespaces as typed consts.
- [x] `oxixml-turtle` — oxttl-shaped: N-Triples/N-Quads/Turtle/TriG (+ N3 subset) streaming parsers + serializers, prefix events, error recovery mode. Gate: rdf-tests 1.1+1.2 all green.
- [x] `oxixml-canon` — RDFC-1.0 (URDNA2015) via support::sha. Gate: rdf-canon 86/86.
- [x] `oxixml-hdt` — HDT binary read (+write): dictionary, bitmap triples. Gate: sample HDT corpora.
- [x] `oxixml-sparql-syntax` — SPARQL 1.0/1.1/1.2 query+update parser → spargebra-shaped algebra.
- [x] `oxixml-rdfxml` — RDF/XML parse+serialize on oxixml-xml. Gate: rdf-tests rdf-xml 166/166.
- [x] `oxixml-trix` — TriX parse/serialize.
- [x] `oxixml-jsonld` — JSON-LD 1.1 expansion/compaction/flattening + toRdf/fromRdf, streaming profile, remote-context loader trait (no network in default). Gate: json-ld-api + streaming, all sections green.
- [x] `oxixml-sparql-results` — sparesults-shaped XML/JSON/CSV/TSV readers+writers. Gate: oxigraph-tests.
- [x] `oxixml-io` — oxrdfio-shaped unified parse/serialize with format autodetect.
- [x] `oxixml-rdfa` — RDFa 1.1 Core extraction (HTML5/XHTML1/XHTML5/XML hosts, @role, rdfa:copy patterns, @datetime). Gate: W3C RDFa Test Suite (rdfa1.1) 654/654 (100%) across all four host languages via OXIXML_RDFA_SUITE_DIR.

## Phase 4 — Trees & validation  ✅

- [x] `oxixml-dom` — DOM Level 3 Core-class arena tree: Document/Element/Attr/Text/Comment/PI/CDATA/DocType, namespaces, sibling/child navigation, mutation, serialization round-trip. Gate: xmlts valid 383 round-tripped.
- [x] `oxixml-sax` — SAX2-style push ContentHandler/ErrorHandler driven by oxixml-xml.
- [x] `oxixml-infoset` — XDM: node kinds, typed values, document order, XPath data model over DOM (+ streaming adapter hooks).
- [x] `oxixml-html` — HTML5 tokenizer (all states) + tree construction (core insertion modes) → DOM; fragment parsing for RDFa. Gate: html5lib-tests — tokenizer 7032/7032 (100%), tree construction 1792/1792 (100%, incl. `<selectedcontent>`), encoding 82/82 (all labels supported).
- [x] `oxixml-dtd` — internal/external subset parsing, entity expansion (billion-laughs limits), attribute defaulting, ID/IDREF, validation. Gate: xmlconf DTD 933/933 (incl. TESTSUITE-rooted eduni catalogs).
- [x] `oxixml-catalog` — OASIS XML Catalogs 1.1 resolve (public/system/rewrite/delegate).
- [x] `oxixml-xinclude` — XInclude 1.0/1.1 with fallback, xpointer element() scheme.
- [x] `oxixml-schema` — XSD: schema-doc parsing → components; validation engine: particles (UPA), complex/simple types, facets (via -regex/-xsd), identity constraints, PSVI basics; 1.1 assertions + CTA evaluated via oxixml-xpath, 1.1 xs:all restriction rules. Gate: XSTS — 1.0 99.7% (39007/39131), 1.1 whole-suite 99.6% (41275/41427), 1.1 contributions 99.1% (2247/2267).
- [x] `oxixml-relaxng` — RELAX NG full + compact syntax, Clark derivative validation. Gate: jing-trang spectest 100% (schemas 385/385, valid 289/289, invalid 291/291).
- [x] `oxixml-schematron` — ISO Schematron on XPath engine. Gate: schematron suite subset.

## Phase 5 — Query & transform (staircase 1.0 → 3.x)  ✅

- [x] `oxixml-fn` — F&O 3.1 function library over XDM values (strings/numbers/dates/sequences/regex funcs), collation framework (codepoint + UCA-lite), err:* codes.
- [x] `oxixml-xpath` — lexer/parser for 1.0→3.1 grammar (path exprs, predicates, FLWOR-lite for 3.1 `let`, maps/arrays), static context (ns/vars/functions), dynamic eval over infoset, number/string/boolean coercion rules per version.
- [x] `oxixml-xquery` — XQuery 3.1 on the xpath core: FLWOR (+ window/group by), constructors, modules, typeswitch. Gate: QT3 99.4% suite-wide (per-crate, 29409 attempted incl. catalogue environments), 99.7% grammar slice (3082/3092); workspace driver (`testsuite/oxixml-testsuite`) 99.3% (27617/27815 attempted, 198 failed) — clears the 99% ship gate. Residue: arbitrary-precision decimal profile, UCA collation tailoring (`caseblind` et al.), `fn:format-dateTime` timezone-name database, a handful of namespace/prefix and grammar-ambiguity edge cases — documented gaps; XQUF documented gap.
- [x] `oxixml-xslt` — XSLT 1.0 complete (template rules, apply/call, keys, number, sort, output method) then 2.0/3.0 essentials (grouping, regex instrs, functions, initial-template, xsl:context-item, xsl:map; streaming out of scope this cycle). Gate: xslt30-test 99.9% (756/757) over the 72-set core-language allowlist; residue: xsl:function cache="yes" memoization (1 honest timeout); streaming/packaging/schema-awareness/HOF documented gaps.

## Phase 6 — Security & formatting  ✅

- [x] `oxixml-c14n` — Canonical XML 1.0 + 1.1 + Exclusive 1.0 (+ 2.0 parse), from DOM and from streaming events; InclusiveNamespaces PrefixList. Gate: xml-c14n2 30/30, dsig-interop SignedInfo 45/45.
- [x] `oxixml-dsig` — XMLDSig Core: Reference/Transforms (enveloped, c14n, base64, XPath filter), digest via support::hash, HMAC sign/verify, RSA PKCS#1 v1.5 sign+verify via support::bigint, SignedInfo canonicalization; KeyInfo model. Gaps: DSA/ECDSA/RSASSA-PSS, XSLT transform, X.509 certificate-chain validation. Gate: W3C interop 45 docs incl. forged/tampered negative sweeps.
- [x] `oxixml-enc` — XMLEnc structure model + AES-128/256-CBC/GCM (pure, safe) encrypt/decrypt, RSA-OAEP + PKCS#1 v1.5 key transport, key wrap (AES-KW). Gaps: RSA key generation, key agreement/derivation (DH/ECDH-ES), Triple DES (disallowed by policy).
- [x] `oxixml-fo` — XSL-FO 1.1 object/property model, FO tree building + property resolution (inheritance, shorthands), simple area-model line-breaking primitives; **rendering stays in `fop`**.

## Phase 7 — Umbrella, CLI, testsuite harness

- [x] `oxixml` facade — all 42 re-exportable crates as features (8-family table), feature-edge audit against real API leakage, `full`, docs.rs all-features metadata, 8 runnable feature-gated doctests.
- [x] `oxixml-cli` — subcommands: doc/fmt/lint/validate (xsd/rng/rnc/schematron/dtd)/transform (xslt)/query (xpath+xquery)/canon (c14n/rdf-canon)/convert/rdf-format/hdt/sparql, `--catalog`/`--xinclude` support, 159 tests incl. per-subcommand integration harness over `run_status`.
- [x] `oxixml-testsuite` — manifest runners: xmlconf, XSTS (1.0+1.1), QT3 (xpath+xquery drivers), XSLT3, RELAX NG, Schematron, c14n, xmldsig, rdf-tests, rdf-canon, JSON-LD, SPARQL, RDFa (654/654 verified against rdfa-website checkout); env-var discovery; per-suite reports + `oxixml-conformance-report` bin.

## Phase 8 — Release engineering (0.1.0 readiness)

- [x] Per-crate Cargo.toml: description/keywords/categories/readme + `[package.metadata.docs.rs] all-features = true` (all 44 publishable crates).
- [x] Per-crate README.md (what/why/example/conformance) referenced by `readme =` (Apache-2.0-only license lines, matching workspace SPDX).
- [x] `cargo doc --workspace` with `RUSTDOCFLAGS="-D warnings"` clean (both default and --all-features); examples in crate roots.
- [x] `cargo deny check` (bans + licenses + advisories + sources) clean.
- [x] `cargo publish --dry-run` per crate in topological order → RELEASING.md (8-tier Kahn order; tier-1 leaves package cleanly, rest blocked only by expected unpublished-sibling errors).
- [x] CHANGELOG.md (workspace-level).
- [x] tokei/cocomo status snapshot for docs: 918 Rust files, 296,319 LoC Rust
  (297,939 total SLoC); COCOMO estimate ~$10.7M / 33.9 months / 28.1 people.
- [x] Final stub sweep: no `todo!`/`unimplemented!`/empty pub fns anywhere (4 quick-xml-heritage FIXME comments in oxixml-xml tracked separately).
- [x] LICENSE copied into each of the 44 publishable crate dirs (verified packaged via `cargo package --list`). The crates.io `oxixml` 0.0.1 placeholder is superseded by the 0.1.0 release version.
- [x] Version bump to **0.1.0** (2026-07-29): `[workspace.package] version` + all 44 `[workspace.dependencies]` entries, README install snippets, facade/compat doc snippets, RELEASING.md baseline, CHANGELOG heading, Cargo.lock.
- [ ] **Maintainer decisions:** branch policy switch + release commit/tag + publish (`--dry-run` only until then).

## Phase 9 — Ecosystem migration (post-release, separate effort)

- [ ] XML consumers → oxixml-xml/compat: trivial (~11) → serde (rs3gw, legalis, oxirs-samm, oxigeo-metadata, oximedia-qc) → oxirs-core (async+NsReader+Decoder). Drop dead decls (crewland, oxigeo-qc).
- [ ] RDF consumers → oxixml-*: oxirs-core (preserve `oxiri::{Iri,IriParseError}` re-export shape), oxiephemeris, tensorlogic-oxirs-bridge.
- [ ] Ecosystem-wide `cargo deny check bans` + dependency replacement-table row (maintainer).

---
*Documented scope gaps (feature-gated or deferred, stated in crate docs):* XSLT 3.0 streaming ·
XSD 1.1 full assertion coverage · XMLDSig DSA/ECDSA/RSASSA-PSS + certificate-chain validation ·
XMLEnc RSA key generation + key agreement (DH/ECDH-ES) · CJK legacy encodings ·
SpecialCasing full case mapping · HDT write optimization · RDFa full suite.
