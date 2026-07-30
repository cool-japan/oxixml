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

> **Status:** **0.1.0** (2026-07-29), first release — all nine implementation phases complete
> (XML core, trees/validation, query/transform, security/formatting, RDF/SPARQL). 7,084 tests
> passing with `--all-features` (4,469 with default features), 787 doc-tests, 0 failures.
> See [`TODO.md`](TODO.md) for phase-by-phase detail and documented scope gaps.

## Installation

```toml
[dependencies]
oxixml = "0.1.0"
```

Every crate in the table below is also published independently; `oxixml` is a facade that
re-exports them behind feature flags.

## Workspace layout

| Tier | Crates | Replaces / implements |
|---|---|---|
| Primitives | `oxixml-support` · `-unicode` · `-encoding` · `-text` · `-regex` | (internal foundation) |
| Atoms | `oxixml-iri` · `-langtag` · `-xsd` · `-qname` | oxiri · oxilangtag · oxsdatatypes |
| XML core | `oxixml-xml` · `-quickxml-compat` | **quick-xml 0.41** |
| Trees | `oxixml-dom` · `-sax` · `-infoset` · `-html` | Xerces DOM/SAX · XDM · HTML5 |
| Validation | `oxixml-dtd` · `-schema` · `-relaxng` · `-schematron` · `-catalog` · `-xinclude` | Xerces XSD · Jing · Schematron |
| Query/transform | `oxixml-fn` · `-xpath` · `-xquery` · `-xslt` | Xalan / Saxon |
| Security/format | `oxixml-c14n` · `-dsig` · `-enc` · `-fo` | XMLDSig · XMLEnc · Apache FOP |
| RDF | `oxixml-model` · `-json` · `-turtle` · `-rdfxml` · `-jsonld` · `-rdfa` · `-trix` · `-hdt` · `-canon` · `-io` · `-vocab` | the Oxigraph RDF stack |
| SPARQL | `oxixml-sparql-results` · `-sparql-syntax` | sparesults · spargebra/sparopt |
| Top | `oxixml` (facade) · `oxixml-cli` · `oxixml-testsuite` | — |

Execution engines (SPARQL query execution, SHACL validation, FO→PDF rendering, OWL/RDFS reasoning)
stay in their host projects (`oxirs-arq`, `oxirs-shacl`, `fop`, `oxirs`) and depend on OxiXML for
parsing, the data model, and validation primitives.

## License

Licensed under the Apache License, Version 2.0 ([LICENSE](LICENSE) or
<http://www.apache.org/licenses/LICENSE-2.0>).
