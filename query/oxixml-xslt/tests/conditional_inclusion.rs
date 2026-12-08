//! Elements excluded by `[xsl:]use-when`.
//!
//! [XSLT 3.0 §3.13.1](https://www.w3.org/TR/xslt-30/#conditional-inclusion): "When a node is
//! effectively excluded from a stylesheet module the stylesheet module has the same effect as if
//! the node were not there. Among other things this means that no static or dynamic errors will be
//! reported in respect of the element and its contents, other than errors in the use-when
//! attribute itself." That sentence is the oracle of most cases below: a stylesheet whose element
//! says `use-when="false()"` must behave exactly as the same stylesheet with the element deleted,
//! and one whose element says `use-when="true()"` exactly as the stylesheet without the
//! attribute — which also pins that an error an included element raises is still reported, with
//! its own code. Only what the sentence does not settle has an expectation of its own: an error in
//! the expression itself, the module element, the static variables an expression sees, a
//! stylesheet compiled through `fn:transform`, a module reached more than once, the order in which
//! two errors are reported — and white space. §3.13.1 excludes elements "after stripping of
//! whitespace text nodes from the stylesheet", so deleting an excluded element from the source,
//! which joins the text on either side of it, is not the same stylesheet: the white space cases
//! carry the output the stylesheet had before conditional exclusion was implemented, when nothing
//! joined those text nodes either.

use std::sync::{Arc, Mutex};

use oxixml_infoset::{NodeRef, Tree};
use oxixml_xslt::{ErrorPhase, MemoryResolver, Resolver, StaticOptions, Stylesheet, XsltError};

const XSLT: &str = "http://www.w3.org/1999/XSL/Transform";

/// The source document every case transforms.
const SOURCE: &str = "<doc><e>1</e><e>2</e></doc>";

/// An XSLT 3.0 stylesheet holding `body`, writing XML without a declaration.
fn stylesheet(body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}" xmlns:f="urn:f" xmlns:p="urn:p" xmlns:q="urn:q" xmlns:ext="urn:ext" exclude-result-prefixes="f p q ext"><xsl:output method="xml" omit-xml-declaration="yes"/>{body}</xsl:stylesheet>"#
    )
}

/// [`stylesheet`] with `body` as the template rule for the document node.
fn rule(body: &str) -> String {
    stylesheet(&format!(r#"<xsl:template match="/">{body}</xsl:template>"#))
}

/// The output of compiling `text` with `options` and transforming [`SOURCE`] — or the code and
/// the phase of the error raised.
fn outcome_with(text: &str, options: StaticOptions) -> String {
    let run = || -> Result<String, XsltError> {
        let compiled = Stylesheet::compile_str_with(text, options)?;
        let tree = Tree::parse_str(SOURCE)
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        compiled.transform_to_string(&tree.root())
    };
    match run() {
        Ok(output) => format!("ok {output}"),
        Err(error) => {
            let phase = match error.phase() {
                ErrorPhase::Static => "static",
                _ => "dynamic",
            };
            format!("{} {phase}", error.code().unwrap_or("no code"))
        }
    }
}

/// [`outcome_with`] with no options.
fn outcome(text: &str) -> String {
    outcome_with(text, StaticOptions::new())
}

/// One stylesheet with one conditional element: `⟦` and `⟧` around the element, `◊` where its
/// `[xsl:]use-when` attribute goes.
struct Case {
    label: &'static str,
    text: String,
    /// `use-when` on an element in the XSLT namespace, `xsl:use-when` on any other.
    attribute: &'static str,
    /// What the stylesheet does when the element is included.
    included: &'static str,
}

/// A case whose conditional element is in the XSLT namespace.
fn xslt(label: &'static str, text: String, included: &'static str) -> Case {
    Case {
        label,
        text,
        attribute: "use-when",
        included,
    }
}

/// A case whose conditional element is a literal result element or an extension instruction.
fn other(label: &'static str, text: String, included: &'static str) -> Case {
    Case {
        label,
        text,
        attribute: "xsl:use-when",
        included,
    }
}

/// `text` with the conditional element carrying `attribute="value"`, or with no attribute when
/// `value` is `None`.
fn with_condition(text: &str, attribute: &str, value: Option<&str>) -> String {
    let condition = value.map_or_else(String::new, |value| format!(r#" {attribute}="{value}""#));
    text.replace(['⟦', '⟧'], "").replace('◊', &condition)
}

/// `text` without the conditional element.
fn without_element(text: &str) -> String {
    match (text.find('⟦'), text.find('⟧')) {
        (Some(start), Some(end)) => format!("{}{}", &text[..start], &text[end + '⟧'.len_utf8()..]),
        _ => text.to_owned(),
    }
}

/// Checks every case against the oracle, reporting all the cases that disagree at once.
fn check(cases: &[Case]) {
    let mut wrong = Vec::new();
    for case in cases {
        let excluded = outcome(&with_condition(&case.text, case.attribute, Some("false()")));
        let absent = outcome(&without_element(&case.text));
        let included = outcome(&with_condition(&case.text, case.attribute, Some("true()")));
        let plain = outcome(&with_condition(&case.text, case.attribute, None));
        if excluded != absent {
            wrong.push(format!(
                "{}: excluded gives `{excluded}`, deleted gives `{absent}`",
                case.label
            ));
        }
        if included != plain || plain != case.included {
            wrong.push(format!(
                "{}: included gives `{included}`, without the attribute `{plain}`, expected `{}`",
                case.label, case.included
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// An instruction that is excluded raises nothing, whatever is wrong with it or inside it.
#[test]
fn an_excluded_instruction_is_as_if_it_were_not_there() {
    check(&[
        xslt(
            "an unknown instruction inside",
            rule(r#"[⟦<xsl:if test="true()"◊><xsl:bogus-instruction/>x</xsl:if>⟧]"#),
            "XTSE0010 static",
        ),
        xslt(
            "an attribute the element may not carry",
            rule(r#"[⟦<xsl:sequence◊ select="1" bogus="1"/>⟧]"#),
            "XTSE0090 static",
        ),
        xslt(
            "an expression that does not parse",
            rule(r#"[⟦<xsl:value-of◊ select="1 +"/>⟧]"#),
            "XPST0003 static",
        ),
        xslt(
            "a shadow attribute naming no static variable",
            rule(r#"[⟦<xsl:value-of◊ _select="{$nowhere}"/>⟧]"#),
            "XPST0008 static",
        ),
        xslt(
            "a default collation the processor does not recognize",
            rule(r#"[⟦<xsl:if test="true()"◊ default-collation="urn:bogus">x</xsl:if>⟧]"#),
            "XTSE0125 static",
        ),
        xslt(
            "an expand-text that is no boolean",
            rule(r#"[⟦<xsl:if test="true()"◊ expand-text="maybe">x</xsl:if>⟧]"#),
            "XTSE0020 static",
        ),
        xslt(
            "a default mode with an undeclared prefix",
            rule(r#"[⟦<xsl:if test="true()"◊ default-mode="nope:m">x</xsl:if>⟧]"#),
            "XTSE0280 static",
        ),
        xslt(
            "a prefix list naming no namespace",
            rule(r#"[⟦<xsl:if test="true()"◊ exclude-result-prefixes="nope">x</xsl:if>⟧]"#),
            "XTSE0808 static",
        ),
        xslt(
            "a misplaced xsl:break",
            rule(
                r#"[<xsl:iterate select="1 to 3"><xsl:break/>⟦<xsl:sequence◊ select="1"/>⟧</xsl:iterate>]"#,
            ),
            "XTSE3120 static",
        ),
        xslt(
            "the instruction an xsl:param follows",
            stylesheet(
                r#"<xsl:template match="/"><xsl:call-template name="t"/></xsl:template>
                   <xsl:template name="t">⟦<xsl:sequence◊ select="'a'"/>⟧<xsl:param name="p" select="1"/>[<xsl:value-of select="$p"/>]</xsl:template>"#,
            ),
            "XTSE0010 static",
        ),
    ]);
}

/// A declaration that is excluded declares nothing, and raises nothing either.
#[test]
fn an_excluded_declaration_is_as_if_it_were_not_there() {
    check(&[
        xslt(
            "a template rule with a prefix list naming no namespace",
            stylesheet(
                r#"<xsl:template match="/">[<xsl:apply-templates select="doc/e"/>]</xsl:template>⟦<xsl:template match="e"◊ exclude-result-prefixes="nope"/>⟧"#,
            ),
            "XTSE0808 static",
        ),
        xslt(
            "a second template of the same name",
            stylesheet(
                r#"<xsl:template match="/"><xsl:call-template name="t"/></xsl:template><xsl:template name="t">1</xsl:template>⟦<xsl:template name="t"◊>2</xsl:template>⟧"#,
            ),
            "XTSE0660 static",
        ),
        xslt(
            "a function called where the call is never evaluated",
            stylesheet(
                r#"⟦<xsl:function name="f:f"◊><xsl:sequence select="1"/></xsl:function>⟧<xsl:template match="/">[<xsl:value-of select="if (doc) then 0 else f:f()"/>]</xsl:template>"#,
            ),
            "ok [0]",
        ),
        xslt(
            "a key that is used",
            stylesheet(
                r#"⟦<xsl:key name="k" match="e" use="."◊/>⟧<xsl:template match="/">[<xsl:value-of select="count(key('k', '1'))"/>]</xsl:template>"#,
            ),
            "ok [1]",
        ),
        xslt(
            "a mode that fails on no match",
            stylesheet(
                r#"⟦<xsl:mode on-no-match="fail"◊/>⟧<xsl:template match="/">[<xsl:apply-templates select="doc"/>]</xsl:template>"#,
            ),
            "XTDE0555 dynamic",
        ),
        xslt(
            "an attribute set that is used",
            stylesheet(
                r#"⟦<xsl:attribute-set name="s"◊><xsl:attribute name="a">1</xsl:attribute></xsl:attribute-set>⟧<xsl:template match="/"><out xsl:use-attribute-sets="s"/></xsl:template>"#,
            ),
            r#"ok <out a="1"/>"#,
        ),
        xslt(
            "a character map that is used",
            format!(
                r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text" use-character-maps="c"/>⟦<xsl:character-map name="c"◊><xsl:output-character character="1" string="one"/></xsl:character-map>⟧<xsl:template match="/"><xsl:value-of select="doc"/></xsl:template></xsl:stylesheet>"#
            ),
            "ok one2",
        ),
        xslt(
            "an accumulator",
            stylesheet(
                r#"⟦<xsl:accumulator name="a" initial-value="0"◊><xsl:accumulator-rule match="e" select="$value + 1"/></xsl:accumulator>⟧<xsl:template match="/">[x]</xsl:template>"#,
            ),
            "OXIXML0001 static",
        ),
        xslt(
            "an output declaration that conflicts with another",
            format!(
                r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text"/>⟦<xsl:output method="xml"◊/>⟧<xsl:template match="/">[x]</xsl:template></xsl:stylesheet>"#
            ),
            "XTSE1560 static",
        ),
        xslt(
            "a namespace alias",
            stylesheet(
                r#"⟦<xsl:namespace-alias stylesheet-prefix="p" result-prefix="q"◊/>⟧<xsl:template match="/"><p:out/></xsl:template>"#,
            ),
            r#"ok <out xmlns="urn:q"/>"#,
        ),
        xslt(
            "a global variable that is read",
            stylesheet(
                r#"⟦<xsl:variable name="g" select="1"◊/>⟧<xsl:template match="/">[<xsl:value-of select="$g"/>]</xsl:template>"#,
            ),
            "ok [1]",
        ),
        xslt(
            "a second global parameter of the same name",
            stylesheet(
                r#"<xsl:param name="g" select="1"/>⟦<xsl:param name="g" select="2"◊/>⟧<xsl:template match="/">[<xsl:value-of select="$g"/>]</xsl:template>"#,
            ),
            "XTSE0580 static",
        ),
        xslt(
            "a static variable a later use-when reads",
            stylesheet(
                r#"⟦<xsl:variable name="s" static="yes" select="true()"◊/>⟧<xsl:template match="/" use-when="$s">[yes]</xsl:template>"#,
            ),
            "ok [yes]",
        ),
        xslt(
            "a static parameter with content",
            stylesheet(
                r#"⟦<xsl:param name="s" static="yes" select="1"◊><xsl:sequence select="2"/></xsl:param>⟧<xsl:template match="/">[x]</xsl:template>"#,
            ),
            "XTSE0620 static",
        ),
        xslt(
            "an instruction at the top level",
            stylesheet(r#"⟦<xsl:if test="true()"◊/>⟧<xsl:template match="/">[x]</xsl:template>"#),
            "XTSE0010 static",
        ),
        xslt(
            "an include of a module that cannot be retrieved",
            stylesheet(
                r#"⟦<xsl:include href="missing.xsl"◊/>⟧<xsl:template match="/">[x]</xsl:template>"#,
            ),
            "XTSE0165 static",
        ),
    ]);
}

/// A child that an instruction's content model constrains is left out of the content model too:
/// the rules apply to what is left.
#[test]
fn an_excluded_child_of_an_instruction_is_as_if_it_were_not_there() {
    check(&[
        xslt(
            "one xsl:when of several",
            rule(
                r#"[<xsl:choose><xsl:when test="false()">a</xsl:when>⟦<xsl:when test="true()"◊>b</xsl:when>⟧<xsl:otherwise>c</xsl:otherwise></xsl:choose>]"#,
            ),
            "ok [b]",
        ),
        xslt(
            "the only xsl:when",
            rule(
                r#"[<xsl:choose>⟦<xsl:when test="true()"◊>b</xsl:when>⟧<xsl:otherwise>c</xsl:otherwise></xsl:choose>]"#,
            ),
            "ok [b]",
        ),
        xslt(
            "xsl:otherwise",
            rule(
                r#"[<xsl:choose><xsl:when test="false()">a</xsl:when>⟦<xsl:otherwise◊>c</xsl:otherwise>⟧</xsl:choose>]"#,
            ),
            "ok [c]",
        ),
        xslt(
            "an xsl:fallback with an unknown instruction inside",
            rule(
                r#"[<xsl:if test="true()">x⟦<xsl:fallback◊><xsl:bogus-instruction/></xsl:fallback>⟧</xsl:if>]"#,
            ),
            "XTSE0010 static",
        ),
        xslt(
            "one xsl:fallback of an extension instruction",
            rule(
                r#"[<ext:op xsl:extension-element-prefixes="ext">⟦<xsl:fallback◊>a</xsl:fallback>⟧<xsl:fallback>b</xsl:fallback></ext:op>]"#,
            ),
            "ok [ab]",
        ),
        xslt(
            "xsl:sort",
            rule(
                r#"[<xsl:for-each select="doc/e">⟦<xsl:sort select="." order="descending"◊/>⟧<xsl:value-of select="."/></xsl:for-each>]"#,
            ),
            "ok [21]",
        ),
        xslt(
            "the xsl:param of a template",
            stylesheet(
                r#"<xsl:template match="/"><xsl:call-template name="t"/></xsl:template><xsl:template name="t">⟦<xsl:param name="p" select="1"◊/>⟧[<xsl:value-of select="$p"/>]</xsl:template>"#,
            ),
            "ok [1]",
        ),
        xslt(
            "a second xsl:param of the same name",
            stylesheet(
                r#"<xsl:template match="/"><xsl:call-template name="t"/></xsl:template><xsl:template name="t"><xsl:param name="p" select="1"/>⟦<xsl:param name="p" select="2"◊/>⟧[<xsl:value-of select="$p"/>]</xsl:template>"#,
            ),
            "XTSE0580 static",
        ),
        xslt(
            "an xsl:param of a function",
            stylesheet(
                r#"<xsl:function name="f:f"><xsl:param name="a"/>⟦<xsl:param name="b"◊/>⟧<xsl:sequence select="$a"/></xsl:function><xsl:template match="/">[<xsl:value-of select="f:f(1)"/>]</xsl:template>"#,
            ),
            "XPST0017 static",
        ),
        xslt(
            "an xsl:with-param",
            stylesheet(
                r#"<xsl:template match="/"><xsl:call-template name="t">⟦<xsl:with-param name="p" select="2"◊/>⟧</xsl:call-template></xsl:template><xsl:template name="t"><xsl:param name="p" select="1"/>[<xsl:value-of select="$p"/>]</xsl:template>"#,
            ),
            "ok [2]",
        ),
        xslt(
            "an xsl:catch with an undeclared prefix",
            rule(
                r#"[<xsl:try><xsl:sequence select="error()"/>⟦<xsl:catch errors="nope:x"◊>a</xsl:catch>⟧<xsl:catch>b</xsl:catch></xsl:try>]"#,
            ),
            "XTSE0280 static",
        ),
        xslt(
            "xsl:on-empty",
            rule(r#"<out><xsl:sequence select="()"/>⟦<xsl:on-empty◊>empty</xsl:on-empty>⟧</out>"#),
            "ok <out>empty</out>",
        ),
        xslt(
            "an xsl:on-empty something follows",
            rule(r#"<out>⟦<xsl:on-empty◊>empty</xsl:on-empty>⟧<xsl:sequence select="1"/></out>"#),
            "XTSE0010 static",
        ),
        xslt(
            "xsl:matching-substring",
            rule(
                r#"[<xsl:analyze-string select="'a1'" regex="\d">⟦<xsl:matching-substring◊>d</xsl:matching-substring>⟧<xsl:non-matching-substring>n</xsl:non-matching-substring></xsl:analyze-string>]"#,
            ),
            "ok [nd]",
        ),
        xslt(
            "an xsl:attribute of an attribute set",
            stylesheet(
                r#"<xsl:attribute-set name="s"><xsl:attribute name="a">1</xsl:attribute>⟦<xsl:attribute name="b"◊>2</xsl:attribute>⟧</xsl:attribute-set><xsl:template match="/"><out xsl:use-attribute-sets="s"/></xsl:template>"#,
            ),
            r#"ok <out a="1" b="2"/>"#,
        ),
        xslt(
            "an xsl:output-character of a character map",
            format!(
                r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text" use-character-maps="c"/><xsl:character-map name="c"><xsl:output-character character="1" string="one"/>⟦<xsl:output-character character="2" string="two"◊/>⟧</xsl:character-map><xsl:template match="/"><xsl:value-of select="doc"/></xsl:template></xsl:stylesheet>"#
            ),
            "ok onetwo",
        ),
    ]);
}

/// A literal result element and an extension instruction are excluded by `xsl:use-when`.
#[test]
fn an_excluded_literal_result_element_or_extension_instruction_is_as_if_it_were_not_there() {
    check(&[
        other(
            "a literal result element",
            rule(r#"<out>⟦<in◊>x</in>⟧</out>"#),
            "ok <out><in>x</in></out>",
        ),
        other(
            "a literal result element with an attribute value template that does not parse",
            rule(r#"<out>⟦<in◊ a="{1 +}"/>⟧</out>"#),
            "XPST0003 static",
        ),
        other(
            "a literal result element with an attribute in the XSLT namespace it may not carry",
            rule(r#"<out>⟦<in◊ xsl:bogus="1"/>⟧</out>"#),
            "XTSE0805 static",
        ),
        other(
            "an extension instruction with a fallback",
            rule(
                r#"[⟦<ext:op◊ xsl:extension-element-prefixes="ext"><xsl:fallback>fb</xsl:fallback></ext:op>⟧]"#,
            ),
            "ok [fb]",
        ),
        other(
            "an extension instruction without one",
            rule(r#"[⟦<ext:op◊ xsl:extension-element-prefixes="ext"/>⟧]"#),
            "XTDE1450 dynamic",
        ),
    ]);
}

/// What a stylesheet guards with `use-when` to stay portable — an instruction, a declaration, an
/// attribute this processor does not know — compiles once the guard excludes it.
#[test]
fn a_construct_a_processor_may_not_support_can_be_guarded() {
    for (label, body) in [
        (
            "an instruction",
            r#"<xsl:template match="/">[<xsl:if test="true()" use-when="false()"><xsl:bogus-instruction/>x</xsl:if>]</xsl:template>"#,
        ),
        (
            "a template",
            r#"<xsl:template match="/">[]</xsl:template><xsl:template match="a" use-when="false()" exclude-result-prefixes="nope"/>"#,
        ),
        (
            "an attribute",
            r#"<xsl:template match="/">[<xsl:sequence use-when="false()" select="1" bogus="1"/>]</xsl:template>"#,
        ),
        (
            "an availability test",
            r#"<xsl:template match="/">[<xsl:new-instruction use-when="element-available('xsl:new-instruction')"/>]</xsl:template>"#,
        ),
    ] {
        assert_eq!(outcome(&stylesheet(body)), "ok []", "{label}");
    }
}

/// An error in the `use-when` expression itself is reported — wherever the element stands, the
/// content of an `xsl:fallback` the processor never evaluates included — unless the element is
/// inside one already excluded.
#[test]
fn an_error_in_the_expression_itself_is_reported() {
    for (label, body, expected) in [
        (
            "on a declaration",
            r#"<xsl:template match="/" use-when="1 +">[x]</xsl:template>"#,
            "XPST0003 static",
        ),
        (
            "on an instruction",
            r#"<xsl:template match="/">[<xsl:sequence select="1" use-when="$nowhere"/>]</xsl:template>"#,
            "XPST0008 static",
        ),
        (
            "on a literal result element",
            r#"<xsl:template match="/"><out xsl:use-when="."/></xsl:template>"#,
            "XPDY0002 static",
        ),
        (
            "inside an xsl:fallback that is never evaluated",
            r#"<xsl:template match="/">[<xsl:if test="true()"><xsl:fallback><xsl:sequence select="1" use-when="."/></xsl:fallback></xsl:if>]</xsl:template>"#,
            "XPDY0002 static",
        ),
        (
            "inside an excluded element",
            r#"<xsl:template match="/">[<xsl:if test="true()" use-when="false()"><xsl:sequence select="1" use-when="1 +"/></xsl:if>]</xsl:template>"#,
            "ok []",
        ),
    ] {
        assert_eq!(outcome(&stylesheet(body)), expected, "{label}");
    }
}

/// `use-when` on the module element excludes its children and not the element: its own
/// attributes are read, and reported, as ever.
#[test]
fn use_when_on_the_module_element_excludes_its_children_only() {
    for element in ["stylesheet", "transform"] {
        let module = |attributes: &str| {
            format!(
                r#"<xsl:{element} version="3.0" xmlns:xsl="{XSLT}" use-when="false()" {attributes}><xsl:output method="text"/><xsl:template match="/"><xsl:bogus-instruction/></xsl:template></xsl:{element}>"#
            )
        };
        // No declaration is left — no template, and no output declaration either — so the
        // built-in rules write the text of the document, as XML.
        assert_eq!(
            outcome(&module("")),
            r#"ok <?xml version="1.0" encoding="UTF-8"?>12"#,
            "xsl:{element}"
        );
        assert_eq!(
            outcome(&module(r#"default-collation="urn:bogus""#)),
            "XTSE0125 static",
            "xsl:{element} with a default collation it does not recognize"
        );
        assert_eq!(
            outcome(&module(r#"bogus="1""#)),
            "XTSE0090 static",
            "xsl:{element} with an attribute it may not carry"
        );
        // A stray text child goes with the rest; with `use-when="true()"` it is `XTSE0120`.
        let with_text = |condition: &str| {
            format!(
                r#"<xsl:{element} version="3.0" xmlns:xsl="{XSLT}" use-when="{condition}">text<xsl:output method="text"/></xsl:{element}>"#
            )
        };
        assert_eq!(
            outcome(&with_text("false()")),
            r#"ok <?xml version="1.0" encoding="UTF-8"?>12"#,
            "xsl:{element} with a text child"
        );
        assert_eq!(outcome(&with_text("true()")), "XTSE0120 static");
    }
    // An included module whose element is excluded contributes no declaration, and none of the
    // errors inside it.
    let resolver = MemoryResolver::new().with_document(
        "urn:test:lib.xsl",
        &format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}" use-when="false()"><xsl:template match="/">[lib<xsl:bogus-instruction/>]</xsl:template></xsl:stylesheet>"#
        ),
    );
    let principal = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text"/><xsl:include href="urn:test:lib.xsl"/><xsl:template match="/" priority="-1">[principal]</xsl:template></xsl:stylesheet>"#
    );
    assert_eq!(
        outcome_with(
            &principal,
            StaticOptions::new().with_resolver(Arc::new(resolver))
        ),
        "ok [principal]"
    );
}

/// A `use-when` sees the static variables declared before its element in stylesheet tree order
/// — in its own module or in one imported before it — and no others.
/// [XSLT 3.0 §9.7](https://www.w3.org/TR/xslt-30/#static-expression): "The static variables
/// visible within the containing package whose declarations occur prior to the element
/// containing the static expression in stylesheet tree order."
#[test]
fn a_use_when_sees_the_static_variables_declared_before_it() {
    let guarded = r#"<xsl:template match="/">[<xsl:sequence select="'a'" use-when="$on"/><xsl:sequence select="'b'" use-when="not($on)"/>]</xsl:template>"#;
    assert_eq!(
        outcome(&stylesheet(&format!(
            r#"<xsl:variable name="on" static="yes" select="false()"/>{guarded}"#
        ))),
        "ok [b]",
        "declared earlier in the same module"
    );
    let resolver = MemoryResolver::new().with_document(
        "urn:test:settings.xsl",
        &format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:param name="on" static="yes" select="true()"/></xsl:stylesheet>"#
        ),
    );
    assert_eq!(
        outcome_with(
            &stylesheet(&format!(
                r#"<xsl:import href="urn:test:settings.xsl"/>{guarded}"#
            )),
            StaticOptions::new().with_resolver(Arc::new(resolver))
        ),
        "ok [a]",
        "declared in an imported module"
    );
    // A variable declared after the element is not in scope, on a declaration and on an
    // instruction alike.
    let late = r#"<xsl:variable name="on" static="yes" select="true()"/>"#;
    for (label, body) in [
        (
            "on a declaration",
            r#"<xsl:template match="/" use-when="$on">[x]</xsl:template>"#,
        ),
        ("on an instruction", guarded),
    ] {
        assert_eq!(
            outcome(&stylesheet(&format!("{body}{late}"))),
            "XPST0008 static",
            "a static variable declared later, read {label}"
        );
    }
}

/// A resolver that records every URI it is asked about.
#[derive(Debug)]
struct Recording {
    modules: MemoryResolver,
    asked: Mutex<Vec<String>>,
}

impl Recording {
    fn note(&self, uri: &str) {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(uri.to_owned());
        }
    }
}

impl Resolver for Recording {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.note(uri);
        self.modules.document(uri)
    }

    fn stylesheet(&self, uri: &str) -> Option<NodeRef> {
        self.note(uri);
        self.modules.stylesheet(uri)
    }

    fn resolve_uri(&self, href: &str, base: Option<&str>) -> String {
        self.note(href);
        self.modules.resolve_uri(href, base)
    }
}

/// An excluded `xsl:include` or `xsl:import` is neither retrieved nor even resolved.
#[test]
fn an_excluded_module_reference_is_not_resolved() {
    let module = format!(r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"/>"#);
    for condition in ["false()", "true()"] {
        let resolver = Arc::new(Recording {
            modules: MemoryResolver::new()
                .with_document("urn:test:a.xsl", &module)
                .with_document("urn:test:b.xsl", &module),
            asked: Mutex::new(Vec::new()),
        });
        let text = format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:import href="urn:test:a.xsl" use-when="{condition}"/><xsl:include href="urn:test:b.xsl" use-when="{condition}"/><xsl:output method="text"/><xsl:template match="/">[x]</xsl:template></xsl:stylesheet>"#
        );
        let options =
            StaticOptions::new().with_resolver(Arc::clone(&resolver) as Arc<dyn Resolver>);
        assert_eq!(
            outcome_with(&text, options),
            "ok [x]",
            "use-when=\"{condition}\""
        );
        let asked = resolver
            .asked
            .lock()
            .map(|asked| asked.clone())
            .unwrap_or_default();
        if condition == "false()" {
            assert!(asked.is_empty(), "asked about {asked:?}");
        } else {
            assert!(
                !asked.is_empty(),
                "the included modules were never asked for"
            );
        }
    }
}

/// A stylesheet that `fn:transform` compiles has its elements excluded like any other, whether
/// the call is made while a transformation runs or while a static expression of the calling
/// stylesheet is evaluated.
#[test]
fn a_stylesheet_compiled_through_fn_transform_has_its_elements_excluded() {
    // The inner stylesheet travels as a string literal in a `select` attribute: its own
    // attributes are delimited with apostrophes and its markup escaped.
    let inner = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text"/><xsl:template match="/">[<xsl:if test="true()" use-when="false()"><xsl:bogus-instruction/></xsl:if>inner]</xsl:template></xsl:stylesheet>"#
    )
    .replace('"', "'")
    .replace('<', "&lt;");
    let call = "transform(map{'stylesheet-text': $inner, 'source-node': parse-xml('&lt;a/>'), 'delivery-format': 'serialized'})?output";
    let at_run_time = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text"/><xsl:variable name="inner" select="&quot;{inner}&quot;"/><xsl:template match="/"><xsl:value-of select="{call}"/></xsl:template></xsl:stylesheet>"#
    );
    assert_eq!(outcome(&at_run_time), "ok [inner]", "at run time");
    let at_compile_time = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output method="text"/><xsl:template match="/" use-when="false()"><xsl:bogus-instruction/></xsl:template><xsl:variable name="inner" static="yes" select="&quot;{inner}&quot;"/><xsl:variable name="result" static="yes" select="{call}"/><xsl:template match="/" use-when="$result = '[inner]'">[<xsl:value-of select="$result"/><xsl:sequence select="1" use-when="false()" bogus="1"/>]</xsl:template></xsl:stylesheet>"#
    );
    assert_eq!(
        outcome(&at_compile_time),
        "ok [[inner]]",
        "from a static expression"
    );
}

/// A text node beside an excluded element is judged on its own when white space is stripped, as
/// it was before the element was excluded: §3.13.1 excludes elements "after stripping of
/// whitespace text nodes from the stylesheet". Joined to the text on the other side of the
/// element, a white space node that should have gone would survive — `<p>  Hello</p>` — and one
/// that should have survived would be dropped. A comment, removed by §4.3 *before* white space is
/// stripped, does join the text on either side of it.
#[test]
fn white_space_beside_an_excluded_element_is_stripped_as_if_the_element_were_there() {
    let ruled = |body: &str| {
        format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:output omit-xml-declaration="yes"/>{body}</xsl:stylesheet>"#
        )
    };
    let rule = |body: &str| ruled(&format!(r#"<xsl:template match="/">{body}</xsl:template>"#));
    let excluded = r#"<xsl:sequence select="1" use-when="false()"/>"#;
    for (label, text, expected) in [
        (
            "before",
            rule(r#"<p>  <xsl:value-of select="1" use-when="false()"/>Hello</p>"#),
            "ok <p>Hello</p>",
        ),
        (
            "after",
            rule(r#"<p>Hello<xsl:value-of select="1" use-when="false()"/>  </p>"#),
            "ok <p>Hello</p>",
        ),
        (
            "between text and an element",
            rule(r#"<p>See <xsl:if test="1" use-when="false()">this</xsl:if> <b>x</b></p>"#),
            "ok <p>See <b>x</b></p>",
        ),
        (
            "two in a row",
            rule(
                r#"<p>a <xsl:if test="1" use-when="false()"/> <xsl:if test="1" use-when="false()"/> b</p>"#,
            ),
            "ok <p>a  b</p>",
        ),
        (
            "an indented line",
            rule(
                "<title>\n    <xsl:value-of select=\"'Draft: '\" use-when=\"false()\"/>Report</title>",
            ),
            "ok <title>Report</title>",
        ),
        (
            "a literal result element",
            rule(r#"<p>  <br xsl:use-when="false()"/>Hello</p>"#),
            "ok <p>Hello</p>",
        ),
        (
            "a variable",
            rule(&format!(
                r#"<xsl:variable name="v">  {excluded}t</xsl:variable><p><xsl:value-of select="string-length($v)"/></p>"#
            )),
            "ok <p>1</p>",
        ),
        ("a template body", rule(&format!("  {excluded}x")), "ok x"),
        (
            "a function body",
            ruled(&format!(
                r#"<xsl:function name="f:g" xmlns:f="urn:f" as="item()*">  {excluded}t</xsl:function><xsl:template match="/"><p><xsl:value-of select="string-length(string-join(f:g(), ''))" xmlns:f="urn:f"/></p></xsl:template>"#
            )),
            "ok <p>1</p>",
        ),
        (
            "xsl:if",
            rule(&format!(
                r#"<p><xsl:if test="true()">  {excluded}x</xsl:if></p>"#
            )),
            "ok <p>x</p>",
        ),
        (
            "xsl:when",
            rule(&format!(
                r#"<p><xsl:choose><xsl:when test="true()">  {excluded}x</xsl:when></xsl:choose></p>"#
            )),
            "ok <p>x</p>",
        ),
        (
            "xsl:element",
            rule(&format!(
                r#"<xsl:element name="p">  {excluded}x</xsl:element>"#
            )),
            "ok <p>x</p>",
        ),
        (
            "xsl:attribute",
            rule(&format!(
                r#"<p><xsl:attribute name="a">  {excluded}x</xsl:attribute></p>"#
            )),
            r#"ok <p a="x"/>"#,
        ),
        (
            "xsl:copy",
            rule(&format!(
                r#"<xsl:for-each select="doc"><xsl:copy>  {excluded}x</xsl:copy></xsl:for-each>"#
            )),
            "ok <doc>x</doc>",
        ),
        (
            "xsl:try and xsl:catch",
            rule(&format!(
                r#"<p><xsl:try>  {excluded}x<xsl:catch>c</xsl:catch></xsl:try><xsl:try><xsl:sequence select="error()"/><xsl:catch>  {excluded}c</xsl:catch></xsl:try></p>"#
            )),
            "ok <p>xc</p>",
        ),
        (
            "xsl:iterate",
            rule(&format!(
                r#"<p><xsl:iterate select="1">  {excluded}x</xsl:iterate></p>"#
            )),
            "ok <p>x</p>",
        ),
        (
            "xsl:matching-substring",
            rule(&format!(
                r#"<p><xsl:analyze-string select="'a1'" regex="1"><xsl:matching-substring>  {excluded}x</xsl:matching-substring></xsl:analyze-string></p>"#
            )),
            "ok <p>x</p>",
        ),
        (
            "white space in front of an excluded xsl:param, kept by xml:space",
            ruled(
                r#"<xsl:template match="/"><p><xsl:call-template name="t"/></p></xsl:template><xsl:template name="t" xml:space="preserve"> <xsl:param name="b" select="2" use-when="false()"/> <xsl:param name="a" select="1"/><xsl:value-of select="$a"/></xsl:template>"#,
            ),
            "ok <p>1</p>",
        ),
        (
            "white space in front of an excluded xsl:sort, kept by xml:space",
            rule(
                r#"<p><xsl:for-each select="doc/e" xml:space="preserve"> <xsl:sort select="1" use-when="false()"/> <xsl:sort select="." order="descending"/><xsl:value-of select="."/></xsl:for-each></p>"#,
            ),
            "ok <p>21</p>",
        ),
        (
            "white space in front of an excluded xsl:with-param, kept by xml:space",
            ruled(
                r#"<xsl:template match="/"><xsl:call-template name="t" xml:space="preserve"> <xsl:with-param name="a" select="2" use-when="false()"/> <xsl:with-param name="b" select="3"/></xsl:call-template></xsl:template><xsl:template name="t"><xsl:param name="a" select="1"/><xsl:param name="b"/>[<xsl:value-of select="$a, $b"/>]</xsl:template>"#,
            ),
            "ok [1 3]",
        ),
        (
            "white space kept by xml:space",
            rule(&format!(r#"<p xml:space="preserve">  {excluded}x</p>"#)),
            r#"ok <p xml:space="preserve">  x</p>"#,
        ),
        (
            "an included element, for comparison",
            rule(r#"<p>  <xsl:value-of select="1" use-when="true()"/>Hello</p>"#),
            "ok <p>1Hello</p>",
        ),
        (
            "a comment, for comparison",
            rule("<p>  <!--c-->Hello</p>"),
            "ok <p>  Hello</p>",
        ),
    ] {
        assert_eq!(outcome(&text), expected, "{label}");
    }
}

/// The modules of [`a_module_reached_more_than_once_is_read_alike_every_time`]: `urn:d` holds
/// `body`, and `urn:b` and `urn:c` each import it.
fn reached_modules(body: &str) -> MemoryResolver {
    let module = |content: &str| {
        format!(
            r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}" xmlns:f="urn:f">{content}</xsl:stylesheet>"#
        )
    };
    MemoryResolver::new()
        .with_document("urn:b", &module(r#"<xsl:import href="urn:d"/>"#))
        .with_document("urn:c", &module(r#"<xsl:import href="urn:d"/>"#))
        .with_document("urn:d", &module(body))
}

/// A module reached more than once is read alike every time: a resolver hands every load of a URI
/// the same tree, and an element excluded on the first load is excluded on every other one.
/// Whatever the module holds, reaching it twice gives what reaching it once does.
#[test]
fn a_module_reached_more_than_once_is_read_alike_every_time() {
    let ways = [
        ("once", r#"<xsl:import href="urn:b"/>"#),
        (
            "through two imports",
            r#"<xsl:import href="urn:b"/><xsl:import href="urn:c"/>"#,
        ),
        (
            "imported and included",
            r#"<xsl:import href="urn:b"/><xsl:include href="urn:d"/>"#,
        ),
        (
            "included and imported",
            r#"<xsl:include href="urn:d"/><xsl:import href="urn:b"/>"#,
        ),
        (
            "imported directly and indirectly",
            r#"<xsl:import href="urn:b"/><xsl:import href="urn:d"/>"#,
        ),
    ];
    let template =
        r#"<xsl:template match="/">[<xsl:apply-templates select="//e"/>]</xsl:template>"#;
    for (label, body, call, expected) in [
        (
            "an excluded template",
            r#"<xsl:template match="e" use-when="false()">WRONG</xsl:template><xsl:template match="e" priority="-1">right</xsl:template>"#,
            template,
            "ok [rightright]",
        ),
        (
            "an excluded template that holds an unknown instruction",
            r#"<xsl:template match="e" use-when="false()"><xsl:frobnicate/></xsl:template><xsl:template match="e" priority="-1">right</xsl:template>"#,
            template,
            "ok [rightright]",
        ),
        (
            "an excluded instruction",
            r#"<xsl:template match="e">right<xsl:if test="true()" use-when="false()">WRONG</xsl:if></xsl:template>"#,
            template,
            "ok [rightright]",
        ),
        (
            "an excluded import of a module that does not exist",
            r#"<xsl:import href="urn:missing" use-when="false()"/><xsl:template match="e" priority="-1">right</xsl:template>"#,
            template,
            "ok [rightright]",
        ),
        (
            "alternative functions",
            r#"<xsl:function name="f:g" use-when="false()"><xsl:sequence select="'WRONG'"/></xsl:function><xsl:function name="f:g" use-when="true()"><xsl:sequence select="'right'"/></xsl:function>"#,
            r#"<xsl:template match="/" xmlns:f="urn:f">[<xsl:value-of select="f:g()"/>]</xsl:template>"#,
            "ok [right]",
        ),
        (
            "alternative static variables",
            r#"<xsl:variable name="s" static="yes" select="true()" use-when="false()"/><xsl:variable name="s" static="yes" select="false()" use-when="true()"/>"#,
            r#"<xsl:template match="/">[<x xsl:use-when="$s">WRONG</x><x xsl:use-when="not($s)">right</x>]</xsl:template>"#,
            "ok [right]",
        ),
        (
            "alternative outputs",
            r#"<xsl:output method="text" use-when="false()"/><xsl:output method="xml" omit-xml-declaration="yes" use-when="true()"/>"#,
            "<xsl:template match=\"/\"><o/></xsl:template>",
            "ok <o/>",
        ),
        (
            "an excluded module element",
            r#"<xsl:template match="e">WRONG</xsl:template>"#,
            template,
            "ok [12]",
        ),
    ] {
        for (way, references) in ways {
            // Including a module that declares a global variable, a function or a static
            // variable as well as importing it declares them twice at one import precedence,
            // which is an error with or without `use-when`; those ways are left out for them.
            let doubles = way.contains("included");
            if doubles
                && (label.starts_with("alternative functions")
                    || label.starts_with("alternative static"))
            {
                continue;
            }
            let module_body = if label == "an excluded module element" {
                None
            } else {
                Some(body)
            };
            let resolver = match module_body {
                Some(body) => reached_modules(body),
                None => MemoryResolver::new()
                    .with_document(
                        "urn:b",
                        &format!(r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:import href="urn:d"/></xsl:stylesheet>"#),
                    )
                    .with_document(
                        "urn:c",
                        &format!(r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}"><xsl:import href="urn:d"/></xsl:stylesheet>"#),
                    )
                    .with_document(
                        "urn:d",
                        &format!(r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}" use-when="false()">{body}</xsl:stylesheet>"#),
                    ),
            };
            let output = if call.contains("<o/>") {
                ""
            } else {
                r#"<xsl:output method="text"/>"#
            };
            let text = format!(
                r#"<xsl:stylesheet version="3.0" xmlns:xsl="{XSLT}">{references}{output}{call}</xsl:stylesheet>"#
            );
            assert_eq!(
                outcome_with(
                    &text,
                    StaticOptions::new().with_resolver(Arc::new(resolver))
                ),
                expected,
                "{label}, reached {way}"
            );
        }
    }
}

/// What is wrong with a module as written is reported ahead of what reading it raises, as before
/// conditional exclusion was implemented, as long as nothing in the module is excluded: a module
/// that carries `use-when` somewhere is validated once its exclusions are known, but an error
/// raised on the way does not overtake the validation error the module has.
#[test]
fn a_validation_error_is_reported_ahead_of_what_reading_the_module_raises() {
    for (label, body, expected) in [
        (
            "a module that cannot be retrieved",
            r#"<xsl:variable name="q" select="1" use-when="true()"/><xsl:include href="missing.xsl"/><xsl:template match="e" bogus="1"/>"#,
            "XTSE0090 static",
        ),
        (
            "a static parameter with content",
            r#"<xsl:param name="s" static="yes" select="1" use-when="true()"><xsl:sequence select="2"/></xsl:param><xsl:template match="/"/>"#,
            "XTSE0620 static",
        ),
        (
            "a static variable whose value cannot be computed",
            r#"<xsl:variable name="s" static="yes" select="1 idiv 0"/><xsl:template match="/" use-when="true()"/><xsl:template match="e" bogus="1"/>"#,
            "XTSE0090 static",
        ),
        (
            "an error in a use-when expression",
            r#"<xsl:template match="/" use-when="$nowhere"/><xsl:template match="e" bogus="1"/>"#,
            "XTSE0090 static",
        ),
        (
            "an error the validation does not see, once the excluded element is gone",
            r#"<xsl:template match="e" bogus="1" use-when="false()"/><xsl:include href="missing.xsl"/>"#,
            "XTSE0165 static",
        ),
    ] {
        assert_eq!(outcome(&stylesheet(body)), expected, "{label}");
    }
}
