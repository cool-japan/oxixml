//! The static context a pattern's predicates are evaluated under, the default priority of a
//! predicate pattern, what an error raised while a pattern is matched does, the steps a pattern
//! may not take, and the key names a `key()` call in a pattern expands.
//!
//! [XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics) defines matching by
//! evaluating the pattern's predicates, which are expressions of the element the pattern is
//! written on: they see the namespaces, the default collation and the static base URI in scope
//! there, exactly as an expression in a `select` attribute of the same element does. Each test
//! of the static context therefore asks the same question twice, once in a pattern and once in a
//! `select`, and expects one answer.
//!
//! [XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority) gives a predicate pattern the
//! priority 1 when it has predicates, however many, and −1 when it is a bare `.`.
//!
//! [XSLT 3.0 §5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors) makes a dynamic error or a
//! type error raised while a pattern is matched against an item a non-match for that item,
//! wherever the pattern is written; a circularity, and a static error, are still reported.
//!
//! The grammar of [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) gives a step
//! of a pattern a forward axis or none, so `..` and `parent::` are `XTSE0340` outside a
//! predicate.
//!
//! [XSLT 3.0 §20.2.2](https://www.w3.org/TR/xslt-30/#func-key) expands the name a `key()` call is
//! given with the namespace declarations in scope for the call, in a pattern as in a `select`.

use oxixml_infoset::Tree;
use oxixml_xslt::{ErrorPhase, Parameters, Stylesheet, XsltError};

/// The XPath 3.1 html-ascii-case-insensitive collation, under which `'abc' = 'ABC'`.
const CASE_BLIND: &str =
    "http://www.w3.org/2005/xpath-functions/collation/html-ascii-case-insensitive";

/// A text-writing XSLT 3.0 stylesheet carrying `attributes` on its root element, with `xs` bound.
fn stylesheet(attributes: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
                          xmlns:xs="http://www.w3.org/2001/XMLSchema" {attributes}>
             <xsl:output method="text"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// Compiles `text` and transforms `source`, returning the text output.
fn run(text: &str, source: &str) -> Result<String, XsltError> {
    let compiled = Stylesheet::compile_str(text)?;
    let tree = Tree::parse_str(source)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    compiled.transform_to_string(&tree.root())
}

/// The error code a transformation raised, or a readable stand-in for its output.
fn error_code(outcome: Result<String, XsltError>) -> String {
    match outcome {
        Ok(text) => format!("no error, produced `{text}`"),
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

/// The `id` of each `e` of `source` that a template rule matching `e[{predicate}]` selects, then
/// `|`, then the value of `predicate` in a `select` with each `e` in turn as the context item.
///
/// Both templates carry `template_attributes` and the stylesheet carries `stylesheet_attributes`,
/// so the pattern and the expression are written under one static context.
fn match_and_select(
    stylesheet_attributes: &str,
    template_attributes: &str,
    predicate: &str,
    source: &str,
) -> Result<String, XsltError> {
    let body = format!(
        r#"<xsl:template match="/">
             <xsl:apply-templates select="//e"/>|<xsl:apply-templates select="//e" mode="select"/>
           </xsl:template>
           <xsl:template match="e[{predicate}]" {template_attributes}>[<xsl:value-of select="@id"/>]</xsl:template>
           <xsl:template match="e" priority="-9"/>
           <xsl:template match="e" mode="select" {template_attributes}><xsl:value-of select="{predicate}"/>;</xsl:template>"#
    );
    run(&stylesheet(stylesheet_attributes, &body), source)
}

// --- the static context of a pattern's predicates ----------------------------------------------

/// A runtime cast to `xs:QName` resolves the prefix of its operand against the namespaces in
/// scope for the expression ([XPath 3.1 §3.14.2](https://www.w3.org/TR/xpath-31/#id-cast)), so a
/// prefix bound on the `xsl:template` resolves in its pattern as in its `select`. The pattern used
/// to see only the predeclared prefixes, so the cast failed and the rule matched nothing.
#[test]
fn a_qname_cast_in_a_predicate_resolves_with_the_patterns_namespaces() -> Result<(), XsltError> {
    let source = r#"<r><e id="1" q="p:local"/><e id="2" q="p:other"/><e id="3" q="local"/></r>"#;
    let predicate = "xs:QName(string(@q)) eq QName('urn:x', 'local')";
    assert_eq!(
        match_and_select("", r#"xmlns:p="urn:x""#, predicate, source)?,
        "[1]|true;false;false;"
    );
    // The binding nearest the pattern wins over the stylesheet's.
    assert_eq!(
        match_and_select(
            r#"xmlns:p="urn:elsewhere""#,
            r#"xmlns:p="urn:x""#,
            predicate,
            source
        )?,
        "[1]|true;false;false;"
    );
    Ok(())
}

/// A general comparison of strings uses the default collation in scope
/// ([XSLT 3.0 §3.7.1](https://www.w3.org/TR/xslt-30/#default-collation-attribute)), which
/// `[xsl:]default-collation` on the `xsl:template` sets for its pattern as for its `select`. The
/// pattern used to compare with the collation of the stylesheet as a whole.
#[test]
fn a_comparison_in_a_predicate_uses_the_patterns_default_collation() -> Result<(), XsltError> {
    let source = r#"<r><e id="1" a="abc"/><e id="2" a="abd"/></r>"#;
    assert_eq!(
        match_and_select(
            "",
            &format!(r#"default-collation="{CASE_BLIND}""#),
            "@a = 'ABC'",
            source
        )?,
        "[1]|true;false;"
    );
    // The other way round: the template restores the code point collation the stylesheet
    // replaced.
    assert_eq!(
        match_and_select(
            &format!(r#"default-collation="{CASE_BLIND}""#),
            r#"default-collation="http://www.w3.org/2005/xpath-functions/collation/codepoint""#,
            "@a = 'ABC'",
            source
        )?,
        "|false;false;"
    );
    Ok(())
}

/// The static base URI of an expression is the base URI of the element containing it
/// ([XSLT 3.0 §5.3.1](https://www.w3.org/TR/xslt-30/#static-context)), which `xml:base` on
/// the `xsl:template` moves for its pattern as for its `select`. The pattern used to see the base
/// URI of the stylesheet as a whole.
#[test]
fn a_predicate_sees_the_static_base_uri_of_the_patterns_element() -> Result<(), XsltError> {
    let source = r#"<r><e id="1" href="a.xml"/></r>"#;
    assert_eq!(
        match_and_select(
            "",
            r#"xml:base="http://example.com/rules/""#,
            "static-base-uri() eq xs:anyURI('http://example.com/rules/')",
            source
        )?,
        "[1]|true;"
    );
    assert_eq!(
        match_and_select(
            r#"xml:base="http://example.com/style/""#,
            r#"xml:base="rules/""#,
            "resolve-uri(@href) eq xs:anyURI('http://example.com/style/rules/a.xml')",
            source
        )?,
        "[1]|true;"
    );
    Ok(())
}

/// The patterns of `xsl:key`, `xsl:number` and `xsl:for-each-group` are matched under their own
/// static context too.
#[test]
fn key_number_and_grouping_patterns_use_their_own_static_context() -> Result<(), XsltError> {
    let local = "e[xs:QName(string(@q)) eq QName('urn:x', 'local')]";
    let body = format!(
        r#"<xsl:key name="k" match="{local}" use="'all'" xmlns:p="urn:x"/>
           <xsl:template match="/" xmlns:p="urn:x">
             <xsl:value-of select="key('k', 'all')/@id"/>
             <xsl:text>|</xsl:text>
             <xsl:for-each select="//e"><xsl:number count="{local}" level="any"/>,</xsl:for-each>
             <xsl:text>|</xsl:text>
             <xsl:for-each-group select="//e" group-starting-with="{local}">
               <xsl:value-of select="count(current-group())"/>,</xsl:for-each-group>
           </xsl:template>"#
    );
    let source = concat!(
        r#"<r><e id="1" q="p:other"/><e id="2" q="p:local"/>"#,
        r#"<e id="3" q="p:other"/><e id="4" q="p:local"/></r>"#
    );
    assert_eq!(run(&stylesheet("", &body), source)?, "2 4|,1,1,2,|1,2,1,");
    Ok(())
}

// --- the default priority of a predicate pattern -----------------------------------------------

/// A predicate pattern with predicates takes the priority 1, whatever the number of predicates;
/// a bare `.` takes −1. The predicates used to count half a point each, and the bare `.` −0.5.
#[test]
fn a_predicate_pattern_takes_priority_one_and_a_bare_dot_minus_one() -> Result<(), XsltError> {
    let applied: String = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|mode| format!(r#"<xsl:apply-templates select="//foo" mode="{mode}"/>"#))
        .collect();
    let body = format!(
        r#"<xsl:template match="/">{applied}</xsl:template>
           <xsl:template match=".[true()]" mode="a">[dot]</xsl:template>
           <xsl:template match="foo[@x]" mode="a">[foo]</xsl:template>
           <xsl:template match=".[true()]" mode="b">[dot]</xsl:template>
           <xsl:template match="foo" priority="0.99" mode="b">[foo]</xsl:template>
           <xsl:template match=".[true()][true()][true()]" mode="c">[dot]</xsl:template>
           <xsl:template match="foo" priority="1.2" mode="c">[foo]</xsl:template>
           <xsl:template match="node()" mode="d">[node]</xsl:template>
           <xsl:template match="." mode="d">[dot]</xsl:template>
           <xsl:template match="." mode="e">[dot]</xsl:template>
           <xsl:template match="foo" priority="-0.75" mode="e">[foo]</xsl:template>
           <xsl:template match="." mode="f">[dot]</xsl:template>
           <xsl:template match="foo" priority="-1.25" mode="f">[foo]</xsl:template>"#
    );
    // a: 1 against 0.5, declared first; b: 1 against 0.99; c: three predicates are still 1, below
    // 1.2; d: −1 against −0.5, declared last; e: −1 against −0.75; f: −1 against −1.25.
    assert_eq!(
        run(&stylesheet("", &body), r#"<r><foo x="1"/></r>"#)?,
        "[dot][dot][foo][node][foo][dot]"
    );
    Ok(())
}

/// The priorities are exactly 1 and −1: a rule declaring that priority ties with the predicate
/// pattern, which a mode declaring `on-multiple-match="fail"` reports as `XTDE0540`.
#[test]
fn a_predicate_pattern_ties_with_a_declared_priority_of_one_or_minus_one() {
    for (pattern, priority) in [
        (".[true()]", "1"),
        (".[true()][true()][true()]", "1"),
        (".[. instance of element()]", "1"),
        (".", "-1"),
    ] {
        let body = format!(
            r#"<xsl:mode name="m" on-multiple-match="fail"/>
               <xsl:template match="/"><xsl:apply-templates select="//foo" mode="m"/></xsl:template>
               <xsl:template match="{pattern}" mode="m">[dot]</xsl:template>
               <xsl:template match="foo" priority="{priority}" mode="m">[foo]</xsl:template>"#
        );
        assert_eq!(
            error_code(run(&stylesheet("", &body), "<r><foo/></r>")),
            "XTDE0540",
            "{pattern} against priority {priority}"
        );
    }
}

/// Only an item that is not a node falls through to the bare `.` once kind tests and predicate
/// patterns have had their turn.
#[test]
fn a_bare_dot_still_matches_what_nothing_else_does() -> Result<(), XsltError> {
    let body = r#"<xsl:template match="/">
          <xsl:apply-templates select="1, 's', r/foo, r/@x" mode="m"/>
        </xsl:template>
        <xsl:template match="." mode="m">[dot]</xsl:template>
        <xsl:template match=".[. instance of xs:integer]" mode="m">[int]</xsl:template>
        <xsl:template match="node()" mode="m">[node]</xsl:template>
        <xsl:template match="@*" mode="m">[attribute]</xsl:template>"#;
    assert_eq!(
        run(&stylesheet("", body), r#"<r x="1"><foo/></r>"#)?,
        "[int][dot][node][attribute]"
    );
    Ok(())
}

// --- an error while matching a pattern ---------------------------------------------------------

/// The declarations the error tests call on: `$name` names no key, `my:stop` ends with
/// `xsl:message terminate="yes"`, and `my:typed` returns a string where it declares
/// `xs:integer`.
const RAISING: &str = r#"<xsl:variable name="name" select="'nokey'"/>
    <xsl:function name="my:stop" xmlns:my="urn:my">
      <xsl:message terminate="yes">stop</xsl:message><xsl:sequence select="true()"/>
    </xsl:function>
    <xsl:function name="my:typed" as="xs:integer" xmlns:my="urn:my">
      <xsl:sequence select="'s'"/>
    </xsl:function>"#;

/// The source the error tests match against: three `e` elements, of which only the second makes
/// a predicate written with [`raising_for_the_second`] raise its error.
const THREE: &str = r#"<doc><e id="1"/><e id="2"/><e id="3"/></doc>"#;

/// A predicate that is true for the `e` elements of [`THREE`] but the second, for which it
/// evaluates `error`.
fn raising_for_the_second(error: &str) -> String {
    format!("if (@id = '2') then {error} else true()")
}

/// An error raised while a template rule's pattern is tested makes that node a non-match, and the
/// node goes to the rule of lower priority, whatever the error: a type error in `treat as`, an
/// error raised with a code of the stylesheet's own, a call to `key()` with a name nothing
/// declares, an availability function given a name that is not an `EQName`, a function that ends
/// the transformation with `xsl:message`, and a function result of the wrong type. Each of these
/// used to stop the transformation; only the errors of the `FO` and `XPTY` families were a
/// non-match.
#[test]
fn an_error_while_a_template_rule_is_matched_makes_the_node_a_non_match() -> Result<(), XsltError> {
    for error in [
        ". treat as element(f)",
        "error(QName('urn:app', 'app:stop'))",
        "key($name, 'v')",
        "function-available('&#xA0;concat')",
        "my:stop()",
        "my:typed()",
        "xs:integer('two')",
    ] {
        let body = format!(
            r#"{RAISING}
               <xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
               <xsl:template match="e[{}]" xmlns:my="urn:my">[<xsl:value-of select="@id"/>]</xsl:template>
               <xsl:template match="e" priority="-9">-</xsl:template>"#,
            raising_for_the_second(error)
        );
        assert_eq!(run(&stylesheet("", &body), THREE)?, "[1]-[3]", "{error}");
    }
    Ok(())
}

/// The rule holds wherever a pattern is matched: the `match` of `xsl:key`, the `count` and `from`
/// of `xsl:number`, `group-starting-with` and `group-ending-with`, a step on the `descendant` axis,
/// a pattern matched as the expression it is (one using `except`), and a predicate pattern tested
/// against an atomic value.
///
/// A step's predicate is applied to every node the step's axis selects, so that a positional
/// predicate sees the whole sequence; a node for which it raises drops out of that sequence and
/// the others stay, on the `descendant` axis as on the `child` axis. A pattern matched as its
/// equivalent expression is evaluated as a whole, and the error makes every node it was
/// evaluated for a non-match.
#[test]
fn an_error_while_any_pattern_is_matched_makes_the_item_a_non_match() -> Result<(), XsltError> {
    for error in [
        ". treat as element(f)",
        "error(QName('urn:app', 'app:stop'))",
        "key($name, 'v')",
    ] {
        let predicate = raising_for_the_second(error);
        let atomic = format!("if (. = 2) then {error} else true()");
        for (site, body, expected) in [
            (
                "xsl:key",
                format!(
                    r#"<xsl:key name="k" match="e[{predicate}]" use="'all'"/>
                       <xsl:template match="/"><xsl:value-of select="key('k', 'all')/@id"/></xsl:template>"#
                ),
                "1 3",
            ),
            (
                "xsl:number count",
                format!(
                    r#"<xsl:template match="/"><xsl:for-each select="//e">
                         <xsl:number count="e[{predicate}]" level="any"/>;</xsl:for-each></xsl:template>"#
                ),
                "1;1;2;",
            ),
            (
                "xsl:number from",
                format!(
                    r#"<xsl:template match="/"><xsl:for-each select="//e">
                         <xsl:number count="e" from="e[{predicate}]" level="any"/>;</xsl:for-each></xsl:template>"#
                ),
                "1;2;1;",
            ),
            (
                "group-starting-with",
                format!(
                    r#"<xsl:template match="/">
                         <xsl:for-each-group select="//e" group-starting-with="e[{predicate}]">(<xsl:value-of select="current-group()/@id"/>)</xsl:for-each-group>
                       </xsl:template>"#
                ),
                "(1 2)(3)",
            ),
            (
                "group-ending-with",
                format!(
                    r#"<xsl:template match="/">
                         <xsl:for-each-group select="//e" group-ending-with="e[{predicate}]">(<xsl:value-of select="current-group()/@id"/>)</xsl:for-each-group>
                       </xsl:template>"#
                ),
                "(1)(2 3)",
            ),
            (
                "a step on the descendant axis",
                format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
                       <xsl:template match="doc/descendant::e[{predicate}]">[<xsl:value-of select="@id"/>]</xsl:template>
                       <xsl:template match="e" priority="-9">-</xsl:template>"#
                ),
                "[1]-[3]",
            ),
            (
                "a pattern matched as an expression",
                format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
                       <xsl:template match="doc/e[{predicate}] except f">[<xsl:value-of select="@id"/>]</xsl:template>
                       <xsl:template match="e" priority="-9">-</xsl:template>"#
                ),
                "---",
            ),
            (
                "a predicate pattern and an atomic value",
                format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="1, 2, 3"/></xsl:template>
                       <xsl:template match=".[{atomic}]">[<xsl:value-of select="."/>]</xsl:template>
                       <xsl:template match="." priority="-9">-</xsl:template>"#
                ),
                "[1]-[3]",
            ),
        ] {
            assert_eq!(
                run(&stylesheet("", &format!("{RAISING}{body}")), THREE)?,
                expected,
                "{site}: {error}"
            );
        }
    }
    Ok(())
}

/// The error does not escape the matching at all, so an `xsl:try` around the instruction that
/// matched the pattern sees nothing to catch. It used to catch the error.
#[test]
fn an_error_while_a_pattern_is_matched_cannot_be_caught() -> Result<(), XsltError> {
    let body = format!(
        r#"{RAISING}
           <xsl:template match="/">
             <xsl:try><xsl:apply-templates select="//e"/><xsl:catch>caught</xsl:catch></xsl:try>
           </xsl:template>
           <xsl:template match="e[{}]">[<xsl:value-of select="@id"/>]</xsl:template>
           <xsl:template match="e" priority="-9">-</xsl:template>"#,
        raising_for_the_second("key($name, 'v')")
    );
    assert_eq!(run(&stylesheet("", &body), THREE)?, "[1]-[3]");
    Ok(())
}

/// Three kinds of failure stay errors. A circularity, which §5.5.4 itself exempts: an `xsl:key`
/// whose pattern reads a global variable defined by the same key is `XTDE0640`, and so is a
/// predicate recursing without end, which exhausts the stack the transformation may take. A
/// static error that is only raised when the predicate runs, such as a reference to a variable
/// nothing declares. And a limit the application set, such as the budget of instructions. A
/// predicate pattern tested against an atomic value reports them too; it used to swallow every
/// error.
#[test]
fn a_circularity_a_static_error_and_a_limit_are_still_reported() -> Result<(), XsltError> {
    let circular = r#"<xsl:key name="k" match="e[@id = $p]" use="@id"/>
        <xsl:variable name="p" select="string(key('k', '2')/@id)"/>
        <xsl:template match="/"><xsl:value-of select="count(key('k', '2'))"/></xsl:template>"#;
    assert_eq!(
        error_code(run(&stylesheet("", circular), THREE)),
        "XTDE0640"
    );

    let recursive = r#"<xsl:function name="my:deep" xmlns:my="urn:my">
          <xsl:param name="n"/><xsl:sequence select="my:deep($n + 1)"/>
        </xsl:function>
        <xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
        <xsl:template match="e[my:deep(1)]" xmlns:my="urn:my">[e]</xsl:template>"#;
    assert_eq!(
        error_code(run(&stylesheet("", recursive), THREE)),
        "XTDE0640"
    );

    let unbound = r#"<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
        <xsl:template match="e[$nope]">[e]</xsl:template>"#;
    match run(&stylesheet("", unbound), THREE) {
        Ok(output) => panic!("the unbound variable gave {output:?}"),
        Err(error) => {
            assert_eq!(error.code(), Some("XPST0008"), "{error}");
            assert_eq!(error.phase(), ErrorPhase::Static, "{error}");
        }
    }

    // A mode applied to atomic values alone, so that no node is ever tested against the rule.
    for predicate in ["$nope", "my:deep(1)"] {
        let atomic = format!(
            r#"<xsl:function name="my:deep" xmlns:my="urn:my">
                 <xsl:param name="n"/><xsl:sequence select="my:deep($n + 1)"/>
               </xsl:function>
               <xsl:template match="/"><xsl:apply-templates select="1, 2" mode="m"/></xsl:template>
               <xsl:template match=".[{predicate}]" mode="m" xmlns:my="urn:my">[m]</xsl:template>"#
        );
        let expected = if predicate == "$nope" {
            "XPST0008"
        } else {
            "XTDE0640"
        };
        assert_eq!(
            error_code(run(&stylesheet("", &atomic), THREE)),
            expected,
            "{predicate} on an atomic value"
        );
    }

    let busy = r#"<xsl:function name="my:busy" xmlns:my="urn:my">
          <xsl:for-each select="1 to 100000"><xsl:if test="false()"/></xsl:for-each>
          <xsl:sequence select="true()"/>
        </xsl:function>
        <xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
        <xsl:template match="e[my:busy()]" xmlns:my="urn:my">[e]</xsl:template>
        <xsl:template match="e" priority="-9">-</xsl:template>"#;
    let compiled = Stylesheet::compile_str(&stylesheet("", busy))?;
    let tree = Tree::parse_str(THREE)
        .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
    let limited = compiled
        .transform_with(&tree.root(), &Parameters::new().with_step_limit(1000))
        .map(|transformation| transformation.as_str().to_owned());
    assert_eq!(error_code(limited), "OXIXML0001");
    Ok(())
}

/// A global variable or parameter whose evaluation fails reports its own error, and so does every
/// global that reads it, directly, through a chain of others, through a key or through a pattern
/// predicate: a global that failed is not "in progress", so reading it is no circularity. Only a
/// chain of globals that leads back to itself is `XTDE0640`
/// ([XSLT 3.0 §9.11](https://www.w3.org/TR/xslt-30/#circularity)), and of a circularity and a
/// failure in one stylesheet, the one that is met first is reported. Every failing case used to
/// report `XTDE0640`.
#[test]
fn a_global_that_fails_reports_its_own_error_and_not_a_circularity() {
    let template = r#"<xsl:template match="/"><xsl:value-of select="$g"/></xsl:template>"#;
    let failing = r#"<xsl:variable name="h" select="xs:integer('x')"/>"#;
    for (label, declarations, expected) in [
        (
            "a variable read before it",
            format!(r#"<xsl:variable name="g" select="$h + 1"/>{failing}"#),
            "FORG0001",
        ),
        (
            "a variable read after it",
            format!(r#"{failing}<xsl:variable name="g" select="$h + 1"/>"#),
            "FORG0001",
        ),
        (
            "a chain of variables",
            format!(
                r#"<xsl:variable name="g" select="$i"/><xsl:variable name="i" select="$h"/>{failing}"#
            ),
            "FORG0001",
        ),
        (
            "a parameter's default",
            format!(r#"<xsl:param name="g" select="$h"/>{failing}"#),
            "FORG0001",
        ),
        (
            "a parameter that fails",
            r#"<xsl:variable name="g" select="$h"/><xsl:param name="h" as="xs:integer" select="'x'"/>"#
                .to_owned(),
            "XTTE0600",
        ),
        (
            "a key whose use reads it",
            format!(
                r#"<xsl:key name="k" match="e" use="$h"/><xsl:variable name="g" select="count(key('k', '1'))"/>{failing}"#
            ),
            "FORG0001",
        ),
        (
            "a pattern predicate that reads it",
            format!(
                r#"<xsl:variable name="g"><xsl:apply-templates select="//e" mode="m"/></xsl:variable>
                   <xsl:template match="e[$h]" mode="m">[e]</xsl:template>{failing}"#
            ),
            "FORG0001",
        ),
        (
            "a circularity",
            r#"<xsl:variable name="g" select="$i"/><xsl:variable name="i" select="$g"/>"#
                .to_owned(),
            "XTDE0640",
        ),
        (
            "a circularity through a key",
            r#"<xsl:key name="k" match="e" use="$g"/><xsl:variable name="g" select="count(key('k', '1'))"/>"#
                .to_owned(),
            "XTDE0640",
        ),
        (
            "a circularity declared before a failure",
            format!(
                r#"<xsl:variable name="g" select="$i"/><xsl:variable name="i" select="$g"/>{failing}"#
            ),
            "XTDE0640",
        ),
        (
            "a circularity after a failure that nothing refers to",
            format!(
                r#"{failing}<xsl:variable name="g" select="$i"/><xsl:variable name="i" select="$g"/>"#
            ),
            "XTDE0640",
        ),
        (
            "a failure met before a circularity",
            format!(
                r#"{failing}<xsl:variable name="g" select="$h, $i"/><xsl:variable name="i" select="$g"/>"#
            ),
            "FORG0001",
        ),
    ] {
        assert_eq!(
            error_code(run(&stylesheet("", &format!("{declarations}{template}")), THREE)),
            expected,
            "{label}"
        );
    }
}

/// A pattern that starts with a `key()` call names its key with a string literal, so a name that
/// is not an `EQName`, a prefix with no namespace declaration in scope, and a name no `xsl:key`
/// declares are known before anything is matched, and §20.2.2 lets them be reported as the
/// static error `XTDE1260` — in every XSLT version, and whether or not the pattern is ever
/// matched. Under §5.5.4 the dynamic error would otherwise make the rule silently match nothing.
/// The same call inside a predicate is still evaluated, and its error is a non-match.
#[test]
fn a_pattern_rooted_at_key_with_a_name_nothing_declares_is_a_static_error() -> Result<(), XsltError>
{
    let key = r#"<xsl:key name="k" match="e" use="@id"/>"#;
    let unused = |pattern: &str| {
        format!(
            r#"{key}<xsl:template match="/">x</xsl:template>
               <xsl:template match="{pattern}" mode="never">[k]</xsl:template>"#
        )
    };
    for (label, body) in [
        ("an undeclared key", unused("key('nokey', '2')")),
        ("an undeclared prefix", unused("key('zz:k', '2')")),
        (
            "a name that is not an EQName",
            unused("key('k&#xA0;', '2')"),
        ),
        ("the fn: spelling", unused("fn:key('nokey', '2')")),
        ("after a comment", unused("(: k :) key('nokey', '2')")),
        ("the second alternative", unused("e | key('nokey', '2')")),
        (
            "a key use-when excludes",
            format!(
                r#"<xsl:key name="nokey" match="e" use="@id" use-when="false()"/>{}"#,
                unused("key('nokey', '2')")
            ),
        ),
        (
            "the match of xsl:key",
            format!(
                r#"{key}<xsl:key name="k2" match="key('nokey', '2')" use="1"/>
                   <xsl:template match="/">x</xsl:template>"#
            ),
        ),
        (
            "the count of xsl:number",
            format!(
                r#"{key}<xsl:template match="/"><xsl:for-each select="//e">
                     <xsl:number count="key('nokey', '2')"/></xsl:for-each></xsl:template>"#
            ),
        ),
    ] {
        for version in ["1.0", "2.0", "3.0"] {
            let text = stylesheet("", &body).replacen(
                r#"version="3.0""#,
                &format!(r#"version="{version}""#),
                1,
            );
            match Stylesheet::compile_str(&text) {
                Ok(_) => panic!("{label} ({version}) compiled"),
                Err(error) => {
                    assert_eq!(
                        error.code(),
                        Some("XTDE1260"),
                        "{label} ({version}): {error}"
                    );
                    assert_eq!(
                        error.phase(),
                        ErrorPhase::Static,
                        "{label} ({version}): {error}"
                    );
                }
            }
        }
    }
    // A key declared after the rule, and one named in the braced notation, are declared.
    let declared = r#"<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
        <xsl:template match="key('Q{}k', '2')">[k]</xsl:template>
        <xsl:template match="e" priority="-9">-</xsl:template>
        <xsl:key name="k" match="e" use="@id"/>"#;
    assert_eq!(run(&stylesheet("", declared), THREE)?, "-[k]-");
    // Inside a predicate the call runs, and raises the error the rule turns into a non-match.
    let predicate = format!(
        r#"{key}<xsl:template match="/"><xsl:apply-templates select="//e"/></xsl:template>
           <xsl:template match="e[key('nokey', '2')]">[k]</xsl:template>
           <xsl:template match="e" priority="-9">-</xsl:template>"#
    );
    assert_eq!(run(&stylesheet("", &predicate), THREE)?, "---");
    Ok(())
}

// --- the steps a pattern may take ----------------------------------------------------------------

/// The pattern grammar has no reverse step: `ForwardStepP` is the only step it defines, and
/// `parent::` and the abbreviated `..` are reverse steps. Every pattern below parses as an
/// expression and is `XTSE0340` as a pattern — in a template rule, an `xsl:key`, `xsl:number` and
/// `xsl:for-each-group`, and in every XSLT version. They used to compile, and meant something
/// else: `parent::doc/e` matched an `e` whose parent is a `doc`, as the expression does;
/// `e except ..` and `e union ..` matched every `e`; and the others matched nothing, `..` being
/// read as the name of an element, and `parent::node()` never selecting the node it is tested
/// against.
#[test]
fn a_reverse_step_outside_a_predicate_is_not_a_pattern() {
    let common = [
        "..",
        "e/..",
        "@*/..",
        "/..",
        "../e",
        "doc/e/..",
        "parent::doc/e",
        "parent::node()",
    ];
    let in_3_0_only = [
        "(..)",
        "e except ..",
        "e union ..",
        "$v/..",
        "key('k', '1')/..",
    ];
    for version in ["1.0", "2.0", "3.0"] {
        let patterns: Vec<&str> = if version == "3.0" {
            common.iter().chain(in_3_0_only.iter()).copied().collect()
        } else {
            common.to_vec()
        };
        // The same stylesheets with a forward step in place of the reverse one compile.
        for pattern in ["e", "doc/e", "key('k', '1')/e"] {
            let body = format!(
                r#"<xsl:key name="k" match="e" use="1"/><xsl:template match="/">x</xsl:template>
                   <xsl:template match="{pattern}">[x]</xsl:template>
                   <xsl:key name="k2" match="{pattern}" use="1"/>
                   <xsl:template name="t"><xsl:number count="{pattern}"/>
                     <xsl:for-each-group select="*" group-starting-with="{pattern}"/></xsl:template>"#
            );
            let text = stylesheet("", &body).replacen(
                r#"version="3.0""#,
                &format!(r#"version="{version}""#),
                1,
            );
            if let Err(error) = Stylesheet::compile_str(&text) {
                panic!("({version}): `{pattern}`: {error}");
            }
        }
        for pattern in patterns {
            for (site, body) in [
                (
                    "template",
                    format!(r#"<xsl:template match="{pattern}">[x]</xsl:template>"#),
                ),
                (
                    "xsl:key",
                    format!(r#"<xsl:key name="k2" match="{pattern}" use="1"/>"#),
                ),
                (
                    "xsl:number",
                    format!(
                        r#"<xsl:template name="t"><xsl:number count="{pattern}"/></xsl:template>"#
                    ),
                ),
                (
                    "xsl:for-each-group",
                    format!(
                        r#"<xsl:template name="t">
                             <xsl:for-each-group select="*" group-starting-with="{pattern}"/>
                           </xsl:template>"#
                    ),
                ),
            ] {
                let body = format!(
                    r#"<xsl:variable name="v" select="/"/><xsl:key name="k" match="e" use="1"/>
                       <xsl:template match="/">x</xsl:template>{body}"#
                );
                let text = stylesheet("", &body).replacen(
                    r#"version="3.0""#,
                    &format!(r#"version="{version}""#),
                    1,
                );
                match Stylesheet::compile_str(&text) {
                    Ok(_) => panic!("{site} ({version}): `{pattern}` compiled"),
                    Err(error) => assert_eq!(
                        error.code(),
                        Some("XTSE0340"),
                        "{site} ({version}): `{pattern}`: {error}"
                    ),
                }
            }
        }
    }
}

/// A predicate holds an expression, not a pattern, so a reverse step inside one is as legal as
/// anywhere else in XPath.
#[test]
fn a_reverse_step_inside_a_predicate_is_legal() -> Result<(), XsltError> {
    let source = r#"<doc><a><b id="1"/></a><c><b id="2"/></c></doc>"#;
    for (pattern, expected) in [
        ("b[..]", "[1][2]"),
        ("b[parent::a]", "[1]-"),
        ("b[../self::c]", "-[2]"),
        ("b[ancestor::doc][preceding::b]", "-[2]"),
        ("*[b]/b[parent::c]", "-[2]"),
    ] {
        let body = format!(
            r#"<xsl:template match="/"><xsl:apply-templates select="//b"/></xsl:template>
               <xsl:template match="{pattern}">[<xsl:value-of select="@id"/>]</xsl:template>
               <xsl:template match="b" priority="-9">-</xsl:template>"#
        );
        assert_eq!(run(&stylesheet("", &body), source)?, expected, "{pattern}");
    }
    Ok(())
}

// --- the name of a key ---------------------------------------------------------------------------

/// The key every key-name test looks up: `p:k` in the namespace `urn:k`, declared on the
/// stylesheet, whose items are found by their `v`.
const KEY: &str = r#"<xsl:key name="p:k" match="item" use="@v" xmlns:p="urn:k"/>"#;

/// The source of the key-name tests.
const ITEMS: &str = r#"<r><item v="1"/><item v="2"/></r>"#;

/// The number of items `key(name, '1')` finds in a `select`, with `attributes` on the template
/// the call is written in, or the code of the error it raises.
fn key_in_select(name: &str, attributes: &str) -> String {
    let body = format!(
        r#"{KEY}<xsl:template match="/" {attributes}><xsl:value-of select="count(key({name}, '1'))"/></xsl:template>"#
    );
    match run(&stylesheet("", &body), ITEMS) {
        Ok(output) => output,
        Err(error) => format!("{} {:?}", error.code().unwrap_or("no code"), error.phase()),
    }
}

/// [XSLT 3.0 §20.2.2](https://www.w3.org/TR/xslt-30/#func-key) expands a lexical `QName` given
/// to `key()` "as described in 5.1.1 Qualified Names" — with the namespace declarations in scope
/// for the call, and no namespace for an unprefixed name — and makes a name that is not an
/// `EQName`, or whose prefix has no namespace declaration in scope, `XTDE1260`. Only XML white
/// space is trimmed from the ends, and the URI of a braced name is whitespace-collapsed. A prefixed
/// name used to be matched against the declared keys by its local part alone, so any prefix found
/// `p:k`, declared or not; a name padded with a no-break space was trimmed and found it too; and
/// the braced notation was not understood at all.
#[test]
fn the_name_given_to_key_is_expanded_where_the_call_is_written() {
    for (name, attributes, expected) in [
        ("'q:k'", r#"xmlns:q="urn:k""#, "1"),
        ("'&#x9; q:k &#xA;'", r#"xmlns:q="urn:k""#, "1"),
        ("'Q{urn:k}k'", "", "1"),
        ("'Q{ urn:k&#x9;}k'", "", "1"),
        ("'zz:k'", "", "XTDE1260 Dynamic"),
        ("'zz:k'", r#"xmlns:zz="urn:other""#, "XTDE1260 Dynamic"),
        ("'q:k&#xA0;'", r#"xmlns:q="urn:k""#, "XTDE1260 Dynamic"),
        ("'Q{urn:k&#xA0;}k'", "", "XTDE1260 Dynamic"),
        ("'1k'", "", "XTDE1260 Dynamic"),
        ("'k'", "", "XTDE1260 Dynamic"),
    ] {
        assert_eq!(
            key_in_select(name, attributes),
            expected,
            "{name} {attributes}"
        );
    }
    // A prefix declared on some other element of the stylesheet is not in scope for the call.
    let elsewhere = format!(
        r#"{KEY}<xsl:template name="unused" xmlns:q="urn:k"/>
           <xsl:template match="/"><xsl:value-of select="count(key('q:k', '1'))"/></xsl:template>"#
    );
    assert_eq!(
        error_code(run(&stylesheet("", &elsewhere), ITEMS)),
        "XTDE1260"
    );
}

/// In a pattern the name is expanded with the namespace declarations in scope for the pattern —
/// in a predicate, where an error is a non-match, and at the head of the pattern, where the
/// literal is checked when the stylesheet is compiled.
#[test]
fn the_name_given_to_key_in_a_pattern_is_expanded_where_the_pattern_is_written()
-> Result<(), XsltError> {
    let in_predicate = |name: &str, attributes: &str| {
        format!(
            r#"{KEY}<xsl:template match="/"><xsl:apply-templates select="//item"/></xsl:template>
               <xsl:template match="item[key({name}, @v)]" {attributes}>[<xsl:value-of select="@v"/>]</xsl:template>
               <xsl:template match="item" priority="-9">-</xsl:template>"#
        )
    };
    for (name, attributes, expected) in [
        ("'q:k'", r#"xmlns:q="urn:k""#, "[1][2]"),
        ("'Q{urn:k}k'", "", "[1][2]"),
        ("'zz:k'", "", "--"),
        ("'q:k&#xA0;'", r#"xmlns:q="urn:k""#, "--"),
    ] {
        assert_eq!(
            run(&stylesheet("", &in_predicate(name, attributes)), ITEMS)?,
            expected,
            "predicate {name} {attributes}"
        );
    }
    let at_head = |name: &str, attributes: &str| {
        format!(
            r#"{KEY}<xsl:template match="/"><xsl:apply-templates select="//item"/></xsl:template>
               <xsl:template match="key({name}, '1')" {attributes}>[<xsl:value-of select="@v"/>]</xsl:template>
               <xsl:template match="item" priority="-9">-</xsl:template>"#
        )
    };
    for (name, attributes) in [("'q:k'", r#"xmlns:q="urn:k""#), ("'Q{urn:k}k'", "")] {
        assert_eq!(
            run(&stylesheet("", &at_head(name, attributes)), ITEMS)?,
            "[1]-",
            "head {name} {attributes}"
        );
    }
    for (name, attributes) in [
        ("'zz:k'", ""),
        ("'zz:k'", r#"xmlns:zz="urn:other""#),
        ("'q:k&#xA0;'", r#"xmlns:q="urn:k""#),
    ] {
        match Stylesheet::compile_str(&stylesheet("", &at_head(name, attributes))) {
            Ok(_) => panic!("head {name} {attributes} compiled"),
            Err(error) => {
                assert_eq!(error.code(), Some("XTDE1260"), "head {name}: {error}");
                assert_eq!(error.phase(), ErrorPhase::Static, "head {name}: {error}");
            }
        }
    }
    Ok(())
}

/// The elements of `source` a rule matching `pattern` selects, by their `n` attribute, in document
/// order.
fn matched(pattern: &str, source: &str) -> String {
    let text = stylesheet(
        "",
        &format!(
            r#"<xsl:template match="/"><xsl:apply-templates select="//*" mode="m"/></xsl:template>
               <xsl:template match="*" mode="m" priority="-5"/>
               <xsl:template match="{pattern}" mode="m" priority="5"><xsl:value-of select="@n, ''"/></xsl:template>"#
        ),
    );
    match run(&text, source) {
        Ok(text) => text.trim_end().to_owned(),
        Err(error) => error.to_string(),
    }
}

/// XSLT 3.0 §5.5.3: a node matches when it is in `root(.)//(EE)`, which evaluates the pattern from
/// every node of the tree. A call written with the prefix `fn` may have arguments that read that
/// node, its position among them and their number.
#[test]
fn a_call_that_reads_the_node_it_is_evaluated_from_is_evaluated_from_every_node() {
    // `root(.)//.` is the document node, `r`, the four elements and the text node: seven.
    let source = r#"<!DOCTYPE r [<!ATTLIST e id ID #IMPLIED>]><r><e n="1" id="p1"/><e n="5" id="p5"/><e n="7" id="p7"/><b n="b" ref="p5">x</b></r>"#;
    for (pattern, expected) in [
        ("fn:id(string(@ref))", "5"),
        ("fn:id(string(@ref))/self::e", "5"),
        ("(fn:id(string(@ref)))[1]", "5"),
        ("fn:id(string(@ref)) except b", "5"),
        // Seven positions, and so `p1`, `p5` and `p7`.
        ("fn:id(concat('p', position()))", "1 5 7"),
        ("(fn:id(concat('p', position())) | x)[1]", "1 5 7"),
        ("fn:id(concat('p', last()))", "7"),
        // From any other node the call raises an error, which leaves what `b` selects.
        ("(fn:id(if (@ref) then string(@ref) else error()))[1]", "5"),
        // The root of the tree is the same from everywhere.
        ("fn:root(.)/r/e[2]", "5"),
    ] {
        assert_eq!(matched(pattern, source), expected, "{pattern}");
    }
}

/// A predicate of a step counts the nodes the step selects from the context node, however many
/// they are and in whatever order they are matched. The expected value is the definition's:
/// `//item[@k = 3][2]` in a `select`.
#[test]
fn positions_are_counted_alike_among_few_and_many_siblings() {
    let list = |start: usize, count: usize| -> String {
        let items: String = (start..start + count)
            .map(|n| format!(r#"<item n="{n}" k="{}"/>"#, n % 4))
            .collect();
        format!("<list>{items}</list>")
    };
    let source = format!("<r>{}{}{}</r>", list(1, 40), list(101, 8), list(201, 25));
    for (pattern, expected) in [
        // 3, 7, 11 …; 103, 107; 203, 207 …
        ("item[@k = 3][2]", "7 107 207"),
        ("item[@k = 3][last()]", "39 107 223"),
        ("item[@k = 3][last() - 1]", "35 103 219"),
        ("item[@k = 3][position() = 10]", "39"),
        ("item[position() > 4][@k = 3][1]", "7 107 207"),
        ("item[20]", "20 220"),
        ("item[1.5]", ""),
        ("item[@k = 9][1]", ""),
        ("list/descendant::item[@k = 0][last()]", "40 108 224"),
        ("list[2]/item[last()]", "108"),
        ("descendant::item[@k = 0][last()]", "40 108 224"),
        // An error drops the sibling that raises it from the count (§5.5.4).
        ("item[if (@n = 3) then error() else @k = 3][1]", "7 103 203"),
    ] {
        assert_eq!(matched(pattern, &source), expected, "{pattern}");
    }
}

/// A union with positional predicates counts what each of its operands selects from the node the
/// union is evaluated from, whether an operand starts from that node or not.
#[test]
fn a_union_of_a_rooted_and_a_relative_path_counts_both() {
    // From each `g` the union holds the three `/r/e` and the `x` children of that `g`.
    let source = r#"<r><g n="g1"><x n="1"/></g><e n="2" k="1"/><g n="g2"><x n="3"/><x n="4" k="1"/></g><e n="5"/><e n="6" k="1"/><g n="g3"><x n="7" k="1"/></g></r>"#;
    for (pattern, expected) in [
        // From a node without an `x`: 2 5 6. From g1: 1 2 5 6; from g2: 2 3 4 5 6; from g3:
        // 2 5 6 7.
        ("(/r/e | x)[1]", "1 2"),
        ("(/r/e | x)[2]", "2 3 5"),
        ("(/r/e | x)[3]", "4 5 6"),
        ("(/r/e | x)[4]", "5 6 7"),
        ("(/r/e | x)[5]", "6"),
        ("(/r/e | x)[6]", ""),
        ("(/r/e | x)[last()]", "6 7"),
        // Of those with a `k`: 2 6; g1: 2 6; g2: 2 4 6; g3: 2 6 7.
        ("(/r/e | x)[@k][2]", "4 6"),
        ("(/r/e | x)[@k][last()][self::x]", "7"),
        ("(/r/e | x)[@k]", "2 4 6 7"),
        // Everywhere 2 4 5 6 7, with 1 from g1 and 3 from g2.
        ("(x | /r/e | /r/g/x[@k])[2]", "2 3 4"),
        ("(/r/e | x)[position() = 2]", "2 3 5"),
    ] {
        assert_eq!(matched(pattern, source), expected, "{pattern}");
    }
}
