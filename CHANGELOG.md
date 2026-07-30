# Changelog

All notable changes to the OxiXML workspace are documented here.
Format: [Keep a Changelog](https://keepachangelog.com/) · versioning per COOLJAPAN branch policy.

## 0.1.0 - 2026-07-29

### Added
- Phase 1 foundation: `oxixml-support` (SWAR byte scan, SHA-1/2 + HMAC, BigUint modpow, PRNG),
  `oxixml-unicode` (Unicode 17.0.0 tables, NFC/NFD/NFKC/NFKD, XML name classes),
  `oxixml-encoding` (UTF-8/16, US-ASCII, the WHATWG single-byte set — ISO-8859-2..16,
  windows-125x, KOI8-R/U, IBM866, macintosh, x-mac-cyrillic — plus Shift_JIS, EUC-JP and
  ISO-2022-JP with incremental state machines; XML Appendix-F sniffing),
  `oxixml-text` (base64/hex/percent, ECMAScript + XSD float formatting),
  `oxixml-regex` (XSD + XPath regex flavors), `oxixml-iri` (RFC 3987, oxiri-shaped),
  `oxixml-langtag` (BCP 47, oxilangtag-shaped), `oxixml-xsd` (XSD 1.1 datatypes,
  oxsdatatypes-shaped), `oxixml-qname` (names, namespaces).
- Phase 2 XML core: `oxixml-xml` — a complete quick-xml 0.41-shaped pull parser and writer
  (`Reader`, `NsReader`, `Writer`/`ElementWriter`, events, escaping, `Config`), the serde
  deserializer and serializer behind `serialize`, and the `async-tokio` feature; plus
  `oxixml-quickxml-compat`, a path-compatible drop-in shim for downstream `quick_xml` users.
- Phase 3 RDF base: `oxixml-model` (oxrdf-shaped RDF 1.2 model), `oxixml-json`
  (json-event-parser-shaped streaming JSON), `oxixml-vocab`, `oxixml-turtle`
  (N-Triples/N-Quads/Turtle/TriG/N3), `oxixml-rdfxml`, `oxixml-trix`, `oxixml-jsonld`
  (JSON-LD 1.1 expand/compact/flatten/toRdf/fromRdf), `oxixml-canon` (RDFC-1.0),
  `oxixml-hdt` (HDT binary read/write), `oxixml-io` (unified RDF I/O facade),
  `oxixml-sparql-syntax` (spargebra-shaped SPARQL 1.0/1.1/1.2 query+update to algebra),
  `oxixml-sparql-results` (XML/JSON/CSV/TSV results I/O).
- Phase 4 trees & validation: `oxixml-dom` (DOM Level 3 Core-class arena tree with namespace
  fixup serialization), `oxixml-sax` (SAX2-style push API), `oxixml-infoset` (XDM data model),
  `oxixml-html` (HTML5 tokenizer + tree construction), `oxixml-dtd` (validating DTD processor
  with entity-expansion limits), `oxixml-catalog` (OASIS XML Catalogs 1.1),
  `oxixml-xinclude` (XInclude 1.0/1.1), `oxixml-schema` (XSD 1.0/1.1 validation),
  `oxixml-relaxng` (RELAX NG XML + compact syntax, derivative validation),
  `oxixml-schematron` (ISO Schematron).
- Phase 5 query & transform: `oxixml-fn` (XPath/XQuery F&O 3.1 function library),
  `oxixml-xpath` (XPath 1.0–3.1), `oxixml-xquery` (XQuery 3.1), `oxixml-xslt`
  (XSLT 1.0 complete + 2.0/3.0 essentials).
- Phase 6 security & format: `oxixml-c14n` (Canonical XML 1.0/1.1/Exclusive + 2.0),
  `oxixml-dsig` (XMLDSig sign+verify incl. RSA PKCS#1 v1.5 + HMAC), `oxixml-enc`
  (XMLEnc AES-CBC/GCM + AES-KW + RSA-OAEP/PKCS#1v1.5), `oxixml-fo` (XSL-FO 1.1 tree/property model).
- Phase 7 umbrella & tools: `oxixml-rdfa` (RDFa 1.1 Core for HTML5/XHTML1/XHTML5/XML host
  languages, @role, rdfa:copy/rdfa:Pattern property copying, @datetime inference), the `oxixml`
  facade (42 feature-gated re-exports across 8 families with runnable doctests), `oxixml-cli`
  (xmllint/xsltproc-class tool: doc/fmt/lint/validate/transform/query/canon/convert/rdf-format/
  hdt/sparql subcommands with `--catalog` and `--xinclude`), and `oxixml-testsuite`
  (manifest-driven runners for every vendored conformance corpus plus an
  `oxixml-conformance-report` aggregator binary).
- Phase 8 release engineering: per-crate description/keywords/categories/readme +
  `[package.metadata.docs.rs] all-features = true` across all 44 publishable crates, per-crate
  READMEs, and `RELEASING.md` with the 8-tier topological publish order and dry-run baseline.
- Workspace scaffold: 45 layered crates, deny.toml bans for superseded upstream crates,
  workspace lints (`unsafe_code = "deny"`, `clippy::unwrap_used = "deny"`).
- `async-tokio` feature across the full RDF I/O stack (`oxixml-turtle`, `oxixml-rdfxml`,
  `oxixml-jsonld`, `oxixml-trix`, `oxixml-json`, `oxixml-io`, `oxixml-sparql-results`),
  signature-compatible with upstream oxttl/oxrdfio/sparesults, forwarded by the facade.
- `arbitrary` feature on `oxixml-xml` (Arbitrary impls for all event types, mirroring
  quick-xml 0.41) forwarded by `oxixml-quickxml-compat`; `serde` feature on `oxixml-iri`.
- Configurable element-depth guard in `oxixml-xml` (`Config::max_element_depth`,
  default 1024) surfaced through `oxixml-dom`'s `BuilderOptions::with_max_element_depth`.
- New embedding controls in `oxixml-xslt`: `Parameters::with_recursion_limit` (raises the
  default 1000-level template-instantiation ceiling) and `StaticOptions::with_backwards_compatibility`
  (default permissive; set `false` for strict `XTDE0160` rejection of evaluated `version="1.0"`
  elements); `CompiledStylesheet::transform_optional` transforms with an absent global context
  item (no source document required). `oxixml-xpath` gained `StaticContext::with_xslt_functions`
  (admits XSLT 1.0's `format-number`/`generate-id` under an XPath 1.0 static context) and an
  exported `calling_focus`, giving a host-defined function — XSLT's `fn:key`/`fn:id` — the
  calling context item.

### Fixed

- Production-hardening sweep (100+ confirmed findings across the workspace):
  XML 1.1 RestrictedChar enforcement and Namespaces 1.1 prefix undeclaration; entity-expansion
  budget (10k expansions / 10 MiB); namespace nesting-depth overflow (u16 → usize with
  checked push); UTF-16 byte-order evidence no longer overridden by a bare declared label;
  DOM end-of-line normalization, duplicate-attribute rejection, conflicting-prefix fixup and
  content-outside-root rejection; SAX ill-formedness now fatal (no infinite loop); HTML
  `<template>` contents serialization; iterative rewrites and depth guards eliminating
  stack-overflow aborts across infoset/html/xpath/xquery/jsonld/sparql/regex/dsig;
  SPARQL fresh-name collision and aggregate-serialization fixes with VALUES
  duplicate-variable rejection; F&O implicit-timezone semantics threaded end-to-end
  (XPath comparisons, XQuery FLWOR `order by`/`group by`, fn:min/max/distinct-values/
  index-of/sort/deep-equal, xsl:sort); collation-aware XSLT keys/sort/grouping;
  `TextPosition` unified on 0-based storage with 1-based Display (upstream-compatible).
- 99%-gate conformance campaign: reader end-of-input
  well-formedness checks now run exactly once (previously an unclosed document made
  `check_well_formedness` synthesize `MissingEndTag` forever — unbounded memory growth);
  `XdmMap` rewritten as a persistent hash array-mapped trie (map:put/map:remove were
  O(n) full copies, quadratic in derivation loops), with `same_key`/`same_key_hash`
  consistency across numeric promotion and per-type timezone distinction; XDM nodes
  retain the written namespace prefix; xsl:context-item, xsl:map/xsl:map-entry,
  fn:current-output-uri, fn:copy-of/fn:snapshot implemented; ordering comparisons
  reject non-ordered atomic types per F&O §8.2; `castable as` follows erratum XP.E5;
  wildcard name-tests are single terminals (no interior whitespace/comments); JSON
  function family (fallback option, duplicates policies, FOJS codes) and
  format-date/dateTime/number picture handling completed; gMonth pre-erratum leniency
  dropped; CTA/assertion inheritable-attribute visibility, targetNamespace on local
  declarations, open-content extension merging and XSD 1.1 particle-restriction
  relaxations; QT3/xslt30 drivers gained a 30 s per-case budget (timeouts are recorded
  failures, never silent skips); the CLI lint two-phase workaround was removed.

### Conformance

All suites run against vendored W3C / RDF-tests corpora (discovered via `OXIXML_XML_SUITES_DIR`
and `OXIXML_TESTSUITE_DIR`; skipped silently when unset):

Aggregate (oxixml-conformance-report, all suites end-to-end): 137656 of 138249 cases
(99.6%); every individual suite at or above the 99% production gate.

- W3C XML Conformance (incl. XML 1.1 + Namespaces 1.1): 984/988 not-well-formed cases
  detected (4 documented allowlist entries), 478/478 valid + invalid documents parsed;
  workspace harness well-formedness 1257/1257 and validity 931/931.
- RDF 1.1 Turtle 313/313, TriG 356/356, N-Triples 70/70, N-Quads 87/87;
  RDF 1.2 Turtle 96/96, TriG 60/60, N-Triples 70/70, N-Quads 68/68.
- RDF/XML 166/166 · RDFC-1.0 canonicalization 86/86.
- JSON-LD 1.1: expand 376/376, compact 244/244, flatten 55/55, toRdf 455/455,
  streaming toRdf 471/471, fromRdf 52/52.
- SPARQL syntax (parse + algebra round-trip, positive + negative tests all passing):
  1.0 199/199, 1.1 169/169, 1.2 198/198 (workspace harness; per-crate gate agrees).
- ISO Schematron (schematron.com corpus): 307/307 (38 suite-defective fixtures
  documented and skipped: dangling sch:extends, non-castable anyType targets).
- W3C xmlconf DTD validation (oxixml-dtd): 933/933 (incl. the TESTSUITE-rooted eduni
  errata/namespaces/XML-1.1 catalogs).
- XML Schema Test Suite: XSD 1.0 39007 pass / 124 fail (99.7%); XSD 1.1 whole-suite
  41275 pass / 152 fail (99.6%) with assertions/CTA evaluated, inheritable attributes,
  targetNamespace on local declarations, open-content extension merging and 1.1
  particle-restriction relaxations — 1.1 contribution sets (Saxonica/IBM/Oracle)
  2247 pass / 20 fail (99.1%).
- QT3 (30 s per-case budget): XPath 21379 passed of 21473 attempted (99.6%);
  XQuery 27617 passed of 27815 attempted (99.3%, 1 residual timeout — the app-Demos
  ray tracer). Version-pinned cases (XQ10/XQ30-exact) are skipped, not attempted.
- xslt30-test: 756 passed of 757 attempted (99.9%) over the 72-set core-language
  allowlist incl. xsl:context-item (streaming, packaging, schema-awareness and
  higher-order/dynamic evaluation excluded as documented gaps; the 1 residual failure
  is xsl:function cache="yes" memoization, reported as an honest timeout).
- html5lib-tests (oxixml-html): tokenizer 7032/7032 cases (100%) across all six initial
  states; tree construction 1792/1792 blocks (100%, scripting off, incl. the
  `<selectedcontent>` customizable-select reaction); encoding 82/82 runnable blocks.
- W3C RDFa Test Suite (rdfa1.1, via `OXIXML_RDFA_SUITE_DIR`): html5 170/170, xhtml1 181/181,
  xhtml5 177/177, xml 126/126 — 654/654 (100%) across all four host languages, verified by both
  the in-crate harness and the oxixml-testsuite runner.
- RELAX NG spectest: schemas 385/385, valid 289/289, invalid 291/291; compact syntax 87/87.
- Canonical XML 2.0 test cases: 30/30 · XMLDSig 1.1 interop: 45 documents verified as
  expected, incl. forged-signature / tampered-payload / wrong-HMAC negative sweeps.
