//! How the parts of a stylesheet outside its expressions are read: white space, the default
//! mode, user data elements, static declarations and value templates.

use oxixml_infoset::{Tree, XdmNode as _};
use oxixml_xslt::{Parameters, StaticOptions, Stylesheet, XsltError};

/// An XSLT 3.0 stylesheet with `attributes` on its root element.
fn stylesheet(attributes: &str, body: &str) -> String {
    format!(
        r##"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:xs="http://www.w3.org/2001/XMLSchema" exclude-result-prefixes="#all" {attributes}><xsl:output omit-xml-declaration="yes"/>{body}</xsl:stylesheet>"##
    )
}

/// The result of `text` over `source`, or the code of the error raised.
fn outcome_with(
    text: &str,
    source: &str,
    options: StaticOptions,
    parameters: &Parameters,
) -> String {
    let run = || -> Result<String, XsltError> {
        let compiled = Stylesheet::compile_str_with(text, options)?;
        let tree = Tree::parse_str(source)
            .map_err(|error| XsltError::dynamic("XTDE0000", error.message().to_owned()))?;
        Ok(compiled
            .transform_with(&tree.root(), parameters)?
            .into_string())
    };
    match run() {
        Ok(output) => output,
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

fn outcome(text: &str, source: &str) -> String {
    outcome_with(text, source, StaticOptions::new(), &Parameters::new())
}

/// XSLT 3.0 §2.2 types these attributes by schema types whose white-space facet is `collapse`,
/// which strips #x20, #x9, #xD and #xA and nothing else (XML Schema Part 2 §4.3.6).
#[test]
fn a_keyword_is_padded_with_xml_white_space_only() {
    let copy = |separator: &str| {
        stylesheet(
            "",
            &format!(
                r#"<xsl:template match="/"><xsl:text disable-output-escaping="{separator}">a</xsl:text></xsl:template>"#
            ),
        )
    };
    assert_eq!(outcome(&copy(" yes&#x9;"), "<r/>"), "a");
    for other in ["&#xA0;yes", "yes&#x3000;", "&#x85;yes"] {
        assert_eq!(outcome(&copy(other), "<r/>"), "XTSE0020", "{other}");
    }
}

/// The same holds for a keyword that is computed: with a no-break space, `number` is not the value
/// of `data-type`, and the strings are sorted as strings (§13.1.2).
#[test]
fn a_computed_keyword_is_padded_with_xml_white_space_only() {
    let sorted = |data_type: &str| {
        let body = format!(
            r#"<xsl:template match="/"><xsl:for-each select="'9', '10'"><xsl:sort select="." data-type="{{'{data_type}'}}"/><xsl:value-of select="."/>,</xsl:for-each></xsl:template>"#
        );
        outcome(&stylesheet("", &body), "<r/>")
    };
    assert_eq!(sorted(" number&#x9;"), "9,10,");
    assert_eq!(sorted("&#xA0;number"), "10,9,");
}

/// §3.9.1: "Expressions contained in text value templates are always evaluated with XPath 1.0
/// compatibility mode set to false", and §9.7 says the same of static expressions. The other
/// expressions of a 1.0 stylesheet have the grammar of XPath 1.0, by the choice of this processor.
#[test]
fn xslt_1_0_behavior_does_not_reach_static_expressions_and_text_value_templates() {
    let version_1 = |body: &str| {
        let text = stylesheet("", body).replacen(r#"version="3.0""#, r#"version="1.0""#, 1);
        assert!(text.contains(r#"version="1.0""#), "{text}");
        outcome(&text, "<r><a>1</a><b>2</b></r>")
    };
    for (body, expected) in [
        (
            r#"<xsl:template match="/" expand-text="yes">{r/(a | b)} {if (r) then 'x' else 'y'}</xsl:template>"#,
            "1 2 x",
        ),
        (
            r#"<xsl:template match="/"><xsl:text use-when="(1, 2) = 2 (: c :)">x</xsl:text></xsl:template>"#,
            "x",
        ),
        (
            r#"<xsl:variable name="s" static="yes" select="'a', 'b'"/><xsl:template match="/"><xsl:text _use-when="{if ($s[2] = 'b') then 'true()' else 'false()'}">x</xsl:text></xsl:template>"#,
            "x",
        ),
        (
            r#"<xsl:template match="/"><xsl:value-of select="r/(a | b)"/></xsl:template>"#,
            "XPST0003",
        ),
        (
            r#"<xsl:template match="/"><xsl:element name="{(: c :) 'e'}"/></xsl:template>"#,
            "XPST0003",
        ),
    ] {
        assert_eq!(version_1(body), expected, "{body}");
    }
}

/// XSLT 3.0 §11.1.4: `stylesheet-prefix` is a prefix or `#default`, padded or not.
#[test]
fn the_prefixes_of_a_namespace_alias_may_be_padded() {
    let text = stylesheet(
        r#"xmlns:a="urn:alias" xmlns:b="urn:real""#,
        r##"<xsl:namespace-alias stylesheet-prefix=" a " result-prefix="&#xA;b&#x9;"/><xsl:template match="/"><a:e/></xsl:template>"##,
    );
    let compiled = Stylesheet::compile_str(&text).expect("compiles");
    let source = Tree::parse_str("<r/>").expect("well-formed");
    let result = compiled.transform(&source.root()).expect("transforms");
    let names: Vec<_> = result
        .root()
        .children()
        .iter()
        .filter_map(|child| child.node_name())
        .map(|name| {
            (
                name.namespace().map(str::to_owned),
                name.local_name().to_owned(),
            )
        })
        .collect();
    assert_eq!(names, [(Some("urn:real".to_owned()), "e".to_owned())]);
}

/// XSLT 3.0 §4.3 and §4.4 strip text nodes that consist of the characters #x20, #x9, #xD and
/// #xA; a no-break space is content.
#[test]
fn a_no_break_space_is_not_stripped() {
    let text = stylesheet(
        "",
        r#"<xsl:strip-space elements="*"/><xsl:template match="/"><o> <i>&#xA0;</i> <xsl:copy-of select="r"/></o></xsl:template>"#,
    );
    assert_eq!(
        outcome(&text, "<r> <e>&#xA0;</e> </r>"),
        "<o><i>\u{A0}</i><r><e>\u{A0}</e></r></o>"
    );
}

/// XSLT 3.0 §2.3.3: "If no initial mode is supplied explicitly, then the initial mode is that
/// named in the `default-mode` attribute of the (explicit or implicit) `xsl:package` element of
/// the top-level package or in the absence of such an attribute, the unnamed mode."
#[test]
fn the_initial_mode_is_the_default_mode_of_the_principal_module() {
    let rules = r##"<xsl:template match="/">m</xsl:template><xsl:template match="/" mode="n">n</xsl:template><xsl:template match="/" mode="#unnamed">u</xsl:template>"##;
    let named = |mode: Option<&str>, attributes: &str| {
        let parameters = match mode {
            Some(mode) => Parameters::new().with_initial_mode(mode),
            None => Parameters::new(),
        };
        outcome_with(
            &stylesheet(attributes, rules),
            "<r/>",
            StaticOptions::new(),
            &parameters,
        )
    };
    let default_mode = r#"default-mode="m""#;
    for (mode, expected) in [
        (None, "m"),
        (Some("#default"), "m"),
        (Some("m"), "m"),
        (Some("n"), "n"),
        (Some("#unnamed"), "u"),
        (Some("o"), "XTDE0045"),
    ] {
        assert_eq!(named(mode, default_mode), expected, "{mode:?}");
    }
    // Two rules in the unnamed mode, the later of which is chosen (§6.4).
    assert_eq!(named(None, ""), "u");
    // §2.3.3 makes the mode that `default-mode` names eligible even when no rule is in it: the
    // built-in rules then copy the text.
    let empty = stylesheet(
        r#"default-mode="o""#,
        r#"<xsl:template match="/" mode="m">m</xsl:template>"#,
    );
    assert_eq!(outcome(&empty, "<r>text</r>"), "text");
}

/// XSLT 3.0 §3.8: a simplified stylesheet is one template rule that matches `/` in the unnamed
/// mode.
#[test]
fn a_default_mode_within_a_simplified_stylesheet_is_not_the_initial_mode() {
    let text = r#"<o xsl:version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xsl:default-mode="m"/>"#;
    let compiled = Stylesheet::compile_str(text).expect("compiles");
    let source = Tree::parse_str("<r>text</r>").expect("well-formed");
    let result = compiled.transform(&source.root()).expect("transforms");
    assert_eq!(result.root().children().len(), 1);
    assert_eq!(result.root().string_value(), "");
}

/// XSLT 3.0 §9.6: the static context of a static expression "only contains those static
/// variables … whose declarations occur prior to the element containing the static expression
/// in stylesheet tree order", and "a static variable is not in scope within its own
/// declaration".
#[test]
fn a_static_expression_sees_only_the_static_variables_declared_before_it() {
    let variable = r#"<xsl:variable name="v" static="yes" select="'t'"/>"#;
    let template = r#"<xsl:template match="/"><xsl:value-of _select="'{$v}'"/></xsl:template>"#;
    let name = r#"<xsl:template _name="{$v}" match="/">t</xsl:template>"#;
    for user in [template, name] {
        assert_eq!(
            outcome(&stylesheet("", &format!("{variable}{user}")), "<r/>"),
            "t",
            "{user}"
        );
        assert_eq!(
            outcome(&stylesheet("", &format!("{user}{variable}")), "<r/>"),
            "XPST0008",
            "{user}"
        );
    }
    let own = stylesheet(
        "",
        r#"<xsl:variable name="v" static="yes" select="'t'" _as="xs:{$v}"/>"#,
    );
    assert_eq!(outcome(&own, "<r/>"), "XPST0008");
}

/// XSLT 3.0 §9.2.1 and §9.3 convert the value of a variable or parameter to the type `as`
/// declares, and §9.6 says that static ones "can be used in the same way as other global
/// variables".
#[test]
fn a_static_variable_has_the_type_it_declares() {
    let run = |declaration: &str, supplied: Option<&str>| {
        let text = stylesheet(
            "",
            &format!(
                r#"{declaration}<xsl:template match="/" use-when="$v instance of xs:double">double <xsl:value-of select="$v instance of xs:double"/></xsl:template><xsl:template match="/" use-when="not($v instance of xs:double)">other</xsl:template>"#
            ),
        );
        let options = match supplied {
            Some(value) => StaticOptions::new()
                .with_static_parameter("v", oxixml_infoset::AtomicValue::untyped_atomic(value)),
            None => StaticOptions::new(),
        };
        outcome_with(&text, "<r/>", options, &Parameters::new())
    };
    let parameter = r#"<xsl:param name="v" static="yes" as="xs:double" select="1"/>"#;
    // An integer is promoted to `xs:double`, and an untyped value is cast to it.
    assert_eq!(run(parameter, None), "double true");
    assert_eq!(run(parameter, Some("2")), "double true");
    let variable = |select: &str| {
        format!(r#"<xsl:variable name="v" static="yes" as="xs:double" select="{select}"/>"#)
    };
    assert_eq!(run(&variable("1"), None), "double true");
    assert_eq!(run(&variable("'a'"), None), "XTTE0570");
    let boolean = r#"<xsl:param name="v" static="yes" as="element()" select="1"/>"#;
    assert_eq!(run(boolean, Some("2")), "XTTE0590");
    assert_eq!(run(boolean, None), "XTTE0600");
    // §9.2.2: without an explicit default, a type that excludes the empty sequence makes the
    // parameter mandatory, and §9.5 gives a mandatory parameter without a value XTDE0050.
    let mandatory = r#"<xsl:param name="v" static="yes" as="xs:double"/>"#;
    assert_eq!(run(mandatory, None), "XTDE0050");
    assert_eq!(run(mandatory, Some("2")), "double true");
    let optional = r#"<xsl:param name="v" static="yes" as="xs:double?"/>"#;
    assert_eq!(run(optional, None), "other");
}

/// XSLT 3.0 §3.7.3: a processor "must ignore such data elements without giving an error if it
/// does not recognize the namespace URI"; one in no namespace is `XTSE0130`.
#[test]
fn user_data_elements_are_ignored_whatever_they_contain() {
    let template = r#"<xsl:template match="/">t</xsl:template>"#;
    for data in [
        // None of these would be allowed in a sequence constructor.
        r#"<u:d xmlns:u="urn:u"><xsl:template bogus="1"/><xsl:break/><xsl:nonsense/></u:d>"#,
        r#"<u:d xmlns:u="urn:u" xsl:bogus="1" xsl:version="x" xsl:default-collation="urn:none"/>"#,
        r#"<u:d xmlns:u="urn:u" xsl:exclude-result-prefixes="none"><e xsl:use-when="$none"/></u:d>"#,
        r#"<u:d xmlns:u="urn:u" xsl:use-when="true()"><xsl:sort select="1 +"/></u:d>"#,
    ] {
        assert_eq!(
            outcome(&stylesheet("", &format!("{data}{template}")), "<r/>"),
            "t",
            "{data}"
        );
    }
    let nameless = stylesheet("", &format!("<d/>{template}"));
    assert_eq!(outcome(&nameless, "<r/>"), "XTSE0130");
    // The conditions of the declarations after such an element are still found.
    let after = stylesheet(
        "",
        r#"<u:d xmlns:u="urn:u"><e xsl:use-when="$none"/></u:d><xsl:template match="/" use-when="false()">no</xsl:template><xsl:template match="/"><xsl:text use-when="false()">no</xsl:text>t</xsl:template>"#,
    );
    assert_eq!(outcome(&after, "<r/>"), "t");
}

/// XSLT 3.0 §5.6 gives a variable part without an expression a zero-length string as its value, in
/// an attribute, in a text and in a shadow attribute.
#[test]
fn a_value_template_may_have_empty_braces() {
    let text = stylesheet(
        "",
        r#"<xsl:template _name="n{}{(: comment :)}" match="/"><o a="{}" b="x{ }y{(:c:)}" xsl:expand-text="yes">[{}]{ (:c:) }<i>{}</i></o></xsl:template>"#,
    );
    assert_eq!(outcome(&text, "<r/>"), r#"<o a="" b="xy">[]<i/></o>"#);
}

/// XSLT 3.0 §4.3 removes the white space before an `xsl:param`, `xsl:sort` or `xsl:on-completion`
/// "regardless of any xml:space attributes", and §3.13.1 has elements excluded "after stripping
/// of whitespace text nodes from the stylesheet": the white space goes, whether or not the
/// element that follows it stays.
#[test]
fn white_space_before_an_excluded_parameter_is_removed() {
    for (body, expected) in [
        (
            r#"<xsl:template match="/" xml:space="preserve"> <xsl:param name="a" use-when="false()"/>x </xsl:template>"#,
            "x ",
        ),
        (
            r#"<xsl:template match="/" xml:space="preserve"> <xsl:param name="a"/> <xsl:param name="b" use-when="false()"/>x </xsl:template>"#,
            "x ",
        ),
        (
            r#"<xsl:template match="/"><xsl:iterate xml:space="preserve" select="1"> <xsl:param name="a" use-when="false()"/> <xsl:on-completion use-when="false()"/>x </xsl:iterate></xsl:template>"#,
            "x ",
        ),
        (
            r#"<xsl:template match="/"><xsl:for-each xml:space="preserve" select="1"> <xsl:sort use-when="false()"/>x </xsl:for-each></xsl:template>"#,
            "x ",
        ),
        // Another excluded element removes nothing but itself.
        (
            r#"<xsl:template match="/" xml:space="preserve"> <xsl:if test="1" use-when="false()"/>x </xsl:template>"#,
            " x ",
        ),
    ] {
        assert_eq!(outcome(&stylesheet("", body), "<r/>"), expected, "{body}");
    }
}

/// XSLT 3.0 §4.4.2: if several name tests of the same precedence and default priority match, "the
/// declaration that appears last in declaration order is used".
#[test]
fn the_last_of_two_equal_space_declarations_counts() {
    let measured =
        r#"<xsl:template match="/"><xsl:value-of select="string-length(.)"/></xsl:template>"#;
    for (declarations, expected) in [
        (
            r#"<xsl:strip-space elements="*:b"/><xsl:preserve-space elements="f:*"/>"#,
            "1",
        ),
        (
            r#"<xsl:preserve-space elements="f:*"/><xsl:strip-space elements="*:b"/>"#,
            "0",
        ),
        // A name test of higher priority counts wherever it stands.
        (
            r#"<xsl:strip-space elements="f:b"/><xsl:preserve-space elements="*:b f:*"/>"#,
            "0",
        ),
    ] {
        assert_eq!(
            outcome(
                &stylesheet(r#"xmlns:f="urn:f""#, &format!("{declarations}{measured}")),
                r#"<b xmlns="urn:f"> </b>"#
            ),
            expected,
            "{declarations}"
        );
    }
}
