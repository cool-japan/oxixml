# oxixml-cli

The `oxixml` command-line tool — a single `xmllint`/`xsltproc`/`rapper`-class binary over the
whole [OxiXML](https://github.com/cool-japan/oxixml) workspace. It wires ten subcommands to
the sibling library crates that already implement them; the CLI itself contributes no XML or
RDF parsing logic of its own beyond command-line ergonomics — see the
[`oxixml`](https://docs.rs/oxixml) crate for that.

## Install

```sh
brew install cool-japan/tap/oxixml   # macOS and Linux
cargo install oxixml-cli             # everywhere, compiled on your computer
```

This installs a binary named `oxixml` (see `oxixml --help` for the full reference). Homebrew takes it from the
[release page](https://github.com/cool-japan/oxixml/releases), where you can download it yourself, too. The binary for
Linux is static: it runs on every distribution, whatever its C library is.

## Usage

```sh
$ echo '<a><b/></a>' | oxixml fmt -
<a>
  <b/>
</a>
```

The library surface behind the binary is public too — `run_status` takes the same arguments as
a real invocation and returns the raw exit status, which is what the crate's own tests assert on:

```rust
use oxixml_cli::run_status;

let args = vec!["fmt".to_owned(), "-".to_owned()];
let mut stdin: &[u8] = b"<a><b/></a>";
let mut stdout = Vec::new();
let mut stderr = Vec::new();

let status = run_status(&args, &mut stdin, &mut stdout, &mut stderr);
assert_eq!(status, 0);
assert_eq!(String::from_utf8(stdout).expect("utf8 output"), "<a>\n  <b/>\n</a>\n");
```

## Subcommands

| Subcommand | What it does | Backed by |
|---|---|---|
| `fmt` | Pretty-print / canonically re-indent an XML document | `oxixml-dom` |
| `lint` | Well-formedness check, `line:col` diagnostics | `oxixml-xml` |
| `validate` | Validate against a DTD, XSD, RELAX NG or Schematron schema | `oxixml-dtd`, `oxixml-schema`, `oxixml-relaxng`, `oxixml-schematron` |
| `transform` | Apply an XSLT stylesheet | `oxixml-xslt` |
| `query` | Evaluate an XPath expression or an XQuery query | `oxixml-xpath`, `oxixml-xquery` |
| `canon` | XML canonicalization, or RDF dataset canonicalization (RDFC-1.0) | `oxixml-c14n`, `oxixml-canon` |
| `convert` | RDF format conversion, or SPARQL results format conversion | `oxixml-io`, `oxixml-sparql-results` |
| `hdt` | Build, dump, or report statistics about an HDT file | `oxixml-hdt` |
| `sparql` | Parse a SPARQL query and print its algebra (SSE) | `oxixml-sparql-syntax` |
| `svg` | SVG-aware lint, statistics, and pretty/minified re-serialization | `oxixml-svg` |

## Recipes

Did the content of an XML document change, or only its layout? `canon` settles the order of attributes, quotes,
CDATA, character references, the encoding and comments, and `fmt` after it the indentation:

```sh
norm() { oxixml canon --algorithm exc-c14n "$1" | oxixml fmt --indent 2 -; }
diff -u <(norm old.xml) <(norm new.xml)
```

White space alone between two elements counts as layout here, and white space in text as content. Another
prefix for the same namespace still shows, because canonical XML keeps prefixes.

What the DTD of a document declares is part of its canonical form: default attributes are added, values
normalized by their type, and entities replaced by their text, as `xmllint --c14n` does. An external DTD is read
only if `--catalog` names a file for it. Without that a warning tells that attributes may be missing, which
`--quiet` suppresses.

Are two files the same RDF graph, whatever their formats and the names of their blank nodes?

```sh
diff <(oxixml canon --algorithm rdfc10 old.ttl) <(oxixml canon --algorithm rdfc10 new.jsonld)
```

Literals count as they are written: `1.5` is an `xsd:decimal` in Turtle and an `xsd:double` in JSON-LD.

A gate for files that a program or a language model wrote, in a commit hook for instance. The exit code tells
whether to go on, and the diagnostics what to correct:

```sh
oxixml lint feed.xml && oxixml svg --deny-warnings icon.svg && oxixml validate --rnc feed.rnc feed.xml
```

One source, many files: `transform` writes the documents of `xsl:result-document` below the directory that
`--result-documents` names, each in the encoding that the stylesheet states for it, and the principal result to
standard output or `--output`:

```sh
oxixml transform --xsl site.xsl --result-documents public --output public/index.html book.xml
```

The addresses are relative to that directory. If one leads out of it, stands for the file of another result or
would replace a file that has been read (the source, a module of the stylesheet, a document that it opens),
no file is written and the exit code is `2`. Two names that a file system takes for one, `a.xml` and `A.xml` on
macOS and Windows, are found only while the files are written. Without the option the documents are not written,
and a warning names them.

XML for `jq`, with `serialize` of XPath 3.1:

```sh
oxixml query --version 3.1 --xpath 'serialize(
  array { //item ! map { "id": string(@id), "count": xs:integer(@n) } },
  map { "method": "json" })' doc.xml | jq -c '.[] | select(.count > 5)'
```

[`examples/oxixml-10way.sh`](https://github.com/cool-japan/oxixml/blob/master/examples/oxixml-10way.sh)
in the repository uses all ten subcommands in one audit of one document, in parallel through named pipes.

## Cargo features

| Feature | Default | What it enables |
|---|---|---|
| `rdf-12` | off | RDF 1.2 triple terms (`<<( s p o )>>`) and directional language-tagged strings (`"text"@en--ltr`) in `convert`, `canon` and `hdt`: both terms in the Turtle family, N-Quads and RDF/XML (Working Draft of 10 December 2026) and, for the latter, `@direction` in JSON-LD (`convert`); canonicalization of datasets holding them (`canon`); both terms in `hdt build` and `hdt dump`; `its:dir` and triple terms in SPARQL results (`convert --results`). TriX has no syntax for either term, nor JSON-LD for a triple term, so converting one to them fails with `cannot convert to <format>`. `sparql --parse` reads SPARQL 1.2 (Working Draft of 22 December 2026): both terms, reifiers, annotations and the functions on them. |

Without `rdf-12`, the Turtle-family and SPARQL results parsers reject both terms as syntax errors, and `sparql --parse` reads SPARQL 1.1.

```sh
cargo install oxixml-cli --features rdf-12
```

Exit codes: `0` success, `1` the command line itself was invalid, `2` the input, schema or
stylesheet could not be read or processed, `3` the check completed and found a problem: `lint`
found the input not well-formed, `validate` found it not valid, `svg` found an error-severity
problem or, with `--deny-warnings`, a warning. Run `oxixml <subcommand> --help` for a subcommand's
full reference.

For input that is not well-formed, the subcommands exit with:

| Subcommand | Exit code | Notes |
|---|---|---|
| `lint` | `3` | The problem is printed to stdout as `<path>:<line>:<col>: error: …`. |
| `validate` | `2` | With every schema kind, for the instance as for an XML schema (and for a DTD that cannot be read); `3` is reserved for a well-formed instance that is not valid. |
| `fmt`, `canon`, `query`, `transform` | `2` | Also for a stylesheet (`transform`) that is not well-formed. |
| `svg` | `2` | In every mode; `3` is reserved for what the lint finds. |
| `convert`, `hdt build` | `2` | For RDF/XML and TriX input. The SPARQL XML results reader of `convert --results` checks the constraints of XML 1.0 but not those of Namespaces in XML: an element with an undeclared prefix is read by its local name. |
| `sparql`, `hdt dump`, `hdt stats` | — | They read no XML. |

## What it replaces

A Pure-Rust stand-in for the `xmllint` / `xsltproc` / `rapper`-class tools built on libxml2,
libxslt and raptor.

## License

Licensed under the Apache License, Version 2.0
([LICENSE](https://github.com/cool-japan/oxixml/blob/master/LICENSE) or
<http://www.apache.org/licenses/LICENSE-2.0>).
