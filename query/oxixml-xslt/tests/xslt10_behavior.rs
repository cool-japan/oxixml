//! XSLT 1.0 behavior ([XSLT 3.0 §3.9.1](https://www.w3.org/TR/xslt-30/#backwards-1.0)): which
//! elements have it, and what it changes about numbers and about sequences of several items.

use oxixml_infoset::Tree;
use oxixml_xslt::{MemoryResolver, StaticOptions, Stylesheet};
use std::sync::Arc;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Transforms `<r><n>30</n><n>4</n><n>100</n></r>` with the declarations `body` in a stylesheet
/// of `version`, as text.
fn transform(version: &str, body: &str) -> Result<String, Box<dyn std::error::Error>> {
    let stylesheet = Stylesheet::compile_str(&format!(
        r#"<xsl:stylesheet xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
             xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:f="urn:f"
             exclude-result-prefixes="xs f" version="{version}">
           <xsl:output method="xml" omit-xml-declaration="yes"/>{body}</xsl:stylesheet>"#
    ))?;
    let source = Tree::parse_str("<r><n>30</n><n>4</n><n>100</n></r>")?;
    Ok(stylesheet.transform_to_string(&source.root())?)
}

/// The result of one template for the document node.
fn template(version: &str, content: &str) -> Result<String, Box<dyn std::error::Error>> {
    transform(
        version,
        &format!(r#"<xsl:template match="/"><o>{content}</o></xsl:template>"#),
    )
}

#[test]
fn a_number_is_written_in_decimal_digits() -> TestResult {
    // XPath 1.0 §4.2: "if the number is an integer, the number is represented in decimal form as a
    // Number with no decimal point and no leading zeros"; otherwise with as many digits after the
    // point "as are needed to uniquely distinguish the number"; negative zero is `0`.
    for (expression, expected) in [
        ("1000 * 1000", "1000000"),
        ("-1234567.5 * 1", "-1234567.5"),
        ("1000000 * 1000000", "1000000000000"),
        ("1 div 10000000", "0.0000001"),
        ("1 div 0", "Infinity"),
        ("-1 div 0", "-Infinity"),
        ("0 div 0", "NaN"),
        ("0 * -1", "0"),
        ("round(-0.2)", "0"),
        ("sum(//n) * 10000", "1340000"),
        ("0.1 + 0.2", "0.30000000000000004"),
    ] {
        for content in [
            format!(r#"<xsl:value-of select="{expression}"/>"#),
            format!(r#"<xsl:value-of select="string({expression})"/>"#),
            format!(r#"<xsl:value-of select="concat('', {expression})"/>"#),
            format!(r#"<xsl:copy-of select="{expression}"/>"#),
        ] {
            assert_eq!(
                template("1.0", &content)?,
                format!("<o>{expected}</o>"),
                "{content}"
            );
        }
        for content in [
            format!(r#"<a v="{{{expression}}}"/>"#),
            format!(
                r#"<a><xsl:attribute name="v"><xsl:value-of select="{expression}"/></xsl:attribute></a>"#
            ),
            format!(
                r#"<a><xsl:attribute name="v"><xsl:copy-of select="{expression}"/></xsl:attribute></a>"#
            ),
        ] {
            assert_eq!(
                template("1.0", &content)?,
                format!(r#"<o><a v="{expected}"/></o>"#),
                "{content}"
            );
        }
    }
    Ok(())
}

#[test]
fn later_versions_keep_the_exponent() -> TestResult {
    // F&O 3.1 §19.1.1.
    let content = r#"<xsl:value-of select="1e3 * 1e3, 1e0 div 0"/>"#;
    assert_eq!(template("3.0", content)?, "<o>1.0E6 INF</o>");
    Ok(())
}

/// XSLT 1.0 has a `version` attribute on the stylesheet element alone (on another element of its
/// own it is an error, XSLT 1.0 §2.1), so one elsewhere is of a later version, which asks for the
/// XPath 1.0 compatibility mode (XSLT 3.0 §3.9.1). That mode does not change how a double becomes
/// a string (`xpath-compat-0109` and `xslt-compat-012` of the W3C suite).
#[test]
fn a_part_of_a_later_stylesheet_keeps_the_exponent() -> TestResult {
    let million = r#"<xsl:value-of select="number('1000') * 1000"/>"#;
    for (select, expected) in [
        ("number('1000') * 1000", "1.0E6"),
        ("string(1 div 0)", "INF"),
        ("concat('', -1 div 0)", "-INF"),
        ("contains(1000 * 1000, 'E')", "true"),
        // The mode converts the operands of an operator (XPath 3.1 §3.5), so those are doubles. A
        // literal by itself keeps its type (`xpath-compat-0202`).
        ("1000000", "1000000"),
        ("0.0000001", "0.0000001"),
        ("substring-before(123456789, 5)", "1234"),
        ("-1000000", "-1.0E6"),
        ("7 div 2", "3.5"),
        ("string(//n[2])", "4"),
        ("2 = '2.0'", "true"),
    ] {
        let content = format!(
            r#"<x xsl:version="1.0" v="{{{select}}}"><xsl:value-of select="{select}"/></x>"#
        );
        assert_eq!(
            template("3.0", &content)?,
            format!(r#"<o><x v="{expected}">{expected}</x></o>"#)
        );
        let content = format!(r#"<xsl:copy-of version="1.0" select="{select}"/>"#);
        assert_eq!(template("3.0", &content)?, format!("<o>{expected}</o>"));
    }
    // The other way round, the part has the version it says.
    assert_eq!(
        template(
            "1.0",
            &format!(r#"<x xsl:version="3.0">{million}</x>{million}"#)
        )?,
        "<o><x>1.0E6</x>1000000</o>"
    );
    Ok(())
}

/// XSLT 1.0 §7.7: a value that is no number is written as `NaN`, whatever it was (`number-0815`).
#[test]
fn a_formatted_value_that_is_no_number_is_nan() -> TestResult {
    assert_eq!(
        template("1.0", r#"<xsl:number value="'fizz'"/>"#)?,
        "<o>NaN</o>"
    );
    assert_eq!(
        template("1.0", r#"<xsl:number value="' -3 '"/>"#)?,
        "<o>-3</o>"
    );
    assert_eq!(
        template(
            "3.0",
            r#"<x xsl:version="1.0"><xsl:number value="'fizz'"/></x>"#
        )?,
        "<o><x>NaN</x></o>"
    );
    Ok(())
}

#[test]
fn a_copied_number_keeps_its_type_in_a_sequence() -> TestResult {
    let result = transform(
        "3.0",
        r#"<xsl:function name="f:n" as="xs:double">
             <xsl:copy-of version="1.0" select="1000 * 1000"/>
           </xsl:function>
           <xsl:template match="/"><o><xsl:value-of select="f:n() instance of xs:double"/></o>
           </xsl:template>"#,
    )?;
    assert_eq!(result, "<o>true</o>");
    Ok(())
}

#[test]
fn the_first_item_alone_counts_by_the_version_of_the_element() -> TestResult {
    // XSLT 3.0 §11.4.3 (`xsl:value-of`), §5.6.1 (attribute value templates).
    let content = r#"<xsl:value-of select="//n"/><a v="{//n}"/>"#;
    assert_eq!(template("1.0", content)?, r#"<o>30<a v="30"/></o>"#);
    assert_eq!(
        template("3.0", content)?,
        r#"<o>30 4 100<a v="30 4 100"/></o>"#
    );
    let older = r#"<x xsl:version="1.0"><xsl:value-of select="//n"/><a v="{//n}"/></x>"#;
    assert_eq!(template("3.0", older)?, r#"<o><x>30<a v="30"/></x></o>"#);
    let newer = r#"<x xsl:version="3.0"><xsl:value-of select="//n"/><a v="{//n}"/></x>"#;
    assert_eq!(
        template("1.0", newer)?,
        r#"<o><x>30 4 100<a v="30 4 100"/></x></o>"#
    );
    Ok(())
}

#[test]
fn a_separator_asks_for_every_item() -> TestResult {
    // XSLT 3.0 §11.4.3: the rule of the first item is for "no separator attribute".
    let content = r#"<xsl:value-of select="//n" separator="|"/>"#;
    assert_eq!(template("1.0", content)?, "<o>30|4|100</o>");
    Ok(())
}

#[test]
fn a_formatted_number_has_the_first_item_by_the_version_of_the_element() -> TestResult {
    // XSLT 3.0 §12.2.
    let content = r#"<xsl:number value="//n" format="1-1"/>"#;
    assert_eq!(template("3.0", content)?, "<o>30-4-100</o>");
    assert_eq!(template("1.0", content)?, "<o>30</o>");
    let older = r#"<xsl:number version="1.0" value="//n" format="1-1"/>"#;
    assert_eq!(template("3.0", older)?, "<o>30</o>");
    // "If the atomized sequence is empty, it is replaced by a sequence containing the xs:double
    // value NaN".
    let empty = r#"<xsl:number value="//none"/>"#;
    assert_eq!(template("1.0", empty)?, "<o>NaN</o>");
    Ok(())
}

#[test]
fn what_is_no_integer_is_nan_in_its_place_of_the_format() -> TestResult {
    // XSLT 3.0 §12.2: "If any value in the sequence cannot be converted to an integer … then the
    // string NaN is inserted into the formatted result string in its proper position."
    for value in ["'fizz'", "//none", "1 div 0", "-1 div 0"] {
        for (attributes, expected) in [
            ("", "NaN"),
            (r#"format="(i) ""#, "(NaN) "),
            (r#"format="1. " start-at="5""#, "NaN. "),
            (
                r#"format="001" grouping-separator="," grouping-size="1""#,
                "NaN",
            ),
        ] {
            let content = format!(r#"<xsl:number value="{value}" {attributes}/>"#);
            assert_eq!(
                template("1.0", &content)?,
                format!("<o>{expected}</o>"),
                "{content}"
            );
        }
    }
    // Without that behavior they are errors, an infinity among them.
    for value in ["'fizz'", "xs:double('INF')", "-0.51"] {
        let error = template("3.0", &format!(r#"<xsl:number value="{value}"/>"#))
            .err()
            .ok_or("no integer is an error")?;
        assert!(error.to_string().contains("XTDE0980"), "{error}");
    }
    // F&O 3.1 §4.4.4: a half is rounded towards positive infinity, so -0.5 is zero.
    for version in ["1.0", "3.0"] {
        assert_eq!(
            template(version, r#"<xsl:number value="-0.5"/>"#)?,
            "<o>0</o>"
        );
    }
    Ok(())
}

#[test]
fn a_sort_key_has_the_first_item_by_the_version_of_the_sort() -> TestResult {
    // XSLT 3.0 §13.1.2: "With XSLT 1.0 behavior, the effective sort key value is the first item in
    // the sequence. In other cases, this is a type error", XTTE1020.
    let sorted = |version: &str| {
        format!(
            r#"<xsl:for-each select="//n">
                 <xsl:sort version="{version}" select=". | following-sibling::n"
                           data-type="number"/>
                 <xsl:value-of select="."/>,</xsl:for-each>"#
        )
    };
    for outer in ["1.0", "3.0"] {
        assert_eq!(template(outer, &sorted("1.0"))?, "<o>4,30,100,</o>");
        let error = template(outer, &sorted("3.0"))
            .err()
            .ok_or("a sort key of several items is an error")?;
        assert!(error.to_string().contains("XTTE1020"), "{error}");
    }
    Ok(())
}

#[test]
fn a_key_compares_strings() -> TestResult {
    // XSLT 3.0 §20.2.2: with an `xsl:key` of XSLT 1.0 behavior the values are converted to strings
    // on both sides; XSLT 1.0 §12.2 has the same.
    let declarations = |version: &str| {
        format!(
            r#"<xsl:key version="{version}" name="k" match="n" use="."/>
               <xsl:key name="square" match="n" use=". * 10000"/>
               <xsl:template match="/"><o><xsl:value-of select="count(key('k', 4))"/>
               <xsl:value-of select="count(key('square', '1000000'))"/></o></xsl:template>"#
        )
    };
    assert_eq!(transform("1.0", &declarations("1.0"))?, "<o>11</o>");
    assert_eq!(transform("3.0", &declarations("1.0"))?, "<o>10</o>");
    assert_eq!(transform("3.0", &declarations("3.0"))?, "<o>00</o>");
    Ok(())
}

/// §20.2.2 makes the strings "by applying a cast to each item", so in a stylesheet of a later
/// version a number has the string that `string()` gives it there.
#[test]
fn a_key_has_the_strings_of_its_module() -> TestResult {
    let count = |module: &str, value: &str| {
        transform(
            module,
            &format!(
                r#"<xsl:key version="1.0" name="k" match="n" use=". * 10000"/>
                   <xsl:template match="/"><o><xsl:value-of select="count(key('k', {value}))"/></o>
                   </xsl:template>"#
            ),
        )
    };
    for (module, value, expected) in [
        ("3.0", "'1.0E6'", 1),
        ("3.0", "string(1e6)", 1),
        ("3.0", "1e6", 1),
        ("3.0", "'1000000'", 0),
        ("1.0", "'1000000'", 1),
        ("1.0", "string(1000000)", 1),
        ("1.0", "'1.0E6'", 0),
    ] {
        assert_eq!(
            count(module, value)?,
            format!("<o>{expected}</o>"),
            "{module} {value}"
        );
    }
    Ok(())
}

/// Each module has the version its own outermost element says, whichever module includes it.
#[test]
fn an_included_module_has_its_own_version() -> TestResult {
    let million = r#"<xsl:value-of select="1000 * number('1000')"/>"#;
    for (principal, included, expected) in [
        ("3.0", "1.0", "<o>1.0E6<i>1000000</i></o>"),
        ("1.0", "3.0", "<o>1000000<i>1.0E6</i></o>"),
    ] {
        let resolver = MemoryResolver::new().with_document(
            "urn:included",
            &format!(
                r#"<xsl:stylesheet version="{included}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:template name="i"><i>{million}</i></xsl:template></xsl:stylesheet>"#
            ),
        );
        let stylesheet = Stylesheet::compile_str_with(
            &format!(
                r#"<xsl:stylesheet version="{principal}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:include href="urn:included"/><xsl:output omit-xml-declaration="yes"/><xsl:template match="/"><o>{million}<xsl:call-template name="i"/></o></xsl:template></xsl:stylesheet>"#
            ),
            StaticOptions::new()
                .with_resolver(Arc::new(resolver))
                .with_base_uri("urn:principal"),
        )?;
        let source = Tree::parse_str("<r/>")?;
        assert_eq!(stylesheet.transform_to_string(&source.root())?, expected);
    }
    Ok(())
}
