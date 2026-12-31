# OxiXML

**The Pure-Rust foundation for all XML and RDF processing in the COOLJAPAN ecosystem.**

OxiXML is a single, foundation-pure workspace that natively implements the capabilities of
Apache **Xerces** + **Xalan** + **FOP**, **Saxon**, and **Oxigraph** — from a byte-level XML
scanner up through XSLT 3.0 / XQuery / XSD 1.1 / RELAX NG / Schematron / XMLDSig / XSL-FO, and the
complete RDF 1.2 / Turtle / RDF-XML / JSON-LD / RDFa / canonicalization / SPARQL-results stack.

- **Pure Rust, 0 external crates in default features.** Optional features only (`serialize`,
  `async-tokio`, `encoding`, `simd`, `crypto`). Depends on nothing else in the ecosystem, so any
  project can rely on it with no dependency cycles.
- **Drop-in migration.** `oxixml-xml` mirrors the `quick-xml` 0.41 API (`oxixml-quickxml-compat`
  re-exports it under `quick_xml::*`); `oxixml-model` is oxrdf-shaped.
- **Conformance-driven.** Every parser, validator, and engine is gated on its W3C test suite.

> **Status:** **0.2.2** (in development; 0.2.1 released 2026-12-31) — every
> implementation phase complete (XML core, trees/validation, query/transform,
> security/formatting, RDF/SPARQL, SVG); migrating the rest of the ecosystem onto OxiXML is a
> separate effort. 476,103 lines of Rust across 1,327 files in 46 crates; 11,202 tests and 983
> doc-tests passing with `--all-features` (8,473 and 902 with default features), 0 failures.
> 0.2.0 breaks compatibility with 0.1.4 deliberately: some calls now give the answer their
> specification requires, some inputs, stylesheets and schemas that were accepted are now
> rejected, and a few public types changed — [`CHANGELOG.md`](CHANGELOG.md) lists each change under
> Breaking, with what a program has to change. See [`TODO.md`](TODO.md) for
> phase-by-phase detail and the published gap list.

## Installation

```toml
[dependencies]
oxixml = "0.2.2"
```

The crates need Rust 1.88 or later.

Every crate in the table below is also published independently; `oxixml` is a facade that
re-exports them behind feature flags.

## Workspace layout

| Tier | Crates | Replaces / implements |
|---|---|---|
| Primitives | `oxixml-support` · `-unicode` · `-encoding` · `-text` · `-regex` | (internal foundation) |
| Atoms | `oxixml-iri` · `-langtag` · `-xsd` · `-qname` | oxiri · oxilangtag · oxsdatatypes |
| XML core | `oxixml-xml` · `-quickxml-compat` | **quick-xml 0.41** |
| Trees | `oxixml-dom` · `-sax` · `-infoset` · `-html` · `-svg` | Xerces DOM/SAX · XDM · HTML5 · SVG 1.1/2 |
| Validation | `oxixml-dtd` · `-schema` · `-relaxng` · `-schematron` · `-catalog` · `-xinclude` | Xerces XSD · Jing · Schematron |
| Query/transform | `oxixml-fn` · `-xpath` · `-xquery` · `-xslt` | Xalan / Saxon |
| Security/format | `oxixml-c14n` · `-dsig` · `-enc` · `-fo` | XMLDSig · XMLEnc · Apache FOP |
| RDF | `oxixml-model` · `-json` · `-turtle` · `-rdfxml` · `-jsonld` · `-rdfa` · `-trix` · `-hdt` · `-canon` · `-io` · `-vocab` | the Oxigraph RDF stack |
| SPARQL | `oxixml-sparql-results` · `-sparql-syntax` | sparesults · spargebra/sparopt |
| Top | `oxixml` (facade) · `oxixml-cli` · `oxixml-testsuite` | — |

Execution engines (SPARQL query execution, SHACL validation, FO→PDF rendering, OWL/RDFS reasoning)
stay in their host projects (`oxirs-arq`, `oxirs-shacl`, `fop`, `oxirs`) and depend on OxiXML for
parsing, the data model, and validation primitives.

## Command line

`brew install cool-japan/tap/oxixml` (macOS and Linux) or `cargo install oxixml-cli` installs `oxixml`, one program
with ten subcommands: `fmt`, `lint`, `validate`, `transform`, `query`, `canon`, `convert`, `hdt`, `sparql` and `svg`.
[`examples/oxixml-10way.sh`](examples/oxixml-10way.sh) uses all ten in one audit of one document, most of
them in parallel through named pipes. Without arguments it tests itself; with a document and schemas
(`oxixml-10way.sh doc.xml -s a.xsd -s rules.sch`) it audits those. From its report:

```text
xpath_3_1        : bundle|3|6
xml_c14n11_sha   : 16810c0a7b274ed87c1ee565... (with comments)
xml_excc14n_sha  : ddeb76fd052eb846d27ccc45... (without comments)
rdfc10_direct    : 78c5efc03ed660d372afdd1f...
rdfc10_via_hdt   : 78c5efc03ed660d372afdd1f...
rdfc10_proof     : MATCH (blank-node isomorphic)
```

The last line says that the RDF made from the document is still the same graph after Turtle, JSON-LD,
N-Triples and HDT. The [README of the command](tools/oxixml-cli/README.md#recipes) has shorter recipes: a diff
that sees changes of content and not of layout, the same for RDF graphs in different formats, a gate for a
commit hook, and XML for `jq`.

### End-to-End PDF Publishing With FOP Rust

Pair `oxixml` with **[FOP Rust](https://github.com/cool-japan/fop)** to run `XML → XInclude → RNC/Schematron →
XSLT → XSL-FO → PDF/A-2b & PDF/UA-1` alongside RDFC-1.0/HDT provenance and reverse SVG auditing, with two
pure Rust programs and without libxml2, a JVM or Node.js.

See [`examples/oxixml-fop-dag.sh`](https://github.com/cool-japan/fop/blob/master/examples/oxixml-fop-dag.sh) in
the FOP Rust repository for the 19-stage closed-loop audit script.

## Conformance

Every engine is gated on its W3C test suite. The five largest, measured from one binary built
once and driven repeatedly, on the 0.2.0 tree and the editions the suites had on 28 December 2026.
XSLT, XPath and XQuery were measured again on the 0.2.1 tree, with the same result:

```text
XSLT 3.0    xslt30-test        7380 / 7451 adjudicated passed,  71 failed,  7150 skipped
                               99.0% of adjudicated cases, over the whole 14601-case catalogue
XPath 3.1   QT3/FOTS          21731 / 21731 passed,   0 failed, 10090 skipped   100.0%
XQuery 3.1  QT3/FOTS          29744 / 29744 passed,   0 failed,  2077 skipped   100.0%
XSD 1.0     xsdtests          39271 / 39309 passed,  38 failed,     11 skipped   99.9%
XSD 1.1     xsdtests          41434 / 41463 passed,  29 failed,     11 skipped   99.9%
```

**Every failure in that table is named in an expected-failure ledger inside the runner, and each
run asserts that its failing set is exactly that ledger — in both directions.** A case that starts
failing is a regression; a ledgered case that stops failing is a stale claim; both turn the run
red, which is what separates a ledger from an allowlist. An entry carries one of five classes and
its evidence: `suite-defect`, the case or its expectation is wrong or unsatisfiable, with a
specification citation; `dependency`, a capability this processor declares it does not have
(checked against the engine's own `system-property()` answer) or a resource the run cannot reach;
`unicode-version`, an expectation pinned to a Unicode version this workspace has moved past;
`performance`, a case that does not finish inside the per-case budget — **currently empty**; and
`engine-gap`, a genuine gap here, each with the mechanism that closes it, tracked as roadmap work
in [`TODO.md`](TODO.md). Of the 138 entries across the XSLT 3.0 and XML Schema suites, 114 are the
suite's own defect, a declared dependency or an older Unicode version, and **24 are this workspace's
backlog**. The QT3
drivers hold no entries: they are gated on zero *wrong answers* rather than zero failures, because
a per-case timeout measures the machine while a wrong answer measures the processor.

The remaining suites, as measured for the 0.1.0 release and itemised in
[`CHANGELOG.md`](CHANGELOG.md), run at 100% of their cases: RDF 1.1/1.2 Turtle · TriG ·
N-Triples · N-Quads · RDF/XML · RDFC-1.0 · JSON-LD 1.1 · SPARQL 1.0/1.1/1.2 syntax · RELAX NG ·
html5lib-tests · RDFa 1.1 · Canonical XML 2.0 · XMLDSig interop · xmlconf DTD validation. Two sit
just under 100% and say why: W3C XML conformance detects 984 of 988 not-well-formed cases (four
documented allowlist entries), and ISO Schematron is 307/307 with 38 suite-defective fixtures
documented and skipped. The `rdf-tests` of December 2026 have two RDF/XML cases, and two more for RDF 1.2, on
the namespace declarations of XML literals that do not pass; [`TODO.md`](TODO.md) names them and says why.

Every suite is discovered from `OXIXML_XML_SUITES_DIR` / `OXIXML_TESTSUITE_DIR` and is skipped
with a `SKIPPED` line on standard error when unset, so the corpora are never vendored into this repository.

## License

Licensed under the Apache License, Version 2.0 ([LICENSE](LICENSE) or
<http://www.apache.org/licenses/LICENSE-2.0>).
