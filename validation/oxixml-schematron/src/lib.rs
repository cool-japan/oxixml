//! `oxixml-schematron` — [ISO/IEC 19757-3](https://www.iso.org/standard/55982.html) Schematron
//! rule-based validation, on the [`oxixml_xpath`] engine.
//!
//! Part of the [OxiXML](https://github.com/cool-japan/oxixml) workspace — the COOLJAPAN
//! Pure-Rust foundation for all XML and RDF processing.
//!
//! Schematron is a different kind of schema language from DTD, XSD or RELAX NG: instead of
//! describing a grammar, a schema is a set of *patterns*, each a set of *rules* that fire on the
//! nodes matching a *context*, each asserting or reporting the truth of an XPath *test*. This
//! crate [`Schematron::compile`]s a schema once — resolving `sch:phase` activation, `sch:let`
//! variables, `sch:pattern is-a`/`sch:param` instantiation of abstract patterns, and
//! `sch:rule`/`sch:extends` rule inheritance — into a [`Compiled`] schema that
//! [`Compiled::validate`]s any number of documents, producing a structured
//! [`SchematronReport`] with an [SVRL](https://schematron.com/document/321.html) serialization.
//!
//! # Example
//!
//! ```
//! use oxixml_schematron::Schematron;
//!
//! let schema = r#"
//!     <schema xmlns="http://purl.oclc.org/dsdl/schematron">
//!       <ns prefix="c" uri="urn:example:catalog"/>
//!       <pattern id="prices">
//!         <rule context="c:book">
//!           <assert test="c:price" id="has-price">every book needs a price</assert>
//!           <report test="c:price &lt; 0" role="warning">a negative price looks wrong</report>
//!         </rule>
//!       </pattern>
//!     </schema>
//! "#;
//!
//! let compiled = Schematron::compile(schema, None)?;
//!
//! let good = r#"<c:catalog xmlns:c="urn:example:catalog">
//!                 <c:book><c:price>9.99</c:price></c:book>
//!               </c:catalog>"#;
//! assert!(compiled.validate(good)?.is_valid());
//!
//! let bad = r#"<c:catalog xmlns:c="urn:example:catalog"><c:book/></c:catalog>"#;
//! let report = compiled.validate(bad)?;
//! assert!(!report.is_valid());
//! let failure = report.failed_asserts().next().expect("one failure");
//! assert_eq!(failure.id.as_deref(), Some("has-price"));
//! assert_eq!(failure.message, "every book needs a price");
//! # Ok::<(), oxixml_schematron::SchematronError>(())
//! ```
//!
//! # What is here
//!
//! | Concern | Type |
//! |---|---|
//! | Compiling | [`Schematron::compile`], [`Schematron::compile_with`] |
//! | A compiled schema | [`Compiled`] |
//! | `sch:include`/`sch:extends href` resolution | [`parse::IncludeResolver`] |
//! | Validating | [`Compiled::validate`], [`Compiled::validate_tree`] |
//! | Results | [`SchematronReport`], [`ActivePatternReport`], [`FiredRule`], [`CheckResult`], [`CheckOutcome`] |
//! | Errors | [`SchematronError`], [`SchematronResult`] |
//!
//! # Query binding
//!
//! Every XPath expression in a schema — `context`, `test`, `let`, `select`, `path`, `subject` —
//! compiles under [`oxixml_xpath`], the language level chosen by `queryBinding`: the default and
//! `"xslt"`/`"xslt1"` select XPath 1.0 semantics (what XSLT 1.0's Schematron skeleton evaluates
//! against), `"xslt2"` selects XPath 2.0, and `"xslt3"` selects XPath 3.0. See
//! [`compile::query_binding_version`] for the exact mapping.
//!
//! The `xslt` bindings — the default, `"xslt"`/`"xslt1"`, `"xslt2"` and `"xslt3"` — also put
//! XSLT's `current()` function in scope, as the ISO reference implementation, which compiles a
//! schema into a stylesheet, does. In a `test`, `let`, `value-of`, `name`, `subject` or
//! diagnostic expression it is the rule's context node, also from inside a predicate, where `.`
//! has already moved on. The XPath-only bindings (`"xpath"`, `"xpath2"`, `"xpath3"`, `"xpath31"`
//! and their variant spellings) do not have it. The rest of XSLT's function library — `key()`,
//! `document()`, `system-property()`, `format-number()`, `generate-id()` and so on — is not
//! offered under any binding.
//!
//! A rule's `context` is an XSLT pattern, and what a pattern may contain depends on the version of
//! XSLT the binding follows:
//!
//! | In a `context` | default, `"xslt"`, `"xslt1"` | `"xslt2"` | `"xslt3"` | XPath-only bindings |
//! |---|---|---|---|---|
//! | `current()` | rejected, `XPST0017` | the node being matched | the node being matched | not in scope, `XPST0017` |
//! | `$variable` | a `let` in scope | a `let` in scope | a `let` in scope | a `let` in scope |
//! | a dynamic error while matching a node | reported | the node does not match | the node does not match | reported |
//! | `.` followed by predicates | `.` is the document node | `.` is the document node | a predicate pattern | `.` is the document node |
//!
//! [XSLT 1.0 §12.4](https://www.w3.org/TR/1999/REC-xslt-19991116#misc-func) makes it an error to
//! use the current function in a pattern, so under the default, `"xslt"` and `"xslt1"` a
//! `context` that calls `current()` is rejected when the schema is compiled, with a message saying
//! why. [XSLT 2.0 §16.6.1](https://www.w3.org/TR/xslt20/#function-current) and [XSLT 3.0
//! §20.4.1](https://www.w3.org/TR/xslt-30/#func-current) allow it, as the node being matched
//! against the pattern, so under `"xslt2"` and `"xslt3"` the `context`
//! `item[count(//item[@key = current()/@key]) > 1]` matches exactly the `item`s whose key another
//! `item` shares (see below for how such a `context` is matched). The XPath-only bindings, under
//! which a `context` is an XPath expression rather than an XSLT pattern, have no `current()`. A
//! call to `current()` through a function item — `current#0()`, or
//! `function-lookup(xs:QName('fn:current'), 0)()` — raises `XTDE1360` wherever it is made, since
//! XSLT 3.0 §20.4.1 evaluates such a call "as if the context item is absent".
//!
//! Under every binding a `context` may refer to a variable, so `*[local-name() = $name]` sees a
//! `let` named `name`. XSLT 2.0 and 3.0 let a pattern refer to variables, and so does XSLT 1.0's
//! pattern grammar, [§5.2](https://www.w3.org/TR/1999/REC-xslt-19991116#patterns): "Predicates in
//! a pattern can use arbitrary expressions just like predicates in a location path." XSLT 1.0
//! forbids a variable reference only in the `match` attribute of `xsl:template`
//! ([§5.3](https://www.w3.org/TR/1999/REC-xslt-19991116#section-Defining-Template-Rules)) and the
//! `match` and `use` attributes of `xsl:key`
//! ([§12.2](https://www.w3.org/TR/1999/REC-xslt-19991116#key)), not in a pattern as such: the
//! `count` and `from` patterns of `xsl:number`
//! ([§7.7](https://www.w3.org/TR/1999/REC-xslt-19991116#number)) may hold one. The `let`s a
//! `context` may refer to are the schema's, the active phase's and its pattern's, but not its own
//! rule's, which are evaluated with the rule's context node in focus; a variable that is not in
//! scope is reported when the schema is compiled.
//!
//! Under `"xslt2"` and `"xslt3"`, a dynamic or type error raised while a `context` is matched
//! against a node means that the node does not match, as [XSLT 3.0
//! §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors) says and as [XSLT 2.0
//! §5.5.4](https://www.w3.org/TR/xslt20/#pattern-errors) allows as its recovery action: the node
//! goes to the next rule of the pattern whose context matches it, if any, and nothing is
//! reported. A static error is still reported, and so is `XPDY0130`, an implementation limit. Under
//! the other bindings every error in a `context` is reported, and under every binding so is every
//! error in an assertion, a `let` or a message.
//!
//! Under `"xslt3"` a `context` that is `.` followed by zero or more predicates is a predicate
//! pattern ([XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)): it matches every
//! node of the document — namespace nodes aside — that its predicates, applied to that node alone,
//! keep. Only a whole `context` is one, since [XSLT 3.0
//! §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) makes a predicate pattern a whole pattern
//! (`Pattern30 ::= PredicatePattern | UnionExprP`) that starts with `.`: in `. | item` the `.` is
//! not one, and nor is `(.)[@k]`. Everywhere else — under the other bindings, and for a `.` that
//! starts one alternative or operand among others — a `.` that is the first token of an
//! alternative or of an operand keeps the reading it has always had here: the root of the tree,
//! the document node of a parsed document, wherever the syntax tree puts it, so that
//! `./b => head()`, whose tree is `head(./b)`, is evaluated once, from the root, as it always has
//! been. Inside parentheses, as in `(.)/b` or `(. | /a)`, `.` is the node the expression is
//! evaluated for, as anywhere in XPath, and such a `context` is matched from every node, as it
//! always has been.
//!
//! ```
//! use oxixml_schematron::Schematron;
//!
//! // Inside the predicate `.` is each candidate `item`; `current()` is the `item` the rule fired
//! // on, which makes this the idiomatic duplicate-key check.
//! let compiled = Schematron::compile(
//!     r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
//!          <pattern>
//!            <rule context="item">
//!              <assert test="count(//item[@key = current()/@key]) = 1">duplicate key</assert>
//!            </rule>
//!          </pattern>
//!        </schema>"#,
//!     None,
//! )?;
//! let unique = r#"<list><item key="a"/><item key="b"/></list>"#;
//! assert!(compiled.validate(unique)?.is_valid());
//! let duplicated = r#"<list><item key="a"/><item key="a"/></list>"#;
//! assert_eq!(compiled.validate(duplicated)?.failed_asserts().count(), 2);
//! # Ok::<(), oxixml_schematron::SchematronError>(())
//! ```
//!
//! Under `"xslt2"` and `"xslt3"` the same test can be the rule's `context`, so that the rule fires
//! on the duplicates alone:
//!
//! ```
//! use oxixml_schematron::Schematron;
//!
//! let compiled = Schematron::compile(
//!     r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt3">
//!          <pattern>
//!            <rule context="item[count(//item[@key = current()/@key]) &gt; 1]">
//!              <report test="true()">duplicate key <value-of select="@key"/></report>
//!            </rule>
//!          </pattern>
//!        </schema>"#,
//!     None,
//! )?;
//! let report =
//!     compiled.validate(r#"<list><item key="a"/><item key="b"/><item key="a"/></list>"#)?;
//! let duplicates: Vec<_> = report
//!     .successful_reports()
//!     .map(|check| (check.location.as_str(), check.message.as_str()))
//!     .collect();
//! assert_eq!(
//!     duplicates,
//!     [
//!         ("/list[1]/item[1]", "duplicate key a"),
//!         ("/list[1]/item[3]", "duplicate key a")
//!     ]
//! );
//!
//! // Under `xslt`, as when `queryBinding` is absent, XSLT 1.0 forbids it.
//! let xslt = Schematron::compile(
//!     r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron" queryBinding="xslt">
//!          <pattern>
//!            <rule context="item[count(//item[@key = current()/@key]) &gt; 1]">
//!              <report test="true()">duplicate key</report>
//!            </rule>
//!          </pattern>
//!        </schema>"#,
//!     None,
//! );
//! assert!(xslt.is_err());
//! # Ok::<(), oxixml_schematron::SchematronError>(())
//! ```
//!
//! A variable in a `context`, unlike `current()`, works under every binding:
//!
//! ```
//! use oxixml_schematron::Schematron;
//!
//! let schema = r#"<schema xmlns="http://purl.oclc.org/dsdl/schematron">
//!                   <let name="reserved" value="//reserved/@name"/>
//!                   <pattern>
//!                     <rule context="user[@name = $reserved]">
//!                       <report test="true()">reserved name <value-of select="@name"/></report>
//!                     </rule>
//!                   </pattern>
//!                 </schema>"#;
//! let users = r#"<users><reserved name="root"/><user name="ann"/><user name="root"/></users>"#;
//! for binding in ["", r#" queryBinding="xslt2""#, r#" queryBinding="xpath""#] {
//!     let schema = schema.replace("<schema ", &format!("<schema{binding} "));
//!     let report = Schematron::compile(&schema, None)?.validate(users)?;
//!     let messages: Vec<_> = report
//!         .successful_reports()
//!         .map(|check| check.message.as_str())
//!         .collect();
//!     assert_eq!(messages, ["reserved name root"]);
//! }
//! # Ok::<(), oxixml_schematron::SchematronError>(())
//! ```
//!
//! **The `xslt` query binding's *executable* half — running an embedded XSLT sequence
//! constructor, as opposed to compiling its `select`/`test`/`context` attributes as XPath — is
//! out of scope for this crate and left for a future XSLT-hosted validator.** Every schema this
//! crate accepts is valid ISO Schematron; the boundary is that `sch:let` values, messages and
//! attributes must be XPath expressions rather than arbitrary `xsl:` sequence constructors,
//! which is how the overwhelming majority of real-world Schematron schemas are written.
//!
//! `context` is a restricted subset of XPath — an [XSLT match pattern] — that this crate
//! evaluates by rewriting it into a selecting path expression from the document root (see
//! [`compile::context_selecting_expression`]) rather than by implementing XSLT's full pattern
//! recognition algorithm, which needs an XSLT processor's node-test machinery this crate does
//! not have. Each top-level `|` alternative is evaluated as written if it is *rooted*, selecting
//! the same nodes from every node of the tree: if its first step is `/` or `//`, a variable
//! reference or a call that a pattern may start a path with (below), or `.` as its first token,
//! which is the root there, or if it is a parenthesized expression whose operands all are rooted,
//! such as `(/a | $v)/b`. Any other alternative is prefixed with `//` — a parenthesized one
//! included, so that `(/doc | section)` matches the `doc` element and every `section`, as
//! `//(/doc | section)` does — and with `//self::` when its first step is a `document-node()` test
//! with no axis written before it, which XSLT 2.0 and 3.0 §5.5.3 take "as self rather than child".
//! This is the same translation essentially every non-XSLT Schematron engine performs, and it is
//! exact for the pattern grammar real schemas use in practice: axis-free, `/`- and `|`-composed
//! steps with predicates.
//!
//! An alternative that is not a path at all, which no pattern grammar admits, is read the same
//! way when its value may hold a node. It is rooted if what it is applied to is — through `!`,
//! `treat as` and the like, as in `//a ! b` or `/r treat as element()` — or if it is a sequence of
//! rooted operands, or a call, not at the head of a path, whose arguments are rooted or literals,
//! as in `head(//a)`, which is how `//a => head()` reads. Otherwise `//` in front of it would apply
//! to its first operand alone, so under the bindings whose XPath is 2.0 or later it is evaluated
//! from every node instead, as `//(…)` around it would evaluate it: `a => head()` matches the
//! first `a` child of every node, as `root(.)//(EE)` says, not the first `a` of the document. A
//! leading `.` stays the root there, so `./b, c` matches the root's `b` children and every `c`, as
//! `./b | c` does. Under
//! the bindings that compile to XPath 1.0, whose expressions that may select nodes are all paths —
//! a call such as `id(@ref)` is one — every such alternative is prefixed with `//`, which applies
//! to the whole of a path, as it always has been.
//!
//! An alternative whose value cannot hold a node — a comparison, `and`, `or`, arithmetic, a sign,
//! `instance of`, a cast, a literal — matches no node however it is read, and under every binding
//! it is read as it always has been: as written if it starts with `/` or `.`, and with `//` in
//! front of it otherwise. So `/list/@k = 'x'` and `. = b` compile and match nothing, while
//! `-/list`, which becomes `//-/list`, does not compile. A whole `context` whose value cannot hold
//! a node is read as it always has been too, split at every top-level `|`: `a | b = 1`, which is
//! `(a | b) = 1`, is read `//a | //b = 1`, which compares every `b` of the document with `1`, and
//! raises the errors that comparison raises. A `||` outside brackets, which XPath 3.0
//! reads as string concatenation, is in no pattern grammar and selects no node: the alternatives of
//! a pattern are separated by `|`, and a `context` that has one is rejected with `XPST0003` under
//! every binding, as it always has been.
//!
//! The calls a pattern may start a path with are, under the bindings whose XPath is 1.0 or 2.0,
//! those of XSLT 1.0 and 2.0: "Location path patterns can also start with an id or key function
//! call with a literal argument" ([XSLT 1.0
//! §5.2](https://www.w3.org/TR/1999/REC-xslt-19991116#patterns)). Under the bindings whose XPath is
//! 3.0 or later they are those of XSLT 3.0, where "the EQName used for the function name must have
//! local part doc, id, element-with-id, key, or root, and must use the standard function
//! namespace", and `root()` takes no argument ([XSLT 3.0
//! §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax)). Their arguments must be literals or
//! variable references, as XSLT 3.0's are. `key()` is among them, but this crate does not offer it
//! under any binding, so a `context` that calls it does not compile. A path that starts with any
//! other call, such as `exactly-one(//list)/item`, is prefixed with `//`: the call is evaluated
//! from every node of the tree, as `root(.)//(EE)` evaluates it, which selects the same nodes at
//! the cost described below.
//!
//! A `context` is compiled once, as written, against the schema's own static context — its
//! namespaces, its default element namespace, and the function library its binding gives a
//! `context` — before it is rewritten, and its static errors are reported then, wherever they
//! stand, in a part the rewriting leaves out too: a syntax error, a prefix the schema does not
//! bind, a function that is not in scope, and a variable that names no `let` the `context` sees.
//! Two other static errors do not come from that compile: a `||` outside brackets, rejected as
//! above, and the rewriting's — an alternative whose value cannot hold a node is written as it
//! always has been, and that text may not compile where the `context` does: the `- a` of `- a | b`
//! is written `//- a`, which is then the error, `XPST0003`, as it has always been. Whether an
//! alternative is rooted, whether its value may hold a node and whether it starts with a
//! `document-node()` test is read off the syntax tree of that compile rather than off the text —
//! but for a leading `.`, which the tree, where parentheses leave no trace, cannot tell from a
//! parenthesized one, and which is read off the first token. The text is split where a scan of it
//! finds the operators, skipping string literals, braced URIs and comments — a comment, which
//! [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) permits "between tokens",
//! changes nothing, whatever it holds — and each piece is compiled on its own with the schema's
//! binding of each prefix it writes, and kept only if it compiles to its subtree as the rewriting
//! changes it; a `context` whose text a scan misreads is matched whole, from every node. Which
//! prefixes a piece writes is read off its subtree where the schema binds one prefix to the
//! namespace of a name, and otherwise from the XPath parser, which reports a prefix it cannot
//! resolve, or from the names of a compile against a context that binds each prefix sharing a
//! namespace with another to a namespace of its own.
//!
//! [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) puts `union`, `intersect` and
//! `except` in the pattern grammar too, and §5.5.3's `root(.)//(EE)` applies such an operator to
//! what its operands select from each node of the tree. Under the bindings whose XPath has these
//! operators — `"xslt2"`, `"xslt3"`, `"xpath2"`, `"xpath3"` and `"xpath31"` — an alternative whose
//! outermost operator is one of them is rewritten to do the same, rather than having only its first
//! operand prefixed with `//`. `union` separates alternatives as `|` does, so `a union b` matches
//! every `a` and every `b`. Operands joined by `intersect` and `except` are evaluated together from
//! every node of the tree, as `//(…)` around them would evaluate them, with `self::` before one
//! that starts with a `document-node()` test: `* except b` matches every element but the `b`s, as
//! `//(* except b)` does, and `a intersect *[@x]` matches every `a` with an `x` attribute. A rooted
//! operand selects the same nodes from every node, so where the operators allow it, it is left out
//! of that and evaluated once — `a intersect //b` is `//a intersect //b` — and operands that all
//! are rooted are evaluated as written. Among the operands evaluated from every node, one rooted by
//! its leading `.` is evaluated with `root(.)` in place of that `.`, so that it is the root there
//! too. This crate evaluates them from one node after another itself, rather than by writing
//! `//(…)` around them, which would nest them a level deeper than the pattern does and so could
//! take from the pattern one of the 64 levels of nesting the XPath parser allows. Evaluated so,
//! apart from the other alternatives, they still raise the type errors the expression would:
//! `XPTY0004` for an operand of the union, of `intersect` or of `except` that holds a value that is
//! not a node, and `XPTY0018` for a last step that gives both nodes and other values.
//!
//! The definition takes a difference node by node: `$v except b` leaves a `b` of `$v` out only of
//! what is selected from its own parent, so it matches every node of `$v`, the `b`s included. In
//! general `I except D`, with a rooted `I` and a `D` whose first step goes down from the node it is
//! applied to — along the `child`, `descendant`, `attribute` or `namespace` axis — matches what `I`
//! does: on a tree rooted at a document node some node has nothing that step reaches (a node
//! without children, or the document node, which has no attributes and no namespace nodes), and
//! from that node `D` selects nothing. So `$v except b` is evaluated as `$v`, and
//! `$v except b except //c` as `$v except //c`, and `D` is never evaluated — nor, then, is a
//! dynamic error it would raise, as [XPath 3.1
//! §2.3.4](https://www.w3.org/TR/xpath-31/#id-errors-and-opt) allows of a rewritten expression; a
//! static error in it is reported, as above. Any other run of `intersect` and `except` is evaluated
//! from every node, which evaluates its operands once per node of the document, which for an
//! operand such as `$v` is a pass over its value per node. A word is an operator only where the
//! XPath parser reads one, after an operand: in `r/union union b` only the second `union` is one,
//! an element named `union`, `intersect`, `except` or `current` stays an element, and `/ union /*`
//! is a path through an element named `union`, the reading XSLT 3.0 §5.5.2 notes — `(/) union (/*)`
//! is the union of `/` and `/*`. The text is split where its words are read as the XPath lexer
//! reads them, so `.union b` is `. union b`, and the split is kept only if the syntax tree the
//! parser made of the pattern says the same.
//!
//! Under every binding each alternative is evaluated on its own: one evaluated once, once, from
//! the root, however deep its syntax tree, and one evaluated from every node from one node after
//! another; every node of the validated tree they select matches. A node of another tree — one
//! that a variable holds, made by `parse-xml()` or read by `doc()` — never matches, under any
//! binding. Under `"xslt2"` and `"xslt3"` an alternative that does not call `current()` is
//! evaluated once in the same way, and matched one node at a time should that evaluation raise a
//! dynamic error, so that the error drops only the nodes it was raised for (an alternative that
//! cannot be taken apart into steps, as below, then matches nothing: without `current()` its every
//! evaluation raises the same error); one that calls it selects nodes that depend on the node
//! being matched, so no single evaluation from the root gives what it matches, and it is matched
//! one node at a time from the start. A path of forward-axis steps —
//! `child`, `attribute`, `self`, `descendant`, `descendant-or-self` or `namespace`, abbreviated or
//! not — starting with `/`, `//`, a leading `.`, a variable reference or a call a pattern may start
//! a path with (above), none of them calling `current()`, is matched right to left, as an XSLT
//! processor matches a pattern: a node matches if it passes the last step's axis, node test and
//! predicates and the node that step is applied to is selected by the steps before it, or by what
//! the path starts with. A predicate that cannot depend on a node's position, as in the
//! duplicate-key check above, is evaluated once per candidate node, which is the cost of the same
//! test written as an assertion. After `//`, the ancestors of the nodes tried are looked at once
//! for the whole document while the steps before do not call `current()`; once one does, they are
//! walked again for every candidate, as they are for a step on the `descendant` or
//! `descendant-or-self` axis, at a cost that grows with the depth of the tree. A step with a
//! predicate that may read the position, such as `[1]`, is evaluated whole from the candidate's
//! parent, for each candidate that passes the predicates before it: beside a predicate that scans
//! the document, as in `item[count(//item[@key = current()/@key]) > 1][1]`, that makes matching
//! cubic in the number of such `item`s. Any other alternative — a parenthesized step, a reverse
//! axis, a path that starts with any other call, operands of `intersect` or `except` evaluated
//! from every node as above, a syntax tree nested more than 256 levels deep — is matched by the
//! definition [XSLT 2.0](https://www.w3.org/TR/xslt20/#pattern-semantics) and
//! [XSLT 3.0](https://www.w3.org/TR/xslt-30/#pattern-semantics) give in §5.5.3: a node matches if
//! the alternative's selecting expression, evaluated from the root with `current()` bound to that
//! node, selects it. That costs a whole evaluation of the alternative per candidate node, and an
//! error that does not depend on `current()` is raised for every candidate, so that none matches.
//!
//! With the exceptions named below, compiling a `context` costs in proportion to its text,
//! whatever the size of the schema: it is
//! compiled as written against the schema's static context, which is not copied for it, and each
//! part of it against a static context that holds the schema's bindings of the prefixes the part
//! writes, however many prefixes the schema binds, to one namespace or to many; what the parts of a
//! pattern's contexts compile against is made once for the schema and shared. Where several
//! prefixes share a namespace, a part learns which it writes from the XPath parser, which reports a
//! prefix it cannot resolve, one compile of the part's text at a time, or from one compile against
//! a context, made for the schema at most four times whatever the number of its parts, that shows
//! every such prefix at once — but for prefixes of XML Schema's namespace and prefixes a function
//! reference is written through, which only the reports show. So a part that writes many of those
//! costs one compile of its text for each, in
//! proportion to their number times its length — an alternative that casts through thousands of
//! prefixes bound to XML Schema's namespace costs more than in proportion to its text — and binding
//! every prefix of such a namespace at once, which spares that, copies over the whole schema at
//! most four times the prefixes it declares. And every assertion, `let` and message is compiled
//! against the schema's whole static context and keeps a copy of its namespaces, as before, so a
//! schema that declares n namespaces and has n rules with an assertion each costs in proportion to
//! n squared. Nothing this crate does with a `context` — taking it apart, comparing, copying,
//! printing or dropping it — follows its syntax tree's nesting on the native stack further than a
//! fixed depth of 256, and a `context` that is a path of a hundred thousand steps, or a union of as
//! many alternatives, is compiled and matched on a small stack. The XPath parser and evaluator it
//! calls follow some nesting on the native stack, as they always have: the parser allows 64 levels
//! of brackets, and a long chain of operators is evaluated by recursion — a predicate of some 3,500
//! `and`s, `[a0 and … and a3485]`, overflows a 2 MiB thread's stack when it is matched — and the
//! variables bound for a validation are held as a chain as long as their number, which some 40,000
//! `let`s make long enough to overflow such a stack too. A predicate of that length in an operand
//! of a set operation, which is evaluated from every node, is evaluated on each node the operand
//! selects there: under `xslt3`, `a intersect item[@key = 'x0' or … or @key = 'x3999']` overflows a
//! 2 MiB thread's stack on a document with an `item` below its document element.
//!
//! The rewriting has these limits:
//!
//! * A `context` is matched from the root of a tree rooted at a document node, which is what
//!   [`Compiled::validate`] parses. An alternative whose rewritten form evaluates a leading `/` —
//!   one that starts with `/` or `//`, as written or prefixed, as `..` and `../b` are, one
//!   evaluated from every node, one with a set operator that has such an operand or is reduced to
//!   its first operand as above, or one that is no path and applies to such an operand or passes
//!   one to a call, as `//a ! b` and `head(//a)` do — can be matched on no other tree: on a tree
//!   whose root is not a document node, such as one built with
//!   `oxixml_infoset::TreeBuilder::new_element_rooted`, it fails with `XPDY0050` under every
//!   binding, before it is evaluated, and the failure is reported. So does `. except b`, whose
//!   rewritten form stands for one evaluated from every node, and so do `..`, `(.)/b`, `./b, c`,
//!   `. union b` and `. intersect self::node()`, each of which has a part read from every node. A
//!   rooted alternative that starts otherwise — with `.` as its first token, as `./b => head()`
//!   does, a variable reference or a call such as `id()` — and so a predicate pattern, or one
//!   whose value cannot hold a node and that starts with `.`, such as `. = b`, is evaluated as
//!   written on any tree, and an error it raises there is an error of the pattern like any other:
//!   the `FODC0001` of `id()` on a tree not rooted at a document node is reported under the
//!   bindings that report errors and means no match under `xslt2` and `xslt3`, and so does an
//!   `XPDY0050` raised by `treat as`. So the adjustments XSLT 2.0 and 3.0
//!   §5.5.3 make for a node without a parent, the `child-or-top`, `attribute-or-top` and
//!   `namespace-or-top` axes, never come into play, and nor does XSLT 2.0 §5.5.4's rule that a
//!   pattern starting with `/` or `//` does not match a node of such a tree rather than raising an
//!   error.
//! * Under the bindings that compile to XPath 1.0 only `|` separates alternatives. `intersect` and
//!   `except` do not compile there, and `union`, which the XPath parser accepts as `|`, is read as
//!   that operator inside one alternative, so only its first operand is prefixed with `//`, if it
//!   is not rooted — unless the alternative is parenthesized, as `(/a union b)` is, which is read
//!   whole, as any parenthesized alternative is.
//! * A `document-node()` test that starts a relative path inside parentheses, as in
//!   `(document-node() | a)/b`, is taken on the child axis rather than the self axis, so it never
//!   matches.
//! * A `context` is not checked against the pattern grammar of its binding's XSLT version: an
//!   expression the grammar does not allow is accepted and evaluated as rewritten. So a
//!   `context` that starts with a variable reference, such as `$v` or `$v//item`, which XSLT 3.0
//!   allows but XSLT 1.0 and 2.0 do not, is evaluated as written under every binding, and matches
//!   the nodes it selects; and one that starts with a call the grammar does not admit there is
//!   evaluated from every node, as above.
//!
//! # `let` scoping
//!
//! A `sch:let` inside a `sch:rule` is evaluated for every rule firing, with the rule's context
//! node as the context item. Every other `let` — a child of `sch:schema`, of the active
//! `sch:phase` or of a `sch:pattern` — is a global variable
//! ([ISO/IEC 19757-3 §5.4.5](https://www.iso.org/standard/55982.html)): it is evaluated once per
//! validated document, with the *document node* as the context item. So a pattern's `<let
//! name="n" value="count(*)"/>` counts the children of the document node (one, for a
//! well-formed document), not the children of the node a rule happens to fire on. Variables are
//! bound in the order schema, phase, pattern, rule: each may refer to those before it, and a
//! later one shadows an earlier one of the same name.
//!
//! A rule's `context` sees the same variables except its rule's own, under every binding (see
//! above). A pattern's `let`s are evaluated once the pattern is known to fire — unless the context
//! of one of its rules refers to one of them, as `$name` anywhere in it as written that the context
//! does not bind itself (in a part the rewriting leaves out too, but not inside
//! `some $name in …`, which binds a `$name` of its own): they are then evaluated before the rules
//! are matched, whether the pattern fires or not.
//!
//! [XSLT match pattern]: https://www.w3.org/TR/xslt-30/#patterns

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod compile;
mod current;
mod error;
mod location;
mod message;
mod model;
pub mod parse;
mod pattern;
pub mod report;
mod validate;

pub use compile::{Compiled, Schematron};
pub use error::{SchematronError, SchematronResult};
pub use model::{SCHEMATRON_1_5_NS, SCHEMATRON_NS, SVRL_NS};
pub use report::{ActivePatternReport, CheckOutcome, CheckResult, FiredRule, SchematronReport};
