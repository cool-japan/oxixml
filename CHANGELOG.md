# Changelog

All notable changes to the OxiXML workspace are documented here.
Format: [Keep a Changelog](https://keepachangelog.com/) · versioning per COOLJAPAN branch policy.

## 0.2.2 - Unreleased

### Added

- The program `oxixml` for macOS (arm64 and x86_64) and Linux (x86_64 and aarch64, static) is attached to each release on
  GitHub from now on, and to 0.2.1 afterwards. `brew install cool-japan/tap/oxixml` installs it without compiling.

## 0.2.1 - 2026-12-31

### Added

- `examples/oxixml-10way.sh`: all ten subcommands of `oxixml` in one audit of one document, in parallel through
  named pipes, with a proof that its RDF is the same graph after Turtle, JSON-LD, N-Triples and HDT. The README
  of `oxixml-cli` has recipes for comparing XML documents and RDF graphs by content, and for `jq`.
- `oxixml-dom`: `SerializeOptions::with_reindent`, with which the indentation takes the place of the white
  space that lays a document out already, and `SerializeOptions::with_verbatim_element`, for elements in which
  white space is not layout. `oxixml-svg`: `SvgDocument::to_xml_pretty`.
- `oxixml svg --deny-warnings` ends with 3 for a warning, too, for a hook or a script that has to refuse such a
  file. Among the warnings are misspelled attributes and invalid values.
- `oxixml-svg`: `AttrId` knows 399 attribute names instead of 216: all names of the attribute indexes of SVG 1.1
  and SVG 2 except `aria-*`, and in addition `xml:id` and the event attributes that came later (HTML, Pointer
  Events, Touch Events, CSS Animations, CSS Transitions, Selection API). They are a closed list, so `onclik` is
  still an `unknown-attribute`. `AttrId::is_event` tells the event attributes from the others.
- `oxixml-dtd`: `DocumentExpander` writes a document out as a processor that has read its DTD sees it: with the
  default attributes, the values normalized by their type, and the entities replaced by their text.
  `DtdParser::with_validation(false)` and `with_standalone` read a DTD as a processor that does not validate does:
  what cannot be read is left out and recorded (`Dtd::has_left_out_entities`,
  `AttributeDecl::has_unresolved_default`). `ExpansionLimits` bounds what the attributes add, too.
- `oxixml-xinclude`: `ResourceLoader::parse_xml`, with which a loader can parse the included documents itself.
- `oxixml transform --result-documents <DIR>` writes the documents of `xsl:result-document` below a directory.
  Their addresses are relative to it. One that leads out of it, two for one file, and one that would replace a file
  that has been read, such as a module of the stylesheet, are refused before a file is written.
- `oxixml-xslt`: `OutputProperties::encode` gives the bytes of a result in the encoding that the stylesheet states,
  and `Transformation::secondary_output_properties` the properties of a document of `xsl:result-document`.
- `oxixml-fn`: `SerializationParameters::with_unencodable_characters` names what a legacy encoding does not have,
  for a program that encodes the result of `xmlio::serialize`.
- `pyproject.toml` and a workflow that build the program `oxixml` as wheels for pip and uv, on Linux (glibc and
  musl), macOS and Windows, and run each of them. Nothing is on PyPI yet.

### Fixed

- `oxixml canon`: the canonical form lacked what the DTD of the document declares: default attributes, the
  normalization of values by their type, and entities whose text comes from a parameter entity. **The output,
  and so the hash, of such a document changes.** It is that of `xmllint --c14n` now, and that of 428 of the 432
  expected outputs of the W3C XML Conformance Test Suite; three of the other four hold a processing instruction
  of the DTD, which is not part of the canonical form, and the fourth has names that namespaces do not allow. An
  external DTD is read if `--catalog` names a file for it. Without that a warning tells that attributes may be
  missing. With `--xinclude` the same is so for the documents that are included. A document may have more
  than 10,000 references now, and its DTD may add up to 10 MiB and a hundred times its length.
- `oxixml-dtd`, `oxixml validate --dtd`: an entity that is declared by the text of an internal parameter entity
  was looked up next to the file with that text, not next to the one with the reference (XML 1.0 §4.2.2).
- `oxixml-dtd`: of two marks U+FEFF at the start of an external entity, both were dropped. The second one
  is a character of the entity.
- `oxixml validate --dtd`: with `--catalog` and a `--base` that is not a file, an entity declared in a file of
  the catalog was looked up next to the instance, not next to that file.
- `oxixml-dom`: a system identifier with a `"` in it was written between `"`, which is not well-formed.
- `oxixml fmt`, `oxixml svg --pretty`: a document that was laid out already kept its line breaks, and mixed two
  indentations. It gets the new layout now, and formatting it again changes nothing. Text stays as it is:
  mixed content, an element that holds white space alone, and the content of an element with
  `xml:space="preserve"`.
- `oxixml-dom`: `SerializeOptions::pretty` and `with_indent` put line breaks into the elements within mixed
  content, although their documentation said that they do not, and into the content of an element with
  `xml:space="preserve"`.
- `oxixml-svg`: `SvgBuilder::to_string_pretty` and `svg --pretty` put line breaks between the `tspan` elements of
  a `text`, which show as spaces. The content of `text`, `title`, `desc` and `foreignObject` stays as it is.
- `oxixml-svg`, `oxixml svg`: the linter reported valid SVG. On the 525 files of the W3C SVG 1.1 test suite the
  findings that are not about a deprecated name fall from 13,731 to 83: `attribute-not-applicable` from 10,490 to
  17, `unknown-attribute` from 2,399 to 5, `content-model-violation` from 563 to 3, `invalid-attribute-value`
  from 225 to 12, `character-data-not-allowed` from 7 to 0, `dangling-reference` from 29 to 28. Of the 83, 70 are
  mistakes in the files, 12 are properties on elements where they have no effect, and one is a reference whose target
  a script makes. `attribute_applies` and `allows_child` give the new answers too.
  - Attributes: what the index of SVG 1.1 or that of SVG 2 names is known, and applies where one of them says so.
    New are the event attributes, those of SVG fonts, `xml:id`, `media` and `title` of `style`, `filterRes`,
    `externalResourcesRequired` and others. `x` and `y` apply to `text`, `tspan`, `tref`, `altGlyph`, `glyphRef`
    and `cursor`, `to` to `set`, `pathLength` and the marker properties to every shape, `additive` and
    `accumulate` to `animateColor`. A name that SVG 2 removed, such as `viewTarget`, is a `deprecated-attribute`.
  - An attribute that stands for a property applies to an element if the element or something in it can use the
    property: `fill` or `font-family` to `g`, `svg`, `defs`, `symbol`, `a`, `mask` and the like, and `stop-color`
    to `g` and to a gradient, where a `stop` takes it with `inherit`. On a `rect` it is still reported.
  - Content: `font-face` may stand in `svg`, `g`, `defs`, `symbol`, `a`, `marker`, `pattern`, `mask` and the glyphs,
    and an `a` takes what the element around it takes, so character data and `tspan` inside a `text`. Shapes and text
    take gradients, patterns, masks and markers, as in SVG 2.
  - Values: the system colors of CSS 2 and CSS Color 4, the color functions of CSS such as `rgb(255 0 0 / 50%)` and
    `oklch(60% 0.15 50)`, `calc()`, `min()`, `max()`, `clamp()` and the other math functions, the keywords of
    `font-size` and those of `refX` and `refY`, and in `style` the functions that CSS has for `transform` and `d`.
    `calc(100% -` and `calc(10px 5px)` are still reported. A property with a `var()` in it is not judged, since its
    value is not known before the cascade. On the text elements `x`, `y`, `dx` and `dy` are lists of lengths, as in
    `x="320 332 344"`. `stroke-miterlimit` may lie between 0 and 1 (SVG 2 §13.5.5).
  - References: `xml:id` names an element as `id` does. `#xpointer(id(a))` and `#%61` lead to the element `a`, and
    the `href` of an `a` may lead to a view of the document, as `#svgView(viewBox(0,0,9,9))` does. An id in foreign
    content, such as the XHTML in a `foreignObject`, is a target, too. The rest of that content stays unchecked.
- `oxixml-svg`: **an offset with a fraction in `begin` or `end` was read as an event**, `0.5s` as the event `5s` of
  the element `0`, and `a.begin+1.5s` as one of `a.begin+1`. It is an offset now. White space may stand on both
  sides of the sign, as in `a.begin + 1s`, `accessKey(;)` is a key, and the backslash in `my\-id.end` is not part of
  the id. An event name that starts with a digit (`1.5sec`), white space in an id, and a sign before it (`-a.end`)
  are errors.
- `oxixml-svg`: `TransformList::parse` refused `translate(50 50)rotate(45)`, as programs that shorten SVG write it,
  and the typed model lost the transform. No separator is needed between two functions now.
- `oxixml-svg`: `dominant-baseline` is inherited, as in SVG 2 (§11.10.2.5). `PropertyId::inherited` says so, and the
  computed style of a `tspan` or `text` has the value of the `g` around it.
- `oxixml-svg`: the parser of the `style` attribute dropped a custom property without a value (`--x:;`), which is a
  declaration (CSS Variables 1 §2).
- `oxixml-xslt`, `oxixml transform`: the `html` and `xhtml` output methods indent the result when the stylesheet
  does not say `indent`, as XSLT 1.0 §16.2, 2.0 §20 and 3.0 §26 have it, also where the result itself selects
  the method. The default was "no" for every method. `indent="no"`, on `xsl:output` or `xsl:result-document`,
  gives the old output. (#9)
  - White space is no longer added next to an inline element such as `b` or `img`, nor in `pre`, `script`,
    `style`, `title`, `textarea` and the elements that `suppress-indentation` names. The `xml` method keeps an
    element that holds white space alone, and adds none to one that holds only comments or processing
    instructions, since it may do so only where there are element children (Serialization 3.1 §5.1.4). No method
    adds white space under `xml:space="preserve"`. With `build-tree="no"`, `fn:serialize` writes the result:
    there `indent` stays "no" unless it is stated, and `indent="yes"` still breaks lines next to inline elements.
  - Where the stylesheet names no method, a page in the XHTML namespace is written with the `xml` method, so
    without a `meta` element for the content type, if the stylesheet has version 1.0 or the root element is not
    `html` in lower case (XSLT 3.0 §26). The version is that of the principal module; a simplified stylesheet
    that it includes replaced it, which `system-property('xsl:version')` showed.
  - `fn:transform` heeds `indent` in `serialization-params`, and delivers a secondary result as the tree that was
    built. It read the serialized text back, which failed on the `meta` element of an HTML page (`FOXT0003`).
- `oxixml transform` dropped the documents that `xsl:result-document` writes to an `href`, and the text of
  `xsl:message`, and ended with 0 without a word. A document that is not written is a warning now, and a message
  goes to standard error; `--quiet` suppresses both.
- `oxixml transform` wrote every result in UTF-8, also where its XML declaration named the encoding of
  `xsl:output`: a parser misread a result in ISO-8859-1 and refused one in UTF-16. **The result is written in the
  encoding that the stylesheet states.** Where that does not have a character and no character reference can stand
  for it, as in the `text` method, in a comment or in a name, the command ends with 2 (`SERE0008`).
- `oxixml-xslt`: a character that the output encoding does not have was written as a character reference for
  US-ASCII and ISO-8859-1 alone, and with `build-tree="no"` for none. It is for every encoding now, and in JSON
  an escape stands for it. That includes a yen sign (U+00A5) and a minus sign (U+2212) in Shift_JIS and EUC-JP: these
  have bytes for them which a parser reads as a backslash and a full-width hyphen. The `text` method uses the bytes.
  Every encoding of `oxixml-encoding` can be the one of `xsl:output`. GBK, Big5, EUC-KR, ISO-8859-7 and others were
  refused with `SESU0007`.
- `fn:serialize`: with the `encoding` US-ASCII or ISO-8859-1, a character that it does not have was written as it is
  by the `xml`, `html` and `xhtml` methods, not as a character reference (Serialization 3.1 §4).

## 0.2.0 - 2026-12-30

### Breaking

A requirement such as `oxixml = "0.1"` stays at 0.1.4; ask for `"0.2"` to get this version, for all `oxixml`
crates of a program at once, since the types of the two versions differ. Each entry ends with what a program
has to change. A correction that leaves a program nothing to do is under Fixed. This is what changed since
0.1.4; a program that comes from an earlier version has to heed the entries of 0.1.4 below as well.

#### API

Compared with the public items of 0.1.3, all features on: no item is gone and no signature differs except
these and those that the section on 0.1.4 lists.

- `oxixml-fo`: `Measure` is `#[non_exhaustive]`, so a `match` on it needs an arm `_`. **Change:** add an arm
  `_`, or call `Measure::resolve` with the reference length, which handles every form.
- `oxixml-regex`: `RegexError` has the new variant `Interrupted`. **Change:** add an arm for it to a `match`
  without an arm `_`.
- `oxixml-infoset`: `AtomicData::Text` holds a `Text` and `AtomicData::Binary` an `Octets`, which share a long
  value between its copies; they held a `String` and a `Vec<u8>`. Both deref to `str` and `[u8]`. **Change:**
  wrap a value with `.into()` or `Text::from`, or use the constructors of `AtomicValue`; call `into_string` or
  `to_string` where the `String` itself is needed.
- `oxixml-infoset`, `oxixml-xpath`: the iterators of `Sequence` and `XpathValue` are the new type
  `memory::IntoIter`; they were `std::vec::IntoIter`. **Change:** write the new type where the old one was
  spelled out.
- `oxixml-schema`: `Schema::validate_document_at` takes a third argument, the `SchemaResolver` that reads the
  schemas `xsi:schemaLocation` names; it read them from the file system. **Change:** pass
  `Box::new(FileSystemResolver::new())` for the earlier behaviour, or a resolver of the program's own.

#### Results: XML, trees and DTD

- `oxixml-html`: `<?name data>` and `<?name data?>` are a processing instruction in the tree and the token
  stream, as in the HTML standard since 25 June 2026 (§13.2.5.72 to 76); they became the comment
  `?name data`. **Change:** expect one, or have the comment with
  `ParseOptions::with_processing_instructions(false)`.
- `oxixml-infoset`: a document whose elements nest more than 10,000 deep is refused, also by `parse-xml()`
  and the resolvers. **Change:** raise the limit with `ParseOptions::max_depth`.
- `oxixml-schema`: a `SchemaSet` reads what `xs:include`, `xs:import`, `xs:redefine` and `xs:override` name
  through its resolver only. Without one, a schema given as text reads nothing, where it read files; a schema
  given with `add_file` still reads those beside it. `FileSystemResolver` declines `http:` and other schemes
  instead of taking them for a path. **Change:** call `SchemaSet::with_resolver` with
  `Box::new(FileSystemResolver::new())` for a text whose schemas are files.
- `oxixml-relaxng`: `RelaxNgBuilder::new` reads no file for `include` and `externalRef`; `RelaxNg::from_file`
  does as before. **Change:** give the builder `Box::new(FileResolver)` with `RelaxNgBuilder::resolver`.

#### Results: XPath, XSLT and Schematron

- `oxixml-fn`, `oxixml-xpath`, `oxixml-xslt`, `oxixml-xquery`: `parse-xml()` reads no external entity or DTD by
  itself. It read files below the directory of a `file:` base URI, whatever the resolver of the host allowed.
  An entity comes from the new `DocumentResolver::external_entity` or, in XSLT, `Resolver::external_entity`,
  which give nothing unless they are implemented, and a reference to one that is not given is `FODC0006`. The
  same holds for `stylesheet-text` of `fn:transform`, and for the text given to `Stylesheet::compile_str_with`.
  `FileResolver` gives entities with `with_external_entities`, `MemoryResolver` the texts of `with_text`.
  `xmlio::parse_xml` has no entities, `xmlio::parse_xml_with_resolver` takes a resolver. `oxixml transform` and
  `oxixml query` give none to `parse-xml()`. **Change:** implement `external_entity` where the texts that a
  stylesheet or query parses may read entities.
- `oxixml-xslt`: `fn:transform` finds `stylesheet-location` and `stylesheet-base-uri` with the
  `Resolver::resolve_uri` of the host, as `xsl:include` does, so catalogs apply. The inner transformation has
  the functions of the host (`StaticOptions::with_functions`), its setting for `version="1.0"` and what is left
  of its recursion limit, besides the resolver, limits, deadline and cancellation it had already. **Change:**
  expect the resolver to be asked for these URIs, and recursion that crosses `fn:transform` to end earlier.
- `oxixml-xslt`: the limit of `Parameters::with_step_limit` is the error `OXIXML0002`. `OXIXML0001` is left
  for what is not implemented; the two could not be told apart. **Change:** compare with `OXIXML0002` where
  the step limit is meant.
- `oxixml-xslt`: a stylesheet whose elements nest too deeply for the stack is the error `OXIXML0005`, no
  longer an abort. A stack of 2 MiB is assumed, on which 100 to 240 levels fit, and 34 to 84 in a build without
  optimization. **Change:** for more, compile on a larger stack and say so with
  `StaticOptions::with_stack_size`.
- `oxixml-xslt`: `generate-id()` gives other names than before to nodes of temporary trees. **Change:** do not
  compare the names of two versions.

#### Results: XSL-FO

- `oxixml-fo`: the padding and the border widths of the five regions are zero, as §6.4.14 to §6.4.18 require,
  and `FoError::RegionBorderOrPadding`, a warning, names each attribute that has no effect for this reason.
  They were kept, and made the margins of an `fo:region-body` negative. **Change:** remove a correction of
  these margins; take borders and padding from a block inside the region.
- `oxixml-fo`: lengths in `em` for `change-bar-offset` and `change-bar-width` are errors (§7.30.3, §7.30.6), and
  so are `thin`, `medium` and `thick` for a padding. The computed `change-bar-width` is a length for these
  keywords, also for the initial `medium`. **Change:** write an absolute length, and take the length instead of
  comparing with the keywords.

#### Results: RDF and SPARQL

- `oxixml-sparql-syntax`: with `sparql-12`, `\uXXXX` and `\UXXXXXXXX` stand for a character in IRIs and strings
  only, and once, as SPARQL 1.2 §19.2 has it: `"\u005CA"` is the string `\A`, `ns:a\u0062c` an error.
  They were replaced anywhere before the query was read. **Change:** write the character itself elsewhere.
- `oxixml-rdfxml`: an XML literal keeps the comments and processing instructions in it, as RDF/XML 1.1 §7.2.17
  and the 1.2 draft §6.2.17 have it with `fn:serialize`; they were left out. **Change:** expect them, or
  remove them from the document.

#### Results: `oxixml-cli`

- `oxixml-cli`: `--catalog` follows `nextCatalog` and `delegate*` entries, which were ignored, and warns about
  a catalog that cannot be used. **Change:** remove entries that are not to apply; `--quiet` leaves the
  warnings out.

### Added

- A limit on the strings, sequences, arrays, maps and other values an evaluation holds at a time, outside of the
  trees of a stylesheet: `EvaluationLimits::declare_memory` for XPath and XQuery (`XPDY0130`),
  `Parameters::with_value_limit` and, for static expressions, `StaticOptions::with_value_limit` for XSLT
  (`OXIXML0003`). A string that doubles or a nested `for` ended the process. The limit is checked before the
  memory is taken, stays exceeded, so that `try` and `xsl:try` are no way around it, and holds for `fn:transform`
  too. It covers what an evaluation makes besides its values: compiled expressions and stylesheets, regular
  expressions with their groups, serialized text with its character maps, messages, sort keys, key indexes and
  the results of `cache="yes"`. It counts bytes by estimate: a peak of two to four times the limit is possible
  for a moment. There is no limit unless one is set. **Note:** `StaticOptions::with_value_limit` counts the
  stylesheet too, its tree and its compiled form: mostly 50 to 100 times its text, 35 MB for DocBook XSL.
- `oxixml-infoset`: the module `memory` with `MemoryLimit`, `reserve`, `check` and the containers that count;
  `Text`, `Octets`; `TreeBuilder::counted` and `ParseOptions::counted` for trees that count as values;
  `Sequence::try_append`. `oxixml-xpath`: `XpathValue::try_append`. `oxixml-regex`: `replace_within` and
  `tokenize_within` stop at a length, and `limit_memory` lets a host refuse the memory of a pattern and its
  groups. `oxixml-unicode`: `norm::normalize_by_pieces` hands on the normal form as it is made.
- `oxixml-xpath`, `oxixml-xslt`: `external_entity` in `DocumentResolver` and `Resolver` (see Breaking).
- `oxixml-xslt`: `Parameters::with_node_limit` and `with_text_limit` bound what all trees of a transformation
  hold at a time, the result and variables alike, names and namespaces with the text, while they are built
  (`OXIXML0003`). `xsl:try` catches neither these nor the step limit, and `fn:transform` shares them.
- `oxixml-xslt`: `Parameters::with_cancellation` stops a transformation from outside with a `Cancellation`, a
  flag or a function that is asked at every instruction and within regular expressions, sorting,
  `deep-equal`, `distinct-values` and copying (`OXIXML0004`). A deadline is heeded there too.
  `oxixml-xpath` and `oxixml-fn`: `EvaluationLimits::declare_cancellation`, `CallLimits::declare_cancellation`;
  `oxixml-regex`: `interrupt_when`.
- `oxixml-xslt`: `CompiledStylesheet::parameters` lists the parameters of a stylesheet: name, type, whether
  one is required and whether it is static.
- `oxixml-xslt`: `Parameters::with_serialization(false)` leaves out the text of the principal result.
- `oxixml-xslt`: `StaticOptions::with_stack_size`; `oxixml-xpath`: `EvaluationLimits::check_stack` and
  `stack_used` for a host that recurses itself; `oxixml-infoset`: `ParseOptions::max_depth`.
- `oxixml-catalog`: `CatalogLoader::unusable` is told about a catalog that is missing, malformed or past a
  limit, and why (`UnusableCatalog`). `Catalog::forget_loaded`, `MAX_CATALOGS`.
- `oxixml-fo`: property value functions as a part of a shorthand, `border="1pt solid
  from-parent(border-top-color)"` and `background="from-parent(color)"`.
- `oxixml-fo`: a property value function after a minus sign, `text-indent="-from-parent(text-indent)"`.
- `oxixml-fo`: `StyleScope::specifying_ancestor`, from which `from-nearest-specified-value(line-height.optimum)`
  takes the font size; it was that of the parent. An `FoTree` now counts a shorthand on the ancestor, too.

### Fixed

- `oxixml-infoset`: an internal entity that consists of references to external entities only, `<!ENTITY all
  "&one;&two;">`, is expanded; it was reported as not declared (XML 1.0 §4.4.2).
- `oxixml-xslt`: `xsl:number` panicked where the picture asks for more than 65,535 digits (XSLT 3.0 §12.3).
- `oxixml-fn`, `oxixml-xslt`: `format-integer()`, `format-number()`, `parse-json()` of an object with many keys
  and the check of `xsl:strip-space` against `xsl:preserve-space` take time in proportion to their input, not to
  its square; `contains()` and the like heed the deadline while they search under a collation.
- `oxixml-schematron`: `context_selecting_expression` no longer copies its table of namespaces for every prefix
  of the pattern: 8,000 alternatives with a prefix each take 0.4 s in a debug build instead of 5.7 s.
- `oxixml-infoset`, `oxixml-xpath`: an item takes 56 bytes, not 128 (in XPath 168), so sequences take less than
  half of the memory, and the measured expressions, queries and stylesheets 15 % less time on average.
- `oxixml-xslt`: result and temporary trees take less than a tenth of the memory: a transformation to 300,000
  elements, each with two attributes and text, takes 98 MB instead of 1,267 MB and 1.1 s instead of 1.9 s,
  its text included. Copying a source of 23 MB takes 2.0 GB, nearly all of it for the source, instead of 3.3.
- `oxixml-xslt`, `oxixml-xpath`, `oxixml-fn`, `oxixml-xquery`, `oxixml-infoset`: `xsl:copy-of`, `copy-of()`,
  `snapshot()`, `xsl:strip-space`, `xsl:key`, `xsl:number`, `deep-equal()`, the constructors of XQuery, the
  functions of EXSLT and serialization take no stack for the depth of a tree, wherever it comes from. Arrays
  and maps that hold each other are compared, flattened, atomized and dropped without recursion, and a copy
  of an array no longer copies its members.
- `oxixml-xslt`: built-in template rules on a deep tree or array, long chains of attribute sets and
  transformations that `fn:transform` starts in each other end in an error where the stack was used up.
  `oxixml-xquery`: so does compiling a nested query within `EvaluationLimits::declare`.
- `oxixml-xslt`: an element with 100,000 attributes is built in 0.1 s, not 20 s and more, and more than 999
  prefixes can be invented for one element. `oxixml-fn`: `innermost()`, `outermost()` and
  `parse-xml-fragment()` of a deep or large tree no longer take quadratic time or memory.
- `oxixml-xpath`: `wasm32` is taken to have 1 MiB of stack, as its linker gives it, not 2 MiB: recursion ended
  in a trap instead of an error.
- `oxixml-xpath`: sorting stops at the first comparison that fails.
- `oxixml-catalog`: a catalog that `nextCatalog` or `delegate*` names is loaded and parsed once, not at every
  lookup, and a chain of `nextCatalog` without an end is given up.
- `oxixml-cli`: `transform` says why a module, document or text cannot be read, and `unparsed-text()` fails
  with `FOUT1190` or `FOUT1200` where it was always `FOUT1170`. As with `FileResolver`, `FOUT1190` is for an
  encoding that is named, `FOUT1200` for a text that is not UTF-8 when none is; they were the other way round.
- Conformance, 30 December 2026: XSLT 3.0 7380/7451, 71 failed (0.1.4: 7377/7448, 71 failed), QT3 and XSTS as
  before.
- `oxixml-cli`: `validate --schematron` reads the documents that `pattern/@documents` and `doc()` name, through
  `--catalog` if given, names them in the diagnostics, and tells on stderr of a rule context that matches nothing.
- `oxixml-dtd`: `FilesystemResolver`, and so `validate --dtd`, reads an external entity in the encoding its text
  declaration names; one in another encoding than it declares, as its byte order mark tells, is an error
  (XML 1.0 §4.3.3).
- `oxixml-rdfxml`: an entity whose replacement text holds markup is read in place of the reference (XML 1.0
  §4.4.2) instead of being refused. All of its triples are derived at once.
- `oxixml-xml`, `oxixml-rdfxml`: `&amp;b;` in a namespace name is the text `&b;`, not a second reference to an
  entity `b` the document declares: `?a&amp;b;c` and `?aZc` were the same name, which made attributes duplicates.
  New: `NamespaceResolver::is_as_written`.
- `oxixml-html`: `form` is handled as in the HTML standard of 2026 in a fragment whose context is a `template`,
  where forms may be nested, and in a table in a `template`, where it was dropped; and the start of the body
  after a `template` in or after the head no longer keeps a `frameset` out.
- `oxixml-sparql-syntax`: a query with `GROUP BY` and a `VALUES` clause at its end is written with the clause at
  the end; it was written as a nested `SELECT`, equal in meaning but another algebra when read.
- Tests that need a suite that is not there write a line with `SKIPPED` to standard error, which `cargo test`
  shows; most passed without a word. The html5lib driver finds the tree construction tests in
  web-platform-tests too, to which they moved in June 2026, and no longer takes the encoding tests for them.
- `oxixml-html`: no attribute is lost when its name, rewritten to fit XML, is that of another one: `<p a<=1 a_=2>`
  has `a__2="1"` and `a_="2"`, and `original_html` gives `a<` for the first. It was `a_="1"` alone.
- `oxixml-xml`: a reference in an attribute value costs half as much in the well-formedness check, and one to an
  entity that refers to others is followed once per document, with the same charges against the limits.
- `oxixml-xslt`: in a pattern, `[position() = 1]` and `[position() = last()]` are decided by counting, as `[1]`
  and `[last()]` are: `(/list/item | x)[position() = 1]` no longer reads `/list/item` from each node with an `x`.
  `[0]` and `[0.5]` there no longer panic in a debug build.
- `oxixml-xslt`: many local variables in one sequence constructor no longer take cubic time: 3,000 of them,
  each referred to once, took 45 s and take 0.14 s.

## 0.1.4 - 2026-12-30

### Breaking

Cargo takes 0.1.4 for compatible with 0.1.3, so a requirement such as `oxixml = "0.1.3"` gets this version with
the next `cargo update`. A program that cannot make the changes yet stays with `"=0.1.3"` for every `oxixml`
crate in its tree: the crates ask for each other with ordinary requirements, so a pinned `oxixml` does not hold
the others back. Each entry ends with what a program has to change. A correction that leaves a program nothing
to do is under Fixed.

#### API

Compared with the public items of 0.1.3, all features on: no item is gone and no signature differs except
these. New variants and fields of types that were `#[non_exhaustive]` before are listed further down.

- All crates: `rust-version` is 1.88; it was 1.85. Nothing below 1.88 could build 0.1.3 either: the code uses
  `let` chains, which are stable since then. **Change:** update a toolchain older than 1.88.
- `oxixml-fo`: `Measure` has the new variant `Linear`, a length plus a percentage, so an exhaustive `match` on it
  no longer compiles. **Change:** add an arm for it, or call `Measure::resolve` with the reference length,
  which handles every form.
- `oxixml-fo`: `RefineOptions` has the new fields `sheet_width`, `sheet_height` and `extensions`, so a struct
  literal needs `..RefineOptions::default()`. The iterator of `&ResolvedProperties` has the new type
  `PropertyIter` instead of `Map`. **Change:** end the literal with `..RefineOptions::default()`; write
  `PropertyIter<'_>` where the type of the iterator was spelled out.
- `oxixml-schematron`: `ActivePatternReport` has the new field `document`. **Change:** add `document: None` to
  a struct literal, and `..` to a pattern that names all fields.

#### Results: XML, trees and DTD

- `oxixml-xml`, with the `encoding` feature: a byte order mark wins over an XML declaration that names another
  encoding. With `Config::check_well_formedness` such a declaration is an error
  (`WellFormedError::ConflictingEncoding`), and so is one that names an encoding nothing here decodes
  (`WellFormedError::UnsupportedEncoding`), which was read as UTF-8 without a word (XML 1.0 §4.3.3).
  **Change:** correct the declaration or remove the mark. Text that is UTF-8 already whatever it declares is
  read with `from_str` or `from_utf8_reader`.
- `oxixml-xml`: `PositionInEvent::bytes` counts the bytes of the input in every encoding. **Change:** remove a
  conversion of the program's own for input that is not UTF-8.
- `oxixml-infoset`: parameter entities are expanded: internal ones in every parse, external ones through the
  resolver when `ParseOptions::read_external_subset` is set. Without a resolver nothing is retrieved, as
  before. Expansion is charged against the limits that hold for general entities. **Change:** expect the
  declarations that follow a parameter entity reference to apply, attribute defaults among them, and handle an
  error for a document whose entities exceed the limits or are malformed.
- `oxixml-infoset`: the URI of an unparsed entity, a notation or an external general entity is resolved
  against the entity its declaration was read from, no longer always against the document. **Change:** remove
  code that resolved such a URI against the file of its declaration.
- `oxixml-infoset`, `oxixml-dom`: `FileEntityResolver` followed a symbolic link out of its base directory,
  which its documentation excludes; such a link is refused now. So is what is not a regular file: a FIFO made
  it wait. It stops reading one byte past its limit, where it read the whole file first. **Change:** put a
  copy of the file into the directory, or choose a base directory that holds the target of the link too;
  `FileEntityResolver::with_document_directory` helps where documents are further down.
- `oxixml-dom`, `oxixml-html`: a name that begins with a colon keeps it. `:a` became `a` in the tree, so `<p
  a=1 :a=2>` was written as `a="1" a="2"` and `<p :a=1 a=2>` lost its second attribute. **Change:** look such
  an attribute or element up as `:a`.
- `oxixml-dtd`: text declarations of the external subset and of external parameter entities are checked (XML
  1.0 §4.3.1), as are the characters of a DTD (§2.2) and a bare `%` in an entity value; an external entity may
  not name a later version of XML than the document. These are errors now
  (`DtdErrorKind::InvalidTextDeclaration`, `InvalidCharacter`). In particular a DTD that starts with `<?xml
  version="1.0"?>`, without an encoding, is refused. **Change:** write the encoding, `<?xml version="1.0"
  encoding="UTF-8"?>`, or leave the declaration out, and remove characters XML does not allow.
- `oxixml-dtd`: the external subset is held to the constraints the internal one was: a default value refers to
  declared entities (else `ValidityErrorKind::EntityNotDeclared`) and to no external one, every `&` begins a
  reference, an entity such as `AT&#38;T` may not be used in an attribute value, and comments, processing
  instructions and the white space between the parts of a declaration follow the grammar. **Change:** correct
  the DTD: declare the entities its default values use, and write a literal `&` in an entity value as
  `&#38;#38;`.
- `oxixml-dtd`: an undeclared parameter entity between the declarations of the internal subset is a validity
  error (`ValidityErrorKind::ParameterEntityNotDeclared`), so `oxixml validate` ends with status 3 instead of
  2. It stays fatal in a document that is `standalone="yes"` (XML 1.0 §4.1). **Change:** treat it with the
  validity errors, and status 3 of `oxixml validate` as this case too.
- `oxixml-dtd`: `CR LF` in an attribute value of a document is one space (§2.11), not two. **Change:** expect
  one space, also in values stored or compared earlier.
- `oxixml-catalog`, `oxixml-svg` and `oxixml-xinclude` refuse every document that is not well-formed or breaks
  a constraint of Namespaces in XML, such as a duplicate attribute, `]]>` in text, an undeclared entity or
  prefix, or content after the root element. `oxixml-svg` takes the reader's checks from `SvgOptions`; options
  given with `with_builder_options` decide for themselves. **Change:** correct the documents. For
  `oxixml-svg`, `SvgOptions::with_builder_options` with the checks off reads them as before.
- `oxixml-schema`, `oxixml-rdfa`: a schema document, an instance and an RDFa document in XML must be
  well-formed: a reference to an undeclared entity, `]]>` in text and characters XML does not allow were
  accepted (XML 1.0 §1.2). RDFa in HTML is not affected. **Change:** correct the documents.
- `oxixml-schema`: `SchemaError::position` and `SchemaError::document_uri`, and `ValidationError::position`:
  the line and column of the element of the schema document, or of the element or attribute of the instance,
  that breaks a rule. Every error about a component now also has a `location`. `Display` names the place, and
  `oxixml validate --xsd` prints it. **Change:** take `code()`, `message()`, `location()` and `path()` instead
  of comparing or splitting the text of `Display`.

#### Results: XPath, XSLT and Schematron

- `oxixml-xslt`: `FileResolver` serves only what is in its directory, as documented. Absolute paths, `file:`
  URIs, `..` (also percent-encoded) and symbolic links that lead out of it name nothing for `document()`,
  `doc()`, `unparsed-text()`, `xsl:include` and `xsl:import`; they were all read. A program that relies on the
  old behaviour asks for `FileResolver::unconfined`, as `oxixml transform` does. **Change:** give
  `FileResolver::new` a directory that holds all modules and documents, or use `FileResolver::unconfined` for
  stylesheets that are trusted.
- `oxixml-xslt`: the messages of a transformation that `fn:transform` runs join those of the caller, unless
  its option `enable-messages` is `false()`; they were lost. The description of an error it raises no longer
  repeats the error code. **Change:** pass `"enable-messages": false()` where they are not wanted, and read
  the code of the error from `$err:code`.
- `oxixml-xslt`: `XsltError::location` says where an error is: the URI of the module, the line and the column
  of the innermost instruction or declaration, of the function body that failed, or of the place where a
  module is not well-formed. `Display` puts it in front: `main.xsl:4:5: XTSE0010: …`. **Change:** compare
  `XsltError::code` and `XsltError::message`, which have no location, instead of the text of `Display`.
- `oxixml-xpath`: XPath 1.0 has only the syntax of XPath 1.0. `union`, unary plus, `(: … :)`, `()`, `//(…)`, a
  literal or a call as a step, predicates after `.` and `..`, a doubled quote in a literal and an exponent in
  a number are `XPST0003` there; `- a | b` is `-(a | b)`, and comparisons associate to the left (§3.3 to
  §3.7). **Change:** compile the expression as XPath 2.0 or later, or write it in the syntax of 1.0.
- `oxixml-xslt`: this holds for the expressions of a stylesheet, or an element, with `version="1.0"`, which
  this processor compiles as XPath 1.0: `x/(a | b)`, `()` or `(: … :)` there is `XPST0003` where it was
  accepted. `version="2.0"` or higher keeps them. Patterns, static expressions and text value templates have
  the grammar of XSLT 3.0 in every stylesheet. **Change:** say `version="2.0"` or higher on the stylesheet or
  on the element that uses the newer syntax.
- `oxixml-xpath`: the arrow operator `=>` needs XPath 3.1; it compiled as XPath 3.0 too. **Change:** compile
  such an expression as XPath 3.1, or write the call as `f(x)`.
- `oxixml-schematron`: the query binding `xslt3` is XPath 3.1 (XSLT 3.0 §5.4), so that it keeps `=>`, maps and
  arrays. The bindings `xpath3` and `xpath30` are XPath 3.0 and lose `=>`. Under the bindings of XPath 1.0 the
  syntax above is rejected. **Change:** use the binding `xslt3` for a schema with `=>`, and one of XPath 2.0
  or later for the syntax XPath 1.0 lacks.
- `oxixml-xslt`: a reference to a variable that is not in scope is the static error `XPST0008` (XPath 3.1
  §3.1.2, XSLT 3.0 §9.9) in every expression and pattern. It was reported when the expression was evaluated,
  so that a stylesheet with such a reference in a template it never used compiled. **Change:** declare the
  variable or remove the reference, also in templates that are never used. A host that supplies variables
  finds those it has to declare with `CompiledXPath::undeclared_variables`.
- `oxixml-xslt`: in a stylesheet with `version="1.0"` a number becomes the string XPath 1.0 §4.2 gives it,
  decimal digits at any magnitude, `Infinity` and `-Infinity`; it was `1.0E6`, `1.0E-7` and `INF`. This holds
  for `xsl:value-of`, `xsl:copy-of`, attribute value templates, `xsl:number`, `xsl:sort` and the string
  functions. A part of a later stylesheet that says `version="1.0"` keeps the exponent, as XSLT 3.0 §3.9.1 has
  it, and a literal there is an `xs:integer` or `xs:decimal`: `string(1000000)` is `1000000`. **Change:**
  expect decimal digits and `Infinity`, or say `version="2.0"` or higher for the exponent.
- `oxixml-xpath`: an XPath 1.0 expression converts an `xs:double` to a string in that way too, also for
  `oxixml-schematron` with a query binding of XPath 1.0. `StaticContext::with_exponent_numbers` asks for the
  form of later versions. **Change:** call `StaticContext::with_exponent_numbers` for the earlier form.
- `oxixml-xslt`: whether only the first item of a sequence counts is decided by the version of the element and
  not of the principal module (XSLT 3.0 §3.9), and for `xsl:value-of` without `separator`, attribute value
  templates, `xsl:number` and `xsl:sort` alone. The `select` of `xsl:attribute`, `xsl:comment`,
  `xsl:processing-instruction`, `xsl:namespace` and `xsl:message` has all items with `version="1.0"` too.
  **Change:** write `[1]` where only the first item is meant.
- `oxixml-xslt`: with `version="1.0"`, static expressions (`use-when`, static variables, shadow attributes)
  and the expressions of text value templates are XPath 3.1 without XSLT 1.0 behavior (XSLT 3.0 §9.7, §3.9.1):
  a text value template writes all items of a sequence and not the first alone. **Change:** write `[1]` where
  only the first item is meant.
- `oxixml-xslt`: a shadow attribute that refers to a static variable declared later is `XPST0008` (§9.6). It
  took the value of that variable. **Change:** declare the static variable before the element that uses it.
- `oxixml-xslt`: `xsl:try` does not catch an error that a global variable raises, since that is declared
  outside it (§8.3); an `xsl:try` within the variable does. A circularity met in one is no longer caught. An
  error of a global in the content of `xsl:message` or `xsl:assert`, which has no other effect, is not taken
  for an equal error after it, in the `xsl:try` or in a pattern. **Change:** put an `xsl:try` into the
  variable, or declare the variable inside of the outer one.
- `oxixml-xslt`: a global variable or parameter is evaluated when an expression first refers to it. An unused
  one costs nothing and raises nothing, its messages included; a circularity met from inside `xsl:try` is
  `XTDE0640` (§9.11) and no longer `XPST0008`. A chain of 1,000 globals that each refer to one declared later
  takes 3.3 ms instead of 11.2 s, in the order of their references 3.3 ms instead of 72 ms. A chain takes no
  more stack for its length, also where it leads through functions and templates. **Change:** refer to a
  global whose error or message is wanted, and catch `XTDE0640` where `XPST0008` was caught for a circularity.
- `oxixml-xslt`: the `as` of a static variable or parameter applies: its value is converted, or is `XTTE0570`,
  `XTTE0590` or `XTTE0600`, and a parameter without a value whose type needs one is `XTDE0050`. **Change:**
  correct the type or the value, and supply the parameters whose type needs a value.
- `oxixml-xslt`: an invocation that names no initial mode starts in the `default-mode` of the principal module
  (XSLT 3.0 §2.3.3). `#unnamed` as the initial mode asks for the unnamed mode. **Change:** pass `#unnamed` to
  `Parameters::with_initial_mode` for the unnamed mode.
- `oxixml-xslt`: text on the two sides of a comment or a processing instruction in the body of a template or
  function is one text node, so white space after the comment stays when there is text before it (§4.3).
  **Change:** put text whose white space matters into `xsl:text`.
- `oxixml-xslt`: only space, tab, CR and LF are white space around keywords, between names and in the text
  nodes that `xsl:strip-space` removes; a no-break space is not. The prefixes of `xsl:namespace-alias` may be
  padded. **Change:** remove no-break spaces that are not meant as content.
- `oxixml-xslt`: of two `xsl:strip-space` and `xsl:preserve-space` name tests of the same precedence and
  priority the one declared last counts (§4.4.2), not the first. **Change:** put the declaration that is to
  win last.
- `oxixml-xslt`: a character map includes the maps of the maps it uses, in whatever order they are declared,
  and a map of higher import precedence replaces what the one it overrides uses (§26.1). **Change:** put the
  mapping that is to win into the map of higher import precedence.
- `oxixml-xslt`: `xsl:assert` reads its `error-code` as `xsl:message` does, fails when its test raises an
  error, sends what it says as a message and passes it on as `$err:value` (§23.2). `xsl:message` and
  `xsl:assert` may have both a `select` attribute and content. **Change:** correct a test that raises an
  error, and expect the message of a failed assertion with the others.
- `oxixml-xslt`: a computed `cdata-section-elements` or `suppress-indentation` that holds something other than
  an EQName is `XTDE0030` (§2.2), not `SEPM0016`. **Change:** catch `XTDE0030` instead of `SEPM0016`.
- `oxixml-xslt`: with `version="1.0"`, `xsl:number` writes `NaN` for a value that is no number, infinite or
  empty, in its place of the format (§12.2): `NaN. ` with `format="1. "`. It wrote the value, or `0` for
  infinity. Without XSLT 1.0 behavior infinity is `XTDE0980` too, and -0.5 is 0 in every version. **Change:**
  test for an empty, infinite or non-numeric value before `xsl:number` if the output is not to have `NaN`, or
  the transformation is not to fail.
- `oxixml-xslt`: `fn:transform` works in `use-when`, and resolves a relative `stylesheet-location` or
  `stylesheet-base-uri` against the static base URI of the call, not that of the principal module. **Change:**
  give an absolute `stylesheet-location`, or one relative to the module that holds the call.
- `oxixml-schematron`: `pattern/@documents` applies a pattern to the documents it names, and
  `Compiled::with_document_resolver` supplies them (also to `doc()`); the attribute was ignored, and the
  pattern applied to the document being validated. SVRL has the document in `active-pattern/@documents`.
  **Change:** supply the documents with `Compiled::with_document_resolver`, without which validation ends with
  the new error `SchematronError::Document`, or remove the attribute.

#### Results: XSL-FO

- `oxixml-fo`: character data between two tags is one text node; comments, processing instructions and CDATA
  sections no longer divide it. Only XML white space (space, tab, CR, LF) counts as blank, so a no-break space
  is content, and an error where character data is not allowed. **Change:** join no adjacent text nodes any
  more, and do not take a no-break space for blank.
- `oxixml-fo`: a reference to an external entity, or to one the document does not declare, is an error; it
  used to vanish from the text. **Change:** declare the entity in the internal subset, or write its text.
- `oxixml-fo`: the replacement text of an entity is held to the constraints of the document: an undeclared
  prefix or a duplicate attribute in it was accepted. **Change:** declare the prefix, or remove the duplicate
  attribute.
- `oxixml-fo`: computed values that now follow XSL 1.1:
  - a `margin-*` written on the object takes precedence over the corresponding indent (§5.3.2);
  - `fo:table` is not a reference area, so an inherited indent is added to its margin; `fo:table-caption`,
    `fo:external-graphic` and `fo:instream-foreign-object` are (§6.7.3, §6.7.5, §6.6.5, §6.6.6);
  - a maximum below the optimum is raised to it, and a minimum above is lowered (§5.11);
  - a border width is zero only when the style is `none` in both the relative and the absolute spelling;
  - an absolute property written on the object determines all components of the relative one (§5.11);
  - `bolder` and `lighter` become a number on the scale of CSS Fonts;
  - `label-end()` and `body-start()` keep percentages for layout; `label-end()` was `Absent` without a known
    reference width;
  - a percentage in a `margin-*` keeps its reference value in the `space-*` derived from it;
  - the implied `column-number` follows the `column-number` of the preceding cell or column, and starts at 1
    after `ends-row` and at `starts-row` (§7.28.8);
  - `merge-property-values()` falls back to the value of the parent (§5.10.4);
  - `RefineOptions::initial_font_size` is the length of `medium`, as documented; it had no effect on the
    keyword.
  **Change:** remove what corrected the earlier values, in stylesheets and in the formatter. A formatter that
  resolved `label-end()` and `body-start()` itself, or margins after refinement, takes the computed value and
  gives `Measure::resolve` the reference width.
- `oxixml-fo`: computed values that now follow XSL 1.1:
  - `baseline-shift` in percent refers to the line height of the parent (§7.14.3); it was 1.2 times the font
    size of the object. `alignment-adjust` in percent is a length if the line height, the font size of an
    `fo:character` or the height of a graphic is known (§7.14.1). A percentage of a `normal` line height stays
    one;
  - a length or a percentage as `line-height` has the precedence `force` and the conditionality `retain`, and
    a component of `line-height` on top of a number or of `normal` no longer makes the others zero (§7.16.4);
  - `font-stretch="wider"` and `"narrower"` are a step from the parent (§7.9.5);
  - `size="landscape"` and `"portrait"` set the page width and height (§7.31.21); they meant `auto`;
  - only the region of `xml:lang` is a `country`: `zh-Hant-TW` gave `Hant-TW`. Without a region it is `none`;
    it was that of the parent (§7.31.24);
  - a component with `inherit` is that of the parent; it was ignored;
  - a percentage that a function takes from another property for `font-size` or `line-height` is one of the
    font size, and the result a length;
  - negative dimensions, also `min-height`, `max-height`, `min-width` and `max-width`, `column-gap` and
    `extent` are zero, and counts such as `column-count` and `initial-page-number` are rounded to an integer
    of at least 1;
  - `from-parent(font-size)` on the root is a length and not `medium`.
  **Change:** as above. To keep the earlier result, write a length for `baseline-shift` and `size="auto"`.
- `oxixml-fo`: `font="caption"` and the other system fonts no longer make the font properties `Absent`. They
  have their initial values, and a warning says so (see Added). **Change:** describe the fonts in
  `StyleScope::function`, or read the warning in `FoTree::warnings`; do not test the font properties for
  `Absent`.
- `oxixml-fo`: values that are errors now, as the definitions of the properties have it:
  - negative widths of borders and change bars, paddings, `font-size`, `line-height`, `height`, `width` and
    `border-separation`;
  - a `font-weight` outside of 100 to 900;
  - an expression with an infinite result or none, `1pt div 0`, and a length beyond `Length::MAX`,
    2147483.647pt;
  - an empty shorthand, `font-family`, `voice-family`, `language`, `country`, `script` or `text-align`;
    `border=""` meant `border="none"`;
  - a property value function whose value is not of a type that the property has, such as
    `color="from-parent(font-size)"` or `margin-top="from-parent(space-before)"` (§5.9.12), or whose argument
    is a shorthand or not a property (§5.10.4). The argument was ignored if it was unknown;
  - `proportional-column-width()` for anything but `column-width` (§5.10.4);
  - `.conditionality` other than `discard` and `retain`, `.precedence` other than `force` and a number;
  - two widths, styles or colours in `border`; a single length, an empty part or a colour between the lengths
    in `text-shadow`.
  **Change:** correct the value; for `border=""` write `border="none"`.
- `oxixml-fo`: `PropertySpec::percent_base` names what a percentage refers to for `alignment-adjust`,
  `block-progression-dimension`, `inline-progression-dimension`, `height` and `extent`, the last with the new
  variant `PercentBase::PageViewport`. It was `PercentBase::None`. **Change:** remove a special case for these
  properties.
- `oxixml-fo`: `ResolvedProperties::from_pairs` keeps the last of several values for a property, as
  documented; it kept the first. **Change:** put the value that is to win last.
- `oxixml-fo`: an error inside the XML or document type declaration is reported where it is, and offsets count
  a byte order mark, so that they index the text given to `FoDocument::parse`. **Change:** do not add the
  length of the byte order mark to an offset.

#### Results: RDF and SPARQL

- `oxixml-trix`: an error inside a declaration is reported where it is, and offsets count a byte order mark,
  so that they index the input as given. **Change:** do not add the length of the byte order mark to an
  offset.
- `oxixml-rdfxml`: `buffer_position` counts a byte order mark. **Change:** do not add its length.
- `oxixml-rdfxml`: the parser refuses every document that is not well-formed or breaks a constraint of
  Namespaces in XML, also inside `rdf:parseType="Literal"`. `RdfXmlParser::lenient` skips these checks.
  **Change:** correct the document, or call `RdfXmlParser::lenient`.
- `oxixml-rdfxml`: entity declarations between `'`, external ones, comments in the internal subset and
  `&#38;#38;` are read as XML 1.0 has them, the first declaration of an entity is binding, and the texts of
  all entities take at most 10 MiB; ten nested declarations could take all memory. **Change:** write long
  texts out instead of declaring entities for them.
- `oxixml-rdfxml`: a `lenient` parser limits the text the references to entities stand for to ten times the
  input read, or 10 MiB if that is more; 5 MB could ask for any amount. Without `lenient` nothing changes.
  **Change:** as above; no option raises this limit.
- `oxixml-io`, `oxixml` and `oxixml-cli` with `rdf-12`: RDF/XML is read and written as RDF/XML 1.2, as the
  feature is forwarded to `oxixml-rdfxml` (see Added); it was 1.1. `rdf:annotation`, `rdf:annotationNodeID`
  and `rdf:version` are no longer names of properties or nodes, `rdf:parseType="Triple"` is no XML literal,
  and where `rdf:version` is 1.2 or greater `its:dir` is a base direction and no property. **Change:** rename
  such properties, and expect triple terms and directional strings; a build without `rdf-12` keeps RDF/XML
  1.1.
- `oxixml-rdfxml`: the serializer no longer declares `xmlns:its` in every document. It declares the prefix
  when it is given with `with_prefix`, and only for its own namespace. **Change:** call `with_prefix` with the
  prefix and the namespace of ITS to have the declaration.
- `oxixml-rdfxml`: the serializer refuses the predicates `rdf:aboutEach`, `rdf:aboutEachPrefix` and
  `rdf:bagID`, which the parser rejects; writes a type whose IRI does not end in an XML name as an `rdf:type`
  property, not as an element `<oxprefix:>`; names no element with the prefix `xmlns`; and ignores a prefix
  that Namespaces in XML does not let it declare. **Change:** write such triples in another format, or rename
  the predicate; read `rdf:type` properties as well as typed elements.
- `oxixml-turtle`: with `rdf-12`, a triple term nested more than 128 deep is an error in every format, as in
  the term parser of `oxixml-model`; 200,000 levels overflowed the stack (Turtle, TriG, N-Triples, N-Quads).
  **Change:** nest less deeply; the limit is fixed.
- `oxixml-sparql-results`: the XML reader refuses every document that is not well-formed, and reads the
  document of a boolean result to its end. The constraints of Namespaces in XML stay unchecked, as before.
  **Change:** correct the document. A stream that goes on after a boolean result has to be cut there.

#### Results: `oxixml-cli`

- `oxixml-cli`: every command reads an XML document, stylesheet, schema or catalog in the encoding it
  declares; `fmt`, `canon`, `query`, `transform` and `svg` read UTF-8 only. `fmt` writes UTF-8 and changes the
  declaration to say so. A document in an unknown encoding (`UTF-32`, `UTF-7`, …) is refused, no longer read
  as UTF-8. **Change:** convert a document whose encoding is unknown to UTF-8, and expect UTF-8 from `fmt`.
- `oxixml-cli`: `lint` accepts a reference, in an attribute value, to an entity that only the unread external
  DTD can declare (XML 1.0 §4.1, WFC: Entity Declared; W3C `sun/valid/not-sa03`), as it does in content.
  `lint`, `validate --dtd` and `validate --schematron` reject two attributes whose namespaces are equal once
  normalized by the types the internal subset declares (W3C `rmt-ns10-012`). `lint` now names the class of a
  problem (`ill-formed document: …`), as `validate` does. **Change:** remove one of the two attributes, and
  look for `ill-formed document:` in the messages of `lint`.
- `oxixml-cli`: `validate --dtd` honours `--catalog`, `--base` and `--xinclude`, and `validate --schematron`
  honours `--xinclude`; they were ignored without a word. The document XInclude processing makes has no lines
  of its own, so problems in it are reported without a position. A file the catalog gives for a system
  identifier is not read when its path has a `..`: an entry that rewrites a prefix keeps the rest of the
  identifier, which the document chose. **Change:** leave these options out where they are not meant.
- `oxixml-cli`: `validate --dtd` keeps the name in the instance's document type declaration, so that an
  instance whose document element is another one is not valid (XML 1.0 §2.8, VC: Root Element Type); it was
  `valid`. **Change:** name the document element in the document type declaration of the instance.

### Added

- `oxixml-xslt`: `output-version` on `xsl:result-document`, which overrides the `version` of `xsl:output`
  (XSLT 3.0 §25.1); it was `XTSE0090`.
- `oxixml-xpath`: `CompiledXPath::atomic_string`, `atomic_string_value_10`,
  `StaticContext::with_exponent_numbers` and `has_exponent_numbers`.
- `oxixml-fo`: `refine_element` and `StyleScope` refine one object at a time, without a `FoTree`.
- `oxixml-fo`: `Linear`, `Value::Linear` and `Value::ColumnWidth` hold sums such as `100% - 32pt` and `1in +
  proportional-column-width(1)`.
- `oxixml-fo`: `FoError::MixedPercentages` and `FoTree::warnings` report a computed value that adds
  percentages of different reference values and is therefore approximated.
- `oxixml-fo`: the colour names of SVG, percentages in `rgb()`, `cmyk()`, `Color::cmyk`, and the profile name
  `#CMYK` in `rgb-icc()`.
- `oxixml-fo`: unquoted URIs in `src` and `external-destination`.
- `oxixml-fo`: `Extensions`, notations beyond XSL 1.1 that are off unless `RefineOptions::extensions` asks for
  them: colour names in any case, `#rgba`, `#rrggbbaa`, `rgba()` and `fop-rgb-icc()`; the unit `ex`; `calc()`;
  `text-decoration` on every formatting object; the `script` in `xml:lang`.
- `oxixml-fo`: `Color::rgba`, `Color::alpha`, `Color::ALPHA_PROFILE` and `Color::from_hex_with_alpha`. A
  colour that is not opaque is a `Color::RgbIcc` with a profile name of its own, so `Color` has no new
  variant.
- `oxixml-fo`: `StyleScope::function` evaluates functions that refinement does not know, such as
  `linear-gradient()`, and describes system fonts. `FoError::SystemFontUnavailable` is the warning about a
  system font that nobody described; `FoError::is_warning` tells warnings from errors.
- `oxixml-fo`: `text-shadow="red 1pt 2pt, 3pt 4pt 5pt"` (§7.17.5), a list with a list for each shadow. Commas
  between the parts of a shadow, the only notation that was read, still give one flat list.
- `oxixml-fo`: `PercentBase::AreaHeight`, `Space::line_height` and `Length::MAX`.
- `oxixml-fo`: property value functions for components, `space-before.optimum="from-parent()"` and
  `"from-parent(space-after.maximum)"` (§5.9.12).
- `oxixml-fo`: white space around the slash in `font="12pt / 14pt serif"`.
- `oxixml-fo`: `max(1pt, 2pt)` and other expressions as the width in `border` and its parts.
- `oxixml-infoset`: `XdmError::position`, the line and column of an error in a document, whether or not the
  parse records source positions.
- `oxixml-xpath`: `ResourceError` and `DocumentResolver::document_result` tell a document that is not there
  from one that is refused, unreadable, or not well-formed; `TextRetrievalError::Refused`.
- `oxixml-xslt`: `Resolver::document_result`, `stylesheet_result` and `unparsed_text_result`, with default
  implementations on top of the existing methods, do the same for `document()`, `doc()`, `unparsed-text()`,
  `xsl:include`, `xsl:import` and `fn:transform`. The error message gives the reason, with the position of a
  well-formedness error.
- `oxixml-xslt`: `FileResolver::with_external_entities` reads external entities, parameter entities among
  them, and the external DTD subset, inside the directory.
- `oxixml-xslt`: `XsltError::messages` keeps what a transformation said before it failed,
  `Parameters::with_message_sink` calls the host with every message while the transformation runs, and
  `Transformation::message_records` gives each message its location and whether it terminates.
- `oxixml-xslt`: `Parameters::with_node_origins` keeps, for every node of the result, the location of the
  instruction that made it and of the source node being processed; `ResultTree::origin` answers with a
  `NodeOrigin`, also for nodes that were built in a variable and copied from there.
- `oxixml-fn`: `exslt::registry` has the functions of EXSLT Common, Math, Sets, Strings, Regular Expressions
  and Dates and Times, and `node-set` under the names of Microsoft and Xalan. They are there for a host that
  asks: `StaticOptions::with_functions(exslt::registry())`. No function writes files; `dyn:evaluate` and
  `func:function` are not provided.
- `oxixml-xpath`: `XPath::compile_shared` compiles against an `Arc<StaticContext>` that several expressions
  use, and `StaticContext::with_shared_functions` takes a library that several contexts use.
- `oxixml-xpath`: `XPathError::unbound_prefixes` lists every prefix of an expression that the static context
  does not bind; the message of `XPST0081` names them all. `XPath::compile_derived` compiles text that a host
  has put together, against a shared static context.
- `oxixml-schematron`: `Compiled::warnings` lists the rule contexts, or alternatives of one, that match no
  node in any document, such as `a = 'x'`.
- `oxixml-xpath`: `CompiledXPath::undeclared_variables` lists the variables that an expression leaves to its
  host.
- `oxixml-xpath`: `VariableResolver` and `DynamicContext::with_variable_resolver` supply the values of
  variables on demand; `DynamicContext::resolve_variable` is what a variable reference evaluates to.
- `oxixml-xpath`: `calling_static_context` and `dynamic_call_depth` tell a host function where it was called
  from.
- `oxixml-infoset`: `ExternalEntity` has the fields `base_uri` and `document_uri` and the method `location`,
  so a resolver can follow a chain of entities (XML 1.0 §4.2.2). The type is `#[non_exhaustive]`.
- `oxixml-infoset`: `FileEntityResolver::with_document_directory`, for documents whose entities are outside
  their own directory, such as the modules of DocBook XSL.
- `oxixml-xml`: namespace declarations that a document type declaration supplies as attribute defaults
  (`<!ATTLIST fo:root xmlns:fo CDATA #FIXED "…">`). With `Config::check_well_formedness`, `NsReader` applies
  those of the internal subset; a program that has read the external subset supplies its declarations with
  `NamespaceResolver::add_default`. Such a prefix was refused as unknown. Defaults count towards the
  declarations one start tag may make.
- `oxixml-dom` and `oxixml-sax`: the limit on the namespace declarations of one start tag can be set
  (`BuilderOptions::with_max_namespace_declarations`, `XMLReader::set_max_namespace_declarations`), and bytes
  transcoded to UTF-8 already can be read whatever encoding they declare (`build::parse_utf8_reader` and its
  `_with` and `_with_resolver` forms, `XMLReader::parse_utf8`).
- `oxixml-sax`: the prefix mappings that the internal subset supplies as attribute defaults are reported, with
  `check_well_formedness` set. `NamespaceResolver::defaults_of` lists them.
- `oxixml-dtd`: documents of XML 1.1: its line ends, its control characters and `RestrictedChar`, in the
  document, the DTD and external entities. `DocumentValidator` takes the version from the document,
  `DtdParser::with_xml_version` sets it.
- `oxixml-xml`: `NsReader::entity_reader` reads the text of an external parsed entity with what the document
  says where it refers to it: the namespace bindings, the declarations of the internal subset, the version,
  the configuration and the limits on expansion.
- `oxixml-support`: `fs::read_within` reads a regular file of bounded size from below one directory.
- `oxixml-dtd`: `ValidationOptions::namespace_valid` reports a colon in a value of type `ID`, `IDREF(S)`,
  `ENTITY`, `ENTITIES` or `NOTATION` (Namespaces in XML 1.0 §7) as `ValidityErrorKind::ColonInValue`. Off by
  default.
- `oxixml-xml`: `Reader::byte_order_mark_len`, what to add to the positions of a reader to get an offset into
  the input as given. `Reader::error_position` of an error in the grammar of the XML or document type
  declaration is where the grammar is broken; it was the end of the declaration.
- `oxixml-rdfxml`: `rdf-12` feature, forwarded from `oxixml-io`, the facade and the CLI: `its:dir`,
  `rdf:parseType="Triple"`, `rdf:annotation`, `rdf:annotationNodeID` and `rdf:version` are read, and triple
  terms and directional language-tagged strings written, after the RDF/XML 1.2 Working Draft of 10 December
  2026. A build with it no longer refuses to write either term.
- `oxixml-relaxng`: `RelaxNg::validate_reader` reads UTF-16 and every other encoding of `oxixml-encoding`, as
  the byte order mark or the encoding declaration of the document says.
- `oxixml-turtle`: with `rdf-12`, the N3 parser reads triple terms, `<<( s p o )>>`, wherever an expression
  may stand, by the production `tripleTerm` of RDF 1.2 Turtle (Working Draft of 18 December 2026); N3 itself
  does not define them. A variable, a formula or a collection inside is an error.
- `oxixml-rdfxml`, `oxixml-trix`: a document that declares another version 1.x of XML is read as one of 1.0
  (XML 1.0 §2.8); it was refused. `oxixml-fo` reads such a document as before.
- `oxixml-cli`: `validate --dtd-root <DIR>` reads the files of `--dtd` from below a directory that holds the
  DTD, so that both the DTD and the instance may refer to files beside their own directory (W3C
  `sun/valid/ext02`).

### Fixed

- `oxixml-fo`: an expression with many operators, `1pt + 1pt + …`, no longer overflows the stack. Chains are
  evaluated and dropped by a loop.
- `oxixml-fo`: `refine_element` evaluates only what is specified. Initial and inherited values are shared
  between objects; they were computed or copied for about 130 properties of each object. It takes about a
  tenth of the time for objects with one attribute and a fifth for objects with many.
- `oxixml-fo`: error messages quote the stylesheet, ``trailing `2pt` ``, and not the tokens of the parser, and
  name what a colour or a number should have been instead of ``is not one of []``.
- `oxixml-xslt`: `key()` with a key of `version="1.0"` compares strings (§20.2.2, XSLT 1.0 §12.2): `key('k',
  4)` found nothing. A number has the string that `string()` gives it in that module.
- `oxixml-xslt`: a namespace declaration that an inner element replaced is written again where an element
  further in has it back; the result was not namespace-well-formed or in another namespace.
- `oxixml-xslt`: `undeclare-prefixes="yes"` writes `xmlns:p=""` when the output is XML 1.1; it did nothing.
- `oxixml-xslt`: `#x7F` to `#x9F` and `#x2028` are written as character references by the `xml` method in
  every version, and outside of CDATA sections (Serialization 3.1 §5); read as XML 1.1 they were line ends.
- `oxixml-xslt`: a serialization parameter of `xsl:output` or `xsl:result-document` can be given by a shadow
  attribute, `_method="{$m}"` (§3.13.2); it was ignored.
- `oxixml-infoset`: a document that declares XML 1.1 may undeclare a prefix with `xmlns:p=""` (Namespaces in
  XML 1.1 §5), unless `ParseOptions::namespaces_version` says otherwise.
- `oxixml-testsuite`: the XML Signature runner expected ECDSA to be unsupported. It asks for core validity
  over P-256 and P-384 now, as the driver of `oxixml-dsig` does: 45 of 45.
- Conformance, 28 December 2026: XSLT 3.0 7377/7448, 71 failed (7348/7428 with the same suite before 0.1.4),
  QT3 and XSTS as before. `date-018` is a new entry of the ledger: it fixes a date that has passed.
- `oxixml-schematron`: a schema keeps its namespaces once. Compiling n namespaces and n rules costs in
  proportion to n rather than n² (4,000 of each: 1,033 ms before, 39 ms now), and an alternative that writes
  many prefixes of one namespace is compiled once (4,000 alternatives with 20 prefixes of the XML Schema
  namespace each: 1,822 ms before, 293 ms now).
- `oxixml-schematron`: a rule context such as `-a | b` compiles; `a | -1` does under the bindings of XPath 2.0
  and later, where a sign is allowed there. They were `XPST0003`.
- `oxixml-xpath`: wildcards with letters outside ASCII, `é:*` and `*:ü`, are read correctly.
- `oxixml-fo`: character references, the predefined entities and entities of the internal DTD subset are
  replaced in text, and the latter in attribute values too. An entity may contain markup. The expansion limits
  of `oxixml-dtd`, a new dependency, apply.
- `oxixml-fo`: `from-table-column()` works on the `fo:table-cell` itself, for columns with
  `number-columns-repeated`, and, like the other property value functions, on compound properties and
  shorthands.
- `oxixml-fo`: spaces inside an expression do not divide the value of a shorthand.
- `oxixml-fo`: an error in the value of a shorthand names the shorthand.
- `oxixml-xslt`: `FileResolver` reads `file:/path` and `file://localhost/path`, and the document URI of a file
  whose name needs percent-encoding is a URI.
- `oxixml-xslt`: `FileResolver` decodes documents in the encoding they declare and texts in the encoding
  `unparsed-text()` names, with `FOUT1190` and `FOUT1200` for those it cannot decode. It read UTF-8 only and
  reported anything else as missing.
- `oxixml-xslt`: `$err:module` is the module the failing instruction is in, also when that one was included or
  imported, and `$err:line-number` and `$err:column-number` are known for every instruction.
- `oxixml-xslt`: a message in a global variable that is evaluated again, because it depends on one declared
  later, is no longer repeated.
- `oxixml-xslt`: a source document keeps its line and column numbers when `xsl:strip-space` applies to it.
- `oxixml-xslt`: the elements of a stylesheet share one static context for equal settings instead of keeping
  one each. Compiling the DocBook XSL 1.79.2 stylesheet for XSL-FO takes 129 MB of peak memory instead of 925
  MB, and about 0.4 s instead of 1.1 s.
- `oxixml-xpath`: `a and b and …`, `or`, `!`, predicates, `?` and calls of a call's result are evaluated in a
  loop, as are any number of variables of one `for`, `let`, `some` or `every`, and a chain of variables is
  freed in one. Before, about 3,500 operators or 40,000 variables overflowed a 2 MiB stack, which ends the
  process. An expression that still nests too deeply is `XPDY0130`.
- `oxixml-xpath`: the operators are parsed by precedence climbing instead of one function a level. In a build
  without optimization 30 nested parentheses need 370 KiB of stack instead of 2.1 MiB.
- `oxixml-xslt`: a template that ends in `xsl:call-template` or `xsl:apply-templates`, also within `xsl:if`
  and `xsl:choose`, is left before the call is made. Recursion of that shape takes no stack and may go on for
  a million calls (`XTDE0640` after that); before, it failed after about 200 with default parameters.
  `Parameters::with_recursion_limit` counts these calls as it did.
- `oxixml-xslt`: recursion that has to come back takes less than half of the stack it took: on a thread of 2
  MiB, 545 levels of a named template fit instead of 211, and 288 of `xsl:apply-templates` instead of 118.
- `oxixml-xslt`: compiling a stylesheet takes less stack for each level its elements nest: on a thread of 2
  MiB, 33 levels fit instead of 22 in a build without optimization, and about 400 instead of 350 in one with
  it.
- `oxixml-xslt`: user-defined data elements are ignored whatever they contain (§3.7.3).
- `oxixml-xslt`: braces with nothing between them, or only white space and comments, are allowed in value
  templates and stand for nothing (§5.6).
- `oxixml-xslt`: an error in an expression within a pattern keeps its code in patterns with parenthesized
  steps, `intersect` or `except`; it was `XTSE0340`. A pattern that nests too deeply says so.
- `oxixml-xslt`: `$err:value` holds the error object of `fn:error`.
- `oxixml-infoset`: an `xml:base` within an external entity holds for all of its element's content. Every
  second level below it had the base URI of the entity.
- `oxixml-xslt`: a function item made from `key`, `system-property` or an availability function expands a
  prefix with the namespaces in scope where the item was made, not where it is applied (XPath 3.1 §3.1.6).
- `oxixml-xslt`: `current-output-uri()` is empty in the body of `function() { … }` (§25.3.1).
- `oxixml-xslt`: the static base URI of an element that an external entity contributes to a stylesheet is that
  of the entity (§5.4.3).
- `oxixml-xslt`: a pattern rooted at a call whose arguments read the node it is evaluated from, such as
  `fn:id(string(@ref))` — which this processor accepts with the prefix `fn` beyond the grammar — is evaluated
  from every node of the tree, as §5.5.3 defines, with that node's position and the number of nodes; it used
  to be evaluated once, from the root. An error raised from one node no longer keeps the nodes selected from
  the others from matching.
- `oxixml-xslt`: matching siblings against a step whose predicates count positions, such as `item[1]` or
  `item[@k = 3][1]`, takes time linear in their number, and so does `(/list/item | x)[1]`; both were
  quadratic.
- `oxixml-xquery`: compiling a module takes time in proportion to what its prolog declares and refers to.
  Finding the private functions, checking the calls to them and the variable references, and the duplicate
  checks of a prolog each read all the declarations again for every one of them: a module of 4,000 functions
  and as many variables compiled in 777 ms and now does in 55 ms. The expressions of a module share its static
  context instead of copying it.
- `oxixml-infoset`: comparing an `xs:double`, an `xs:float` or an arbitrary-precision number as a map key no
  longer goes through decimals whose normalization divided once per trailing zero (1,000 comparisons of a
  4,900-digit number: 272 ms before, 1.2 ms now; of a subnormal double: 3.05 s before, 0.13 ms now).
- `oxixml-infoset`: an unparsed entity no longer replaces an earlier declaration of the same name, and a `[`
  in a system identifier no longer hides the internal subset.
- `oxixml-xml`: the messages of `NamespaceError` quote a name once (`unknown namespace prefix "q"`, where they
  had `'"q"'`).
- `oxixml-xml`: `NsReader::read_to_end`, `read_text` and their buffered and asynchronous forms close the
  namespace scopes of descendants read before the skip. Each such element left a scope open, so a document was
  refused as nested deeper than 1,024 after about 1,020 of them.
- `oxixml-encoding`: the WHATWG label `unicodefeff` names UTF-16LE.
- The documentation of private items builds without a warning in `oxixml-xml`, `oxixml-encoding`,
  `oxixml-support`, `oxixml-infoset`, `oxixml-html` and `oxixml-sax`.
- `oxixml-dtd`: a character reference in the replacement text of an entity is not taken for a `<`, so
  `<!ENTITY less "&#38;#60;">`, the form XML 1.0 §4.6 gives, may be used in an attribute value.
- `oxixml-dtd`: entities being expanded are kept on the heap, so no value of `ExpansionLimits::max_depth`
  makes nested entities overflow the stack. The limits themselves are unchanged.
- `oxixml-dtd`: every error `DocumentValidator` returns says where in the document it is; validity errors, and
  fatal ones met in content, were all at line 1, column 1. A fatal error in the external subset has `[dtd]` as
  the outermost entry of its `entity_stack`. `DtdParser` locates violations in declarations.
- `oxixml-dtd`: `FilesystemResolver` opens files without waiting, so a FIFO that takes the place of a file
  after the resolver has looked at it cannot block it (Linux, Android, Apple systems and the BSDs).
- `oxixml-dom`: with the well-formedness checks on, an external entity could not refer to an entity the
  document declares, use a prefix that an attribute default declares, or use the characters XML 1.1 adds. With
  or without them, one could not be read where more than 256 namespace declarations were in scope.
- `oxixml-xml`: checking entities nested n deep in content takes memory in proportion to n, no longer to its
  square. With the depth limit of the caller raised, 8,000 levels took 1.8 GB in `oxixml-dtd`, and 30,000 took
  158 s; 30,000 now take 0.7 s and 55 MB.
- `oxixml-dtd`: attributes are looked up by index, so validating an element with many declared and written
  attributes no longer takes quadratic time (2,000 attributes on 20 elements: 124 to 14 ms).
- `oxixml-support`: `LineColTracker::advance` takes 22 to 38 % less time on chunks of 1 to 4 bytes, and SAX
  parsing of bare elements 7 % less.
- `oxixml-sparql-results`: the well-formedness checks make the XML reader slower. A result with one short IRI
  takes about 1.0 µs (0.55 µs in 0.1.3), and one of 20,000 namespace declarations on one element 230 ns (190
  ns in 0.1.3, 19 ns in 0.1.2). Without the checks a declaration takes 74 ns.
- `oxixml-rdfxml`: an XML literal is well-formed: it declared a prefix twice, copied references to entities of
  the document type declaration, and kept `"` in a value it put between `"`.
- `oxixml-rdfxml`: `&` in a namespace name is read; it was an error or lost a level of escaping. A namespace
  name that the encoding of the document cannot spell is read as written.
- `oxixml-rdfxml`: the refusal of a character that XML does not allow says whether it is in an IRI, a blank
  node label, a language tag or a literal value.
- `oxixml-relaxng`: a schema error about an attribute that is not allowed or has a bad value is located at the
  attribute, no longer at its element; one about a datatype at its name, its parameter or the declaration of
  its library, also in the compact syntax, where it was at the end of the pattern.
- `oxixml-schema`: an assertion over a deeply nested instance no longer overflows the stack of a thread in a
  debug build.
- `oxixml-turtle`: with `rdf-12`, the object of a triple term or a reified triple may be a long string,
  `"""…"""`, in Turtle and TriG.
- `oxixml-cli`: with `rdf-12`, `sparql --parse` reads SPARQL 1.2 (Working Draft of 22 December 2026), triple
  terms and directional literals included; it read SPARQL 1.1.

## 0.1.3 - 2026-12-08

### Breaking

Each of these changes what a correct call answers, which inputs are accepted, or which stylesheets and schemas compile,
and names the rule it now follows.

- `oxixml-xml`: the namespace well-formedness check reports a colon in a name that Namespaces in XML 1.0 §7 requires to
  be an `NCName` as the new `WellFormedError::InvalidNcName`, naming that production; it used to be `InvalidQName`,
  naming `QName`, so `<?se:choice x?>` now reads "`se:choice` does not match the `NCName` production". The names checked
  are a processing instruction target, the name an entity or notation declaration declares, the notation an `NDATA`
  clause or a `NOTATION` attribute type names, and the entity a reference names: `&name;` in content, in an attribute
  value, in an attribute default or in an entity value, and `%name;` in the internal subset. A target in the internal
  subset, the notations of `NDATA` and `NOTATION`, `%name;`, and `&name;` outside content were not checked before, so
  `<!DOCTYPE d [<?a:b?>]>` and `<!DOCTYPE d [<!ENTITY e '&a:b;'>]>` are no longer namespace-well-formed. A reference in
  content whose name is not even a `Name`, such as `&.e;` or `& e;`, is now reported as `InvalidName`, as it is without
  namespace processing, where it used to be `InvalidQName`.
- `oxixml-xml`: with the `encoding` feature, a document read one byte per character whose declaration names UTF-16,
  under any label of it (`UTF-16`, `UTF-16LE`, `UTF-16BE`, `ucs-2`, `unicode` and the others the encoding table knows),
  is read as UTF-8, `check_well_formedness` or not, as `DecodingReader` output is; it was decoded as UTF-16, so such a
  document in ASCII, which XML 1.0 §4.3.3 makes a fatal error (W3C rmt-e2e-61, an errata case the conformance harnesses
  skip), was rejected and is now read. `oxixml lint` and `validate` refuse it, whichever of those labels it uses.
- `oxixml-xml`: a `Deserializer` reads at most 128 nested elements, `de::DEFAULT_MAX_DEPTH`, whatever its reader allows,
  and refuses a document nested more deeply with a `DeError::Custom` that names the limit; `Deserializer::max_depth`,
  new, sets another limit. This holds for every entry point: `de::from_str`, `de::from_reader`, and the `Deserializer`
  made by `from_str`, `from_str_with_resolver`, `borrowing`, `borrowing_with_resolver`, `from_reader`, `with_resolver`,
  `buffering` or `buffering_with_resolver`. The elements counted are those the deserializer is inside, each from the
  start tag it takes to the end of the element: an element it skips, such as an unknown field, counts as one level and
  nothing inside it counts, and elements read ahead and kept to be read later, as `overlapped-lists` keeps those between
  the items of a list, count only once they are read. Until now only the reader's `max_element_depth`, 1,024 by default,
  bounded the nesting; it still applies. The limit bounds the recursion, not the stack it takes: each level is a call of
  the target type's `Deserialize` implementation, whose frame depends on the type and on the build profile. On a thread
  with a 2 MiB stack, the default for a spawned thread, a type of fifteen fields with a list of children of its own type
  overflowed it at about 950 nested elements in a release build and 150 in a debug build, so a crafted document could
  abort the program; the limit now stops such a document first. Heavier types overflow sooner, in a debug build below
  the limit, at the same depths as before: a type of forty optional string fields with such a list at 63 nested
  elements, an untagged enum of twenty such fields with an optional child of its own type at 126. A program reading such
  types on a small stack lowers the limit with `max_depth`. Keeping the count costs about 11 % on a document of many
  small elements.
- `oxixml-infoset`: `same_key_hash` is keyed with a key drawn at random once per process, so its values differ from one
  process to the next; within a process they stay stable and consistent with `same_key`. Do not store them or compare
  them across processes. The iteration order of `XdmMap` (insertion order) and its equality are unchanged.
- `oxixml-dtd`: a reference to an undeclared entity in a document with no DTD, with only an internal subset free of
  parameter entity references, or with `standalone="yes"` is now `Error::Xml` (WFC: Entity Declared), no longer an
  `EntityNotDeclared` validity error or a `StandaloneViolation`.
- `oxixml-dtd`: `FilesystemResolver` reads only regular files, and at most 40 MiB of one,
  `FilesystemResolver::DEFAULT_MAX_FILE_SIZE`, unless `with_max_file_size`, new, sets another limit (`max_file_size`
  reads it). A FIFO, a device, a socket or a directory is refused as `ResolverError::Unavailable`: the type is checked
  on the path before the file is opened, so that a FIFO no longer makes resolution wait for a writer, and on the file
  once it is open (a FIFO put in the file's place between the two checks would still make the open wait). A larger file
  is refused once one byte more than the limit has been read, and a file read is no longer copied. The limit is four
  bytes for each character the default `ExpansionLimits` let expansions produce, and it applies to the external subset
  too, which those limits do not bound: `validate --dtd` refuses a DTD file larger than 40 MiB, which it read before. An
  entity naming a FIFO made `validate --dtd` wait for ever, and one naming a 400 MiB file took it 844 MB of memory
  before it was refused for its expansion; both are now refused at once, the second with 48 MB.
- `oxixml-schematron`: a `let` that is a child of `pattern` is evaluated once per document, with the document node as
  its context, as a schema's or a phase's is (ISO/IEC 19757-3 §5.4.5). It used to be evaluated at every rule firing with
  the rule's context node, so a pattern-level `let` that relies on the rule context has to move into the `rule`. (#6)
- `oxixml-schematron`: under the `xslt2` and `xslt3` query bindings a dynamic or type error raised while a rule
  `context` is matched against a node means that the node does not match (XSLT 3.0 §5.5.4; XSLT 2.0 §5.5.4's recovery
  action), so a later rule of the pattern can take the node; validation used to fail. Each `|` or `union` alternative is
  then matched on its own, so an error in one leaves the others matching: `doc('missing.xml')//a | b` fires on the `b`s,
  where the definition, which evaluates the whole union, would match nothing. A static error and `XPDY0130` are still
  reported — a static error wherever it stands in the context, which is compiled once, as written, against the schema's
  own static context, before it is rewritten — and so is the `XPDY0050` of a context that starts from `/` — as `item`
  does, read as `//item` — on a tree whose root is not a document node, as is any error under the other bindings and any
  error in an assertion, `let` or message. (#6)
- `oxixml-schematron`: a variable reference in a rule `context` is checked when the schema is compiled, under every
  query binding, wherever it stands in the context: unless the context binds the name itself, as `some $x in …` binds
  `$x`, it must name a `let` the context sees (see Added), or the schema is rejected with `XPST0008` and a message
  saying which `let`s a context sees. A context used to see no variable at all and failed only once a reference was
  evaluated, so a schema whose reference went unevaluated, in a predicate no node reached, validated. (#6)
- `oxixml-schematron`: under the `xslt3` query binding a rule `context` that is `.` followed by zero or more predicates
  is a predicate pattern (XSLT 3.0 §5.5.3). It matches every node of the document, namespace nodes aside, that its
  predicates keep, so `.[@status = 'draft']` fires on each element with that attribute and `.` on every node. Only a
  whole context that starts with `.` is one (XSLT 3.0 §5.5.2): in `. | item` the `.` is still the document node, and
  `(.)[@k]` is read as before. Under `xslt3` `context="."` used to match the document node alone, as it still does under
  the other bindings. (#6)
- `oxixml-schematron`: a rule `context` that starts with `..` is matched from every node, as the definition of a match
  (XSLT 3.0 §5.5.3) reads it, under every query binding: `..` fires on every node that has a child, and `../b` on every
  `b`. Such a context used to be evaluated once, from the document node, which has no parent, and fired on nothing. On a
  tree not rooted at a document node, as one built with `TreeBuilder::new_element_rooted`, it now fails with `XPDY0050`,
  as any context read from every node does; so do, under the bindings that compile to XPath 2.0 or later, `. except b`,
  `. union b`, `. intersect self::node()` and `./b, c`, whose `b`, `self::node()` and `c` are read from every node,
  where they used to be evaluated from the root. On such a tree a context that starts with a call to `id()`, or under
  the bindings that compile to XPath 3.0 or later to `doc()`, `element-with-id()` or `root()`, is now evaluated as
  written, as on any other tree, where the `//` put in front of it failed with `XPDY0050`: `root()/b` fires on the
  root's `b` children, `id('i')` raises `FODC0001`, which under `xslt2` and `xslt3` means no match, and `doc()` raises
  `FODC0002` for a document it cannot read, which under `xslt3` means no match. (#6)
- `oxixml-schematron`: a rule fires only on nodes of the document being validated, under every query binding. A
  `context` that reaches another tree, through `doc()` or `parse-xml()`, used to fire on that tree's nodes too: under
  `xslt3`, `xpath3` and `xpath31`, `parse-xml('<r><item/></r>')//item` fired on a new copy of the `item` for each node
  of the document but its attributes, at a location the document does not have. A `let` that holds nodes of another tree
  is treated the same way. (#6)
- `oxixml-schematron`: `compile::context_selecting_expression` returns the rewriting the crate now evaluates for a rule
  `context` under the `xslt3` binding, in a schema that binds each prefix the context writes. An alternative is kept as
  written when its syntax tree starts with `/`, a variable reference, a call to `doc`, `id`, `element-with-id` or `key`
  with literal or variable arguments, or `root()`, when its first token is `.`, comments aside — the root, wherever the
  syntax tree puts it, so `./b => head()` is kept too — or when it is no path but selects the same nodes from every node
  (`//a ! b`, `//a => head()`); each operand of a top-level `union` is an alternative, `union` being an operator only
  where the XPath parser reads one (`/ union /*` is a path); operands joined by `intersect` and `except` are written
  `//(…)` or reduced (`//item except b` gives `//item`, `$v intersect b` gives `$v intersect //b`); a leading
  `document-node()` test gets `self::`; one whose value cannot hold a node, such as `a = b`, is written as before, and
  so is a whole context whose value cannot hold a node, each piece between two top-level `|` (`a | b = 1` gives `//a |
  //b = 1`); any other alternative gets `//` if that applies to the whole of it, a relative path or a parenthesized
  expression, and is written `//(…)` if not (`a => head()` gives `//(a => head())`), with `root(.)` in place of a
  leading `.` (`./b, c` gives `//(root(.)/b, c)`); a context that does not compile is split at its top-level `|` and
  left as written. It used to prefix `//` to every `|` alternative whose text did not start with `/` or `.`. What is
  written `//(…)` is evaluated from one node after another, so the text returned can nest a level deeper than the XPath
  parser allows. (#6)
- `oxixml-xpath`: in XPath 1.0 mode a general comparison with an empty node-set is false for all six operators, as XPath
  1.0 §3.4 requires: it holds only if some node of the set satisfies it. The empty node-set used to be read as the empty
  string or `NaN`, so `@x != 'y'`, `@x = ''`, `@x != 0` and `@x = @z` were true on an element with neither attribute.
  This reaches XSLT 1.0 stylesheets, Schematron's default query binding — an S1000D BREX rule such as `@attr != "value"`
  no longer fires where the attribute is absent — and any variable holding an empty node-set. (#2)
- `oxixml-xpath`: in XPath 1.0 mode a node-set compared with a boolean is converted with `boolean()` for every operator,
  the orderings included (§3.4), so `@x > true()` is now false on `x="5"`. (#2)
- `oxixml-xpath`: the literal of `processing-instruction('…')` is read the way the XPath version in force reads it.
  XPath 1.0 takes any literal and compares it as written (§2.3): `processing-instruction('se:choice')` compiles instead
  of raising `XPTY0004` — and selects nothing in a namespace-well-formed document, where no target holds a colon — and
  `processing-instruction(' foo ')` no longer selects `<?foo?>`. XPath 2.0 and later still normalize the literal with
  `fn:normalize-space` and raise `XPTY0004` unless the result is an `NCName` (XPath 3.1 §2.5.5.2), but now strip XML
  white space only, so a literal holding a no-break space is `XPTY0004` too. `Display` of the test quotes a target that
  is not an `NCName`. (#4)
- `oxixml-xpath`: `document-node(E)` matches a document node only when its children are one element that `E` matches and
  any number of comments and processing instructions (XPath 3.1 §2.5.5.2). A text node beside the element, which a
  temporary tree or the result of `fn:parse-xml-fragment` can hold, used to be ignored, so `parse-xml-fragment('t<r/>')
  instance of document-node(element(r))` was true. (companion to #4)
- `oxixml-xslt`: an unsupplied stylesheet parameter with neither `select` nor content is the zero-length string (XSLT
  1.0 §11.2, XSLT 3.0 §9.2.2), or the empty sequence when it has an `as` attribute. It used to be the empty sequence in
  every case, so `$p = ''` now holds, `count($p)` is 1, and `$p/x` is the type error `XPTY0019`. (companion to #2)
- `oxixml-xslt`: an `xsl:variable` with no `as`, no `select` and no content, and the implicit default of an unsupplied
  template or `xsl:iterate` parameter, are the zero-length string (XSLT 3.0 §9.3), not an empty document node — the
  value an empty `xsl:with-param` already supplied. `boolean($v)` is now false, `$v/x` is `XPTY0019`, and
  `xsl:apply-templates select="$v"` no longer matches a `/` rule. Content that produces nothing still builds a document
  node. (companion to #2)
- `oxixml-xslt`: the literal of a `processing-instruction('…')` match pattern follows the XPath version in force, as an
  expression's does. With XSLT 1.0 behavior it is compared as written, so `processing-instruction(' foo ')` no longer
  matches `<?foo?>`; in a 2.0 or 3.0 stylesheet it is normalized with `fn:normalize-space` and must then be an `NCName`,
  so `processing-instruction('se:choice')` is now the static error `XPTY0004`. The 1.0 reading is that of XSLT 1.0 and
  XPath 1.0 §2.3, which this processor applies to a 1.0 stylesheet on purpose: XSLT 3.0 §3.9.1 would evaluate it as
  XPath 3.1 in XPath 1.0 compatibility mode, where a literal that is not an `NCName` is still `XPTY0004` (XPath 3.1
  appendix H.3.1). (companion to #4)
- `oxixml-xslt`: a kind test in a pattern whose argument never closes — `element(foo`, or
  `processing-instruction('foo)`, whose literal swallows the `)` — is the static error `XTSE0340` (XSLT 3.0 §5.5.2). It
  used to be read as the same test with no argument, so `element(foo` matched every element. Only XML white space is now
  trimmed from the argument, as in an expression: a no-break space beside it, as in `element(&#xA0;foo)` or
  `processing-instruction('foo'&#xA0;)`, is `XTSE0340` too instead of being trimmed away, and so is an argument that is
  not a name, such as `element(foo bar)`, which used to compile and match nothing. In `document-node(…)`, white space
  may now precede the `(` of `element`; such a test used to match nothing.
- `oxixml-xslt`: `function-available`, `element-available` and `type-available` in a pattern predicate — a template
  `match`, `xsl:key/@match`, `xsl:number/@count` and `@from`, and `group-starting-with`/`group-ending-with` — expand a
  prefix with the namespaces in scope for the pattern, as in any other expression (XSLT 3.0 §24.1.1, §24.1.4, §24.2.2).
  The prefix used to be ignored there and the name looked up by its local part, so `*[function-available('my:concat')]`
  matched every element whatever `my` was bound to. (companion to #7)
- `oxixml-xslt`: `system-property` expands a prefixed name with the namespaces in scope for the expression and takes an
  unprefixed one to be in no namespace (XSLT 3.0 §20.4.4), so only a name in the XSLT namespace has a value. It used to
  read whatever followed the last colon: `system-property('my:version')` gave `3.0` whatever `my` was bound to, and the
  `Q{http://www.w3.org/1999/XSL/Transform}version` form gave the empty string. (companion to #7)
- `oxixml-xslt`: the name given to `function-available`, `element-available`, `type-available` or `system-property` must
  be an `EQName` whose prefix has a namespace declaration in scope for the expression that makes the call, or the call
  raises `XTDE1400`, `XTDE1440`, `XTDE1428` or `XTDE1390` (XSLT 3.0 §24.1.1, §24.2.2, §24.1.4, §20.4.4), which in a
  pattern predicate makes the item a non-match (§5.5.4). A prefix declared only on another element of the stylesheet
  used to be accepted, and the function answered `false` or the empty string; so was `xsl` where nothing bound it, and
  `system-property('xsl:version')` gave `3.0` in a module that binds the XSLT namespace to another prefix. Only XML
  white space is trimmed from the name, so a name padded with a no-break space is now one of these errors instead of
  being answered, and the local part of a `Q{uri}local` name must be an `NCName`. (companion to #7)
- `oxixml-xslt`: a kind test in a pattern is read as the same test in an expression of a 2.0 or 3.0 stylesheet (XSLT 3.0
  §5.5.2, XPath 3.1 §2.5.4). `schema-element(…)` and `schema-attribute(…)` are `XPST0008`, since this processor imports
  no schema; they used to be read as `element(…)` and `attribute(…)`. An argument to `node()`, `text()`, `comment()` or
  `namespace-node()` is `XTSE0340`; it used to be ignored, so `text(foo)` matched every text node. `document-node(a)` is
  `XTSE0340` too, where it used to be read as `document-node(element(a))`, and so is `processing-instruction('a' 'b')`,
  which used to be `XPTY0004`, or with XSLT 1.0 behavior a test for the target `a' 'b`. These errors are the same in
  every XSLT version. A 1.0 stylesheet compiles its expressions, and the predicates of its patterns, as XPath 1.0, and a
  pattern there reads `node()`, `text()`, `comment()` and `processing-instruction(…)` as XPath 1.0 does, a literal
  target as written: `processing-instruction(' pi ')` matches nothing. Such a pattern also accepts the XPath 2.0 tests
  `element(…)`, `attribute(…)`, `document-node(…)` and `namespace-node()`, which its expressions do not have, on a step
  of every forward axis, written with an axis or without one. (companion to #4)
- `oxixml-xslt`: the type name in a pattern's `element(N, T)` or `attribute(N, T)` must be an `EQName`, optionally
  followed by `?` in `element(…)`, that names a type in scope: otherwise the test is `XTSE0340` or `XPST0008`. The type
  is now matched against the node's type annotation (XPath 3.1 §2.5.5.3, §2.5.5.5) instead of being ignored, so
  `element(foo, xs:integer)` no longer matches an untyped `foo` and `attribute(*, xs:string)` no longer matches an
  untyped attribute. `document-node(E)` in a pattern matches a document node only when it holds exactly one element,
  which `E` matches, and no text node (XPath 3.1 §2.5.5.2), as in an expression; it used to match when any element child
  matched `E`. (companion to #4)
- `oxixml-xslt`: the default priority of a typed or document kind test follows XSLT 3.0 §6.5: `element(E, T)` and
  `attribute(A, T)` take 0.25 (was 0), `element(*, T)` and `attribute(*, T)` take 0 (was −0.5), and
  `document-node(element(E))` takes the priority of its element test (was −0.5). (companion to #4)
- `oxixml-xslt`: a predicate pattern takes the default priority XSLT 3.0 §6.5 gives it: 1 when it has predicates,
  however many, and −1 when it is a bare `.`. It used to take 0.5 per predicate and −0.5 for `.`, so `.[p]` lost to
  `.[p][q]` and tied with `foo[p]`, and `.` tied with `node()` instead of losing to it. (companion to #4)
- `oxixml-xslt`: a pattern of one step with no predicate takes the default priority of its node test whatever forward
  axis it is written with (XSLT 3.0 §6.5): `descendant::e` and `descendant-or-self::e` take 0, `descendant::*` −0.5 and
  `descendant::p:*` −0.25, as `e`, `*` and `p:*` do, and white space around `::` changes nothing, so `child :: e` takes
  0 as well. All of these used to take 0.5. An `intersect` or `except` pattern takes the priority of its first operand —
  `e except f` 0, `* except f` −0.5 — where it used to take 0.5.
- `oxixml-xslt`: only XML white space separates the tokens of a pattern (XPath 3.1 §A.2.4.1), and a name holds only XML
  name characters, as in an expression. A no-break space or an ideographic space between steps, around `|` or in the
  argument list of a `key()` pattern — `r&#xA0;/foo`, `foo&#xA0;|&#xA0;e` — is now `XTSE0340` in every version; it used
  to be skipped as white space. (companion to #4)
- `oxixml-xslt`: a step of a pattern takes a forward axis or none, so outside a predicate `..` and `parent::` are now
  the static error `XTSE0340` in every XSLT version: the pattern grammar of XSLT 3.0 §5.5.2 has no reverse step, nor had
  XSLT 1.0 §5.2. They used to compile. `parent::a/b` matched a `b` whose parent is an `a`, as the expression does;
  `e/..`, `@*/..`, `../e`, `/..`, `..`, `(..)` and `parent::node()` matched nothing; and `b except ..` matched every
  `b`. A reverse step inside a predicate is as legal as before: `a[..]`, `a[parent::b]`.
- `oxixml-xslt`: the predicates of a pattern are evaluated under the static context of the element the pattern is
  written on, as any expression there is (XSLT 3.0 §5.5.3): a cast of a string to `xs:QName` resolves its prefix with
  the namespaces in scope there, a comparison uses the `[xsl:]default-collation` in force there (§3.7.1), and
  `static-base-uri()` is the base URI of that element (§5.3.1). They used to see only the predeclared prefixes, such as
  `xs` and `fn`, the default collation of the stylesheet as a whole and the principal module's base URI. This holds for
  template rules, `xsl:key`, `xsl:number` and grouping patterns alike, and for the `FnContext` a host function called
  from a predicate receives. (companion to #7)
- `oxixml-xslt`: a dynamic error or type error raised while a pattern is matched against an item makes that item a
  non-match, wherever the pattern is written — a template rule, `xsl:key`, `xsl:number/@count` and `@from`,
  `group-starting-with` and `group-ending-with` — and an `xsl:try` around the instruction does not see it (XSLT 3.0
  §5.5.4). Only errors of the `FO` and `XPTY` families used to be a non-match on a node. Any other error stopped the
  transformation: `XPDY0050` from `treat as`, `XTDE1260` from `key()`, `XTTE0780` from a function result, a code of the
  stylesheet's own raised with `fn:error`, and the `XTMM9000` of `xsl:message terminate="yes"` among them. Still
  reported, there and on an atomic value, which used to swallow every error: a circularity (`XTDE0640`), a static error
  that only surfaces when a predicate runs, such as `XPST0008`, and a limit of this processor (`XPDY0130`,
  `OXIXML0001`).
- `oxixml-xslt`: a call to `key()` in a pattern outside its predicates — at the head of a path, or as an operand of `|`,
  `union`, `intersect` or `except` — that names its key with a string literal that is not an `EQName`, whose prefix has
  no namespace declaration in scope, or that no `xsl:key` declares, is the static error `XTDE1260` (XSLT 3.0 §20.2.2),
  however the name of the function is written, in every XSLT version, and whether or not the pattern is ever matched.
  Since an error in a pattern is now a non-match, the rule would otherwise never fire and nothing would say why. It used
  to be the dynamic error `XTDE1260` the first time the pattern was tested, so a stylesheet whose rule was never tried,
  such as one in a mode nothing applies, ran.
- `oxixml-xslt`: the arguments of a `doc`, `id`, `element-with-id`, `key` or `root` call in a pattern outside its
  predicates are held to XSLT 3.0 §5.5.2 wherever the call stands, so an operand of `intersect` or `except` follows the
  rule the head of a pattern already did: each argument is a variable reference or a literal, and `e except key('k',
  40+2)` is now `XTSE0340` where it used to compile. A call written with the prefix `fn`, and a `doc`, `element-with-id`
  or `root` call written without a prefix, still take any argument, as they did.
- `oxixml-xslt`: the name given to `key()` is expanded as XSLT 3.0 §20.2.2 and §5.1.1 say: only XML white space is
  trimmed from it, a prefix is resolved with the namespace declarations in scope for the expression that makes the call
  — for a pattern, where the pattern is written — an unprefixed name is in no namespace, and `Q{uri}local` names a key
  directly, its URI whitespace-collapsed. A name that is not an `EQName`, or whose prefix has no declaration in scope,
  is `XTDE1260`, as is one no `xsl:key` declares. A prefixed name used to be matched against the declared keys by its
  local part alone, so `key('zz:k', …)` found the key `p:k` whatever `zz` was bound to, or if it was bound nowhere; a
  name padded with a no-break space was trimmed and found its key; and `key('Q{urn:k}k', …)` was `XTDE1260`.
- `oxixml-xslt`: `[xsl:]xpath-default-namespace` no longer applies to the name of an attribute set, a character map or
  an output definition, where it is declared or referred to: `use-attribute-sets`, `use-character-maps`,
  `xsl:character-map/@name`, `xsl:output/@name` and a constant `xsl:result-document/@format`. Unprefixed, such a name is
  in no namespace (XSLT 3.0 §5.1.2, §5.1.1), as the name of an attribute set and a `format` computed at run time already
  were. Valid stylesheets used to be rejected wherever one side applied it and the other did not: any
  `use-attribute-sets` with it in scope (`XTSE0710`), and a character map or output definition named with it in scope on
  one side only, or by a computed `format` (`XTSE1590`, `XTDE1460`). `m` and `Q{urn:x}m` were taken for the same
  character map (`XTSE1580`), `o` and `Q{urn:x}o` for the same output definition (`XTSE1560`), and a computed `format`
  of `Q{urn:x}o` found the definition named `o` under `xpath-default-namespace="urn:x"`.
- `oxixml-xslt`: an attribute whose value is an `EQName`, or a list of them, has only XML white space trimmed from it,
  and a list is split on XML white space only, as the `collapse` facet of `xs:QName` and XML Schema list types have it
  (XSLT 3.0 §2.2, §5.1.1). That covers the `name` of a declaration, `mode` and `default-mode`, `use-attribute-sets`,
  `use-character-maps`, `cdata-section-elements`, an output `method` and `xsl:result-document/@format`, the name tests
  of `xsl:strip-space`, `xsl:preserve-space` and `xsl:catch/@errors`, the `name` of `xsl:element` and `xsl:attribute`,
  constant or computed (§11.2.2, §11.3), and the `error-code` of `xsl:message` and `xsl:assert` (§23.1); the prefix
  lists have a bullet of their own. A name padded with a no-break or ideographic space, or two names joined by one, used
  to be accepted, since `str::trim` and `split_whitespace` treat those as white space. It is now the error for an
  invalid value of the attribute: `XTSE0020` in general, `XTSE0550` in the `mode` list of a template rule, `XTSE0710` in
  `use-attribute-sets`, `XTSE1590` in `use-character-maps`, `XTSE1570` for an output method and `SERE0022` for one
  computed at run time, `XTDE1460` for the `format` of `xsl:result-document`, `SEPM0016` for a `cdata-section-elements`
  or `suppress-indentation` value computed at run time, and `XTDE0820` or `XTDE0850` for the `name` of `xsl:element` or
  `xsl:attribute`. Such an `error-code` is no `EQName`, so the message raises the default `XTMM9000` instead of the
  padded name. (companion to #4)
- `oxixml-xslt`: the prefix lists `[xsl:]exclude-result-prefixes` and `[xsl:]extension-element-prefixes` are read alike
  wherever they stand and whether or not a literal result element uses them: the unprefixed attribute on an XSLT element
  and the `xsl:` one on any other element (XSLT 3.0 §3.4), split on XML white space only. A token that is not a prefix
  bound in scope is `XTSE0808` in `exclude-result-prefixes` and `XTSE1430` in `extension-element-prefixes` (§11.1.3,
  §24.2.1); so is `#default` where there is no default namespace, `XTSE0809` in the first list, and `#all` in the
  second. In the first list `#all` stands alone: the value "is either `#all`, or a whitespace-separated list of tokens,
  each of which is either a namespace prefix or `#default`" (§11.1.3), so `#all` beside another token — `#all p`, `#all
  #default`, a second `#all` — is `XTSE0020`. Two prefixes joined by a no-break space, `p&#xA0;xs`, used to be read as
  two prefixes; `#all` beside other tokens was accepted in `exclude-result-prefixes`; and `#all` and `#default` with no
  default namespace were accepted in `extension-element-prefixes`. An unprefixed `exclude-result-prefixes` on a literal
  result element is an ordinary attribute, copied to the result: it used to remove the namespaces it named from the
  result as well, and to be `XTSE0808` or `XTSE0809` when a token had no binding.
- `oxixml-xslt`: a QName-valued attribute that is not an `EQName` at all is `XTSE0020`, as it already was for the name
  of a declaration: `cdata-section-elements="1a"` and `<xsl:output name="1a">` used to be taken as written. In the
  braced form `Q{uri}local` no white space may stand between `}` and the local name, and the URI is whitespace-collapsed
  as in an expression (XPath 3.1 §2.4.5), in a pattern's `Q{uri}local` and `Q{uri}*` too, in the name given to an
  availability function or `system-property`, and in the `error-code` of `xsl:message` and `xsl:assert`. Only XML white
  space is collapsed, so a no-break space stays part of the URI. A pattern used to trim it away, so `Q{&#xA0;}*` matched
  every element in no namespace; the functions used to take the URI as written, so `function-available('Q{ urn:app
  }lookup')` was `false` even where that function exists; and an `xsl:catch` caught `Q{ urn:p }t` with the namespace `
  urn:p `. An `error-code` that is no `EQName` in the braced form either — `Q{urn:p} t`, `Q{urn:p}1t`, `Q{urn:p}` —
  raises `XTMM9000` (XSLT 3.0 §23.1); it used to be accepted, or to raise `FORG0001`, which an `xsl:try` around the
  instruction did not catch. (companion to #4 and #7)
- `oxixml-xslt`: every step of a pattern selects what its own axis selects, as XSLT 3.0 §5.5.3 defines a pattern: a node
  matches when the equivalent expression `root(.)//(EE)` selects it. That holds for each forward axis a step may take —
  `child`, `descendant`, `attribute`, `self`, `descendant-or-self` and `namespace` — as the first, a middle or the last
  step, after `/` or `//`, with a name test, a kind test or a wildcard; and a positional predicate, `position()` and
  `last()` count among the nodes that one step selects. A `self::` step after another step used to be read as a
  `child::` step, and a positional predicate on a `self::` step counted the node's siblings: `a/self::b` matched the `b`
  children of an `a` and now matches nothing, `a/self::a` matched only an `a` inside another `a` and now matches every
  `a`, `r/a/self::a/b` matched nothing and now matches the `b` children of that `a`, and `self::b[1]` and `self::b[2]`
  matched the first and the second `b` of a parent where `self::b[1]` now matches every `b` and `self::b[2]` none. A
  first step on the `child`, `attribute` or `namespace` axis also matches a node with no parent that passes its test, as
  the `child-or-top`, `attribute-or-top` and `namespace-or-top` axes of §5.5.3 have it, and the steps after it start
  from that node: `@b/descendant-or-self::node()` matches an attribute `b` with no parent, which it used to miss, and
  `node()/descendant-or-self::node()` no longer matches a document node. A first `self::` or `descendant-or-self::` step
  starts from a node of `root(.)//.`, which holds no attribute or namespace node that has a parent, so it no longer
  matches one: `self::node()` and `descendant-or-self::node()` used to match every attribute of the document, and
  `self::attribute(id)` every `id` attribute, in a template rule and in `xsl:key/@match` alike, and now match none. The
  operands of `intersect` and `except` are relative paths like any other, their first steps widened: `node() except
  text()` no longer matches the document node or a parentless text node, attribute or namespace node, `node() except *`
  no longer matches the document node or a parentless element, attribute or namespace node, and `node() intersect
  node()` now matches a parentless element or text node, as `node()` does. A predicate on a parenthesized step that
  holds a rooted path judges what the step selects from any node of the tree: `(* | /)[last() = 1]` matches the document
  node, where it matched nothing.
- `oxixml-xslt`: every predicate of a predicate pattern is evaluated with the item alone as its focus, so `position()`
  and `last()` are 1 there, for a node and for an atomic value alike (XSLT 3.0 §5.5.3: "A predicate with the numeric
  value 1 (one) always matches, and a predicate with any other numeric value never matches"). For a node they used to
  count it among its siblings: `.[2][self::b]` matched the second `b` of a parent and now matches nothing,
  `.[1][self::b]` matched the first and now matches every `b`, and `.[last() = 1][self::b]` matched nothing where it now
  matches every `b`. An attribute or a namespace node, which never matched a predicate pattern with a predicate, now
  matches one whose predicates hold for it: `.[name() = 'id']` matches an `id` attribute.
- `oxixml-xslt`: an unprefixed name test on the `namespace` axis of a pattern names the namespace node of that prefix
  whatever `[xsl:]xpath-default-namespace` is in scope, since the default applies to the names of elements and types
  only (XSLT 3.0 §5.1.2) and the name of a namespace node is in no namespace. With the attribute in scope,
  `*/namespace::p` used to match nothing.
- `oxixml-xslt`: a predicate that raises an error for one of the nodes a `descendant` or `descendant-or-self` step of a
  pattern selects drops that node from what the step selects, as a `child` step already did, and the other nodes still
  match (XSLT 3.0 §5.5.4): a rule for `doc/descendant::e[...]` whose predicate fails for the second `e` alone now fires
  for the first and the third. Such a step used to be matched as an expression evaluated as a whole, so the failure made
  every node a non-match.
- `oxixml-xslt`: a `[xsl:]use-when` attribute is evaluated while the stylesheet is read, in stylesheet tree order, and
  sees only the static variables and parameters declared before its element (XSLT 3.0 §9.7) — on a template, a function
  or any other declaration, and on every element inside one — as it already did on a static declaration, `xsl:import`
  and `xsl:include`. On those it used to be evaluated once the whole stylesheet had been read, so a reference to a
  static variable declared later resolved; it is now `XPST0008`. A static variable declared twice is judged the same
  way: after a static `$s` declared with `select="false()"`, a second static declaration of `$s` with
  `use-when="not($s)"` is included, and the two are `XTSE0630`, where the stylesheet used to compile.
- `oxixml-xslt`: a predicate on a parenthesized step counts as XSLT 3.0 §5.5.3 counts on a step whose axis takes in a
  node with no parent — the first step of a relative path — in the reading it gives `para[1]`, "any para element that is
  the first para child of its parent, or a para element that has no parent": the parentless node is a sequence of its
  own, and the nodes below it count among the children of their parent. Only a path whose first step takes such an axis
  takes the parentless node itself; what any other path selects — a path whose first step is on the `self` or
  `descendant` axis, a rooted path — counts with the nodes below. On a document, where only the document node has no
  parent, a predicate on a parenthesized step therefore counts among everything the step selects from a node, as in
  `/descendant-or-self::node()/(…)`: from an element with an `i` attribute, `(@i | self::node()/b)[1]` selects the
  attribute alone. Over `<a><a/><a/></a>` with no document node above it, `(a)[1]` now matches the outer `a` and the
  first inner one, as `a[1]` does, where it matched the first inner one only; `(a)[last()]`, `(a | b)[1]` and `(a except
  b)[1]` likewise match the outer `a` too. `(@k)[1]` and `(namespace::p)[1]` now match a parentless attribute `k` or
  namespace node `p`, as `@k[1]` does, in every XSLT version; they matched none.
- `oxixml-xslt`: parenthesized patterns may nest 64 deep, the depth to which an XPath expression may nest in this
  processor; deeper, the pattern is the static error `XTSE0340`, as a deeper expression is `XPST0003`. Parentheses that
  hold nothing but another pair, or nothing but the step a path starts with, do not count, at any depth: `((((a))))` is
  `a` and `((a))[2]` is `a[2]`. A parenthesized step with predicates takes more of that depth, since its equivalent
  expression is written for both the parentless node and the nodes below it: with a name test at the bottom, 60 such
  steps, each the first step of the next, compile, and 30 that each follow `/` in the next, and predicates nested in the
  steps take some of the depth as well; deeper, the pattern is `XTSE0340` too, where up to 63 levels of either used to
  compile. Deeper nesting used to compile until compiling it overflowed the stack and aborted the process: on a thread
  of 2 MiB, 2,000 levels of `((…(a|b0)…)|b1999)` compiled, and 5,000 aborted.
- `oxixml-xslt`: a call to an `xsl:function` that `[xsl:]use-when` excludes is the static error `XPST0017`, as a call to
  a function the stylesheet does not declare at all (XSLT 3.0 §3.13.1). It used to compile, raising `XPST0017` only if
  it was evaluated, so a stylesheet whose call was never reached ran.
- `oxixml-sparql-results`: the XML parser refuses a `<literal>` whose prefixed `dir` attribute has a prefix bound to no
  namespace, such as `its:dir="rtl"` without an `xmlns:its` declaration in scope, in every build: the document is not
  namespace-well-formed, and whether the attribute gives a base direction cannot be told. Before, such a literal was
  read without a direction, except that the `rdf-12` build read the direction of an attribute spelled `its:dir`. With
  `rdf-12`, the ITS `dir` attribute given twice on one `<literal>` under two prefixes is refused as well (before, only
  the one spelled `its:dir` was read), and an attribute spelled `its:dir` whose `its` prefix is bound to another
  namespace no longer gives a direction (before, it did). Such an error is reported for that `<result>` alone, and the
  next `<result>` is read as usual.
- `oxixml-cli`: `validate --dtd` and `--schematron` reject what `lint` rejects as not well-formed, including an instance
  that is not namespace-well-formed (`a:b:c`, an unbound prefix), one nested more than 1024 elements deep, and one that
  refers to an entity only the `--dtd` file declares while it has no document type declaration, only an internal subset
  free of parameter entity references (`<!DOCTYPE r [<!ELEMENT q EMPTY>]><r>&x;</r>`), or `standalone="yes"`: XML 1.0
  makes such a reference a well-formedness error (WFC: Entity Declared), which `--dtd` now reports at the reference,
  exit 2, where it answered `valid` (or, with `standalone="yes"`, invalid). `--schematron` reports an instance that is
  not well-formed as `<path>:<line>:<col>: XML parse error: …`, no longer as `validation error: not well-formed XML: …`.
- `oxixml-cli`: `validate --dtd` checks what the instance's internal subset declares together with the DTD it is given,
  as XML defines for the two subsets, where it dropped the internal subset: an instance whose internal subset declares
  an element the DTD declares too, or gives an element a second `ID` attribute, is now invalid (W3C `id03` was answered
  valid).

### Added

- `oxixml-xml`: `Reader::from_utf8_reader` and `NsReader::from_utf8_reader` read a source that is UTF-8 already whatever
  encoding its declaration names, as `from_str` reads a string.
- `oxixml-xml`: `Config::max_entity_depth`, `Config::max_entity_expansions` and `Config::max_expanded_entity_bytes` set
  the limits within which `check_well_formedness` follows references to internal entities (by default 40 levels, 10 000
  expansions and 10 MiB, as before), so that a validator expanding entities under limits of its own can have the check
  use the same; `MAX_CONTENT_MODEL_DEPTH` (256) and `WellFormedError::ContentModelTooDeep` bound the nesting of the
  groups of a content model the check reads; and `Error::position_in_event` with `PositionInEvent` tell where inside the
  markup of an event a problem lies, such as a declaration of the internal subset.
- `oxixml-xml`: `NamespaceResolver::decode_namespace` decodes a namespace name the resolver bound: in the document's
  encoding, or as the UTF-8 it binds a name that encoding cannot spell.
- `oxixml-dom`: opt-in source positions. `BuilderOptions::with_source_positions(true)` records where each parsed node
  begins — for an attribute, the first character of its name — and `Document::source_position(NodeId)` returns it as an
  `Option<TextPosition>`: 0-based line, column and byte offset with a 1-based `Display`, unlike the 1-based `Position`
  of `oxixml-relaxng`; `TextPosition` is re-exported from `oxixml-support`, now a direct dependency. Line and column
  leave out a leading byte order mark, and the byte offset counts it, so that it indexes the input as given. Off by
  default, and kept in a side table. The parsing functions then also locate the error they fail with, as the new
  `BuildError::Located`, read through `BuildError::position` and `BuildError::without_position`: where the parser found
  the problem, such as the `<` of a tag or the `&` of a reference, the start of text that holds a character the document
  may not contain, or the end of the input for an element left open.
- `oxixml-dom`: `Document::append_attribute`, which adds an attribute without first looking for one of the same name,
  for a caller that knows the element has none — such as a parser that has already dropped repeated names — so that an
  element can be given many attributes in time proportional to their number; and `Document::append_data`, DOM
  `CharacterData.appendData`, which extends a text, CDATA section, comment or processing instruction in place, checking
  what the new data can change rather than the whole value again.
- `oxixml-dom`, `oxixml-sax`, `oxixml-infoset`: an `encoding` feature that enables `oxixml-xml/encoding`.
- `oxixml-support`: `LineColTracker::skipping_byte_order_mark`, a tracker that leaves a UTF-8 byte order mark at the
  start of the stream out of line and column, however the calls to `advance` split it, while the byte offset still
  counts it, and `LineColTracker::text_start`, the position where the text after such a mark begins.
- `oxixml-relaxng`: validation errors carry the 1-based line and column of the node where validation failed — the start
  tag for an element error, the attribute's name for an attribute that is not allowed or whose value does not match, the
  element's start tag for a required attribute that is missing or for content still missing at its end, and the first
  character for text and data — and `Display` then starts with `line N, column M: `. `validate` and `validate_reader`
  record positions themselves; `validate_document` does when the tree was built with
  `BuilderOptions::with_source_positions(true)`. A document that is not well-formed is located where the parser found
  the problem. (#8)
- `oxixml-relaxng`: errors in a schema written in the XML syntax, including those in a resource an `include` or
  `externalRef` brings in, carry a position, as the compact syntax's already did, and so does such a schema that is not
  well-formed. An error found in such a resource, in either syntax, is located within it, and its message begins by
  naming it: ``in `URI`: ``. (#8)
- `oxixml-schema`: a schema document that is not well-formed — an included one too — is reported as `src-schema` with
  `SchemaError::location` set to where the parser found the problem, such as `line 3, column 1`, in the document the
  message names.
- `oxixml-schematron`: `current()` under the `xslt`, `xslt1`, `xslt2` and `xslt3` query bindings and when `queryBinding`
  is absent. It returns the rule's context node, inside a predicate too, where `.` has moved on. It is not available
  under the `xpath*` bindings. In `rule/@context` it follows the binding's XSLT version: under `xslt2` and `xslt3` it is
  the node being matched (XSLT 2.0 §16.6.1, XSLT 3.0 §20.4.1), so `item[count(//item[@k = current()/@k]) > 1]` fires on
  the duplicated `item`s alone; under `xslt`, `xslt1` and an absent `queryBinding` it is rejected with `XPST0017`, as
  XSLT 1.0 §12.4 forbids it in a pattern. Called through a function item, as `current#0()` or
  `function-lookup(xs:QName('fn:current'), 0)()`, it raises `XTDE1360` (XSLT 3.0 §20.4.1). A context that calls it is
  matched node by node, at the cost of the same test written as an assertion when it sits only in predicates that cannot
  read the position. The crate now depends on `oxixml-fn`. (#6)
- `oxixml-schematron`: under every query binding a rule `context` may refer to the `let`s of the schema, of the active
  phase and of its pattern, though not to those of its own rule, which are evaluated with the rule's context node in
  focus. Under `xslt`, `xslt1` and an absent `queryBinding` this follows XSLT 1.0's pattern grammar, whose predicates
  "can use arbitrary expressions" (§5.2); its bans on a variable reference are on `xsl:template`'s `match` (§5.3) and on
  `xsl:key`'s `match` and `use` (§12.2). A pattern one of whose rule contexts refers to one of its `let`s, anywhere in
  the context as written where the context does not bind that name itself, evaluates them before matching, whether it
  fires or not. A context may also start with a variable, as an XSLT 3.0 pattern may (§5.5.1): `$items//sub` matches the
  `sub` descendants of the nodes in `$items` that are in the document, under every binding. (#6)
- `oxixml-xpath`: `StaticContext::with_unknown_function_fallback` (consulted with `unknown_function_fallback`) and the
  `UnknownFunctionFallback` type, for a host language that defers an unknown-function error to evaluation: a complete
  static call to a function that is not in scope compiles, and raises the host's error only if it is evaluated. Named
  function references, partial application and `fn:function-lookup` are unaffected. (#5)
- `oxixml-xslt`: host extension functions. `StaticOptions::with_functions(FunctionRegistry)` makes the host's functions
  callable from every XPath expression of every module — patterns, keys, sort and grouping keys, attribute and text
  value templates, `xsl:function` bodies, and the static expressions of XSLT 3.0 §9.7 — and `function-available()`
  reports them in both its forms. A function receives its arguments unconverted, a node it returns keeps its identity,
  and the focus at the call site is read with `oxixml_xpath::calling_focus()`. A stylesheet's `xsl:function` of the same
  name and arity takes precedence unless it declares `override-extension-function="no"`. A function in no namespace or
  in a reserved namespace is ignored, and a stylesheet compiled by `fn:transform` does not inherit the functions.
  `StaticOptions::functions()` returns them, and `FunctionRegistry` is re-exported at the crate root. (#7)
- `oxixml-fn`: `FunctionRegistry::entries_copied_on_this_thread` counts the entries that changing a registry sharing its
  entries with a clone has copied, so that a host's tests can bound that work.
- `oxixml-model`: `TermRef::holds_blank_node`, in every build, tells whether a term is a blank node or a triple term
  holding one at any depth, so that code built without the `rdf-12` feature can inspect a triple term it receives.
- `oxixml-jsonld`: an off-by-default `rdf-12` feature. The serializer and `from_rdf` write an RDF 1.2 directional
  language-tagged string as a value object with `@language` and `@direction`, whatever `rdf_direction` is set to.
  Reading is unchanged. The `rdf-12` features of `oxixml`, `oxixml-io` and `oxixml-testsuite` now enable it.
- `oxixml-cli`: `validate --rng` and `--rnc` report each validation error at `FILE:LINE:COLUMN`, and an error in an
  XML-syntax schema with its line and column. An instance that is not well-formed is reported at `FILE:LINE:COLUMN` with
  `--rng`, `--rnc` and `--xsd`, where `oxixml lint` reports it, and a schema that is not well-formed with its line and
  column, with `--rng` and `--xsd`.
- `oxixml-cli`: an off-by-default `rdf-12` feature, which turns on the `rdf-12` features of `oxixml-model`, `oxixml-io`,
  `oxixml-canon` and `oxixml-sparql-results`. With it, `convert` reads and writes triple terms and directional
  language-tagged strings (RDF/XML and TriX refuse both, and JSON-LD a triple term, with `cannot convert to <format>`),
  `canon` canonicalizes datasets holding them, `hdt build` and `hdt dump` store and print them, and `convert --results`
  reads and writes `its:dir` and triple terms. `sparql --parse` keeps reading SPARQL 1.1, without either term.

### Fixed

- `oxixml-xml`: a byte order mark, or the start of a UTF-16 `<?xml` (XML 1.0 Appendix F), is recognized however few
  bytes a buffered source yields at a time. `Reader::from_reader`, `NsReader`, the async reader and `de::from_reader`
  looked at the first `fill_buf` only, so a UTF-8 mark that came in two pieces was read as text and a split UTF-16 mark
  picked no decoder. The reader takes at most four bytes to tell, and `Reader::stream` returns those not yet parsed.
- `oxixml-xml`, `oxixml-sax`, `oxixml-dom`, `oxixml-infoset`: a start tag with many attributes is read in time
  proportional to their number. The well-formedness check, the namespace-aware check that no two attributes share an
  expanded name, `DocumentBuilder::push_attribute`, `TreeBuilder::attribute`, and the defaults and declared types an
  internal subset gives to attributes in `oxixml-infoset` compared each name with every earlier one, or with every
  declaration: a tag of 32,000 attributes took 54.7 G instructions to parse into a DOM, 105.0 G with the well-formedness
  check and 51.6 G into an `oxixml-infoset` tree, and now takes 0.24 G, 0.43 G and 0.31 G. The first 32 names are still
  compared one by one, so a tag with a few dozen attributes costs what it did; the names after them are looked up in a
  table of their hashes, which takes in the first 32 too once the tag has 128. The same documents are accepted and
  rejected, with the same error naming the same attribute.
- `oxixml-xml`: the check of `Attributes` for a repeated name hashed the names of a wide tag under a fixed key, so names
  chosen to share the low bits of their hash had each compared with every earlier one: 32,000 such names took `Reader`
  1.57 G instructions, against 0.03 G for as many ordinary names. The hashes are now keyed at random for each tag, and
  those names take 0.02 G.
- `oxixml-xml`: `NsReader` resolves a prefix in bounded time however many namespace bindings are in scope; it searched
  all of them from the innermost outwards, and still does until 256 have been in scope at once. Past that, once
  resolving keeps searching beyond the innermost 128, it finds the bindings beyond those through an index, which it
  keeps up to date as they go out of scope, until no more than 128 are left; either way the answer is the one the search
  gives. Under a root that declares 32,000 prefixes, each of 20,000 small elements took 862,000 instructions to read and
  resolve and now takes 14,550 (9,300 under 2,000 prefixes), and the whole document 37.5 G and now 0.35 G. Spread over
  nested elements, the same bindings took `oxixml-sax` 26.5 G and `oxixml-dom` 18.0 G, and now take 0.66 G and 0.78 G.
- `oxixml-xml`: with `check_well_formedness`, a content model in the internal subset whose groups nest more than 256
  deep is refused as `WellFormedError::ContentModelTooDeep`, located at its `<!ELEMENT` declaration by `oxixml lint` and
  `validate`, by `oxixml-sax`, and by `oxixml-dom` when it records source positions; the check descended into each group
  and overflowed the stack, which aborted those commands and any program reading such input with the checks on. The
  check follows nested entity references on a list rather than by recursion, so their nesting, which the limits bound,
  no longer grows the stack, and reaching the depth limit is reported as `EntityExpansionLimit`, no longer as an entity
  that refers to itself.
- `oxixml-xml`: `NamespaceResolver::push` normalizes the `xmlns` value of a non-UTF-8 document and binds it in that
  document's encoding; a value with references used to be bound unnormalized, or as UTF-8 bytes that the document's
  decoder then read as mojibake. A value that encoding cannot spell — a character it has no bytes for, or one its
  encoder writes as another, as Shift_JIS writes U+00A5 as `\` — is bound as its UTF-8 text, which
  `Namespace::into_inner` then returns; `NamespaceResolver::decode_namespace`, new, decodes a binding of either kind,
  and `oxixml-dom`, `oxixml-sax` and the reader's own checks decode through it, so a namespace name is the one the
  document's UTF-8 form binds, in every encoding. With `check_well_formedness`, two attributes whose prefixes are bound
  to one namespace spelled two ways are reported in every encoding, not only in UTF-8.
- `oxixml-xml`: a declaration naming UTF-16 no longer switches the decoder of input read one byte per character, so a
  document `DecodingReader` transcoded from UTF-16 reads as the UTF-8 it is through `Reader`, `NsReader`, the DOM, SAX
  and serde; it was decoded a second time.
- `oxixml-dom`, `oxixml-sax`: `build::parse_reader*` and `XMLReader::parse` read a document with a UTF-8 byte order mark
  from a source that yields fewer than three bytes at first; they used to fail, reading the mark as character data
  outside the document element.
- `oxixml-dom`, `oxixml-sax`: with `oxixml-xml/encoding` on, element and attribute names, attribute values, namespace
  names, processing instructions and entity names are decoded in the encoding the document declares instead of as UTF-8,
  so a valid ISO-8859-*, windows-125x, Shift_JIS, EUC-JP, GBK, Big5 or EUC-KR document is no longer rejected with
  `cannot decode input using UTF-8`; the DOM and the SAX events equal those of its UTF-8 form, namespace names that
  encoding cannot spell included. A literal XML 1.1 restricted character in an attribute value is rejected in every
  encoding. Bytes of a UTF-8 document that are not UTF-8 — in an element or attribute name, an attribute value, a
  namespace name or a processing instruction, and in `oxixml-dom` also in the XML declaration or the name of an entity
  reference — are reported as `EncodingError::Other` naming UTF-8 (`cannot decode input using UTF-8`), as
  `Decoder::decode` reports them, rather than as `EncodingError::Utf8` with the position (`… from index N`); without
  `oxixml-xml/encoding` the error is unchanged.
- `oxixml-sax`, `oxixml-cli`: the `Locator` leaves a leading UTF-8 byte order mark out of the columns of the first line,
  however the source splits the mark, as the source positions of `oxixml-dom` do. It used to count the mark as a
  character, so `oxixml lint` could put an error on the first line of such a document one column to the right of where
  `oxixml validate` puts it. For an error in the first event of such a document, its byte offset is that of the event's
  first byte in the input, 3, where it was 0.
- `oxixml-sax`: `XMLReader::parse_str` reads its string as UTF-8 whatever its XML declaration names; a string still
  declaring `ISO-8859-1` was decoded a second time.
- `oxixml-infoset`: with `ParseOptions::record_source_positions`, a node of a document that starts with a byte order
  mark is located as in the same document without the mark. The mark took up a column, and every later position was
  taken three bytes early, so a node at the start of the second line could be reported on the first.
- `oxixml-infoset`: an `XdmMap` whose numeric keys share an `xs:float` rounding — such as the integers from 2^40 to 2^40
  + 65535 — no longer keeps them in one collision list, which made building or searching a map of n such keys take time
  in n²: 32,000 of them took 31.4 G instructions to insert and now take 0.06 G. A numeric key is hashed through its
  exact value in lowest terms, so two different numbers never give the hasher the same input.
- `oxixml-html`: parsing takes time in proportion to the input where it took time in the square of part of it: a start
  tag with many attributes (each name was compared with every earlier one, and looked for again among the element's
  attributes), errors on one long line (each column was counted from the start of the line), text built up from many
  pieces (each piece copied and checked the whole text node again), formatting elements with many attributes compared
  under the Noah's Ark clause, and `selectedcontent` elements that the adoption agency algorithm moves or that are
  foster-parented. A tag of 32,000 distinct attributes took 502.4 G instructions and now takes 0.23 G; 32,000 copies of
  one attribute on one line 1.55 G and now 0.07 G; a long sample page 239 M and now 96 M. The trees and errors, with
  their positions, are those it produced before: the html5lib tokenizer, tree-construction and encoding tests and
  800,000 generated documents give identical output; so do 48,640 documents built around attribute names that begin with
  a colon, and 40,012 around form feeds in frameset text.
- `oxixml-dtd`: `INCLUDE` sections nested in one another are read without growing the stack: an external subset, or a
  parameter entity, nesting them a hundred thousand deep overflowed it.
- `oxixml-dtd`: `DocumentValidator` and `validate_str` check that the document is well-formed (XML 1.0 §5.1) instead of
  validating what the reader tolerates: a `<` in an attribute value, a control character, text outside the root element,
  an unclosed element or an empty document is now an `Error::Xml` ending `(at line L, column C)`, never a valid report.
  Fatal errors the validator reports itself (expansion bombs, recursive entities, a `<` reached through an entity)
  remain `Error::Dtd` with their kinds. The check follows references to entities within the `ExpansionLimits` the
  validator was given, so reaching one of them is reported as that limit, `EntityExpansionLimit`, for the default,
  strict and relaxed limits and those of the caller's own alike. The replacement text of an entity declared in the
  external subset or in a parameter entity, and the text of an external entity, must match `content` (§4.3.2) and may
  start with a text declaration (§4.3.1); an unclosed element there was accepted. The check costs a valid document more
  instructions than validating did: about +20 % for a 226-byte document and +26 % for typical 28 KB ones, with an
  internal or an external subset, and for a 14.6 MB one. The replacement text of an entity is checked once however often
  the document refers to it, so references cost about what they did, at most +11 % for documents of 500 to 10,000
  references to entities of 1 to 10,000 characters, in content, in attribute defaults or declared in the external
  subset; 10,000 references in an attribute value cost about +60 %. Checking a large text once weighs most where it is
  referred to a few times: +44 % for 50 references to a 100,000-character entity, +84 % to +90 % for an entity of 1 to 4
  MB referred to two to five times.
- `oxixml-dtd`: after a refused validation, `DocumentValidator::budget` reports the expansion work done up to the
  refusal. Before, it read 0 expansions and 0 bytes after an expansion bomb in a document's content or attribute values
  was refused.
- `oxixml-schematron`: under the query bindings that compile to XPath 2.0 or later (`xslt2`, `xslt3`, `xpath2`,
  `xpath3`, `xpath31`), a rule `context` alternative or `union` operand whose first step is a `document-node()` test
  with no axis written before it matches the document node, as XSLT 2.0 and 3.0 §5.5.3 take such a step as `self` rather
  than `child`: `document-node()` and `document-node()/list` used to match nothing, and `a union document-node()` the
  `a`s alone. A comment before the test changes nothing; inside parentheses, as in `(document-node() | a)/b`, it is
  still taken on the child axis. (Under XPath 1.0 the test does not compile, as before.) (#6)
- `oxixml-schematron`: under the query bindings that compile to XPath 2.0 or later, a rule `context` whose outermost
  operator is `union`, `intersect` or `except` is matched as XSLT 3.0 §5.5.3 defines it, by `root(.)//(EE)`: the
  operator is applied, from each node in turn, to what the operands select from that node. So `a union b` fires on every
  `a` and `b`, `* except b` on every element but the `b`s, and `a intersect *[@x]` on every `a` with an `x` attribute.
  Only the first operand used to be prefixed with `//`, the others being evaluated from the document node, so those
  contexts fired on the `a`s alone, on every element and on nothing, each give or take the document element; and an
  error an operand raises from a node other than the document node is now met: `a union data(@k)/b` fails with
  `XPTY0019` under `xpath2`, `xpath3` and `xpath31` on `<r k="x"><a/></r>`, where it fired on the `a`, as it still does
  under `xslt2` and `xslt3`, the error meaning no match there. Where a context can raise more than one error, the one
  reported under the other bindings can differ from before for the same reason: the alternatives are evaluated in the
  order written, each operand from the nodes it is now read from, and the first error met is reported. A `.` that is the
  first token of an operand is still the root of the tree, whatever follows it, as elsewhere: `. union b` fires on the
  root and every `b`, and so does `. treat as node()+ union b`. An operand that starts with `/`, a variable or `id()` is
  evaluated once, and `$v except b`, which by the definition removes a `b` only from what is selected from its parent,
  matches every node of `$v` without `b` being evaluated, so that an error evaluating `b` would raise is not raised. A
  word is an operator only where the XPath parser reads one: an element named `union`, `intersect` or `except` is still
  an element, and `/ union /*` is a path through an element named `union` (XSLT 3.0 §5.5.2). A predicate inside such an
  operand is now evaluated on every node the operand selects, so one of several thousand `or` or `and` operands, which
  `oxixml-xpath` evaluates by recursion, can overflow a 2 MiB thread stack in a schema that 0.1.2 validated. (#6)
- `oxixml-schematron`: under the query bindings that compile to XPath 2.0 or later, a rule `context` that is no path,
  which no pattern grammar admits, but may select nodes is matched by the same `root(.)//(EE)`: `a => head()` fires on
  the first `a` child of every node, and `a, b` on every `a` and every `b`. A `//` was put in front of the text, where
  it applied to the first operand alone: `a => head()` was `head(//a)`, the first `a` of the document, `a, b` took its
  `b` from the document node, and `a treat as element()+` fired on every `a` (its `XPDY0050`, raised from any node
  without an `a` child, now means no match under `xslt2` and `xslt3` and is reported under the other bindings); and some
  such contexts, as `for $x in a return $x | b` and `if (a) then b else c | d`, were rejected with `XPST0003`, as `//`
  in front of each piece between two `|` made no expression of them: they now compile and are matched the same way. One
  that selects the same nodes from every node, such as `//a ! b`, is evaluated as written, as before, and a leading `.`
  is still the root, wherever the syntax tree puts it: `./b => head()` is evaluated once, as before, and `./b, c` takes
  the root's `b`s and every `c`, as `./b | c` does. A context whose value cannot hold a node, such as a comparison or
  arithmetic, matches nothing and is read as before, under every binding: each piece between two top-level `|` as
  written if it starts with `/` or `.` and after `//` otherwise, so `a | b = 1` is `//a | //b = 1`, which compares every
  `b` with `1`. (#6)
- `oxixml-schematron`: a comment in a rule `context` is white space wherever it stands, whatever it holds. The top-level
  `|` was looked for without skipping comments, and a `//` prefix was put in front of a leading comment, so `a (: it's
  :) | b` fired on the `a`s alone, `a(: ) :)[b | c]` on every `a`, and `(: c :) /r/item` did not compile (`XPST0003`).
  (#6)
- `oxixml-xpath`: a map constructor looks each key up in the map built so far to refuse a repeated one; it listed every
  key of that map, in order, for each entry, so `map { 1: 1, … }` with 32,000 entries took 119.4 G instructions. It now
  takes 0.49 G.
- `oxixml-xslt`: with XSLT 1.0 behavior, an `xsl:with-param` on `xsl:call-template` that names a non-tunnel parameter
  the template does not declare is ignored instead of raising `XTSE0680` (XSLT 3.0 §10.1.2). The effective version of
  the call site decides, not that of the called template. (#3)
- `oxixml-xslt`: with XSLT 1.0 behavior, a call to a function in an extension namespace that has no implementation
  compiles, and raises `XTDE1425` only if it is evaluated (XSLT 3.0 §3.9.1), so a `function-available()` guard works as
  XSLT 1.0 §14.2 intends. Evaluated in a pattern, the error makes the item a non-match (§5.5.4). A 2.0 or 3.0 stylesheet
  still gets `XPST0017`. The W3C test `backwards-014` now passes. (#5)
- `oxixml-xslt`: a name in a pattern may hold any XML name character, as in an expression, so `a·b` (U+00B7) compiles
  instead of raising `XTSE0340`. (companion to #4)
- `oxixml-xslt`: `Q{}*` in the `elements` attribute of `xsl:strip-space` or `xsl:preserve-space` stands for every
  element in no namespace (XSLT 3.0 §4.4.2); it used to match no element.
- `oxixml-xslt`: `union`, `intersect` and `except` are operators in a pattern only after a complete operand; where an
  operand starts they are element names, as XSLT 3.0 §5.5.2 reads `/ union /*`. An element named after one of them can
  now be matched: `match="union"`, `union|e`, `(union)`, `e union union` and `union union intersect` were `XTSE0340`
  "has an empty alternative" in every XSLT version. In a 1.0 stylesheet `intersect` and `except` are still no operators,
  as before: an alternative that uses them as such is `XTSE0340`, since it is compiled as an XPath 1.0 expression.
- `oxixml-xslt`: a pattern may start at a call to `doc`, `id`, `element-with-id`, `key` or `root` written in each
  spelling XSLT 3.0 §5.5.2 allows — without a prefix, with a prefix bound to the standard function namespace, or as
  `Q{http://www.w3.org/2005/xpath-functions}key` — with a variable reference or a literal wherever `ArgumentP` allows
  one, in every XSLT version (in a 1.0 stylesheet `element-with-id`, which XPath 1.0 does not have, is `XPST0017`). A
  1.0 pattern thus accepts the `URIQualifiedName` spelling, which its XPath 1.0 expressions and predicates reject with
  `XPST0003`, as its steps already accepted `Q{uri}local` names. `key($name, 'v')` written without a prefix, a prefix
  other than `fn` bound to that namespace, and the `URIQualifiedName` spelling used to be `XTSE0340`.
- `oxixml-xslt`: a global variable or parameter whose evaluation fails reports its own error, and so does every global
  that reads it — directly, through other globals, through a key or through a pattern predicate. A global that had
  failed stayed marked as being evaluated, so the next read reported `XTDE0640` "the global variable declarations are
  circular" instead: `<xsl:variable name="g" select="$h + 1"/>`, with `$h` failing with `FORG0001`, did. A chain of
  globals that leads back to itself is still `XTDE0640` (XSLT 3.0 §9.11).
- `oxixml-xslt`: a static expression — `[xsl:]use-when`, a static variable or parameter, a shadow attribute — of a
  stylesheet that `fn:transform` compiles is evaluated under that stylesheet's own static context (XSLT 3.0 §9.7):
  `function-available`, `type-available`, `element-available` and `system-property` expand their argument with its
  namespaces, and `system-property('xsl:version')` gives `3.0`. They used to read the namespaces and the version of the
  stylesheet that made the call: the availability functions answered for whatever namespace it bound the prefix to, a
  prefix it did not bind made the compilation fail with `FOXT0002`, and a `version="2.0"` caller made
  `system-property('xsl:version')` answer `2.0`. (companion to #7)
- `oxixml-xslt`: an element that `[xsl:]use-when` excludes is as if it were not there (XSLT 3.0 §3.13.1), on every load
  of its module — a module imported or included twice, or reached through two imports, is read alike each time: nothing
  reads the element, and nothing is reported about it or its contents except an error in the `use-when` expression
  itself. Validation used to read the whole stylesheet before any `use-when` was evaluated, so the guards a portable
  stylesheet writes failed: an excluded `xsl:if` around an instruction this processor does not know was `XTSE0010`, an
  excluded template with an unbound prefix in `exclude-result-prefixes` `XTSE0808`, an excluded `<xsl:sequence
  select="1" bogus="1"/>` `XTSE0090`, and a `default-collation`, `expand-text` or `default-mode` an excluded element
  carried was read and could fail. Nothing else sees an excluded element either: the content model of its parent — an
  `xsl:param` after an excluded instruction is in its place, an `xsl:choose` whose every `xsl:when` is excluded is
  `XTSE0010` — nor the scan for stylesheet functions, which used to count an excluded `xsl:param` in a function's arity,
  nor keys, modes, named templates, attribute sets, character maps, accumulators, outputs, namespace aliases, global and
  static variables and parameters, or `xsl:import` and `xsl:include`, whose module is neither retrieved nor resolved. An
  excluded `xsl:sort`, `xsl:catch`, `xsl:matching-substring`, `xsl:output-character` or `xsl:fallback` of an extension
  instruction used to take effect all the same. Only what the expression itself needs is read from an excluded element:
  its namespaces, `[xsl:]version`, `[xsl:]xpath-default-namespace` and `xml:base`. On `xsl:stylesheet` and
  `xsl:transform`, `use-when` excludes the children and not the element, whose own attributes are read and reported as
  before. Exclusion follows the stripping of white space text nodes from the stylesheet (§3.13.1, §4.3): the white space
  beside an excluded element is stripped as it would be beside the element, and the text on either side of it stays
  apart, as before. `use-when` is read only where §3.13.1 puts it: `xsl:use-when` on an element in the XSLT namespace is
  no condition, and `_use-when` on a literal result element is an attribute to copy, not a shadow attribute. When no
  element is excluded, a stylesheet with several errors reports the one it reported before. The W3C tests
  `use-when-0107`, `-0122`, `-0205`, `-0221`, `-0414`, `-0416`, `-0421` and `-0501` now pass.
- `oxixml-xslt`: a static variable or parameter whose content is only comments, processing instructions or elements
  `[xsl:]use-when` excludes has empty content, as XSLT 3.0 §9.6 requires of it: §4.3 removes comments and processing
  instructions from a stylesheet. A comment inside one used to be `XTSE0010` "must have empty content".
- `oxixml-xslt`: no pattern aborts the process, however long or deeply nested, and none costs time exponential in its
  length. A path is matched with a stack of its own, so a chain of thousands of steps — `a/a/…/a` over a document as
  deep, which aborted, and `a/self::a/…`, which matched nothing — is matched on a thread of 2 MiB. A path that can reach
  a node in more than one way, through `//` or a `descendant` step, remembers what it has ruled out, so a match costs a
  few steps per step and ancestor: `x//a//a//a//a//a//a//a/b` over forty nested `a` elements took some 14 billion
  instructions, and now takes 28 million, most of them starting the processor. Parentheses that mean nothing are dropped
  in one pass, so twenty thousand of them around a name are read in linear time, where they overflowed the stack. An
  alternative matched over the whole tree — `x/(/list)`, `(/list/item | x)[1]`, `(key('k', '3') | x)[1]` — is evaluated
  from each node where one of its steps that start from that node selects something, and from one node where none does,
  which stands for all the others: `(/list/item | x)[1]` matched against an item and the list element of a list of 4,000
  items takes some 86 million instructions, as before. Where many nodes start such a step it is evaluated from each of
  them, which is still quadratic: over a list whose items each have an `x` child, `/list/item` is read once for each
  item. Within a transformation, what the alternative selects from a tree is then kept for every later match against
  that tree, unless it reads something that can change from one match to the next: `current()`, a local variable of
  `xsl:number` or `xsl:for-each-group`, a host function, or a function item. A selection kept does not keep its tree
  alive: a temporary tree the transformation lets go of is freed as before, and what was kept for it is let go the next
  time the kept selections are looked over for trees that are gone. `(//item)[1]` is evaluated once, from the root, so
  matching it against 300 elements takes some 40 million instructions instead of 2 billion.
- `oxixml-xslt`: a step predicate whose value cannot depend on the node's position — one that calls neither `position()`
  nor `last()` in its own focus and whose value cannot be a number, such as `item[@k = 3]`, `item[@k]` or
  `item[not(x)]`, but not `item[2 ! .]`, where `.` is the number 2 — is evaluated for the node being matched alone,
  where it was evaluated for every node the step selects, which made matching all the children of one parent quadratic:
  `item[@k = 3]` over 3,000 siblings took some 106 billion instructions, and now takes 157 million. A number written as
  a literal and `last()` are decided by counting, so `item[@k = 3][1]` stops at the first `item` it can. Since the
  predicate is not evaluated for the other nodes, an error it would raise for one of them, or an `xsl:message` a
  function it calls would write, no longer happens.
- `oxixml-fn`: `builtins()` builds the catalogue once per process and hands out clones that share it, and cloning a
  `FunctionRegistry` no longer copies its entries until the clone is changed. Before, every XPath, XQuery and XSLT
  static context registered its own copy of the 208 built-ins.
- `oxixml-xquery`: compiling a query that imports a long chain of library modules takes time in proportion to the number
  of modules. Before, it grew with their square: each module received its own copy of the function catalogue, built-ins
  and every declared function included, and duplicate declarations and visible variables were found by scanning every
  module's declarations. Compiling and running a query over a chain of 4,000 modules took 40.5 billion instructions and
  now takes 1.0 billion, about 250,000 per module.
- `oxixml-model`: a numeric shorthand (`1`, `1.5`, `1e0`) that is not the end of the text is read as that number.
  Before, its lexical form ran on to the end of the text: `Triple::from_str` and `Quad::from_str` read `<http://e/s>
  <http://e/p> 1 .` as the literal `"1 ."^^xsd:integer` and `<http://e/s> <http://e/p> 1 <http://e/g> .` as `"1
  <http://e/g> ."^^xsd:integer`, and likewise for decimals, doubles and the tab-separated form; `Term::from_str` read
  `<<( <s> <p> 1 )>>` with the object `"1 )>>"`, so the TSV results parser of `oxixml-sparql-results` read such a term
  back as a different one. Which texts are accepted is unchanged.
- `oxixml-turtle`: the crate compiles when another crate of the build enables `oxixml-model/rdf-12` while its own
  `rdf-12` is off, as when a program depends on `oxixml-sparql-results` with `rdf-12` and on `oxixml-turtle` without it.
  In that build the serializers write a triple term in RDF 1.2 syntax and a directional language-tagged literal as
  `"text"@en--ltr`, keeping its language and direction, and `N3Term::from(Term)` turns a triple term into a fresh blank
  node, which the original statement entails. The opt-in `rdf-12-unification-guard` feature tests that configuration.
- `oxixml-rdfxml`: the serializer no longer writes a directional language-tagged string as a plain `xml:lang` literal,
  which dropped its base direction, when another crate of the build enables `oxixml-model/rdf-12`. It refuses the triple
  with an `InvalidInput` error, as it already refused a triple term. Every refusal now happens before the serializer
  changes state: a reserved predicate, an RDF 1.2 term, and a code point that XML cannot represent anywhere in the
  triple. A refused triple therefore leaves no trace, and the next triple is written correctly. A predicate whose IRI
  does not end in an XML name (`http://example.com/`, `http://example.com/1`, `urn:x:`) is refused the same way; before,
  it was written as an element named `oxprefix:`, which is not XML. Before, a refused triple that opened a new subject,
  or the first triple of a document, left the output without its XML declaration, `<rdf:RDF>` or `rdf:Description` start
  tag, or wrote the next triple under the previous subject. The opt-in `rdf-12-unification-guard` feature tests the
  mixed configuration.
- `oxixml-trix`: a document that is not well-formed, or not namespace-well-formed, is rejected even where the parser
  reads nothing: an attribute given twice (`<graph a='1' a='2'>`), an attribute whose prefix is not bound, a comment
  holding `--`, a reference to an undeclared entity. The parser used to read past them, ignoring what it did not need.
- `oxixml-trix`: the serializer no longer writes a directional language-tagged string as a `<plainLiteral>` without its
  base direction when another crate of the build enables `oxixml-model/rdf-12`. It refuses the quad with an
  `InvalidInput` error, as it already refused a triple term. Every refusal, a code point that XML cannot represent
  included, now happens before anything of the quad is written. Before, a refused triple term or character left a
  truncated `<triple>` element in the output. The opt-in `rdf-12-unification-guard` feature tests the mixed
  configuration.
- `oxixml-jsonld`: without its `rdf-12` feature, the serializer no longer writes a directional language-tagged string
  with only `@language` when another crate of the build enables `oxixml-model/rdf-12`. The dataset is refused with the
  new `JsonLdErrorCode::UnsupportedDirectionalLiteral`, and nothing is written. The opt-in `rdf-12-unification-guard`
  feature tests that configuration.
- `oxixml-io`: without its `rdf-12` feature, a triple term that a backend yields because another crate of the build
  enabled `oxixml-turtle/rdf-12` is no longer returned with blank nodes left out of `rename_blank_nodes`; the statement
  is reported as an error instead. The tests no longer force `rdf-12` on through dev-dependencies, so a workspace test
  run covers the default build; the opt-in `rdf-12-unification-guard` feature tests the mixed configuration.
- `oxixml-canon`: without its `rdf-12` feature, a dataset holding a triple term with a blank node inside, at any depth
  and whatever the IRIs around it hold, which can only exist because another crate of the build enabled
  `oxixml-model/rdf-12`, is refused with the new `CanonicalizationError::UnsupportedTripleTerm`. Before, those blank
  nodes were neither hashed nor relabeled, so the output was not canonical, and the link between a blank node inside the
  triple term and the same node elsewhere was lost. A triple term without blank nodes is canonicalized as before.
- `oxixml-sparql-results`: when another crate of the build enables `oxixml-model/rdf-12` while this crate's `rdf-12` is
  off, the serializers no longer drop the base direction of a directional language-tagged string or leave out a triple
  term as if the variable were unbound. TSV writes both terms in RDF 1.2 syntax; XML and JSON, and CSV for a triple
  term, refuse the solution with an `InvalidInput` error that names the `rdf-12` feature, and write none of it. A
  literal that only names `rdf:dirLangString` as its datatype, without a language tag, is an ordinary typed literal and
  is written as before in every build. The opt-in `rdf-12-unification-guard` feature tests that configuration.
- `oxixml-sparql-results`: the XML parser recognizes the ITS `dir` attribute by its namespace,
  `http://www.w3.org/2005/11/its`, under whatever prefix the document binds to it. Without the `rdf-12` feature it now
  rejects the attribute in that namespace instead of ignoring it, which read the literal without its base direction, as
  the JSON parser and `<triple>` already did; with `rdf-12` it reads `i:dir` as well as `its:dir`. A `dir` attribute in
  another namespace is ignored in every build, and so is an unprefixed `dir`. Namespace declarations are read as
  written, as before: neither their number nor a declaration that breaks the constraints of Namespaces in XML makes a
  document fail.
- `oxixml-cli`: `validate --dtd` checks a document that starts with a byte order mark. It put the document type
  declaration in the wrong place, so after the mark an XML declaration was cut short and the document reported as not
  well-formed, and a line break panicked the command.
- `oxixml-cli`: `validate --dtd` and `validate --schematron` check the instance as given, Namespaces in XML included,
  and report one that is not well-formed at `<path>:<line>:<col>` (exit 2) as `--xsd`, `--rng` and `--rnc` do: `--dtd`
  answered `valid` for 407 of the 1,194 W3C and sample inputs `lint` rejects, `--schematron` for 10. `--dtd` keeps the
  lines of the instance in the copy it validates against the DTD, so a problem it finds in the instance's own text, such
  as one that makes it not well-formed, is located at its line in the input; validity errors are still all located at
  line 1, column 1, as before.
- `oxixml-cli`: the DTD that `validate --dtd` is given takes the place of the external subset the instance names, and
  the instance keeps its internal subset: what that declares stays internal, so its entities and its `standalone="yes"`
  mean what they meant. The internal subset was dropped, so an instance that declares entities, elements or attributes
  in it was invalid for want of them. Of the 746 valid W3C documents with an internal subset, validated each with its
  own external subset, or an empty DTD, 14 were valid and 727 now are (`sa02`, `sa03` and `sa04` among them). Of the 19
  others, `lint` rejects 12 too, 6 are XML 1.1 documents using what the validator does not support in that version, and
  one refers to a file outside its own directory, which `--dtd` does not read. Files the DTD refers to are read from
  below its directory, as before, and files the internal subset refers to from below the instance's. An instance read
  from standard input has no directory: the files its internal subset names are not read, and a reference to one is
  refused, exit 2, with a message that says so.
- `oxixml-cli`: `lint` and `validate` read a document in the encoding its byte order mark or XML declaration names, as a
  parser reading its bytes does; they read it as UTF-8, refusing a document in ISO-8859-1 with a character outside
  ASCII. The encodings read are UTF-8, UTF-16, US-ASCII, ISO-8859-1 to -10 and -13 to -16, windows-1250 to -1258,
  KOI8-R, KOI8-U, IBM866, macintosh, x-mac-cyrillic, Shift_JIS, EUC-JP, ISO-2022-JP, GBK, gb18030, Big5 and EUC-KR; a
  declaration naming another encoding, such as UTF-32, UTF-7, an EBCDIC code page or x-user-defined, is read as UTF-8,
  as before. A declaration that contradicts the bytes is refused (XML 1.0 §4.3.3): one naming UTF-16, under any label
  the encoding table gives it (`UTF-16LE`, `ucs-2`, `unicode` and the others), in a document that is not in UTF-16, and
  one naming another encoding than the document's byte order mark, which `lint` accepted (W3C hst-lhs-007). Both are
  reported as input that cannot be read, exit 2, as a document in UTF-16 declared UTF-8 already was. A document of the
  first kind was reported not well-formed by `lint`, exit 3, which read it as UTF-16 (W3C rmt-e2e-61), and answered
  `valid` by `validate`. `unicodefeff`, a label the table lacks, is read as UTF-8 by both, as before.
- `oxixml-cli`: `convert` reports data that the output format cannot hold, such as a JSON-LD `rdf:JSON` literal that is
  not JSON, as `cannot convert to <format>` rather than `cannot write output`, in RDF mode and in `--results` mode.
  `convert --help` lists every case of exit status 2.

## 0.1.2 - 2026-08-10

### Breaking

**`oxrdf` / `oxttl` API parity**

`oxixml-model`'s documentation has always claimed that code written against `oxrdf` ports over by changing only the
`use` path. It was not true: the crate handed out owned terms where `oxrdf` hands out borrows, which broke on the first
`for triple in &graph`. These changes close that gap, checked against `oxrdf` 0.3.3, `oxttl` 0.2.3, `oxrdfxml` 0.2.3,
`oxjsonld` 0.2.5, `oxrdfio` 0.2.5 and `spargebra` 0.4.6. Every signature below now matches its upstream counterpart.

- `oxixml-model` — **iteration yields borrows.** `Graph::iter`, `IntoIterator for &Graph`, `Dataset::iter`,
  `IntoIterator for &Dataset`, and every `GraphView` / `GraphViewMut` iterator now yield `TripleRef<'_>` / `QuadRef<'_>`
  instead of owned `Triple` / `Quad`. The pattern queries follow: `triples_for_subject`/`_predicate`/`_object` and
  `triples_for_pattern` yield `TripleRef<'_>`, `objects_for_subject_predicate` yields `TermRef<'_>`,
  `predicates_for_subject_object` yields `NamedNodeRef<'_>`, `subjects_for_predicate_object` yields
  `NamedOrBlankNodeRef<'_>`, and the singular `object_for_subject_predicate` / `subject_for_predicate_object` return the
  matching `Option<…Ref<'_>>`. Call `into_owned()` where an owned term is needed. The interning layer now decodes by
  borrowing from its string table, so iteration allocates nothing at all.
- `oxixml-model` — **mutators take borrows.** `Graph::insert`, `Dataset::insert` and `GraphViewMut::insert` take `impl
  Into<TripleRef<'a>>` / `impl Into<QuadRef<'a>>`, matching the `remove` and `contains` they sit next to; an owned value
  is now passed as `&triple`. `Dataset::graph_mut` takes `impl Into<GraphNameRef<'_>>` rather than `impl
  Into<GraphName>`, and the blanket `FromIterator`/`Extend` impls are split into an owned pair and a borrowed pair, as
  upstream has them.
- `oxixml-model` — **vocabulary constants are borrowed.** `vocab::{rdf, rdfs, xsd, geosparql}` constants are
  `NamedNodeRef<'static>` (`Copy`) instead of owned `NamedNode`, which is what lets `rdf::TYPE` be passed by value into
  any `impl Into<NamedNodeRef<'_>>` slot. Code that needs an owned node writes `rdf::TYPE.into_owned()`. (`oxixml-vocab`
  already used this shape.) Consequently `Literal::datatype` returns `NamedNodeRef<'_>` rather than `&NamedNode`.
- `oxixml-model` — **`&str` constructors accept any lifetime.** `NamedNode::new`, `NamedNode::new_unchecked`,
  `BlankNode::new`, `Variable::new`, `Literal::new_simple_literal`, `Literal::new_typed_literal` and the language-tagged
  constructors are bound by the new `IntoOxString` trait instead of `Into<OxString>`. `OxString` is `OxStr<'static>`, so
  the old bound rejected any `&str` that did not live for `'static` — the single most common thing a port from `oxrdf`'s
  `impl Into<String>` would hit. Borrowed input is copied; `OxString` and `String` input is moved without a new
  allocation, so the existing zero-copy paths are unchanged.
- `oxixml-model` — `Dataset::canonicalize_blank_nodes` and its `try_` variants return `HashMap<BlankNodeRef<'_>,
  BlankNode>` instead of `HashMap<BlankNode, BlankNode>`.
- `oxixml-turtle`, `oxixml-rdfxml`, `oxixml-jsonld`, `oxixml-trix`, `oxixml-io` — **serializers take borrows.** Every
  `serialize_triple` / `serialize_quad` (blocking, async and low-level) takes `impl Into<TripleRef<'a>>` / `impl
  Into<QuadRef<'a>>` instead of `&Triple` / `&Quad`. Existing `&owned` call sites keep compiling unchanged.
  `oxixml-io`'s internal default-graph extraction now returns a `TripleRef` and no longer clones the terms it forwards.

Three deviations from `oxrdf` remain, now stated in `oxixml-model`'s crate documentation rather than glossed over. None
changes what a term means. `Term` additionally implements `PartialEq` against `NamedNode`/`BlankNode`/`Literal`, which
makes `term == x.into()` ambiguous and requires naming the target as `term == Term::from(x)`; the owned accessors return
`OxString` rather than `String`; and `oxrdf`'s `#[deprecated]` `is_plain` / `LiteralRef::destruct` are not provided.

**Builder options take `impl Into<String>`**

`with_prefix` and `with_base_iri` took `&str`, where every upstream counterpart takes `impl Into<String>`: a `String`
built for the occasion could not be moved in, and generic code holding one had to borrow it back down. Both now take
`impl Into<String>` on `TurtleParser` / `TurtleSerializer`, `TriGParser` / `TriGSerializer`, `N3Parser`, `RdfXmlParser`
/ `RdfXmlSerializer`, `JsonLdParser`, and `oxixml-io`'s `RdfParser` / `RdfSerializer`, checked against `oxttl` 0.2.3,
`oxrdfxml` 0.2.3, `oxrdfio` 0.2.5 and `oxjsonld` 0.2.5. `JsonLdSerializer` already had the upstream signature. N-Triples
and N-Quads have no notion of a prefix in either processor, so neither gains a `with_prefix`.

- `oxixml-io`: `RdfParser::with_document_loader` now requires its closure to be `Send + Sync + UnwindSafe +
  RefUnwindSafe + 'static`, the bound `oxrdfio` states. It required `'static` alone, which is what let a non-`Send`
  loader reach the JSON-LD parsers.

**`oxixml-jsonld` parsers are `Send`**

`ReaderJsonLdParser`, `SliceJsonLdParser` and `TokioAsyncReaderJsonLdParser` held their document loader as `Box<dyn
DocumentLoader>`, so none of them was `Send` and none could be moved onto a worker thread — the ordinary way to read a
document off the request path. The box is now `Box<dyn DocumentLoader + Send>`, and `with_loader` /
`with_load_document_callback` require `Send` to match. `oxjsonld` puts the same bound on its own `LoadDocumentCallback`;
the `DocumentLoader` trait itself is unchanged, so a hand-written loader needs no edit unless it is genuinely
thread-hostile.

### Fixed

- `oxixml-jsonld`: `JsonLdSerializer::with_prefix` and `with_base_iri` were validated, stored, and then ignored — no
  `@context` was ever written, and the base never reached the output. They now produce the document `oxjsonld` produces:
  `{"@context": {…}, "@graph": […]}`, with `@base` first and the prefixes in name order (the empty prefix name written
  as `@vocab`), and node identifiers made relative to the base. Property keys stay expanded IRIs, exactly as upstream
  leaves them — declaring a prefix declares a term, it does not shorten the keys. `@type` is never made relative,
  because expansion resolves a type against `@vocab` rather than `@base`. With neither option set the output is
  unchanged. The one place the two processors genuinely differ — this crate runs the specified *fromRdf* algorithm,
  which folds `rdf:type` into the `@type` keyword, while `oxjsonld` streams it out as an ordinary property key — is now
  stated in the crate documentation instead of being left for a reader to discover. `oxixml-io`'s `RdfSerializer`
  forwards `with_prefix` and `with_base_iri` to the JSON-LD serializer, where `oxrdfio` drops both, so a JSON-LD
  document written through the umbrella crate carries the `@context` envelope where `oxrdfio` writes a bare array.
  Dropping a caller's option is the defect being fixed here, so the forwarding stays; both methods now say so.
- `oxixml-turtle`: `N3Term` gained the `From<NamedNodeRef<'_>>` impl `oxttl` has, so a vocabulary constant can be
  converted directly. Its `NamedNodeRef` was imported only under the `rdf-12` feature while the impl is unconditional,
  which stopped the crate compiling in its default configuration; the import is now unconditional too.

## 0.1.1 - 2026-08-06

A hardening release. It finishes the query/transform tier against its W3C suites, adds a typed SVG document model, and
makes arbitrary-precision `xs:integer`/`xs:decimal` the default. It breaks compatibility with 0.1.0 deliberately and
ships no compatibility shims: 0.1.0 is superseded and is to be yanked from crates.io when 0.1.1 goes out, so 0.1.1 is
the version to depend on.

### Breaking

Two of these change a public signature. The rest change what a correct call *answers*, which in practice matters more —
each names the rule it now follows.

**Public API**

- `oxixml-hdt`: `BitmapTriples::write` now returns `Result` (was infallible), and a new `HdtError::NonDenseSubjectIds`
  variant is returned rather than silently renumbering a gapped-subject structure; the SPO subject axis now handles
  non-dense subject ids correctly. Re-exported via the `oxixml` facade. No in-workspace caller is affected — all go
  through `HdtWriter::write`, which was already fallible.
- `oxixml-dsig` `KeyInfoItem`: the `DsaKeyValue` and `EcKeyValue` variants changed from unit variants to struct variants
  carrying parsed key material (`DsaKeyValue { p, q, g, y }`, `EcKeyValue { named_curve, public_key }`); code that
  pattern-matches on those two must be updated. (`RsaKeyValue` was already a struct variant at 0.1.0 and is unchanged.)

**Behaviour**

- `oxixml-regex`: `Regex::xpath` reads character classes against **XSD 1.0** — the version this processor implements and
  reports, since `system-property('xsl:xsd-version')` answers `1.0`. F&O 3.1 §5.6.1 defines the XPath regular-expression
  syntax by reference to the XML Schema grammar, so which appendix applies is a property of the processor rather than of
  the call. A host that implements XSD 1.1 compiles with the new `Regex::xpath_versioned(pattern, flags, version)`
  instead. `Regex::xsd` is unchanged: a `pattern` facet is read against the version of the schema document that carries
  it, which the validator already passes explicitly to `Regex::xsd_versioned`.
- `oxixml-fn`: `fn:xml-to-json` raises `FOJS0006` for a document node with two element children instead of silently
  taking the first one. A parsed document can never have that shape; an XQuery fragment and an XSLT temporary tree both
  can.
- `oxixml-fn` / `oxixml-xpath`: list-valued lexical forms separate on **XML white space** (`#x20 #x9 #xD #xA`), not on
  Unicode white space. This governs `cast as`, `castable as` and the `xs:IDREFS` / `xs:NMTOKENS` / `xs:ENTITIES`
  constructors (XPath 3.1 §19.3.4), the `cdata-section-elements` and `suppress-indentation` serialization parameters,
  and the pseudo-attributes of a text declaration read by `fn:parse-xml-fragment`. A value separated by a non-XML
  Unicode space such as U+00A0 used to be split into several tokens and now stays one, which is in no item type's
  lexical space — so it raises `FORG0001` (or the corresponding parameter/parse error) rather than silently producing
  extra items.
- `oxixml-fn`: `fn:idref` no longer tokenizes its argument. Each supplied string is one candidate IDREF value; a
  candidate holding white space now matches nothing, where before it matched as though it had been several candidates.
- `oxixml-xpath`: `KindTest::is_subtype_of` implements the XPath 3.1 §2.5.6.2 subtype-itemtype judgement rather than
  accepting only `node()` and identity, so `instance of`, `treat as` and function coercion over function items with a
  declared signature answer more relations true. Linked to it, §2.5.5.3's nilled-element exclusion now applies only to
  an element test that *names a type*: on a schema-validated tree, `element()`, `element(*)` and `element(N)` match a
  nilled element where they did not before.
- `oxixml-infoset` map keys: `same_key` is EXACT value comparison, not double promotion — two integers that round to the
  same `xs:double` stay DISTINCT map keys (QT3 `same-key-026`). `eq`/`compare` and `fn:distinct-values` keep promotion
  semantics, so this bites only for numeric keys of different types that used to collapse onto one `xs:double`.
- `oxixml-xslt`: `Transformation::as_sequence()` answers the raw result of a principal destination whose output method
  builds no tree (`json`, `adaptive` — `build-tree="no"`), instead of the empty document node such a destination used to
  stand for. Separately, the built-in shallow-copy template rule applied to a **document node** at the top level of a
  sequence now builds a document node of its own, which is what `xsl:copy` already did under the same condition (XSLT
  3.0 §6.7.3).

### Added

- New crate `trees/oxixml-svg` — a typed SVG 1.1/2.0 document model over `oxixml-dom` (`SvgDocument`/`SvgElement`),
  reference resolution with cycle detection, and a CSS cascade with a documented selector subset; a complete microsyntax
  layer (path data with spec error-recovery, transform lists, lengths/angles, colors incl. 149 named, paint,
  viewBox/preserveAspectRatio, points, SMIL clock/timing, style declarations); vocabulary catalogs (88 elements, 216
  attributes, content models); a geometry engine (bezier/arc math per SVG Appendix F, exact bounding boxes, path
  length/point-at-length, viewBox transforms); the `SvgBuilder` programmatic writer with correct escaping +
  `PathBuilder`; an SVG-aware linter (18 diagnostic codes); an `oxixml-cli` `svg` subcommand; and a facade `svg`
  feature.
- A W3C SVG 1.1 test-suite roundtrip harness (env-discovered, vendored at the shared suites dir).
- Arbitrary-precision `xs:integer` / `xs:decimal`: unbounded integer/decimal arithmetic, big numeric literals, casts in
  both directions, large `to` ranges, and exact map-key / distinct-values / index-of / sort semantics; `fn:unsignedLong`
  now reaches `u64::MAX`. Fixed-width in-range values are byte-identical (no format/perf change). New `oxixml-infoset`
  `BigInteger`/`BigDecimal` atomics.
- XSD 1.1: circular attribute groups now accepted (W3C bug 15795) and four §3.9.6 particle-restriction relaxations
  (emptiable-base occurrence, unbounded-base recurse reuse, single-branch map-and-sum).
- `oxixml-xml`: the serde `Deserializer` now surfaces text-only elements as scalar strings under `deserialize_any`,
  enabling internally-/adjacently-/untagged and flattened enum/struct deserialization (8 previously-blocked cases); 7
  remain limited by serde#1183 (numeric/bool variant recovery from untyped text), documented in-crate.
- `oxixml-dsig` signature algorithms: DSA (`#dsa-sha1`, `xmldsig11#dsa-sha256`) and ECDSA over P-256 and P-384
  (`xmldsig-more#ecdsa-sha1` through `-sha512`) sign+verify with RFC 6979 deterministic nonces, and RSASSA-PSS
  (`xmldsig-more#rsa-pss`) sign+verify.
- `oxixml-dsig` X.509: RFC 5280 §6.1 certification-path validation (signatures, validity dates, name chaining, basic
  constraints, key usage, critical extensions) via a public `PathValidator`.
- `oxixml-enc` key transport/agreement: RSA key generation (`RsaPrivateKey::generate`), and ECDH-ES (P-256/P-384) plus
  finite-field Diffie-Hellman (`dh-es`) key agreement deriving their key-encryption key via the ConcatKDF (the legacy
  `dh` agreement keeps XMLEnc 1.0 §5.5.2's own fixed key-derivation function).
- **A cooperative deadline for query and transformation.** `EvaluationLimits::declare_deadline` (`oxixml-xpath`) and
  `Parameters::with_deadline` (`oxixml-xslt`) stop a runaway expression or stylesheet with `XPDY0130` — the code the
  specification reserves for an implementation-defined limit — with a message saying the limit is a configurable
  deadline. It is checked *between* steps, at the checkpoints the call-depth budget already uses plus the evaluator's
  per-item loops, so an evaluation with no deadline never reads the clock. It is cooperative rather than a hard kill:
  one builtin that is itself slow runs to completion, and a caller that must reclaim the thread regardless still needs
  its own wall-clock guard.
- `fn:transform` (F&O 3.1 §16.4) in `oxixml-xslt`, which is the crate that can invoke an XSLT processor: the options map
  names a stylesheet, it is compiled with the resolver and base URI the calling transformation is using, and the
  prescribed result map is returned — the principal result under `output`, each secondary result under the absolute URI
  `xsl:result-document` wrote it to. Option entries this processor cannot honour are rejected rather than ignored, so a
  stylesheet is never silently given a transformation it did not ask for.
- A declared base output URI — `Parameters::with_base_output_uri` — which `fn:current-output-uri` and a relative
  `xsl:result-document href` are read against; and XSLT 3.0 §24.3's rule that the output URI is *absent* while
  evaluating stylesheet functions, dynamic function calls, global variables, stylesheet parameters and patterns.
- The `json` and `adaptive` output methods for `xsl:output` / `xsl:result-document`, including `build-tree="no"`
  destinations whose result is a raw sequence rather than a tree.
- `xsl:apply-imports` and `xsl:next-match` search an import-precedence *window* — at or above the floor of the current
  rule's import subtree and strictly below the current rule — so an overridden rule cannot re-match itself.
- `xsl:number` holds an unbounded place-marker value. XSLT 3.0 §12.3 converts `value=` to an `xs:integer` and XPath
  integers are unbounded, so `value="1e100"` now formats its hundred-and-one digits instead of saturating an `i64`; a
  numbering sequence with a range of its own (Roman numerals, words, the alphabetic sequences) falls back to decimal
  notation, which §12.3 licenses in as many words.
- DTD-declared `ID`/`IDREF` typing survives whitespace stripping: a tree `xsl:strip-space` re-materializes is the same
  document under XSLT 3.0 §4.4, so `fn:id`, `fn:idref` and `id(…)` patterns still resolve DTD-declared identifiers over
  it (`id-028` … `id-031`).
- Declared `xsl:function` signatures reach the XPath static context (`StaticContext::with_host_signatures`), so a
  function item obtained for a stylesheet function carries its declared type and takes part in function coercion and
  `instance of`.
- Source positions travel with a failure: `oxixml_infoset::ParseOptions::record_source_positions` is on for stylesheet
  compilation, and `XsltError` carries the position of the innermost instruction the error passed out of — which is what
  makes an `xsl:try`/`xsl:catch` diagnostic point at a line of the stylesheet.
- `FnContext::with_xml_version` — the XML version in force is part of the function context, so serialization and
  character-class decisions that differ between XML 1.0 and 1.1 follow the document rather than a default.
- `oxixml-testsuite`: catalogue `<environment>` reuse and `fn:collection` support across the QT3 drivers, XSLT 3.0 §3.11
  embedded stylesheets (`<source defines-stylesheet="true">`, resolved through the `xml-stylesheet` processing
  instruction and a declared `ID` attribute), and XInclude processing for sources that declare it.

### Changed / Fixed

- `oxixml-sparql-syntax` test harness: the manifest scanner now respects Turtle quoted-string / IRIREF boundaries; the
  crate now measures the full corpus (previously silently dropped ~20 entries whose descriptions contained a bare `a`).
  No parser behavior changed.
- Restore XSLT 3.0 §6.6.1 mode-declaration duplicate check to deferred (winning-precedence) semantics (a
  lower-precedence conflict resolved by a later higher-precedence declaration is not an error).
- A round of smaller F&O / engine completions: full Unicode `SpecialCasing` case mapping for
  `fn:upper-case`/`fn:lower-case` (`ß`→`SS`, ligature expansion, Greek final sigma), `fn:available-system-properties#0`,
  `xs:numeric` correctly subtyping `xs:anyAtomicType`, effective `xsl:function cache="yes"` memoization, two-phase XML
  1.0 §4.4/4.5 `EntityValue` semantics unified across `oxixml-dom`/`oxixml-sax`/`oxixml-infoset`, `fn:serialize`'s
  `json` output method now honoring the caller's `max_depth`, and a `CyrillicSupplementary` regex block-alias fix.
- **Global variables cost nothing per expression.** The XSLT run-time rebound every global variable, by value, into a
  fresh binding chain for every expression evaluated and every pattern matched — so a stylesheet that read a document
  into a global copied every item of it per expression. The globals now live on one shared, immutable binding chain
  built once and retargeted per site. Measured on one binary with the change gated behind an environment variable: 2000
  stylesheet-function calls over a large global, 6.337 s → 40.7 ms.
- XSLT base-URI rules on copies: a parentless copy keeps the base URI it was copied with, an attached copy inherits its
  new parent's (XSLT 3.0 §11.9.1), and a copied `xml:base` is resolved against the *copying* instruction rather than
  against where the original stood (§11.9.2).
- `fn:snapshot` of an attribute or namespace node that has a parent now succeeds for XPath and XQuery callers too, not
  only through `oxixml-xslt`'s own path: it returns the copy of that node on the copy of its parent element. Only a
  *parentless* attribute, namespace or text node is still rejected, which is `fn:copy-of`'s case and is unchanged.
- `oxixml-schema`/`oxixml-testsuite`: the XML Schema Test Suite writes its `version` selector at three levels —
  `testSet`, `testGroup` and the individual test — and the innermost one in force governs. The workspace harness read it
  only on the node it was looking at, so the XSD 1.0 pass was assembling `xs:alternative`, `targetNamespace` on
  `xs:element`, `xs:anyAtomicType` and `+INF` under XSD 1.0 and recording the refusals the suite asked for as failures.
  Measurement defect only; no validator behaviour changed, and the two independent runners now agree slot for slot.
- `oxixml-testsuite`: a retrieved document's external entities resolve against that document's own directory (XML 1.0
  §4.2.2), not against the test set's; and a stylesheet module's own external general entities are retrieved while the
  module is parsed.

### Security

- `oxixml-dsig` and `oxixml-enc` both cap RSA public exponents at a new `MAXIMUM_RSA_PUBLIC_EXPONENT_BITS` (256 bits),
  rejecting an implausibly large exponent before any `modpow` runs: `modpow`'s cost is linear in the exponent's bit
  width, so an unbounded exponent let a crafted key turn a single verify or key-transport operation into seconds of CPU
  time.

### Conformance

Measured on the 0.1.1 tree, from one binary built once and driven repeatedly, with every environment variable that
changes what is measured left unset. The XSLT catalogue was run four times — three from one binary and a fourth from a
fresh build — and all four agree on every one of the 14601 dispositions, id for id.

```text
XSLT 3.0    xslt30-test        7340 / 7420 adjudicated passed,  80 failed,  7181 skipped
                               98.9% of adjudicated cases, over the whole 14601-case catalogue
XPath 3.1   QT3/FOTS          21731 / 21731 passed,   0 failed, 10090 skipped   100.0%
XQuery 3.1  QT3/FOTS          29744 / 29744 passed,   0 failed,  2077 skipped   100.0%
XSD 1.0     xsdtests          39271 / 39309 passed,  38 failed,     11 skipped   99.9%
XSD 1.1     xsdtests          41434 / 41463 passed,  29 failed,     11 skipped   99.9%
```

Every failing case of those suites is named, classed and evidenced in an **expected-failure ledger inside the runner**,
and each run asserts that its failing set is exactly that table — in both directions, so a case that starts failing is a
regression and a ledgered case that stops failing is a stale claim. Both turn the run red. The 147 entries are 75 suite
defects (the case or its expectation is wrong or unsatisfiable, with a citation), 6 declared dependencies (streaming, or
a retrieval over the network), 30 expectations pinned to a Unicode version this workspace has moved past, and **36 named
gaps in this workspace**, listed as roadmap work in `TODO.md`. The QT3 drivers are gated on zero wrong answers rather
than zero failures, since a per-case timeout measures the machine and a wrong answer measures the processor; neither run
produced one.

The 7181 XSLT skips are labelled individually, because "skipped" hides the difference between a case written for a
processor this one is not and a case this processor cannot yet reach:

```text
4898  the catalogue's own <dependencies> declarations — streaming 2899, XSLT 2.0 only 1097,
      schema-aware 672, backwards compatibility 121, dynamic evaluation 59, and 50 across nine
      smaller labels
1460  cost:unicode-90 — a set the driver declines on a whole-catalogue run and runs on request
      (OXIXML_XSLT30_SETS=unicode-90); nothing puts these cases out of audience
 823  this workspace's own limits, of which 703 are stylesheets the compiler declined
      (704 GAP lines — see the note below), by construct:
         432 xsl:package   53 xsl:accumulator   10 xsl:evaluate
          90 xsl:merge     30 xsl:use-package    7 the parameter-document parameter
          59 xsl:source-document                23 xsl:fork
      and the remaining 120 are 65 transformations that raised before producing a tree,
      35 assert-message cases the xsl:message log is not complete enough to decide,
      13 expectations this parser does not accept as a fragment, and 7 across four smaller labels
```

The construct tally counts the 704 `GAP` lines the trace carries, one per stylesheet the compiler declined; 703 of them
are skipped under `not-implemented:compile`, and the extra one (`result-document-1406`) reaches its gap at run time and
is skipped under `not-implemented:transform`.

The other suites — RDF, JSON-LD, SPARQL syntax, RELAX NG, Schematron, HTML5, RDFa, Canonical XML, XMLDSig and xmlconf —
are itemised in the 0.1.0 entry below and were not re-measured for this release.

## 0.1.0 - 2026-07-29

### Added
- Phase 1 foundation: `oxixml-support` (SWAR byte scan, SHA-1/2 + HMAC, BigUint modpow, PRNG), `oxixml-unicode` (Unicode
  17.0.0 tables, NFC/NFD/NFKC/NFKD, XML name classes), `oxixml-encoding` (UTF-8/16, US-ASCII, the WHATWG single-byte set
  — ISO-8859-2..16, windows-125x, KOI8-R/U, IBM866, macintosh, x-mac-cyrillic — plus Shift_JIS, EUC-JP and ISO-2022-JP
  with incremental state machines; XML Appendix-F sniffing), `oxixml-text` (base64/hex/percent, ECMAScript + XSD float
  formatting), `oxixml-regex` (XSD + XPath regex flavors), `oxixml-iri` (RFC 3987, oxiri-shaped), `oxixml-langtag` (BCP
  47, oxilangtag-shaped), `oxixml-xsd` (XSD 1.1 datatypes, oxsdatatypes-shaped), `oxixml-qname` (names, namespaces).
- Phase 2 XML core: `oxixml-xml` — a complete quick-xml 0.41-shaped pull parser and writer (`Reader`, `NsReader`,
  `Writer`/`ElementWriter`, events, escaping, `Config`), the serde deserializer and serializer behind `serialize`, and
  the `async-tokio` feature; plus `oxixml-quickxml-compat`, a path-compatible drop-in shim for downstream `quick_xml`
  users.
- Phase 3 RDF base: `oxixml-model` (oxrdf-shaped RDF 1.2 model), `oxixml-json` (json-event-parser-shaped streaming
  JSON), `oxixml-vocab`, `oxixml-turtle` (N-Triples/N-Quads/Turtle/TriG/N3), `oxixml-rdfxml`, `oxixml-trix`,
  `oxixml-jsonld` (JSON-LD 1.1 expand/compact/flatten/toRdf/fromRdf), `oxixml-canon` (RDFC-1.0), `oxixml-hdt` (HDT
  binary read/write), `oxixml-io` (unified RDF I/O facade), `oxixml-sparql-syntax` (spargebra-shaped SPARQL 1.0/1.1/1.2
  query+update to algebra), `oxixml-sparql-results` (XML/JSON/CSV/TSV results I/O).
- Phase 4 trees & validation: `oxixml-dom` (DOM Level 3 Core-class arena tree with namespace fixup serialization),
  `oxixml-sax` (SAX2-style push API), `oxixml-infoset` (XDM data model), `oxixml-html` (HTML5 tokenizer + tree
  construction), `oxixml-dtd` (validating DTD processor with entity-expansion limits), `oxixml-catalog` (OASIS XML
  Catalogs 1.1), `oxixml-xinclude` (XInclude 1.0/1.1), `oxixml-schema` (XSD 1.0/1.1 validation), `oxixml-relaxng` (RELAX
  NG XML + compact syntax, derivative validation), `oxixml-schematron` (ISO Schematron).
- Phase 5 query & transform: `oxixml-fn` (XPath/XQuery F&O 3.1 function library), `oxixml-xpath` (XPath 1.0–3.1),
  `oxixml-xquery` (XQuery 3.1), `oxixml-xslt` (XSLT 1.0 complete + 2.0/3.0 essentials).
- Phase 6 security & format: `oxixml-c14n` (Canonical XML 1.0/1.1/Exclusive + 2.0), `oxixml-dsig` (XMLDSig sign+verify
  incl. RSA PKCS#1 v1.5 + HMAC), `oxixml-enc` (XMLEnc AES-CBC/GCM + AES-KW + RSA-OAEP/PKCS#1v1.5), `oxixml-fo` (XSL-FO
  1.1 tree/property model).
- Phase 7 umbrella & tools: `oxixml-rdfa` (RDFa 1.1 Core for HTML5/XHTML1/XHTML5/XML host languages, @role,
  rdfa:copy/rdfa:Pattern property copying, @datetime inference), the `oxixml` facade (42 feature-gated re-exports across
  8 families with runnable doctests), `oxixml-cli` (xmllint/xsltproc-class tool:
  doc/fmt/lint/validate/transform/query/canon/convert/rdf-format/ hdt/sparql subcommands with `--catalog` and
  `--xinclude`), and `oxixml-testsuite` (manifest-driven runners for every vendored conformance corpus plus an
  `oxixml-conformance-report` aggregator binary).
- Phase 8 release engineering: per-crate description/keywords/categories/readme + `[package.metadata.docs.rs]
  all-features = true` across all 44 publishable crates, per-crate READMEs, and `RELEASING.md` with the 8-tier
  topological publish order and dry-run baseline.
- Workspace scaffold: 45 layered crates, deny.toml bans for superseded upstream crates, workspace lints (`unsafe_code =
  "deny"`, `clippy::unwrap_used = "deny"`).
- `async-tokio` feature across the full RDF I/O stack (`oxixml-turtle`, `oxixml-rdfxml`, `oxixml-jsonld`, `oxixml-trix`,
  `oxixml-json`, `oxixml-io`, `oxixml-sparql-results`), signature-compatible with upstream oxttl/oxrdfio/sparesults,
  forwarded by the facade.
- `arbitrary` feature on `oxixml-xml` (Arbitrary impls for all event types, mirroring quick-xml 0.41) forwarded by
  `oxixml-quickxml-compat`; `serde` feature on `oxixml-iri`.
- Configurable element-depth guard in `oxixml-xml` (`Config::max_element_depth`, default 1024) surfaced through
  `oxixml-dom`'s `BuilderOptions::with_max_element_depth`.
- New embedding controls in `oxixml-xslt`: `Parameters::with_recursion_limit` (raises the default 1000-level
  template-instantiation ceiling) and `StaticOptions::with_backwards_compatibility` (default permissive; set `false` for
  strict `XTDE0160` rejection of evaluated `version="1.0"` elements); `CompiledStylesheet::transform_optional`
  transforms with an absent global context item (no source document required). `oxixml-xpath` gained
  `StaticContext::with_xslt_functions` (admits XSLT 1.0's `format-number`/`generate-id` under an XPath 1.0 static
  context) and an exported `calling_focus`, giving a host-defined function — XSLT's `fn:key`/`fn:id` — the calling
  context item.

### Fixed

- Production-hardening sweep (100+ confirmed findings across the workspace): XML 1.1 RestrictedChar enforcement and
  Namespaces 1.1 prefix undeclaration; entity-expansion budget (10k expansions / 10 MiB); namespace nesting-depth
  overflow (u16 → usize with checked push); UTF-16 byte-order evidence no longer overridden by a bare declared label;
  DOM end-of-line normalization, duplicate-attribute rejection, conflicting-prefix fixup and content-outside-root
  rejection; SAX ill-formedness now fatal (no infinite loop); HTML `<template>` contents serialization; iterative
  rewrites and depth guards eliminating stack-overflow aborts across infoset/html/xpath/xquery/jsonld/sparql/regex/dsig;
  SPARQL fresh-name collision and aggregate-serialization fixes with VALUES duplicate-variable rejection; F&O
  implicit-timezone semantics threaded end-to-end (XPath comparisons, XQuery FLWOR `order by`/`group by`,
  fn:min/max/distinct-values/ index-of/sort/deep-equal, xsl:sort); collation-aware XSLT keys/sort/grouping;
  `TextPosition` unified on 0-based storage with 1-based Display (upstream-compatible).
- 99%-gate conformance campaign: reader end-of-input well-formedness checks now run exactly once (previously an unclosed
  document made `check_well_formedness` synthesize `MissingEndTag` forever — unbounded memory growth); `XdmMap`
  rewritten as a persistent hash array-mapped trie (map:put/map:remove were O(n) full copies, quadratic in derivation
  loops), with `same_key`/`same_key_hash` using exact-value comparison (not numeric promotion) and per-type timezone
  distinction; XDM nodes retain the written namespace prefix; xsl:context-item, xsl:map/xsl:map-entry,
  fn:current-output-uri, fn:copy-of/fn:snapshot implemented; ordering comparisons reject non-ordered atomic types per
  F&O §8.2; `castable as` follows erratum XP.E5; wildcard name-tests are single terminals (no interior
  whitespace/comments); JSON function family (fallback option, duplicates policies, FOJS codes) and
  format-date/dateTime/number picture handling completed; gMonth pre-erratum leniency dropped; CTA/assertion
  inheritable-attribute visibility, targetNamespace on local declarations, open-content extension merging and XSD 1.1
  particle-restriction relaxations; QT3/xslt30 drivers gained a 30 s per-case budget (timeouts are recorded failures,
  never silent skips); the CLI lint two-phase workaround was removed.

### Conformance

All suites run against vendored W3C / RDF-tests corpora (discovered via `OXIXML_XML_SUITES_DIR` and
`OXIXML_TESTSUITE_DIR`; skipped silently when unset):

- W3C XML Conformance (incl. XML 1.1 + Namespaces 1.1): 984/988 not-well-formed cases detected (4 documented allowlist
  entries), 478/478 valid + invalid documents parsed; workspace harness well-formedness 1257/1257 and validity 931/931.
- RDF 1.1 Turtle 313/313, TriG 356/356, N-Triples 70/70, N-Quads 87/87; RDF 1.2 Turtle 96/96, TriG 60/60, N-Triples
  70/70, N-Quads 68/68.
- RDF/XML 166/166 · RDFC-1.0 canonicalization 86/86.
- JSON-LD 1.1: expand 376/376, compact 244/244, flatten 55/55, toRdf 455/455, streaming toRdf 471/471, fromRdf 52/52.
- SPARQL syntax (parse + algebra round-trip, positive + negative tests all passing): 1.0 199/199, 1.1 169/169, 1.2
  198/198 (workspace harness; per-crate gate agrees).
- ISO Schematron (schematron.com corpus): 307/307 (38 suite-defective fixtures documented and skipped: dangling
  sch:extends, non-castable anyType targets).
- W3C xmlconf DTD validation (oxixml-dtd): 933/933 (incl. the TESTSUITE-rooted eduni errata/namespaces/XML-1.1
  catalogs).
- XML Schema Test Suite: XSD 1.0 39020 pass / 118 fail (99.699%); XSD 1.1 whole-suite 41324 pass / 127 fail (99.694%)
  with assertions/CTA evaluated, inheritable attributes, targetNamespace on local declarations, open-content extension
  merging and 1.1 particle-restriction relaxations — 1.1 contribution sets (Saxonica/IBM/Oracle) 2246 pass / 21 fail
  (99.074%). The single contrib case that flips to fail (`s3_4_2_4si03`) is a stale suite-defect: its "invalid"
  expectation contradicts the same W3C bug-15795 resolution that makes the circular attribute-group cases valid; contrib
  still clears the 99% gate.
- QT3 (30 s per-case budget): XPath 21597 passed of 21645 attempted (99.8%); XQuery 29148 passed of 29271 attempted
  (99.6%). Version-pinned cases (XQ10/XQ30-exact) are skipped, not attempted.
- xslt30-test, 72-set core-language allowlist: 756 passed, 0 failed. Cases outside the allowlist's scope are skipped
  (streaming, packaging, schema-awareness, higher-order/ dynamic evaluation — documented gaps), as are two cases
  (function-0701, call-template-1003) that the engine transforms correctly but whose catalog assertions use absolute
  paths the harness's boolean-assertion evaluator does not bind a context item for.
- html5lib-tests (oxixml-html): tokenizer 7032/7032 cases (100%) across all six initial states; tree construction
  1792/1792 blocks (100%, scripting off, incl. the `<selectedcontent>` customizable-select reaction); encoding 82/82
  runnable blocks.
- W3C RDFa Test Suite (rdfa1.1, via `OXIXML_RDFA_SUITE_DIR`): html5 170/170, xhtml1 181/181, xhtml5 177/177, xml 126/126
  — 654/654 (100%) across all four host languages, verified by both the in-crate harness and the oxixml-testsuite
  runner.
- RELAX NG spectest: schemas 385/385, valid 289/289, invalid 291/291; compact syntax 87/87.
- Canonical XML 2.0 test cases: 30/30 · XMLDSig 1.1 interop: 45 documents verified as expected, incl. forged-signature /
  tampered-payload / wrong-HMAC negative sweeps.
