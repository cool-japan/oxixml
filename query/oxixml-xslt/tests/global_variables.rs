//! When a global variable or parameter is evaluated: XSLT 3.0 §9.5 and §9.11.

use oxixml_infoset::{Item, Tree};
use oxixml_xpath::XpathValue;
use oxixml_xslt::{Parameters, Stylesheet, Transformation, XsltError};

fn transform(body: &str, parameters: &Parameters) -> Result<Transformation, XsltError> {
    let text = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:f="urn:f" xmlns:err="http://www.w3.org/2005/xqt-errors" exclude-result-prefixes="f err"><xsl:output omit-xml-declaration="yes"/>{body}</xsl:stylesheet>"#
    );
    let source = Tree::parse_str("<r><a>1</a><a>2</a></r>").expect("well-formed");
    Stylesheet::compile_str(&text)
        .expect("compiles")
        .transform_with(&source.root(), parameters)
}

/// The serialized result, or the code of the error.
fn outcome(body: &str) -> String {
    match transform(body, &Parameters::new()) {
        Ok(result) => result.as_str().to_owned(),
        Err(error) => error.code().unwrap_or("no code").to_owned(),
    }
}

/// §9.11: "an implementation will signal the error only if it actually executes the instructions
/// and expressions that participate in the circularity", and the same goes for any dynamic error.
#[test]
fn a_global_that_nothing_refers_to_is_not_evaluated() {
    for unused in [
        r#"<xsl:variable name="g" select="1 div 0"/>"#,
        r#"<xsl:param name="g" select="error()"/>"#,
        r#"<xsl:variable name="g" as="element()" select="1"/>"#,
        r#"<xsl:variable name="g" select="$h"/><xsl:variable name="h" select="$g"/>"#,
        r#"<xsl:variable name="g"><xsl:message terminate="yes">no</xsl:message></xsl:variable>"#,
    ] {
        assert_eq!(
            outcome(&format!(
                r#"{unused}<xsl:template match="/"><o/></xsl:template>"#
            )),
            "<o/>",
            "{unused}"
        );
    }
    // A parameter that needs a value needs it all the same: §9.2 has the error raised by the
    // invocation.
    for (parameter, code) in [
        (r#"<xsl:param name="g" required="yes"/>"#, "XTDE0050"),
        (r#"<xsl:param name="g" as="element()"/>"#, "XTDE0700"),
    ] {
        assert_eq!(
            outcome(&format!(
                r#"{parameter}<xsl:template match="/"><o/></xsl:template>"#
            )),
            code
        );
    }
}

/// A global evaluated in the middle of a template sees nothing of it: §9.5 gives it "a singleton
/// focus based on the global context item", §14.2 no current group, §17.2 no captured group and
/// §25.3 no output URI; the current template rule is absent (§6.8).
#[test]
fn a_global_does_not_depend_on_where_it_is_first_referred_to() {
    assert_eq!(
        outcome(
            r#"<xsl:variable name="g" select="name(*), position(), last(), count(current-group()), regex-group(1), 'end'"/>
            <xsl:template match="/"><xsl:for-each select="r/a"><xsl:sort select="." order="descending"/><xsl:analyze-string select="'x'" regex="(x)"><xsl:matching-substring><o g="{$g}" h="{regex-group(1)}"/></xsl:matching-substring></xsl:analyze-string></xsl:for-each></xsl:template>"#
        )
        .replace("XTDE1061", "absent"),
        "absent"
    );
    assert_eq!(
        outcome(
            r#"<xsl:variable name="g" select="name(*), position(), last(), '[' || regex-group(1) || ']'"/>
            <xsl:template match="/"><xsl:for-each select="r/a"><xsl:analyze-string select="'x'" regex="(x)"><xsl:matching-substring><o g="{$g}" h="{regex-group(1)}"/></xsl:matching-substring></xsl:analyze-string></xsl:for-each></xsl:template>"#
        ),
        r#"<o g="r 1 1 []" h="x"/><o g="r 1 1 []" h="x"/>"#
    );
    assert_eq!(
        outcome(
            r#"<xsl:variable name="g"><xsl:result-document href="x"/></xsl:variable><xsl:template match="/"><xsl:value-of select="$g"/></xsl:template>"#
        ),
        "XTDE1480"
    );
    assert_eq!(
        outcome(
            r#"<xsl:variable name="g"><xsl:next-match/></xsl:variable><xsl:template match="/"><xsl:value-of select="$g"/></xsl:template>"#
        ),
        "XTDE0560"
    );
}

/// The value is computed once, so the nodes of a temporary tree are the same nodes each time.
#[test]
fn a_global_has_one_value() {
    let result = transform(
        r#"<xsl:variable name="g"><xsl:message>g</xsl:message><n/></xsl:variable>
        <xsl:function name="f:g"><xsl:sequence select="$g/n"/></xsl:function>
        <xsl:template match="/"><o><xsl:value-of select="f:g() is $g/n, count(f:g() | $g/n)"/></o></xsl:template>"#,
        &Parameters::new(),
    )
    .expect("runs");
    assert_eq!(result.as_str(), "<o>true 1</o>");
    assert_eq!(result.message_records().len(), 1);
}

/// §9.11: a circularity is `XTDE0640`, and a reference to a global that is declared later is none.
/// An `xsl:try` around the reference catches no error of the global, which is declared outside it
/// (§8.3, `try-028` of the W3C suite).
#[test]
fn a_circularity_within_a_try_is_xtde0640() {
    let guarded = r#"<xsl:variable name="a"><xsl:try select="$b"><xsl:catch select="local-name-from-QName($err:code)"/></xsl:try></xsl:variable>"#;
    let shown = r#"<xsl:template match="/"><o><xsl:value-of select="$a"/></o></xsl:template>"#;
    for (other, expected) in [
        (r#"<xsl:variable name="b" select="1"/>"#, "<o>1</o>"),
        (r#"<xsl:variable name="b" select="$a"/>"#, "XTDE0640"),
        (r#"<xsl:variable name="b" select="1 div 0"/>"#, "FOAR0001"),
    ] {
        assert_eq!(outcome(&format!("{guarded}{other}{shown}")), expected);
        assert_eq!(outcome(&format!("{other}{guarded}{shown}")), expected);
    }
}

/// §8.3: an `xsl:try` within the global itself catches the error of the global's own expression,
/// and one around a reference to it does not, wherever the reference is written.
#[test]
fn a_failure_of_a_global_is_caught_within_it_only() {
    let shown = |variable: &str, body: &str| {
        outcome(&format!(
            r#"{variable}<xsl:template name="t"><xsl:value-of select="$g"/></xsl:template><xsl:template match="/"><o>{body}</o></xsl:template>"#
        ))
    };
    let failing = r#"<xsl:variable name="g" select="1 div 0"/>"#;
    let guarded = r#"<xsl:variable name="g"><xsl:try select="1 div 0"><xsl:catch select="'caught'"/></xsl:try></xsl:variable>"#;
    for body in [
        r#"<xsl:try select="string($g)"><xsl:catch select="'no'"/></xsl:try>"#,
        r#"<xsl:try><xsl:value-of select="$g"/><xsl:catch select="'no'"/></xsl:try>"#,
        r#"<xsl:try><xsl:call-template name="t"/><xsl:catch select="'no'"/></xsl:try>"#,
        r#"<xsl:try><xsl:try select="string($g)"><xsl:catch errors="x" select="'no'"/></xsl:try><xsl:catch select="'no'"/></xsl:try>"#,
    ] {
        assert_eq!(shown(failing, body), "FOAR0001", "{body}");
        assert_eq!(shown(guarded, body), "<o>caught</o>", "{body}");
    }
}

/// An error of a global that the content of a message met is done with there (§23.1, §23.2). An equal
/// error of the body of the `xsl:try` itself is caught (§8.3), and one of a pattern is a non-match.
#[test]
fn a_failure_of_a_global_in_a_message_is_not_taken_for_a_later_one() {
    let failing = r#"<xsl:variable name="g" select="1 div 0"/>"#;
    let division = r#"<xsl:value-of select="1 div 0"/>"#;
    for before in [
        r#"<xsl:message select="$g"/>"#,
        r#"<xsl:message><xsl:value-of select="$g"/></xsl:message>"#,
        r#"<xsl:try><xsl:assert test="false()" select="$g"/><xsl:catch/></xsl:try>"#,
    ] {
        assert_eq!(
            outcome(&format!(
                r#"{failing}<xsl:template match="/"><o><xsl:try><x>{before}{division}</x><xsl:catch select="'caught'"/></xsl:try></o></xsl:template>"#
            )),
            "<o>caught</o>",
            "{before}"
        );
        assert_eq!(
            outcome(&format!(
                r#"{failing}<xsl:template match="a[1 div 0]">no</xsl:template><xsl:template match="a">a</xsl:template><xsl:template match="/"><o>{before}<xsl:apply-templates select="r/a"/></o></xsl:template>"#
            )),
            "<o>aa</o>",
            "{before}"
        );
    }
}

/// A chain of globals needs no more stack for its length, whichever end it is declared from.
#[test]
fn a_long_chain_of_globals_is_evaluated() {
    const LENGTH: usize = 3_000;
    let link = |index: usize| match index {
        0 => r#"<xsl:variable name="v0" select="0"/>"#.to_owned(),
        _ if index.is_multiple_of(2) => format!(
            r#"<xsl:variable name="v{index}"><xsl:value-of select="$v{} + 1"/></xsl:variable>"#,
            index - 1
        ),
        _ => format!(
            r#"<xsl:variable name="v{index}" select="$v{} + 1"/>"#,
            index - 1
        ),
    };
    let shown = format!(
        r#"<xsl:template match="/"><o><xsl:value-of select="$v{}"/></o></xsl:template>"#,
        LENGTH - 1
    );
    let forwards: String = (0..LENGTH).map(link).collect();
    let backwards: String = (0..LENGTH).rev().map(link).collect();
    for chain in [forwards, backwards] {
        assert_eq!(
            outcome(&format!("{chain}{shown}")),
            format!("<o>{}</o>", LENGTH - 1)
        );
    }
}

/// So it is with a chain whose links go through functions, named templates or template rules.
#[test]
fn a_long_chain_of_globals_through_functions_and_templates_is_evaluated() {
    const LENGTH: usize = 1_000;
    let link = |index: usize| {
        if index == 0 {
            return r#"<xsl:variable name="source" select="/r"/><xsl:variable name="v0" select="0"/>"#
                .to_owned();
        }
        let before = index - 1;
        match index % 4 {
            0 => format!(
                r#"<xsl:variable name="v{index}" select="f:a{index}(1)"/><xsl:function name="f:a{index}"><xsl:param name="n"/><xsl:sequence select="(1 to $n) ! f:b{index}()"/></xsl:function><xsl:function name="f:b{index}"><xsl:sequence select="$v{before} + 1"/></xsl:function>"#
            ),
            1 => format!(
                r#"<xsl:variable name="v{index}" as="item()"><xsl:call-template name="t{index}"/></xsl:variable><xsl:template name="t{index}"><xsl:sequence select="$v{before} + 1"/></xsl:template>"#
            ),
            2 => format!(
                r##"<xsl:variable name="v{index}"><xsl:apply-templates select="$source" mode="m{index}"/></xsl:variable><xsl:template match="r" mode="m{index}"><xsl:apply-templates select="a[1]" mode="#current"/></xsl:template><xsl:template match="a[$v{before} ge 0]" mode="m{index}"><xsl:value-of select="$v{before} + 1"/></xsl:template>"##
            ),
            _ => format!(
                r#"<xsl:variable name="v{index}" select="for-each(1, f:c{index}#1)"/><xsl:function name="f:c{index}"><xsl:param name="n"/><xsl:sequence select="$v{before} + $n"/></xsl:function>"#
            ),
        }
    };
    let shown = format!(
        r#"<xsl:template match="/"><o><xsl:value-of select="$v{}"/></o></xsl:template>"#,
        LENGTH - 1
    );
    let forwards: String = (0..LENGTH).map(link).collect();
    let backwards: String = (0..LENGTH).rev().map(link).collect();
    for chain in [forwards, backwards] {
        assert_eq!(
            outcome(&format!("{chain}{shown}")),
            format!("<o>{}</o>", LENGTH - 1)
        );
    }
}

/// A circle that a long chain refers to, and never evaluates, does no harm to it, and one that it
/// does evaluate is the circularity it is (§9.11).
#[test]
fn a_circle_beside_a_long_chain_of_globals_is_harmless() {
    const LENGTH: usize = 400;
    let chain = |test: &str| -> String {
        (1..LENGTH)
            .map(|index| {
                let before = index - 1;
                format!(
                    r#"<xsl:variable name="v{index}" select="if ($v{before} {test}) then $c0 else $v{before} + 1"/>"#
                )
            })
            .collect()
    };
    let rest = format!(
        r#"<xsl:variable name="v0" select="0"/><xsl:variable name="c0" select="$c1"/><xsl:variable name="c1" select="$c0"/><xsl:template match="/"><o><xsl:value-of select="$v{}"/></o></xsl:template>"#,
        LENGTH - 1
    );
    assert_eq!(outcome(&format!("{}{rest}", chain("lt 0"))), "<o>399</o>");
    assert_eq!(outcome(&format!("{}{rest}", chain("eq 0"))), "XTDE0640");
    assert_eq!(outcome(&format!("{}{rest}", chain("eq 300"))), "XTDE0640");
}

/// A global that a chain refers to where it is not evaluated, and that catches errors, has the
/// value it has without the chain.
#[test]
fn a_global_that_catches_errors_has_one_value_beside_a_long_chain() {
    const LENGTH: usize = 60;
    // `$t` depends on `$v30`, and `$v10` mentions `$t` without ever reading it: no circle.
    let chain: String = (1..LENGTH)
        .map(|index| {
            let before = index - 1;
            let mention = if index == 10 {
                "if ($v0 = 1) then $t else "
            } else {
                ""
            };
            format!(r#"<xsl:variable name="v{index}" select="{mention}$v{before} + 1"/>"#)
        })
        .collect();
    assert_eq!(
        outcome(&format!(
            r#"<xsl:variable name="v0" select="0"/>{chain}<xsl:variable name="t"><xsl:try select="$v30"><xsl:catch select="'caught'"/></xsl:try></xsl:variable><xsl:template match="/"><o><xsl:value-of select="$v59, $t"/></o></xsl:template>"#
        )),
        "<o>59 30</o>"
    );
}

/// An error of a global that an assertion turns into its own (§23.2), which is then caught, does not
/// make an equal error of a pattern's own that of the global (§5.5.4: the item does not match).
#[test]
fn a_caught_failure_of_a_global_does_not_reach_a_pattern() {
    let rules = r#"<xsl:template match="a[1 div 0]">no</xsl:template><xsl:template match="a">a</xsl:template>"#;
    assert_eq!(
        outcome(&format!(
            r#"<xsl:variable name="g" select="1 div 0"/>{rules}<xsl:template match="/"><o><xsl:try><xsl:assert test="$g"/><xsl:catch/></xsl:try><xsl:apply-templates select="r/a"/></o></xsl:template>"#
        )),
        "<o>aa</o>"
    );
}

/// A function item among the results refers to the globals of a transformation that is over.
#[test]
fn a_function_item_that_is_returned_keeps_the_globals() {
    let result = transform(
        r#"<xsl:output method="adaptive"/><xsl:variable name="g" select="20 + 1"/>
        <xsl:template match="/"><xsl:sequence select="[function() { $g * 2 }]"/></xsl:template>"#,
        &Parameters::new(),
    )
    .expect("runs");
    let Some(Item::Array(array)) = result.as_sequence().first().cloned() else {
        panic!("an array")
    };
    let caller = Stylesheet::compile_str(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:output method="text"/><xsl:param name="made"/><xsl:template name="xsl:initial-template"><xsl:value-of select="$made(1)()"/></xsl:template></xsl:stylesheet>"#,
    )
    .expect("compiles");
    let made = XpathValue::from(oxixml_infoset::Sequence::from(Item::Array(array)));
    let answer = caller
        .transform_optional(None, &Parameters::new().with_parameter("made", made))
        .expect("runs");
    assert_eq!(answer.as_str(), "42");
}
