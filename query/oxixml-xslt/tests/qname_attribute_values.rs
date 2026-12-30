//! QName-valued attributes of the stylesheet: `name`, `mode`, `use-attribute-sets` and the rest.
//!
//! An attribute typed `xs:QName` or `EQName` — or a list of them — has the `collapse` white-space
//! facet of XML Schema, which removes XML white space (#x20, #x9, #xD, #xA) at either end and
//! separates the items of a list with it, and does nothing to any other character. A name padded
//! with a no-break space or an ideographic space is therefore not a name at all, and the
//! attribute holding it raises the error its context gives an invalid name: `XTSE0020` in
//! general (XSLT 3.0 §2.2), `XTSE0550` for the mode list of a template rule (§6.6.2), `XTSE0710`
//! for `use-attribute-sets` (§10.2.1), `XTSE1590` for `use-character-maps` (§26.1), `XTSE1570`
//! for an output method (§26), `XTDE1460` for the `format` of `xsl:result-document` (§25.1), and
//! `XTDE0820` or `XTDE0850` for the `name` of `xsl:element` or `xsl:attribute` (§11.2.2, §11.3).
//! Each such name used to be trimmed with `str::trim`, which removes every Unicode `White_Space`
//! character, and each list split with `str::split_whitespace`, so the padded name was accepted.

use oxixml_infoset::Tree;
use oxixml_xslt::{Stylesheet, XsltError};

const XSL: &str = r#"xmlns:xsl="http://www.w3.org/1999/XSL/Transform""#;
const TEXT_OUTPUT: &str = r#"<xsl:output method="text"/>"#;
const XML_OUTPUT: &str = r#"<xsl:output method="xml" omit-xml-declaration="yes"/>"#;
const ATTRIBUTE_SET: &str =
    r#"<xsl:attribute-set name="s"><xsl:attribute name="a">1</xsl:attribute></xsl:attribute-set>"#;
const CHARACTER_MAP: &str = r#"<xsl:character-map name="m"><xsl:output-character character="x" string="y"/></xsl:character-map>"#;

/// An XSLT 3.0 stylesheet with `attributes` on its root element and `output` before `body`.
fn stylesheet(attributes: &str, output: &str, body: &str) -> String {
    format!(r#"<xsl:stylesheet version="3.0" {XSL} {attributes}>{output}{body}</xsl:stylesheet>"#)
}

/// The output of compiling `text` and transforming `source`, or the code of the error raised.
fn outcome(text: &str, source: &str) -> String {
    let run = || -> Result<String, XsltError> {
        let compiled = Stylesheet::compile_str(text)?;
        let tree = Tree::parse_str(source)
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        compiled.transform_to_string(&tree.root())
    };
    match run() {
        Ok(output) => format!("ok {output}"),
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

/// Checks each `(label, stylesheet, expected)` against `<r><e/></r>`.
fn check(cases: &[(&str, String, &str)]) {
    for (label, text, expected) in cases {
        assert_eq!(outcome(text, "<r><e/></r>"), *expected, "{label}");
    }
}

#[test]
fn a_name_padded_with_non_xml_white_space_is_xtse0020() {
    let call = r#"<xsl:template match="/"><xsl:call-template name="t"/></xsl:template>"#;
    check(&[
        (
            "template name",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(r#"{call}<xsl:template name="&#xA0;t">T</xsl:template>"#),
            ),
            "XTSE0020",
        ),
        (
            "call-template name",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:template match="/"><xsl:call-template name="t&#x3000;"/></xsl:template>
                   <xsl:template name="t">T</xsl:template>"#,
            ),
            "XTSE0020",
        ),
        (
            "variable name",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:variable name="&#xA0;v" select="1"/>
                   <xsl:template match="/"><xsl:value-of select="$v"/></xsl:template>"#,
            ),
            "XTSE0020",
        ),
        (
            "local part of a braced name",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:function name="Q{urn:f}&#xA0;f"><xsl:sequence select="1"/></xsl:function>
                   <xsl:template match="/" xmlns:f="urn:f"><xsl:value-of select="f:f()"/></xsl:template>"#,
            ),
            "XTSE0020",
        ),
        (
            "xsl:output name",
            stylesheet(
                "",
                r#"<xsl:output name="&#xA0;o" method="text"/>"#,
                r#"<xsl:template match="/">x</xsl:template>"#,
            ),
            "XTSE0020",
        ),
        (
            "xsl:character-map name",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:character-map name="&#xA0;m"/><xsl:template match="/">x</xsl:template>"#,
            ),
            "XTSE0020",
        ),
        // XML white space around a name is still removed, and the URI of a braced name is
        // collapsed as XPath collapses it.
        (
            "template name in XML white space",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(r#"{call}<xsl:template name="&#x9;t&#xA;">T</xsl:template>"#),
            ),
            "ok T",
        ),
        (
            "braced URI in XML white space",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:function name="Q{ urn:f&#x9;}f"><xsl:sequence select="1"/></xsl:function>
                   <xsl:template match="/" xmlns:f="urn:f"><xsl:value-of select="f:f()"/></xsl:template>"#,
            ),
            "ok 1",
        ),
    ]);
}

#[test]
fn a_mode_padded_with_non_xml_white_space_is_an_error() {
    let rule = r#"<xsl:template match="*" mode="m">M</xsl:template>"#;
    check(&[
        (
            "apply-templates mode",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="*" mode="&#xA0;m"/></xsl:template>{rule}"#
                ),
            ),
            "XTSE0020",
        ),
        // `#default` followed by a no-break space is no keyword, and no name either.
        (
            "apply-templates mode keyword",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r##"<xsl:template match="/"><xsl:apply-templates select="*" mode="#default&#xA0;"/></xsl:template>
                    <xsl:template match="*">M</xsl:template>"##,
            ),
            "XTSE0020",
        ),
        (
            "template mode",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:template match="/"><xsl:apply-templates select="*" mode="m"/></xsl:template>
                   <xsl:template match="*" mode="&#xA0;m">M</xsl:template>"#,
            ),
            "XTSE0550",
        ),
        // A no-break space does not separate two modes.
        (
            "template mode list",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:template match="/"><xsl:apply-templates select="*" mode="m"/></xsl:template>
                   <xsl:template match="*" mode="m&#xA0;n">M</xsl:template>"#,
            ),
            "XTSE0550",
        ),
        (
            "default-mode",
            stylesheet(
                r#"default-mode="&#xA0;m""#,
                TEXT_OUTPUT,
                &format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="*"/></xsl:template>{rule}"#
                ),
            ),
            "XTSE0020",
        ),
        (
            "xsl:mode name",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:mode name="&#xA0;m"/><xsl:template match="/">x</xsl:template>"#,
            ),
            "XTSE0020",
        ),
        (
            "xsl:mode name keyword",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r##"<xsl:mode name="#unnamed&#xA0;"/><xsl:template match="/">x</xsl:template>"##,
            ),
            "XTSE0020",
        ),
        // XML white space still separates and surrounds modes.
        (
            "apply-templates mode in XML white space",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(
                    r#"<xsl:template match="/"><xsl:apply-templates select="*" mode="&#x9;m "/></xsl:template>{rule}"#
                ),
            ),
            "ok M",
        ),
        (
            "template mode list in XML white space",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:template match="/"><xsl:apply-templates select="*" mode="n"/></xsl:template>
                   <xsl:template match="*" mode="&#x9;m&#xA;n ">M</xsl:template>"#,
            ),
            "ok M",
        ),
        // On the template, so that the rule for `/` stays in the unnamed mode the transformation
        // starts in, while the `xsl:apply-templates` inside it takes the default mode.
        (
            "default-mode in XML white space",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(
                    r##"<xsl:template match="/" mode="#unnamed" default-mode=" m&#x9;"><xsl:apply-templates select="*"/></xsl:template>{rule}"##
                ),
            ),
            "ok M",
        ),
    ]);
}

#[test]
fn an_attribute_set_or_character_map_reference_padded_with_non_xml_white_space_is_an_error() {
    let element = |uses: &str| {
        stylesheet(
            "",
            XML_OUTPUT,
            &format!(
                r#"{ATTRIBUTE_SET}<xsl:template match="/"><xsl:element name="e" use-attribute-sets="{uses}"/></xsl:template>"#
            ),
        )
    };
    check(&[
        ("xsl:element", element("&#xA0;s"), "XTSE0710"),
        (
            "two sets joined by a no-break space",
            element("s&#xA0;s"),
            "XTSE0710",
        ),
        (
            "literal result element",
            stylesheet(
                "",
                XML_OUTPUT,
                &format!(
                    r#"{ATTRIBUTE_SET}<xsl:template match="/"><e xsl:use-attribute-sets="&#xA0;s"/></xsl:template>"#
                ),
            ),
            "XTSE0710",
        ),
        (
            "xsl:copy",
            stylesheet(
                "",
                XML_OUTPUT,
                &format!(
                    r#"{ATTRIBUTE_SET}<xsl:template match="/"><xsl:for-each select="*"><xsl:copy use-attribute-sets="&#xA0;s"/></xsl:for-each></xsl:template>"#
                ),
            ),
            "XTSE0710",
        ),
        (
            "xsl:attribute-set",
            stylesheet(
                "",
                XML_OUTPUT,
                &format!(
                    r#"{ATTRIBUTE_SET}<xsl:attribute-set name="t" use-attribute-sets="&#xA0;s"/>
                       <xsl:template match="/"><e xsl:use-attribute-sets="t"/></xsl:template>"#
                ),
            ),
            "XTSE0710",
        ),
        (
            "xsl:output use-character-maps",
            stylesheet(
                "",
                r#"<xsl:output method="text" use-character-maps="&#xA0;m"/>"#,
                &format!(r#"{CHARACTER_MAP}<xsl:template match="/">x</xsl:template>"#),
            ),
            "XTSE1590",
        ),
        (
            "xsl:character-map use-character-maps",
            stylesheet(
                "",
                r#"<xsl:output method="text" use-character-maps="m2"/>"#,
                &format!(
                    r#"{CHARACTER_MAP}<xsl:character-map name="m2" use-character-maps="&#xA0;m"/>
                       <xsl:template match="/">x</xsl:template>"#
                ),
            ),
            "XTSE1590",
        ),
        (
            "xsl:result-document use-character-maps",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(
                    r#"{CHARACTER_MAP}<xsl:template match="/"><xsl:result-document use-character-maps="&#xA0;m">x</xsl:result-document></xsl:template>"#
                ),
            ),
            "XTSE1590",
        ),
        // XML white space still separates and surrounds the names.
        (
            "xsl:element in XML white space",
            element("&#x9;s "),
            r#"ok <e a="1"/>"#,
        ),
        (
            "use-character-maps in XML white space",
            stylesheet(
                "",
                r#"<xsl:output method="text" use-character-maps=" m&#x9;"/>"#,
                &format!(r#"{CHARACTER_MAP}<xsl:template match="/">x</xsl:template>"#),
            ),
            "ok y",
        ),
    ]);
}

#[test]
fn an_output_name_or_method_padded_with_non_xml_white_space_is_an_error() {
    let named = r#"<xsl:output name="o" method="text"/>"#;
    check(&[
        (
            "result-document format",
            stylesheet(
                "",
                named,
                r#"<xsl:template match="/"><xsl:result-document format="&#xA0;o">x</xsl:result-document></xsl:template>"#,
            ),
            "XTDE1460",
        ),
        (
            "output method",
            stylesheet(
                "",
                r#"<xsl:output method="&#xA0;text"/>"#,
                r#"<xsl:template match="/">x</xsl:template>"#,
            ),
            "XTSE1570",
        ),
        (
            "cdata-section-elements",
            stylesheet(
                "",
                r#"<xsl:output method="xml" cdata-section-elements="&#xA0;e"/>"#,
                r#"<xsl:template match="/"><e>x</e></xsl:template>"#,
            ),
            "XTSE0020",
        ),
        // Given by an attribute value template, the same value is a dynamic error, the one that
        // XSLT 3.0 §2.2 has for "a value that is not one of the permitted values".
        (
            "cdata-section-elements at run time",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:template match="/"><xsl:result-document method="xml" cdata-section-elements="{'&#xA0;e'}"><e>x</e></xsl:result-document></xsl:template>"#,
            ),
            "XTDE0030",
        ),
        (
            "result-document format in XML white space",
            stylesheet(
                "",
                named,
                r#"<xsl:template match="/"><xsl:result-document format=" o&#xA;">x</xsl:result-document></xsl:template>"#,
            ),
            "ok x",
        ),
        (
            "output method in XML white space",
            stylesheet(
                "",
                r#"<xsl:output method=" text&#xA;"/>"#,
                r#"<xsl:template match="/">x</xsl:template>"#,
            ),
            "ok x",
        ),
        (
            "cdata-section-elements at run time in XML white space",
            stylesheet(
                "",
                TEXT_OUTPUT,
                r#"<xsl:template match="/"><xsl:result-document method="xml" omit-xml-declaration="yes" cdata-section-elements="{' e&#x9;'}"><e>x</e></xsl:result-document></xsl:template>"#,
            ),
            "ok <e><![CDATA[x]]></e>",
        ),
    ]);
}

#[test]
fn a_name_test_padded_with_non_xml_white_space_is_xtse0020() {
    let count =
        r#"<xsl:template match="/"><xsl:value-of select="count(//text())"/></xsl:template>"#;
    let strip = |elements: &str| {
        stylesheet(
            r#"xmlns:p="urn:p""#,
            TEXT_OUTPUT,
            &format!(r#"<xsl:strip-space elements="{elements}"/>{count}"#),
        )
    };
    let catch = |errors: &str| {
        stylesheet(
            "",
            TEXT_OUTPUT,
            &format!(
                r#"<xsl:template match="/"><xsl:try><xsl:sequence select="error()"/><xsl:catch errors="{errors}">caught</xsl:catch></xsl:try></xsl:template>"#
            ),
        )
    };
    for (label, text, expected) in [
        ("strip-space name", strip("&#xA0;e"), "XTSE0020"),
        ("strip-space local wildcard", strip("*:e&#xA0;"), "XTSE0020"),
        (
            "strip-space prefix wildcard",
            strip("p&#xA0;:*"),
            "XTSE0020",
        ),
        ("strip-space in XML white space", strip("&#x9;r e "), "ok 0"),
        // `Q{}*` names the elements in no namespace; it used to strip nothing.
        ("strip-space no-namespace wildcard", strip("Q{}*"), "ok 0"),
        (
            "strip-space other-namespace wildcard",
            strip("Q{urn:p}*"),
            "ok 3",
        ),
        ("catch errors", catch("&#xA0;err:FOER0000"), "XTSE0020"),
        (
            "catch errors in XML white space",
            catch("&#x9;err:FOER0000 "),
            "ok caught",
        ),
    ] {
        assert_eq!(outcome(&text, "<r> <e> </e> </r>"), expected, "{label}");
    }
}

/// The prefix lists `exclude-result-prefixes` and `extension-element-prefixes` are separated by
/// XML white space alone too: two prefixes joined by a no-break space are one token, which is no
/// prefix with a namespace binding in scope, and the list is `XTSE0808` or `XTSE1430`
/// ([XSLT 3.0 §11.1.3](https://www.w3.org/TR/xslt-30/#lre-namespaces),
/// [§24.2](https://www.w3.org/TR/xslt-30/#extension-instruction)).
///
/// The outcome is the same whether or not a literal result element is there to read the list:
/// the compiler, which reads it for each literal result element, used to reject it as `XTSE0280`
/// while the validator, which sees every list, split it on any Unicode white space and accepted
/// it.
#[test]
fn a_prefix_list_is_separated_by_xml_white_space_only() {
    let with_list = |attribute: &str, prefixes: &str, body: &str| {
        stylesheet(
            &format!(r#"xmlns:p="urn:p" xmlns:q="urn:q" {attribute}="{prefixes}""#),
            XML_OUTPUT,
            &format!(r#"<xsl:template match="/">{body}</xsl:template>"#),
        )
    };
    for (body, written) in [("<e/>", "<e/>"), (r#"<xsl:element name="e"/>"#, "<e/>")] {
        for (attribute, joined) in [
            ("exclude-result-prefixes", "XTSE0808"),
            ("extension-element-prefixes", "XTSE1430"),
        ] {
            for (prefixes, expected) in [
                ("p&#xA0;q", joined),
                ("&#xA0;p", joined),
                ("p&#x3000;", joined),
                ("p&#x9;q", "ok"),
                ("&#xA;p q&#xD;", "ok"),
            ] {
                let expected = if expected == "ok" {
                    format!("ok {written}")
                } else {
                    expected.to_owned()
                };
                assert_eq!(
                    outcome(&with_list(attribute, prefixes, body), "<r/>"),
                    expected,
                    "{attribute}=\"{prefixes}\" with {body}"
                );
            }
        }
    }
}

/// Writes a stylesheet that carries `attribute="value"` in one place or another.
type Placement<'a> = &'a dyn Fn(&str, &str) -> String;

/// One reading of a prefix list, wherever it stands and whether or not anything reads it
/// ([XSLT 3.0 §11.1.3](https://www.w3.org/TR/xslt-30/#lre-namespaces),
/// [§24.2](https://www.w3.org/TR/xslt-30/#extension-instruction)): a token that is not a prefix
/// with a namespace binding in scope is `XTSE0808` in `exclude-result-prefixes` and `XTSE1430` in
/// `extension-element-prefixes`; `#default` with no default namespace in scope is `XTSE0809` and
/// `XTSE1430`; `#all` is a keyword of `exclude-result-prefixes` alone, and stands alone there:
/// the value "is either `#all`, or a whitespace-separated list of tokens, each of which is either
/// a namespace prefix or `#default`", so `#all` beside any other token — a second `#all`
/// included — is a value the attribute does not have, `XTSE0020`. A token that is no `NCName` at
/// all can name no binding either, which is how the W3C case `error-0808b`
/// (`exclude-result-prefixes="one, two, three"`) reads, with `XTSE0808`.
///
/// Each list is tried on `xsl:stylesheet`, on an XSLT instruction, on a literal result element
/// (as `xsl:exclude-result-prefixes`), and on an `xsl:template` with no literal result element
/// below it; none of them is `XTSE0280` any more. An unprefixed `exclude-result-prefixes` on a
/// literal result element is no prefix list but an attribute of the element it writes.
#[test]
fn a_prefix_list_is_read_alike_wherever_it_stands() {
    let on_stylesheet = |attribute: &str, value: &str| {
        stylesheet(
            &format!(r#"xmlns:p="urn:p" {attribute}="{value}""#),
            XML_OUTPUT,
            r#"<xsl:template match="/"><e/></xsl:template>"#,
        )
    };
    let on_instruction = |attribute: &str, value: &str| {
        stylesheet(
            r#"xmlns:p="urn:p""#,
            XML_OUTPUT,
            &format!(
                r#"<xsl:template match="/"><xsl:if test="true()" {attribute}="{value}"><e/></xsl:if></xsl:template>"#
            ),
        )
    };
    let on_literal = |attribute: &str, value: &str| {
        stylesheet(
            r#"xmlns:p="urn:p""#,
            XML_OUTPUT,
            &format!(r#"<xsl:template match="/"><e xsl:{attribute}="{value}"/></xsl:template>"#),
        )
    };
    let unread = |attribute: &str, value: &str| {
        stylesheet(
            r#"xmlns:p="urn:p""#,
            XML_OUTPUT,
            &format!(
                r#"<xsl:template match="/" {attribute}="{value}"><xsl:element name="e"/></xsl:template>"#
            ),
        )
    };
    let places: [Placement; 4] = [&on_stylesheet, &on_instruction, &on_literal, &unread];
    let names = [
        "xsl:stylesheet",
        "an instruction",
        "a literal result element",
        "a template with no literal result element",
    ];
    for (place, build) in names.into_iter().zip(places) {
        for (attribute, value, expected) in [
            ("exclude-result-prefixes", "p", "ok <e/>"),
            ("exclude-result-prefixes", "#all", "ok <e/>"),
            ("exclude-result-prefixes", "nope", "XTSE0808"),
            ("exclude-result-prefixes", "p,", "XTSE0808"),
            ("exclude-result-prefixes", "p #nope", "XTSE0808"),
            ("exclude-result-prefixes", "&#xA0;#all", "XTSE0808"),
            ("exclude-result-prefixes", "#default", "XTSE0809"),
            ("exclude-result-prefixes", "#all p", "XTSE0020"),
            ("exclude-result-prefixes", "p #all", "XTSE0020"),
            ("exclude-result-prefixes", "#all #default", "XTSE0020"),
            ("exclude-result-prefixes", "#all #all", "XTSE0020"),
            ("extension-element-prefixes", "p", "ok <e/>"),
            ("extension-element-prefixes", "nope", "XTSE1430"),
            ("extension-element-prefixes", "#all", "XTSE1430"),
            ("extension-element-prefixes", "p&#xA0;", "XTSE1430"),
            ("extension-element-prefixes", "#default", "XTSE1430"),
        ] {
            assert_eq!(
                outcome(&build(attribute, value), "<r/>"),
                expected,
                "{attribute}=\"{value}\" on {place}"
            );
        }
    }
    // Unprefixed on a literal result element, the attribute is the result element's own.
    let plain = stylesheet(
        "",
        XML_OUTPUT,
        r##"<xsl:template match="/"><e exclude-result-prefixes="#default nope"/></xsl:template>"##,
    );
    assert_eq!(
        outcome(&plain, "<r/>"),
        r##"ok <e exclude-result-prefixes="#default nope"/>"##
    );
}

/// A pattern is not a QName-valued attribute. A step on an axis the step grammar of the pattern
/// compiler leaves to an expression, such as `descendant::foo`, is no malformed name: it is
/// matched as the expression it is
/// ([XSLT 3.0 §5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)), and a prefix with no
/// namespace declaration in its name test is `XTSE0280`, as anywhere else in a pattern.
#[test]
fn a_pattern_step_on_another_axis_is_not_taken_for_a_name() {
    let source = r#"<doc><foo n="1"/><x><foo n="2"/></x></doc>"#;
    for (pattern, expected) in [
        ("doc/descendant::foo", "ok [1][2]"),
        ("doc/descendant-or-self::foo", "ok [1][2]"),
        ("doc/descendant::foo[1]", "ok [1]"),
        ("descendant::foo except child::foo", "ok [1][2]"),
        ("doc/descendant::q:foo", "XTSE0280"),
    ] {
        let body = format!(
            r#"<xsl:template match="/"><xsl:apply-templates select="//foo"/></xsl:template>
               <xsl:template match="{pattern}">[<xsl:value-of select="@n"/>]</xsl:template>
               <xsl:template match="foo" priority="-9"/>"#
        );
        assert_eq!(
            outcome(&stylesheet("", TEXT_OUTPUT, &body), source),
            expected,
            "{pattern}"
        );
    }
}

/// `[xsl:]xpath-default-namespace` applies to element and type names alone
/// ([XSLT 3.0 §5.1.2](https://www.w3.org/TR/xslt-30/#unprefixed-qnames)). The name of an attribute
/// set, a character map or an output definition is expanded by the rule of
/// [§5.1.1](https://www.w3.org/TR/xslt-30/#qname), under which an unprefixed name is in no
/// namespace, both where the declaration is named and where it is referred to — so with
/// `xpath-default-namespace` in scope on either side, or on both, an unprefixed reference still
/// finds the declaration of that name, and never one in the default namespace for elements. The
/// references, and the names of character maps and output definitions, used to take the default
/// namespace for elements: a valid stylesheet that set it on one side only was rejected
/// (`XTSE0710`, `XTSE1590`, `XTDE1460`), `m` and `Q{urn:x}m` were taken for the same character map
/// (`XTSE1580`), and `o` and `Q{urn:x}o` for the same output definition (`XTSE1560`).
#[test]
fn xpath_default_namespace_does_not_apply_to_the_names_of_declarations() {
    let xdn = r#"xpath-default-namespace="urn:x""#;
    let use_set = |element: &str| {
        format!(r#"{ATTRIBUTE_SET}<xsl:template match="/">{element}</xsl:template>"#)
    };
    let text_with_maps =
        |maps: &str| format!(r#"<xsl:output method="text" use-character-maps="{maps}"/>"#);
    let x = r#"<xsl:template match="/">x</xsl:template>"#;
    let in_output = |format: &str, attributes: &str| {
        format!(
            r#"<xsl:template match="/"><xsl:result-document format="{format}" {attributes}>x</xsl:result-document></xsl:template>"#
        )
    };
    let named_output = r#"<xsl:output name="o" method="text"/>"#;
    let outputs = format!("{XML_OUTPUT}{named_output}");
    check(&[
        (
            "an attribute set used by a literal result element",
            stylesheet(
                xdn,
                XML_OUTPUT,
                &use_set(r#"<o xsl:use-attribute-sets="s"/>"#),
            ),
            r#"ok <o a="1"/>"#,
        ),
        (
            "an attribute set used by xsl:element",
            stylesheet(
                xdn,
                XML_OUTPUT,
                &use_set(r#"<xsl:element name="o" use-attribute-sets="s"/>"#),
            ),
            r#"ok <o a="1"/>"#,
        ),
        (
            "an attribute set used by xsl:copy",
            stylesheet(
                xdn,
                XML_OUTPUT,
                &format!(
                    r#"{ATTRIBUTE_SET}<xsl:template match="/*"><xsl:copy use-attribute-sets="s"/></xsl:template>"#
                ),
            ),
            r#"ok <r a="1"/>"#,
        ),
        (
            "an attribute set used by another",
            stylesheet(
                xdn,
                XML_OUTPUT,
                &format!(
                    r#"<xsl:attribute-set name="t" use-attribute-sets="s"/>{}"#,
                    use_set(r#"<o xsl:use-attribute-sets="t"/>"#)
                ),
            ),
            r#"ok <o a="1"/>"#,
        ),
        (
            "xpath-default-namespace on the literal result element alone",
            stylesheet(
                "",
                XML_OUTPUT,
                &use_set(r#"<o xsl:use-attribute-sets="s" xsl:xpath-default-namespace="urn:x"/>"#),
            ),
            r#"ok <o a="1"/>"#,
        ),
        (
            "an attribute set referred to as Q{}s",
            stylesheet(
                xdn,
                XML_OUTPUT,
                &use_set(r#"<o xsl:use-attribute-sets="Q{}s"/>"#),
            ),
            r#"ok <o a="1"/>"#,
        ),
        (
            "a character map used by xsl:output",
            stylesheet(xdn, &text_with_maps("m"), &format!("{CHARACTER_MAP}{x}")),
            "ok y",
        ),
        (
            "xpath-default-namespace on the character map alone",
            stylesheet(
                "",
                &text_with_maps("m"),
                &format!(
                    r#"<xsl:character-map name="m" xpath-default-namespace="urn:x"><xsl:output-character character="x" string="y"/></xsl:character-map>{x}"#
                ),
            ),
            "ok y",
        ),
        (
            "xpath-default-namespace on xsl:output alone",
            stylesheet(
                "",
                r#"<xsl:output method="text" use-character-maps="m" xpath-default-namespace="urn:x"/>"#,
                &format!("{CHARACTER_MAP}{x}"),
            ),
            "ok y",
        ),
        (
            "a character map referred to as Q{}m",
            stylesheet(xdn, &text_with_maps("Q{}m"), &format!("{CHARACTER_MAP}{x}")),
            "ok y",
        ),
        (
            "the character maps m and Q{urn:x}m",
            stylesheet(
                xdn,
                &text_with_maps("m"),
                &format!(
                    r#"{CHARACTER_MAP}<xsl:character-map name="Q{{urn:x}}m"><xsl:output-character character="x" string="z"/></xsl:character-map>{x}"#
                ),
            ),
            "ok y",
        ),
        (
            "a character map used by xsl:result-document",
            stylesheet(
                "",
                TEXT_OUTPUT,
                &format!(
                    r#"{CHARACTER_MAP}<xsl:template match="/"><xsl:result-document use-character-maps="m" xpath-default-namespace="urn:x">x</xsl:result-document></xsl:template>"#
                ),
            ),
            "ok y",
        ),
        (
            "a character map used by another",
            stylesheet(
                xdn,
                &text_with_maps("n"),
                &format!(
                    r#"{CHARACTER_MAP}<xsl:character-map name="n" use-character-maps="m"/>{x}"#
                ),
            ),
            "ok y",
        ),
        (
            "an output definition named by a constant format",
            stylesheet(xdn, &outputs, &in_output("o", "")),
            "ok x",
        ),
        (
            "an output definition named by a computed format",
            stylesheet(xdn, &outputs, &in_output("{'o'}", "")),
            "ok x",
        ),
        (
            "xpath-default-namespace on the named xsl:output alone",
            stylesheet(
                "",
                &format!(
                    r#"{XML_OUTPUT}<xsl:output name="o" method="text" xpath-default-namespace="urn:x"/>"#
                ),
                &in_output("o", ""),
            ),
            "ok x",
        ),
        (
            "xpath-default-namespace on xsl:result-document alone",
            stylesheet("", &outputs, &in_output("o", xdn)),
            "ok x",
        ),
        (
            "an output definition named as Q{}o",
            stylesheet(xdn, &outputs, &in_output("Q{{}}o", "")),
            "ok x",
        ),
        (
            "the output definitions o and Q{urn:x}o",
            stylesheet(
                xdn,
                &format!(r#"{outputs}<xsl:output name="Q{{urn:x}}o" method="xml"/>"#),
                &in_output("o", ""),
            ),
            "ok x",
        ),
        (
            "a computed format naming Q{urn:x}o",
            stylesheet(xdn, &outputs, &in_output("{'Q{urn:x}o'}", "")),
            "XTDE1460",
        ),
    ]);
}

/// The URI of a `Q{uri}*` step is whitespace-collapsed as in an expression
/// ([XPath 3.1 §2.4.5](https://www.w3.org/TR/xpath-31/#id-uri-literals)). XML white space alone
/// collapses away, so `Q{ }*` stands for every element in no namespace; a no-break space stays
/// part of the URI, so `Q{&#xA0;}*` names a namespace no element here is in. The pattern and the
/// `select` agree on both. The pattern used to trim the no-break space away.
#[test]
fn a_braced_wildcard_collapses_xml_white_space_only_in_match_and_select() {
    for (wildcard, expected) in [("Q{&#x20;}*", "ok [r][e]|2"), ("Q{&#xA0;}*", "ok |0")] {
        let body = format!(
            r#"<xsl:template match="/">
                 <xsl:apply-templates select="//*"/>|<xsl:value-of select="count(//{wildcard})"/>
               </xsl:template>
               <xsl:template match="{wildcard}">[<xsl:value-of select="name()"/>]</xsl:template>
               <xsl:template match="*" priority="-9"/>"#
        );
        assert_eq!(
            outcome(&stylesheet("", TEXT_OUTPUT, &body), "<r><e/></r>"),
            expected,
            "{wildcard}"
        );
    }
}

/// The `name` of `xsl:element` and `xsl:attribute` is an attribute value template whose effective
/// value must be a lexical `QName` once leading and trailing white space is removed
/// ([XSLT 3.0 §5.1.1](https://www.w3.org/TR/xslt-30/#dt-lexical-qname)). Only XML white space
/// is, so a name padded with a no-break or ideographic space is malformed, written as a constant
/// or computed: `XTDE0820` for an element, `XTDE0850` for an attribute. Such a name used to be
/// trimmed and accepted.
#[test]
fn an_element_or_attribute_name_padded_with_non_xml_white_space_is_malformed() {
    let template = |content: &str| {
        stylesheet(
            "",
            XML_OUTPUT,
            &format!(r#"<xsl:template match="/">{content}</xsl:template>"#),
        )
    };
    check(&[
        (
            "element name",
            template(r#"<xsl:element name="e&#xA0;"/>"#),
            "XTDE0820",
        ),
        (
            "computed element name",
            template(r#"<xsl:element name="{'&#xA0;e'}"/>"#),
            "XTDE0820",
        ),
        (
            "attribute name",
            template(r#"<o><xsl:attribute name="a&#x3000;">1</xsl:attribute></o>"#),
            "XTDE0850",
        ),
        (
            "computed attribute name",
            template(r#"<o><xsl:attribute name="{'&#xA0;a'}">1</xsl:attribute></o>"#),
            "XTDE0850",
        ),
        (
            "element name in XML white space",
            template(r#"<xsl:element name=" e&#x9;"/>"#),
            "ok <e/>",
        ),
        (
            "computed attribute name in XML white space",
            template(r#"<o><xsl:attribute name="{' a '}">1</xsl:attribute></o>"#),
            r#"ok <o a="1"/>"#,
        ),
    ]);
}

/// The `error-code` of `xsl:message` and `xsl:assert` is expected to be an `EQName`, and a value
/// that is not one raises the default `XTMM9000` instead
/// ([XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#element-message),
/// [§23.2](https://www.w3.org/TR/xslt-30/#element-assert)). A name padded with a no-break space
/// is not one, in either spelling, while XML white space around a name is removed as usual. (The
/// attribute is a value template, so a brace of `Q{uri}local` is written doubled.)
#[test]
fn an_error_code_padded_with_non_xml_white_space_is_not_an_eqname() {
    let message = |code: &str| {
        stylesheet(
            r#"xmlns:my="urn:my""#,
            TEXT_OUTPUT,
            &format!(
                r#"<xsl:template match="/"><xsl:message terminate="yes" error-code="{code}"/></xsl:template>"#
            ),
        )
    };
    check(&[
        (
            "padded with a no-break space",
            message("my:e&#xA0;"),
            "XTMM9000",
        ),
        (
            "braced, padded with a no-break space",
            message("Q{{urn:my}}e&#xA0;"),
            "XTMM9000",
        ),
        (
            "braced, a no-break space before the local part",
            message("Q{{urn:my}}&#xA0;e"),
            "XTMM9000",
        ),
        ("padded with XML white space", message(" my:e&#x9;"), "e"),
        (
            "braced, padded with XML white space",
            message("&#xA;Q{{urn:my}}e "),
            "e",
        ),
    ]);
}

/// The name an `error-code` gives the error, as an `xsl:catch` sees it: `Q{uri}local`, or the
/// error the instruction raised in its place when nothing caught it.
fn caught_code(instruction: &str) -> String {
    let body = format!(
        r#"<xsl:template match="/"><xsl:try>{instruction}<xsl:catch xmlns:err="http://www.w3.org/2005/xqt-errors">Q{{<xsl:value-of select="namespace-uri-from-QName($err:code)"/>}}<xsl:value-of select="local-name-from-QName($err:code)"/></xsl:catch></xsl:try></xsl:template>"#
    );
    outcome(
        &stylesheet(r#"xmlns:my="urn:my""#, TEXT_OUTPUT, &body),
        "<r/>",
    )
}

/// A braced `error-code` is an `EQName` like any other
/// ([XSLT 3.0 §23.1](https://www.w3.org/TR/xslt-30/#element-message)): its URI is collapsed as in
/// every `URIQualifiedName`, and a value that is not an `EQName` — white space between the braces
/// and the local part, a local part that is no `NCName`, or none — takes the default code,
/// `XTMM9000`, which an `xsl:catch` catches like any other. It used to be taken apart at the
/// first `}` as it stood: the URI kept its spaces, `Q{urn:my} e` named a local part with a space
/// in it, and an empty or ill-formed local part raised `FORG0001`, which no `xsl:catch` caught.
/// `xsl:assert` follows the same rules; its default `XTMM9001` is for an omitted attribute.
#[test]
fn a_braced_error_code_is_collapsed_and_validated() {
    const ERR: &str = "http://www.w3.org/2005/xqt-errors";
    let message =
        |code: &str| format!(r#"<xsl:message terminate="yes" error-code="{code}">m</xsl:message>"#);
    let assertion = |code: &str| format!(r#"<xsl:assert test="false()" error-code="{code}"/>"#);
    for (code, expected) in [
        ("Q{{urn:my}}e", "Q{urn:my}e".to_owned()),
        ("Q{{ urn:my }}e", "Q{urn:my}e".to_owned()),
        (
            "Q{{&#xA;urn:my&#x9;&#x9;two }}e",
            "Q{urn:my two}e".to_owned(),
        ),
        ("Q{{}}e", "Q{}e".to_owned()),
        ("my:e", "Q{urn:my}e".to_owned()),
        ("Q{{urn:my}} e", format!("Q{{{ERR}}}XTMM9000")),
        ("Q{{urn:my}}1e", format!("Q{{{ERR}}}XTMM9000")),
        ("Q{{urn:my}}a b", format!("Q{{{ERR}}}XTMM9000")),
        ("Q{{urn:my}}", format!("Q{{{ERR}}}XTMM9000")),
        ("Q{{urn:my}}&#xA0;e", format!("Q{{{ERR}}}XTMM9000")),
        ("Q{{urn:my}}p:e", format!("Q{{{ERR}}}XTMM9000")),
        ("Q{{urn:{{my}}}}e", format!("Q{{{ERR}}}XTMM9000")),
        ("my: e", format!("Q{{{ERR}}}XTMM9000")),
    ] {
        assert_eq!(
            caught_code(&message(code)),
            format!("ok {expected}"),
            "xsl:message error-code=\"{code}\""
        );
        assert_eq!(
            caught_code(&assertion(code)),
            format!("ok {expected}"),
            "xsl:assert error-code=\"{code}\""
        );
    }
    assert_eq!(
        caught_code(r#"<xsl:assert test="false()"/>"#),
        format!("ok Q{{{ERR}}}XTMM9001")
    );
    // Outside an `xsl:try` the transformation fails under the same name.
    let uncaught = |code: &str| {
        stylesheet(
            "",
            TEXT_OUTPUT,
            &format!(
                r#"<xsl:template match="/">{}</xsl:template>"#,
                message(code)
            ),
        )
    };
    check(&[
        (
            "a local part with a space",
            uncaught("Q{{urn:my}}1 e"),
            "XTMM9000",
        ),
        ("no local part", uncaught("Q{{urn:my}}"), "XTMM9000"),
        ("a padded URI", uncaught("Q{{ urn:my }}e"), "e"),
    ]);
}
