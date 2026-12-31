# OxiXML — Production Implementation TODO

**Mission:** the definitive, self-contained **Pure-Rust** home for *all* XML and RDF/Semantic-Web
processing in COOLJAPAN — present and future. Natively: Apache **Xerces + Xalan + FOP** +
**Saxon** + **Oxigraph**, in one workspace. **Foundation-pure:** 0 external crates in default
features (serde/tokio only behind off-by-default features). Budget ~200–300k LOC — 0.1.0 shipped
at 296k lines of Rust, 0.1.1 stands at 396k, 0.1.2 stands at 397k, 0.1.3 stands at 436k,
0.1.4 stands at 458k, 0.2.0 stands at 466k, 0.2.1 stands at 476k.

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

- [x] Virtual workspace (resolver 3, edition 2024, rust-version 1.85; 1.88 since 0.1.4), 46 crate skeletons (45 at 0.1.0; `oxixml-svg` added in 0.1.1).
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
- [x] `oxixml-rdfxml` — RDF/XML parse+serialize on oxixml-xml. Gate: rdf-tests rdf-xml 164/166 (see R7).
- [x] `oxixml-trix` — TriX parse/serialize.
- [x] `oxixml-jsonld` — JSON-LD 1.1 expansion/compaction/flattening + toRdf/fromRdf, streaming profile, remote-context loader trait (no network in default). Gate: json-ld-api + streaming, all sections green.
- [x] `oxixml-sparql-results` — sparesults-shaped XML/JSON/CSV/TSV readers+writers. Gate: oxigraph-tests.
- [x] `oxixml-io` — oxrdfio-shaped unified parse/serialize with format autodetect.
- [x] `oxixml-rdfa` — RDFa 1.1 Core extraction (HTML5/XHTML1/XHTML5/XML hosts, @role, rdfa:copy patterns, @datetime). Gate: W3C RDFa Test Suite (rdfa1.1) 654/654 (100%) across all four host languages via OXIXML_RDFA_SUITE_DIR.

## Phase 4 — Trees & validation  ✅

- [x] `oxixml-dom` — DOM Level 3 Core-class arena tree: Document/Element/Attr/Text/Comment/PI/CDATA/DocType, namespaces, sibling/child navigation, mutation, serialization round-trip. Gate: xmlts valid 383 round-tripped.
- [x] `oxixml-sax` — SAX2-style push ContentHandler/ErrorHandler driven by oxixml-xml.
- [x] `oxixml-infoset` — XDM: node kinds, typed values, document order, XPath data model over DOM (+ streaming adapter hooks).
- [x] `oxixml-html` — HTML5 tokenizer (all states) + tree construction (core insertion modes) → DOM; fragment parsing for RDFa. Gate: html5lib-tests — tokenizer 7046/7046 (100%), tree construction of web-platform-tests 1967/1967 (100%, incl. `<selectedcontent>`), encoding 82/82 (all labels supported).
- [x] `oxixml-dtd` — internal/external subset parsing, entity expansion (billion-laughs limits), attribute defaulting, ID/IDREF, validation. Gate: xmlconf DTD 933/933 (incl. TESTSUITE-rooted eduni catalogs).
- [x] `oxixml-catalog` — OASIS XML Catalogs 1.1 resolve (public/system/rewrite/delegate).
- [x] `oxixml-xinclude` — XInclude 1.0/1.1 with fallback, xpointer element() scheme.
- [x] `oxixml-schema` — XSD: schema-doc parsing → components; validation engine: particles (UPA), complex/simple types, facets (via -regex/-xsd), identity constraints, PSVI basics; 1.1 assertions + CTA evaluated via oxixml-xpath, 1.1 xs:all restriction rules. Gate: XSTS via the workspace driver — 1.0 39271/39309 passed (38 failed, 11 skipped, 99.9%), 1.1 41434/41463 passed (29 failed, 11 skipped, 99.9%). The crate's own `tests/xsts.rs` measures the same thing independently and agrees exactly — 1.0 test sets 39116 passed / 27 failed, the 1.0-versioned groups of the 1.1 test sets 155 passed / 11 failed (39271 and 38 together), 1.1 whole suite 41434 passed / 29 failed, 1.1 contributions 2269 passed / 3 failed — and both runners compare the 67-slot residue against the expected-failure ledger in both directions.
- [x] `oxixml-relaxng` — RELAX NG full + compact syntax, Clark derivative validation. Gate: jing-trang spectest 100% (schemas 385/385, valid 289/289, invalid 291/291).
- [x] `oxixml-schematron` — ISO Schematron on XPath engine. Gate: schematron suite subset.

## Phase 5 — Query & transform (staircase 1.0 → 3.x)  ✅

- [x] `oxixml-fn` — F&O 3.1 function library over XDM values (strings/numbers/dates/sequences/regex funcs), collation framework (codepoint + UCA-lite), err:* codes.
- [x] `oxixml-xpath` — lexer/parser for 1.0→3.1 grammar (path exprs, predicates, FLWOR-lite for 3.1 `let`, maps/arrays), static context (ns/vars/functions), dynamic eval over infoset, number/string/boolean coercion rules per version.
- [x] `oxixml-xquery` — XQuery 3.1 on the xpath core: FLWOR (+ window/group by), constructors, modules, typeswitch. Gate: QT3/FOTS via the workspace driver (`testsuite/oxixml-testsuite`) — XQuery 29744/29744 passed, 0 failed, 2077 skipped (100.0%); XPath 21731/21731 passed, 0 failed, 10090 skipped (100.0%). Both denominators reconcile to the 31821-case catalogue. The run is gated on **zero wrong answers** rather than zero failures: a per-case timeout measures the machine, a wrong answer measures the processor. XQUF remains a documented gap.
- [x] `oxixml-xslt` — XSLT 1.0 complete (template rules, apply/call, keys, number, sort, output method) then 2.0/3.0 (grouping, regex instrs, functions, initial-template, xsl:context-item, xsl:map, JSON/adaptive output, `fn:transform`, `fn:current-output-uri`; streaming out of scope this cycle). Gate: xslt30-test over the **whole 14601-case catalogue** — 7380/7451 adjudicated passed, 71 failed, 7150 skipped (99.0% of adjudicated cases). All 71 failures are in the expected-failure ledger, which each run compares in both directions; 24 of them are this workspace's own backlog and are listed under "Roadmap" below. The crate's own `tests/conformance.rs` additionally guards a per-test-set floor for each area the work has concentrated on, so a regression cannot hide behind the total.

## Phase 6 — Security & formatting  ✅

- [x] `oxixml-c14n` — Canonical XML 1.0 + 1.1 + Exclusive 1.0 (+ 2.0 parse), from DOM and from streaming events; InclusiveNamespaces PrefixList. Gate: xml-c14n2 30/30, dsig-interop SignedInfo 45/45.
- [x] `oxixml-dsig` — XMLDSig Core: Reference/Transforms (enveloped, c14n, base64, XPath filter), digest via support::hash, HMAC/RSA PKCS#1 v1.5/RSASSA-PSS/DSA/ECDSA sign+verify via support::bigint, SignedInfo canonicalization; KeyInfo model; X.509 parsing + RFC 5280 §6.1 certification-path validation. Gaps: XSLT transform, EC curves beyond P-256/P-384, certificate revocation (CRL/OCSP) and policy/name-constraint checks. Gate: W3C interop 45 docs incl. forged/tampered negative sweeps.
- [x] `oxixml-enc` — XMLEnc structure model + AES-128/256-CBC/GCM (pure, safe) encrypt/decrypt, RSA-OAEP + PKCS#1 v1.5 key transport + RSA key generation, key wrap (AES-KW), ECDH-ES/DH key agreement with ConcatKDF derivation. Gaps: Triple DES + PBKDF2 (disallowed/deferred by policy), curves beyond P-256/P-384, building a `dh`/`dh-es` AgreementMethod by hand.
- [x] `oxixml-fo` — XSL-FO 1.1 object/property model, FO tree building + property resolution (inheritance, shorthands), simple area-model line-breaking primitives; **rendering stays in `fop`**.
  - [x] Refinement for FOP: ranges of values, percentages of baselines, opt-in extensions, sharing of initial and
    inherited values (0.1.4).
  - [x] `from-nearest-specified-value(line-height.optimum)` with the font size of that ancestor, change bars
    without relative lengths and with a length for `medium`, regions without border and padding, property
    value functions in the parts of `border` and `background` (0.2.0).

## Phase 7 — Umbrella, CLI, testsuite harness

- [x] `oxixml` facade — all 42 re-exportable crates as features (43 with `svg` since 0.1.1; 8-family table), feature-edge audit against real API leakage, `full`, docs.rs all-features metadata, 9 runnable feature-gated doctests (the `svg` example added alongside the `svg` feature).
- [x] `oxixml-cli` — subcommands: fmt/lint/validate (xsd/rng/rnc/schematron/dtd)/transform (xslt)/query (xpath+xquery)/canon (c14n/rdf-canon)/convert (RDF + SPARQL-results format conversion)/hdt/sparql/svg (SVG-aware lint/stats/re-serialize, since 0.1.1), `--catalog`/`--xinclude` support, 180 tests incl. per-subcommand integration harness over `run_status`.
- [x] `oxixml-testsuite` — manifest runners: xmlconf, XSTS (1.0+1.1), QT3 (xpath+xquery drivers), XSLT3, RELAX NG, Schematron, c14n, xmldsig, rdf-tests, rdf-canon, JSON-LD, SPARQL, RDFa (654/654 verified against rdfa-website checkout); env-var discovery; per-suite reports + `oxixml-conformance-report` bin.

## Phase 8 — Release engineering (0.1.0 readiness)

- [x] Per-crate Cargo.toml: description/keywords/categories/readme + `[package.metadata.docs.rs] all-features = true` (all 44 publishable crates).
- [x] Per-crate README.md (what/why/example/conformance) referenced by `readme =` (Apache-2.0-only license lines, matching workspace SPDX).
- [x] `cargo doc --workspace` with `RUSTDOCFLAGS="-D warnings"` clean (both default and --all-features); examples in crate roots.
- [x] `cargo deny check` (bans + licenses + advisories + sources) clean.
- [x] `cargo publish --dry-run` per crate in topological order → RELEASING.md (8-tier Kahn order; tier-1 leaves package cleanly, rest blocked only by expected unpublished-sibling errors).
- [x] CHANGELOG.md (workspace-level).
- [x] tokei/cocomo status snapshot for docs, taken at the 0.1.0 tag: 918 Rust files, 296,319 LoC
  Rust (297,939 total SLoC); COCOMO estimate ~$10.7M / 33.9 months / 28.1 people.
  (At 0.1.1: 1,114 Rust files, 396,372 LoC Rust, 398,021 total SLoC; ~$14.5M / 38.0 months /
  33.9 people.) (At 0.1.2: 1,114 Rust files, 396,895 LoC Rust, 398,544 total SLoC; ~$14.5M /
  38.0 months / 33.9 people.) (At 0.1.3: 1,201 Rust files, 436,333 LoC Rust, 438,026 total SLoC;
  ~$16.0M / 39.5 months / 36.1 people.) (At 0.1.4: 1,288 Rust files, 458,457 LoC Rust, 460,162 total SLoC;
  ~$16.9M / 40.3 months / 37.3 people.) (At 0.2.0: 1,309 Rust files, 466,511 LoC Rust, 468,217 total SLoC;
  ~$17.2M / 40.5 months / 37.7 people.) (At 0.2.1: 1,327 Rust files, 476,103 LoC Rust, 478,335 total SLoC;
  ~$17.6M / 40.9 months / 38.2 people.)
- [x] Final stub sweep: no `todo!`/`unimplemented!`/empty pub fns anywhere (4 quick-xml-heritage FIXME comments in oxixml-xml tracked separately).
- [x] LICENSE copied into each of the 44 publishable crate dirs (verified packaged via `cargo package --list`). The crates.io `oxixml` 0.0.1 placeholder is superseded by the 0.1.0 release version.
- [x] Version bump to **0.1.0** (2026-07-29): `[workspace.package] version` + all 44 `[workspace.dependencies]` entries, README install snippets, facade/compat doc snippets, RELEASING.md baseline, CHANGELOG heading, Cargo.lock.
- [x] Release (2026-07-29): branch policy switch to `master` + release commit "Availability of 0.1.0"
  + tag `v0.1.0` + GitHub Release; all 44 publishable crates live on crates.io. Development
  continues on branch `0.1.1`.

## Phase 9 — Ecosystem migration (post-release, separate effort)

- [ ] XML consumers → oxixml-xml/compat: trivial (~11) → serde (rs3gw, legalis, oxirs-samm, oxigeo-metadata, oximedia-qc) → oxirs-core (async+NsReader+Decoder). Drop dead decls (crewland, oxigeo-qc).
- [ ] RDF consumers → oxixml-*: oxirs-core (preserve `oxiri::{Iri,IriParseError}` re-export shape), oxiephemeris, tensorlogic-oxirs-bridge.
- [ ] Ecosystem-wide `cargo deny check bans` + dependency replacement-table row (maintainer).

## Phase 10 — SVG (0.1.1)  ✅

- [x] `oxixml-svg` — typed SVG 1.1/2.0 document model over `oxixml-dom` (`SvgDocument`/`SvgElement`), reference resolution with cycle detection, CSS cascade with a documented selector subset.
- [x] Complete microsyntax layer: path data with spec error-recovery, transform lists, lengths/angles, colors (149 named), paint, viewBox/preserveAspectRatio, points, SMIL clock/timing, style declarations.
- [x] Vocabulary catalogs: 88 elements, 399 attributes, content models.
- [x] Geometry engine: bezier/arc math per SVG Appendix F, exact bounding boxes, path length/point-at-length, viewBox transforms.
- [x] `SvgBuilder` programmatic writer with correct escaping + `PathBuilder`.
- [x] SVG-aware linter (18 diagnostic codes).
- [x] `oxixml-cli` `svg` subcommand; facade `svg` feature.
- [x] Gate: W3C SVG 1.1 corpus parse/roundtrip harness green (numbers recorded in `trees/oxixml-svg/README.md`); full workspace gates green.

## Phase 11 — `oxrdf`/`oxttl` API parity (0.1.2)  ✅

- [x] `oxixml-model` — borrowed iteration: `Graph`/`Dataset` iterators and the
  `triples_for_*`/`objects_for_*`/`predicates_for_*`/`subjects_for_*` pattern queries yield
  `TripleRef`/`QuadRef`/`TermRef`/`NamedNodeRef`/`NamedOrBlankNodeRef` borrows instead of owned
  terms; the interning layer decodes by borrowing its string table, so iteration allocates
  nothing.
- [x] `oxixml-model` — borrowed mutators: `Graph::insert`, `Dataset::insert`,
  `GraphViewMut::insert` take `impl Into<TripleRef<'a>>`/`impl Into<QuadRef<'a>>`;
  `Dataset::graph_mut` takes `impl Into<GraphNameRef<'_>>`; `FromIterator`/`Extend` split into
  owned and borrowed pairs.
- [x] `oxixml-model` — `vocab::{rdf, rdfs, xsd, geosparql}` constants are `NamedNodeRef<'static>`
  (`Copy`); `Literal::datatype` returns `NamedNodeRef<'_>`; `&str` constructors (`NamedNode::new`,
  `BlankNode::new`, `Variable::new`, the `Literal` constructors) accept any lifetime via a new
  `IntoOxString` trait; `canonicalize_blank_nodes` returns `HashMap<BlankNodeRef<'_>, BlankNode>`.
  Checked against `oxrdf` 0.3.3, `oxttl` 0.2.3, `oxrdfxml` 0.2.3, `oxjsonld` 0.2.5, `oxrdfio`
  0.2.5 and `spargebra` 0.4.6; three intentional deviations from `oxrdf` are now stated in the
  crate's own documentation.
- [x] `oxixml-turtle`, `oxixml-rdfxml`, `oxixml-jsonld`, `oxixml-trix`, `oxixml-io` — every
  `serialize_triple`/`serialize_quad` takes `impl Into<TripleRef<'a>>`/`impl Into<QuadRef<'a>>`;
  existing `&owned` call sites keep compiling unchanged.
- [x] Builder options take `impl Into<String>`: `with_prefix`/`with_base_iri` on
  `TurtleParser`/`-Serializer`, `TriGParser`/`-Serializer`, `N3Parser`, `RdfXmlParser`/
  `-Serializer`, `JsonLdParser`, and `oxixml-io`'s `RdfParser`/`RdfSerializer`;
  `RdfParser::with_document_loader`'s closure bound tightened to `Send + Sync + UnwindSafe +
  RefUnwindSafe + 'static` to match `oxrdfio`.
- [x] `oxixml-jsonld` — `ReaderJsonLdParser`, `SliceJsonLdParser` and
  `TokioAsyncReaderJsonLdParser` are `Send` (document loader boxed as
  `Box<dyn DocumentLoader + Send>`).
- [x] Fixed: `JsonLdSerializer::with_prefix`/`with_base_iri` were validated and silently ignored;
  they now emit `@context`/`@base` matching `oxjsonld`'s document shape. Fixed: `oxixml-turtle`'s
  `N3Term: From<NamedNodeRef<'_>>` import now compiles in the default feature configuration
  (previously gated under `rdf-12` while the impl itself was unconditional).

---

## Roadmap — the published gap list

Every item below is a *measured* gap rather than an estimate: it is either an entry in the
expected-failure ledger the conformance runners enforce, or a skip label those runners emit with a
count. Closing a *ledgered* one requires removing its entry in the same change, or the run fails
with `N ledger entr(y/ies) name a case that no longer fails` — that is the intended cost of a table
that can be trusted.

### R1 — the XSLT 3.0 compile-time construct backlog (703 skipped cases)

`not-implemented:compile` is the largest single lever in the catalogue. The tally below is the
engine's own `GAP` line beside each skip — 704 of them, one per stylesheet the compiler declined —
so the backlog is countable rather than anecdotal. 703 of the 704 are skipped under
`not-implemented:compile`; the extra one (`result-document-1406`) reaches its gap at run time and
is skipped under `not-implemented:transform`.

| cases | construct |
|---:|---|
| 432 | `xsl:package` |
| 90 | `xsl:merge` |
| 59 | `xsl:source-document` |
| 53 | `xsl:accumulator` |
| 30 | `xsl:use-package` |
| 23 | `xsl:fork` |
| 10 | `xsl:evaluate` |
| 7 | the `parameter-document` serialization parameter |

- [ ] `xsl:package` / `xsl:use-package` — 462 of the 704, plus five ledgered failures
  (`package-100`, `package-101`, `transform-005`, `transform-006`, `transform-007`).
- [ ] `xsl:merge` (90) · `xsl:source-document` (59) · `xsl:accumulator` (53) · `xsl:fork` (23) —
  the streaming-adjacent declarations, which also unblock part of the 2899 `dependency:streaming`
  cases the catalogue itself gates on.
- [ ] `xsl:evaluate` (10) and the `parameter-document` serialization parameter (7).

### R2 — the named engine gaps, by what closes them

24 of them in the run of 28 December 2026 (xslt30-test of 10 June 2026).

| what it needs | ids |
|---|---|
| `xsl:package` / `xsl:use-package` (R1) | `package-100`, `package-101`, `transform-005`, `transform-006`, `transform-007` |
| a scope-aware rewrite of the compiler's attribute-permission table (which decides 465 passing `error` cases) | `namespace-2633`, `shadow-008`, `static-025`, `static-026` |
| the compile-time construct backlog itself, which these two cases *measure* | `catalog-006`, `catalog-006b` |
| the code for a default value that does not match its declared type | `static-013` |
| one rule each, the mechanism recorded in the ledger entry | `accessor-008`, `accessor-026`, `higher-order-functions-066`, `initial-function-905`, `json-to-xml-typed-010`, `merge-085`, `namespace-6202`, `snapshot-0102a`, `snapshot-0103`, `snapshot-0103a`, `transform-004`, `use-when-0134` |

### R3 — `cost:unicode-90`: 1460 declined cases, and the decline needs re-measuring

1460 cases (10% of the catalogue) are skipped under `cost:unicode-90`. The label is deliberately
**not** spelled `dependency:`: the catalogue declares nothing that puts these cases out of this
processor's audience, the processor answers them, and the driver declined to spend the time on a
whole-catalogue run. Naming the set lifts the decline with no code change —
`OXIXML_XSLT30_SETS=unicode-90` — and the one-line reversal is `costly_set` in
`testsuite/oxixml-testsuite/src/xslt30/mod.rs`.

- [x] Re-measured 2026-08-06, after the 156× per-call reduction, on an otherwise idle machine:
  21 cases adjudicated in ~12 minutes (~34 s per case), extrapolating to roughly **13 hours** for
  the set — the per-call fix did not move this cost, which sits inside single `fn:matches` calls
  over the 121 MB of `docs/unicode-*.xml` fixtures, exactly as predicted when the decline was
  first taken. **The decline now rests on a current measurement and the label stays.** The
  extrapolation is if anything friendly: 1444 of the 1460 cases run the per-class generator
  stylesheet, and the one of those the probe reached spent its full 30-second budget without
  finishing.
- [ ] If the set is ever admitted, investigate the probe's failure sample first: of the 21
  adjudicated, 8 passed and 13 failed, and eight of the failures are large count mismatches
  (`expected /count = 63084, got 1111262`-shaped) that look like a defect in what those cases
  measure rather than Unicode-version drift; four more are `false true` comparisons in the
  C-class, and one is the 30-second timeout above. The raw trace is reproducible with
  `OXIXML_XSLT30_SETS=unicode-90`.

### R4 — XML 1.1 and whitespace-only text nodes  ✅

- [x] `id-016`: text on the two sides of a comment in the body of a template is one text node
  (XSLT 3.0 §4.3); the white space was missing from the stylesheet, not from the source document.
- [x] `xml-version-021`: passes since the last of two equal space declarations counts (§4.4.2).
- [x] `xml-version-041`: a document that declares XML 1.1 may undeclare a prefix, so the case reaches
  the attribute it is about.

### R5 — what follows a parameter entity that was not read (`oxixml-infoset`)

- [ ] After a parameter entity that was not read, `oxixml-infoset` still processes the entity and
  attribute-list declarations that follow, where XML 1.0 §5.1 says not to (unless
  `standalone="yes"`). Following the rule makes documents that load today fail, so it needs a
  decision.

### R6 — ledger entries that must **not** be "fixed"

Recorded here so that nobody closes them by accident. Every one carries the same reasoning in the
runner's own documentation, beside the entry:

- `regex-classes-111` (`IsPrivateUse`) is a **conflict between two W3C suites**, not Unicode drift:
  the XSLT 3.0 reference results require the block to be the union of U+E000–U+F8FF,
  U+F0000–U+FFFFD and U+100000–U+10FFFD, while the XML Schema suite carries four cases asserting
  the opposite for the same escape — all four of which pass today. Extending the block closes one
  case and breaks four.
- `base-uri-052` needs an `xml:base` already present on an included document's root to survive
  XInclude processing. XInclude 1.0 §4.5.5 replaces it, which is what this workspace does, and the
  catalogue's own inline comment beside the assertion says the specification requires the
  replacement "but Xerces doesn't appear to do this".
- XML Schema `Attribute_w3c/attP031` — satisfying its 1.0 instance expectation needs a rule under
  which a `fixed` value constraint makes a `use="prohibited"` attribute use non-prohibiting. XSD
  1.0 maps `use` to `{required}` only, and the same catalogue pins the opposite three times over
  (`attF001`, `attJ002`, `attJ003`), all of which this engine passes.
- XML Schema `introspection` (graded once per pass) is a retrieval wall, not engine work:
  `common/xsts.xsd` imports XLink from an absolute `http:` URI. Measured with a stand-in XLink
  schema in place, `xsts.xsd` assembles and all 91 instance documents the group names validate.
  Do not fix it by relaxing resolution.

The XML Schema residue has **no engine gaps at all** — 65 suite defects and 2 retrieval
dependencies across its 67 slots. Four of those ids were once classed as engine gaps, were
investigated against the suite sources and the running engine, and were reclassified with no code
change.

### R7 — defects and limits recorded while preparing 0.1.3

Measured or observed while 0.1.3 was prepared and not closed in it. Each item says whether 0.1.2
already behaved this way or whether it is the known cost of a 0.1.3 change.

**`oxixml-xslt`**

- [ ] A stylesheet parameter that is mandatory only by its type raises `XTDE0050` when it is static and
  `XTDE0700` when it is not. XSLT 3.0 §2.3.2 has `XTDE0050` for both; `static-012` and `error-0610d` of
  the suite expect `XTDE0700` for both. To be settled one way: `XTDE0050` for both, tried in commit 2e95b43
  and taken back, fails `error-0610d`, which passes now and would have to go into the ledger.
- [ ] A part of a later stylesheet that says `version="1.0"` is compiled as XPath 1.0, whose grammar has
  no `()` or `instance of`; XSLT 3.0 §3.9.1 asks for the XPath 1.0 compatibility mode of XPath 3.1 there,
  which keeps them. A whole stylesheet of `version="1.0"` is in the same position when it is read as one
  of XSLT 3.0. Of the 121 suite cases behind `dependency:backwards_compatibility`, which the run skips,
  72 pass when they are let through and 8 fail; `backwards-023` and `math-3317` passed before XPath 1.0
  had its own grammar here, and are errors since, `backwards-045`, `-046` and `xpath-compat-0102` too. The
  other failures: `backwards-019`, `-032`, `docbook-001`, `-002`, `system-property-019`.
- [ ] `xsl:package` is rejected up front. Present in 0.1.2.
- [x] `parse-xml()` read files without asking the resolver of the host, `fn:transform` did not ask its
  `resolve_uri`, and strings and sequences outside of trees had no limit (0.2.0).
- [ ] The limit on values counts by estimate. While `upper-case`, `replace`, `analyze-string`, `map:find` or
  JSON serialization works, up to about four times the limit were measured (83 MB with a limit of 20 MB).
- [ ] Work that a limit on memory allows and that takes long; a deadline ends it, except while a stylesheet is
  compiled, which has none: `contains()` under a UCA collation in megabytes of text (over 60 s), a constructed
  element with 3,000 namespaces and 5,000 children (34 s). Present before 0.2.0.
- [ ] `xsl:for-each-group` with `group-by` compares a key with every group there is: 1,000 items with 1,000
  keys each take some 20 s in a debug build. A deadline ends it. Present before 0.2.0.
- [x] A sequence constructor that binds n local variables and refers to each of them took time in
  proportion to n³ or so, 45 s at 3,000. An expression binds only the variables it names (0.14 s at 3,000,
  0.94 s at 10,000 with as many `xsl:value-of`).
- [x] `(/list/item | x)[position() = 1]` was evaluated from every node where `x` selects something, reading
  `/list/item` each time; `position() = E` is decided as `[E]` for a number written as a literal and `last()`.
- [ ] The same alternative with another predicate that counts positions, `[position() < 3]` or `[last() - 1]`,
  still is; the predicate would have to be evaluated for every node of the union each time as it stands.
- [ ] A predicated parenthesized step after `/` takes two levels of the XPath nesting ceiling, so 30
  of them nest where 60 do as first steps (63 in 0.1.2), and the equivalent expression grows with
  the square of that depth, to some 10,000 characters at the ceiling. Both follow from §5.5.3: the
  step counts a parentless node apart from the nodes below it, and the union of the two needs
  parentheses of its own within a path. Only a higher ceiling (`MAX_NESTING_DEPTH`) would change
  it, and that guards the native stack.
- [ ] The crate's own W3C XSLT 3.0 driver (`tests/conformance.rs`) evaluates `assert` without a context
  item, so `/out = 'x'` is skipped; the catalogue means the result document, as `oxixml-testsuite`
  has it. Supplying it decides more cases and moves the driver's floors, which takes the suite.
- [x] About 50 linked spec citations in `oxixml-fn` named one section and linked to another. They agree now, as
  does every other link with a section number in the workspace, compared with the documents of 29 December 2026.
- [ ] A numeric predicate is compared with the position as an `xs:double`, so `b[1.00000000000000001]` is
  `b[1]`; XPath 3.1 §3.3.3 compares the `xs:decimal`, which equals no position. The same in `oxixml-xpath`,
  `oxixml-xquery` and patterns; `position() = 1.00000000000000001` is exact. Present before 0.2.0.

**`oxixml-xquery`**

- [ ] Compiling a query recurses along its nesting: in a debug build some 30 nested enclosed
  expressions use up 2 MiB of stack and abort, unless the host declares the stack around
  `XQuery::compile`. Assuming 2 MiB without being told would refuse what compiles on a larger
  thread. Release builds have room for the most levels that are allowed.

**`oxixml-testsuite`**

- [ ] `catalog-003` and `catalog-007` run close to the 30-second per-case budget and time out
  under heavy machine load, failing the XSLT 3.0 gate; alone they pass. Present in 0.1.2. Intended
  as it stands (`xslt30::ledger`), and `OXIXML_QT3_CASE_BUDGET_SECS` raises the budget; what is left
  is to profile the two cases, which needs the suite.

**`oxixml-schematron`**

- [ ] Open question: whether to isolate an error to the alternative that raises it. Raised by the
  0.1.3 rule-context compilation.
- [ ] Open question: how `(document-node() | a)/b` should compile. Raised by the 0.1.3
  rule-context compilation.

**`oxixml-xml`**

- [ ] Deserializer: a heavy type overflows a 2 MiB debug stack below the default limit of 128
  (63 levels of a 40-field struct). Overflow present in 0.1.2; the limit is new in 0.1.3. The
  frames are those of the `Deserialize` implementation of the type, which the deserializer cannot
  move to the heap; `Deserializer::max_depth` is documented for it. A lower default is the owner's
  to choose.
- [ ] Deserializer: counting nesting levels costs about 11 % on small items (80,000 items: 785 M
  → 871 M instructions). Known cost of the 0.1.3 depth limit. By time it is about 2 % (80,000
  items: 50.1 → 51.1 ms with it, 0.1.4).
- [ ] `decode_namespace` costs +0.6–1.0 % per prefixed attribute in a single-codegen-unit build
  (none in the standard build). Known cost of a 0.1.3 change: one test for values bound as UTF-8.

**`oxixml-infoset`**

- [ ] Namespace nodes cost elements × in-scope bindings; declared attribute defaults amplify a
  document through them (20,000 `<e/>` with 100 declared bindings, 82 KB: 2 M nodes, 930 MB).
  Present in 0.1.2. Needs namespace nodes that are not materialized, or a limit for the owner to
  choose; charging the defaults against the entity budget would refuse ordinary DITA documents.
  Nested relative `xml:base` attributes cost likewise, as each node holds its base URI: 9,000 levels
  of 10 characters, 270 KB, take 1.9 GB. For the texts that `parse-xml()` and `json-to-xml()` get, the
  limit of 0.2.0 on the values of an evaluation covers both; documents of the host are still without one.

**`oxixml-html`**

- [x] An attribute name rewritten to fit XML could meet another of the same tag, and the later one was
  dropped: `<p a<=1 a_=2>` kept `a<="1"` only.

**`oxixml-dtd`**

- [ ] An undeclared parameter entity in the external subset is fatal, though XML 1.0 §4.1 makes it a
  violated validity constraint there as well; a test asks for the fatal error. The owner decides.
- [x] A reference in an attribute value cost 46 ns in the well-formedness check; now 23 ns, an entity that
  refers to others is followed once, and a billion laughs in a value is refused in 10 µs instead of 650.
- [ ] The counted guards hold only while code uses the counting wrappers (a scan over the raw
  field passes). Limit of a 0.1.3 addition: that a new scan goes through the wrappers is a matter
  of review.

**`oxixml-cli`**

- [x] `validate --schematron` had no document resolver and did not print `Compiled::warnings`.
- [ ] `parse-xml()` in `transform` and `query` gets no external entities: the resolvers of the program do
  not implement `external_entity`. An option for it is to be chosen.
- [ ] `sch:include` and `sch:extends/@href` are errors in `validate --schematron`: `IncludeResolver` of
  `oxixml-schematron` is not told which file a relative `href` is in, which takes a change of that trait.
- [x] `validate --dtd` read external entities as UTF-8 or marked UTF-16 only: `FilesystemResolver` of
  `oxixml-dtd` ignored the encoding a text declaration names.

**`oxixml-rdfxml`**

- [x] A reference to an entity whose replacement text holds markup was refused, not read.
- [x] An XML literal left out the comments and processing instructions in it.
- [ ] An XML literal declares every namespace in scope on its outermost elements. That is the text of RDF/XML
  1.1 §7.2.17 and of the 1.2 Working Draft of 10 December 2026 §6.2.17, both not normative: `fn:serialize`,
  which keeps the namespace nodes. Exclusive canonical XML, which declares only what is used, is there
  in a comment of the HTML source alone ("old algorithm"). The W3C tests followed `fn:serialize` from June
  2025 to 23 July 2026 and expect the exclusive form since: `xml-canon-test001` and `-test002`, and with
  `rdf-12` `rdf12-xml-an-13` and `-an-14`, fail with the current rdf-tests. w3c/rdf-xml#97 is open on it.
  Which one to follow is a decision for the owner. Present in 0.1.2.
- [x] The RDF 1.2 suite ran without RDF 1.2 in its N-Triples parser when the crate was tested alone (5 of 31
  instead of 29); `rdf-12` turns the feature of `oxixml-turtle`, a dev-dependency, on as well.
- [ ] The serializer writes any blank node label as `rdf:nodeID`; one that is not an `NCName`, as
  `_:0` of N-Triples, is rejected by the parser. Present in 0.1.2.
- [ ] A document with more than 10,000 references to entities is refused unless the parser is `lenient`, as
  since 0.1.3; large ontologies write `&xsd;string` more often than that. `RdfXmlParser` has no option
  for the limits of the reader; whether to raise or to expose them is for the owner to decide.
- [x] A reference written out as text in a namespace name, `?a&amp;b;c`, was replaced a second time when the
  document declares an entity of that name; `NamespaceResolver::is_as_written` tells the two apart now.

**`oxixml-html`**

- [x] `<?name data>` was a comment; the HTML standard has it as a processing instruction since 25 June 2026
  (28 tokenizer tests of September 2026). It is now the default of `with_processing_instructions`.
- [x] The tree construction tests have moved to web-platform-tests (`html/syntax/parsing/resources`); the
  driver found 23 blocks of the encoding tests instead. It looks for `wpt/` beside `html5lib-tests/` now, or
  takes either from `OXIXML_HTML5LIB_TESTS_DIR`, and reports a suite that is not there.
- [x] Six blocks of `template.dat` that are newer than the move: `form` in the contents of a `template` as the
  context of a fragment and in a table, and `frameset` after a `template` in the head.

**`oxixml-sparql-syntax`** (four cases of the rdf-tests of 21 December 2026, all newer than 0.1.3)

- [x] `syn-group-by-values-scope-01` and `-02`: a query with `GROUP BY` and a trailing `VALUES` was written
  with the group in a nested `SELECT`, and reading that gave another algebra.
- [ ] The same is so, with the same meaning, for `HAVING`, for an aggregate inside an expression or in
  `ORDER BY`, and for `GROUP BY` in `ASK`, `CONSTRUCT` and `DESCRIBE`. No case of the suites has it.
- [x] `codepoint-esc-01-bad` and `-03-bad`: SPARQL 1.2 (Working Draft of 22 December 2026, §19.2) no longer
  allows a codepoint escape outside of IRIs and strings, and this parser no longer reads one there.

**`oxixml-sparql-results`**

- [ ] The well-formedness checks of the reader about double the time for ordinary results in XML (0.55 →
  1.0 µs for each result with one IRI), and a namespace declaration still costs 12 times 0.1.2. Known
  cost of a 0.1.4 change; the gain has to come from the checks in `oxixml-xml`.

**`oxixml-trix`**

- [ ] RDF 1.1 syntax only. TriX predates RDF 1.2 and no published draft gives it a triple term or a
  base direction, so the serializer refuses both. A syntax of our own is a decision for the owner.

### R8 — valid SVG that the linter of `oxixml-svg` still reports

Counted on the 525 files of the W3C SVG 1.1 (Second Edition) test suite, without the findings about deprecated names:
13,731 with 0.2.0, 3,220 after the first round of 0.2.1, 83 now. Each of the 83 was looked at: 70 are mistakes in
the files, 12 are properties where they have no effect (the first open point below), and one is a reference whose
target a script makes (`struct-use-14-f`).

- [x] `unknown-attribute` (2,399, now 5): `AttrId` has 399 names, compared by machine with the attribute indexes of
  SVG 1.1 and SVG 2. The event attributes are a closed list.
- [x] `content-model-violation` (563, now 3): `font-face` and its like; the tables are the union of both versions.
- [x] `begin` and `end` with white space around the sign (119, now 0), in `parse_timing_list`.
- [x] The system colors of CSS 2 and CSS Color 4, and the color functions of CSS.
- [x] The keywords of `font-size`, `refX` and `refY`, `calc()` and the other math functions, `var()`.
- [x] `translate(50 50)rotate(45)` (9, now 0), in `TransformList::parse`.
- [x] `stop-color`, `stop-opacity` and the other properties that are not inherited, on what can hold their users.
- [x] `a` inside `text` (7 and 1, now 0).
- [x] `additive` and `accumulate` on `animateColor`.
- [x] The marker properties on every shape.
- [x] `dominant-baseline` is inherited, in `PropertyId::inherited` and in the cascade.
- [x] A reference to an id in foreign content was a `dangling-reference` (1, now 0; `text-tref-02-b`).

Found on the way, and open. 0.2.0 has all of it, except that the linter knows more than the typed model now (the
fourth and the fifth point):

- [ ] `attribute-not-applicable` for a property that has no effect, such as `stop-color` on a `rect` or
  `image-rendering` on a `path`. SVG 2 (§6.6) allows most presentation attributes on every element, so this is
  advice, not a mistake, but `--deny-warnings` refuses the file. `Severity::Info` would tell the two apart.
- [ ] `href-duplicated` is a warning, although SVG 2 (§16.1.6) lets a program write `xlink:href` next to `href` for
  old readers. It should be one only if the two differ.
- [ ] The values of 190 attributes are not read, the 124 event attributes not counted. For some of them any text will
  do, but `stroke-linecap="rund"` gives no finding, nor does a wrong number in `kernelMatrix`, `rotate`, `keyTimes`
  or `units-per-em`.
- [ ] The typed values cannot hold what the linter accepts: system colors, the color functions of CSS Color 4 and 5,
  `calc()`, the keywords of `font-size`, `refX` and `refY`, `var()`. `Color`, `Paint` and `Length` are exhaustive, so
  this needs 0.3.0.
- [ ] `IdIndex`, `SvgElement::id` and `local_reference` know `id` and the bare fragment alone. The linter resolves
  `xml:id`, `#xpointer(id(a))` and `#%61` as well (`follow` in `lint/rules/refs.rs`). Of two elements with one id
  `IdIndex` takes the first, foreign or not, and calls the other a duplicate; the linter takes the one of SVG.
- [ ] `PropertyId::D` is listed as inherited; SVG 2 (§9.3.2) has "Inherited: no".
- [ ] Wrong values that pass: `width="auto"` on `pattern`, `mask` and `filter`, `transform="translate(1),"`, `x="1."`,
  `rotate(5)` without a unit in `style`, `begin=",a.end"`, where the id is `,a`, `begin="1.s"`, which is read as the
  event `s` of the element `1`, and clock values with a part of one digit or above 59 (`1:2:3`, `00:60`).
- [ ] CSS that is not read, so that valid values are reported: escapes (`\72 ed`), `attr()`, `if()`, and
  `width="min-content"`. `Declaration::name` writes `--Foo` in lower case, but custom properties are case-sensitive.
- [ ] Names that stay an `unknown-attribute`: `focusable` (SVG Tiny 1.2, in many icon sets), `nonce` (HTML, for a
  content security policy), the RDFa attributes of SVG Tiny 1.2 (`resource`, `content`), and those of the draft
  elements (`hatch`, mesh gradients).
- [ ] A `switch` takes every child that a `g` takes, but for `font-face`; its list in SVG 1.1 (§5.8.2) is shorter.

### R9 — the command `oxixml`, found while writing its recipes

- [x] `canon` leaves out attributes that the DTD of the document gives a default: `<!ATTLIST a b CDATA "x">` and
  `<a/>` have to become `<a b="x"></a>` (Canonical XML 1.0 §1.1; `xmllint --c14n` does so, and `query` sees the
  attribute). `oxixml-c14n` leaves this to its caller, as its documentation says, and the command did not do it.
  Tokenized attribute types were not normalized either. `xmlconf/output` of the test suite compares it now.
- [x] `svg` ends with 0 when it has warnings only, and a misspelled attribute or an invalid value is a warning. A
  hook or a program that has to refuse such a file has the option `--deny-warnings` now. It still refuses a valid
  file with a property that has no effect or with `xlink:href` next to `href` (R8), and one with an element that
  SVG 2 has dropped, such as `font-face`.
- [ ] `lint` accepts three documents that Namespaces in XML 1.0 (§3) forbids, `NE13a.xml`, `NE13b.xml` and
  `NE13c.xml` in `eduni/namespaces/errata-1e` of the W3C XML Conformance Test Suite:
  `http://www.w3.org/XML/1998/namespace` or `http://www.w3.org/2000/xmlns/` declared as the default namespace, and
  an element with the prefix `xmlns`. `oxixml-dom` (`fmt`, `canon`) accepts the first, and `query` the third.
  `xmlconf/wellformed` skips them, since it leaves out the cases of errata.

### R10 — XSLT, found while the default of `indent` was repaired (#9)

- [x] `oxixml transform` dropped the documents that `xsl:result-document` writes to an `href`, and ended with 0
  without a word. `--result-documents` names the directory that they are written below, and without it a warning
  names each. The command wrote every result in UTF-8, too, whatever encoding its XML declaration named.
- [ ] `build-tree="no"` with `html` or `xhtml` goes through the serializer of `fn:serialize`
  (`oxixml-fn/src/xmlio/serialize/xml`), which with `indent="yes"` breaks lines next to inline elements. It should
  take the rules of `oxixml-xslt/src/serialize/layout.rs`.
- [ ] `fn:transform` takes only `indent` from `serialization-params`, and ignores the others.
- [ ] `--result-documents` takes the names of devices on Windows (`NUL`, `CON`, `COM1`) for names of files.
- [ ] `--result-documents` makes the directory before the transformation starts, so an empty one is left when that
  fails.

---
*Documented scope gaps (feature-gated or deferred, stated in crate docs):* XSLT 3.0 streaming ·
XSD 1.1 full assertion coverage · XMLDSig XSLT transform + certificate-revocation checking
(CRL/OCSP) · XMLEnc Triple DES/PBKDF2 (policy-excluded) + dh/dh-es AgreementMethod construction ·
HDT write optimization · RDFa full suite.
