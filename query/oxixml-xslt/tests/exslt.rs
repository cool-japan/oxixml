//! The EXSLT functions, called from XSLT 1.0 stylesheets.
//!
//! The expected values are the examples of <http://exslt.org/> and of the specifications it
//! refers to, or follow from the calendar and from arithmetic.

use oxixml_fn::exslt;
use oxixml_infoset::Tree;
use oxixml_xslt::{StaticOptions, Stylesheet, XsltError};

const SOURCE: &str = r#"<in><n>3</n><n>-7</n><n>12</n><n>12</n><n id="last">0.5</n><w>one</w><w>two</w><w>one</w><d>P1DT12H</d><d>PT12H</d><m>x</m></in>"#;

/// Runs `body` as the template for the document, in XSLT 1.0.
fn run(body: &str) -> Result<String, XsltError> {
    let stylesheet = format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
            xmlns:exsl="http://exslt.org/common" xmlns:math="http://exslt.org/math"
            xmlns:set="http://exslt.org/sets" xmlns:str="http://exslt.org/strings"
            xmlns:regexp="http://exslt.org/regular-expressions" xmlns:date="http://exslt.org/dates-and-times"
            xmlns:dyn="http://exslt.org/dynamic" xmlns:msxsl="urn:schemas-microsoft-com:xslt"
            xmlns:xalan="http://xml.apache.org/xalan"
            exclude-result-prefixes="exsl math set str regexp date dyn msxsl xalan">
          <xsl:output omit-xml-declaration="yes"/>
          <xsl:template match="/in">{body}</xsl:template>
        </xsl:stylesheet>"#
    );
    let compiled = Stylesheet::compile_str_with(
        &stylesheet,
        StaticOptions::new().with_functions(exslt::registry()),
    )?;
    let source = Tree::parse_str(SOURCE).expect("well-formed");
    compiled.transform_to_string(&source.root())
}

/// The value of an expression, a node-set as its string values with `|` between them.
fn value(expression: &str) -> Result<String, XsltError> {
    let quoted = expression
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;");
    run(&format!(
        r#"<xsl:variable name="v" select="{quoted}"/><xsl:choose><xsl:when test="exsl:object-type($v) = 'node-set'"><xsl:for-each select="$v"><xsl:if test="position() &gt; 1">|</xsl:if><xsl:value-of select="."/></xsl:for-each></xsl:when><xsl:otherwise><xsl:value-of select="$v"/></xsl:otherwise></xsl:choose>"#
    ))
}

#[track_caller]
fn check(cases: &[(&str, &str)]) {
    for (expression, expected) in cases {
        match value(expression) {
            Ok(actual) => assert_eq!(actual, *expected, "{expression}"),
            Err(error) => panic!("{expression}: {error}"),
        }
    }
}

#[test]
fn common() {
    check(&[
        ("exsl:object-type('a')", "string"),
        ("exsl:object-type(1)", "number"),
        ("exsl:object-type(true())", "boolean"),
        ("exsl:object-type(n)", "node-set"),
        ("exsl:object-type(none)", "node-set"),
        ("count(exsl:node-set(n))", "5"),
        // A string becomes a text node.
        ("count(exsl:node-set('a')[self::text()])", "1"),
    ]);
    // A result tree fragment, under each name of the function.
    for function in ["exsl:node-set", "msxsl:node-set", "xalan:nodeset"] {
        let body = format!(
            r#"<xsl:variable name="v"><a>1</a><a>2</a></xsl:variable><xsl:if test="function-available('{function}')"><xsl:value-of select="{function}($v)/a[2]"/></xsl:if>"#
        );
        assert_eq!(run(&body).expect(function), "2", "{function}");
    }
}

#[test]
fn math() {
    check(&[
        ("math:min(n)", "-7"),
        ("math:max(n)", "12"),
        ("count(math:highest(n))", "2"),
        ("math:lowest(n)", "-7"),
        // A value that is not a number, and no value at all.
        ("math:max(n | w)", "NaN"),
        ("math:min(none)", "NaN"),
        ("count(math:highest(n | w))", "0"),
        ("math:abs(-2.5)", "2.5"),
        ("math:sqrt(9)", "3"),
        ("math:power(2, 10)", "1024"),
        ("math:exp(0)", "1"),
        ("math:log(1)", "0"),
        (
            "math:sin(0) + math:tan(0) + math:asin(0) + math:atan(0)",
            "0",
        ),
        ("math:cos(0)", "1"),
        ("math:acos(1)", "0"),
        ("round(math:atan2(1, 0) * 1000)", "1571"),
        ("math:constant('PI', 4)", "3.1416"),
        ("math:constant('E', 2)", "2.72"),
        ("math:constant('SQRRT2', 3)", "1.414"),
        ("math:constant('nothing', 3)", "NaN"),
        ("math:random() >= 0 and math:random() < 1", "true"),
    ]);
}

#[test]
fn sets() {
    check(&[
        ("set:difference(n | w, w)", "3|-7|12|12|0.5"),
        ("set:intersection(n | w, w | d)", "one|two|one"),
        ("set:distinct(n | w)", "3|-7|12|0.5|one|two"),
        ("set:has-same-node(n | w, w | d)", "true"),
        ("set:has-same-node(n, w)", "false"),
        ("set:leading(n, n[3])", "3|-7"),
        ("set:trailing(n, n[3])", "12|0.5"),
        // Only the first node of the second set counts, wherever it comes in the argument.
        ("set:leading(n, n[4] | n[2])", "3"),
        // Without a second set it is all of the first, and with a stranger none of it.
        ("count(set:leading(n, none))", "5"),
        ("count(set:trailing(n, none))", "5"),
        ("count(set:leading(n, w))", "0"),
        ("count(set:trailing(n, w))", "0"),
    ]);
}

#[test]
fn strings() {
    check(&[
        (
            "str:tokenize('2001-06-03T11:40:23', '-T:')",
            "2001|06|03|11|40|23",
        ),
        ("str:tokenize(' date  math str ')", "date|math|str"),
        ("str:tokenize('abc', '')", "a|b|c"),
        ("count(str:tokenize('', ','))", "0"),
        ("name(str:tokenize('a b')[2])", "token"),
        ("str:tokenize('a b c')[2]/preceding-sibling::token", "a"),
        ("str:split('a, simple, list', ', ')", "a|simple|list"),
        ("str:split('date math str')", "date|math|str"),
        ("str:split('foo', '')", "f|o|o"),
        ("concat('[', str:padding(3), ']')", "[   ]"),
        ("str:padding(5, 'ab')", "ababa"),
        ("str:padding(-1, 'ab')", ""),
        ("str:align('abc', '-----')", "abc--"),
        ("str:align('abc', '-----', 'right')", "--abc"),
        ("str:align('ab', '-----', 'center')", "-ab--"),
        ("str:align('abcdef', '---')", "abc"),
        ("str:concat(w)", "onetwoone"),
        (
            "str:encode-uri('http://www.example.com/my résumé.html', false())",
            "http://www.example.com/my%20r%C3%A9sum%C3%A9.html",
        ),
        (
            "str:encode-uri('http://www.example.com/my résumé.html', true())",
            "http%3A%2F%2Fwww.example.com%2Fmy%20r%C3%A9sum%C3%A9.html",
        ),
        ("str:encode-uri('a', true(), 'x-unknown')", ""),
        (
            "str:decode-uri('http%3A%2F%2Fwww.example.com%2Fmy%20r%C3%A9sum%C3%A9.html')",
            "http://www.example.com/my résumé.html",
        ),
        // Latin 1, which is not UTF-8, and a `%` that begins nothing.
        ("str:decode-uri('r%E9sum%E9')", ""),
        ("str:decode-uri('100%')", "100%"),
        ("str:replace('a-b-c', '-', '+')", "a+b+c"),
        // The replacement is the node itself, here an element and then the text behind it.
        ("str:replace('one three', w, n)", "3| three"),
        ("str:replace('abcabc', 'b', '')", "acac"),
    ]);
    let body = r#"<xsl:variable name="s"><s>a</s><s>ab</s><s>c</s></xsl:variable><xsl:variable name="r"><i>1</i><b z="2">2</b></xsl:variable><o><xsl:copy-of select="str:replace('ab a c.', exsl:node-set($s)/s, exsl:node-set($r)/*)"/></o>"#;
    // The longer string first, and nothing for the one without a counterpart.
    assert_eq!(
        run(body).expect("runs"),
        r#"<o><b z="2">2</b> <i>1</i> .</o>"#
    );
    let error = value("str:padding(1000000000000)").expect_err("too long");
    assert_eq!(error.code(), Some("FOAR0002"));
}

#[test]
fn regular_expressions() {
    check(&[
        ("regexp:test('Hello World', 'WORLD', 'i')", "true"),
        ("regexp:test('Hello World', 'WORLD')", "false"),
        (
            r"regexp:match('http://www.bayes.co.uk/xml/index.xml?/xml/utils/rechecker.xml', '(\w+):\/\/([^/:]+)(:\d*)?([^# ]*)')",
            "http://www.bayes.co.uk/xml/index.xml?/xml/utils/rechecker.xml|http|www.bayes.co.uk||/xml/index.xml?/xml/utils/rechecker.xml",
        ),
        (
            r"regexp:match('This is a test string', '\w+', 'g')",
            "This|is|a|test|string",
        ),
        ("name(regexp:match('a', 'a'))", "match"),
        ("count(regexp:match('a', 'b'))", "0"),
        ("regexp:replace('a.b.c', '\\.', 'g', '$1')", "a$1b$1c"),
        ("regexp:replace('a.b.c', '\\.', '', '-')", "a-b.c"),
        // What JavaScript writes differently from XPath: ASCII digits, escapes, stray brackets.
        (r"regexp:test('٣', '\d')", "false"),
        (r"regexp:test('é', '\w')", "false"),
        (
            r"regexp:replace('A{1]\t', '[\x41{\]]', 'g', '_')",
            r"__1_\t",
        ),
        (r"regexp:replace('a{b', '{', '', '(')", "a(b"),
        (r"regexp:replace('aaaa', 'a{3}', '', 'b')", "ba"),
        // ECMA-262 §B.1.4: a hyphen after a complete range, next to a class escape or at either
        // end stands for itself.
        (r"regexp:replace('a-m[x', '[a-z-[x]', 'g', '_')", "_____"),
        (r"regexp:replace('a-m.!', '[\w-.]', 'g', '_')", "____!"),
        (r"regexp:replace('a-5b', '[a-\d]', 'g', '_')", "___b"),
        (r"regexp:replace('-a!', '[-a]', 'g', '_')", "__!"),
        (r"regexp:replace('-a!', '[a-]', 'g', '_')", "__!"),
        (r"regexp:replace('a-c-e', '[^a-c-]', 'g', '_')", "a-c-_"),
        (r"regexp:replace('+,-.', '[+--]', 'g', '_')", "___."),
    ]);
    for pattern in [r"\ba", "a(?=b)", "("] {
        let error = value(&format!("regexp:test('ab', '{pattern}')")).expect_err(pattern);
        assert_eq!(error.code(), Some("FORX0002"), "{pattern}");
    }
    let error = value("regexp:test('ab', 'a', 'x')").expect_err("no such flag");
    assert_eq!(error.code(), Some("FORX0001"));
}

#[test]
fn components_of_dates() {
    // 3 June 2001 was a Sunday.
    check(&[
        ("date:date('2001-06-03T11:40:23Z')", "2001-06-03Z"),
        ("date:date('11:40:23')", ""),
        (
            "date:time('2001-06-03T11:40:23.5+02:00')",
            "11:40:23.5+02:00",
        ),
        ("date:time('2001-06-03')", ""),
        ("date:year('2001-06-03')", "2001"),
        ("date:year('--06')", "NaN"),
        ("date:leap-year('2000')", "true"),
        ("date:leap-year('1900-01')", "false"),
        ("date:month-in-year('--06-03')", "6"),
        ("date:month-name('2001-06')", "June"),
        ("date:month-abbreviation('--09')", "Sep"),
        ("date:week-in-year('2005-01-01')", "53"),
        ("date:week-in-year('2008-12-29')", "1"),
        ("date:week-in-month('2001-06-03')", "1"),
        ("date:week-in-month('2001-06-04')", "2"),
        ("date:day-in-year('2000-12-31')", "366"),
        ("date:day-in-month('---31')", "31"),
        ("date:day-of-week-in-month('2001-06-08')", "2"),
        ("date:day-in-week('2001-06-03')", "1"),
        ("date:day-name('2001-06-03')", "Sunday"),
        ("date:day-name('--06-03')", ""),
        ("date:day-abbreviation('2001-06-04T00:00:00')", "Mon"),
        ("date:hour-in-day('11:40:23')", "11"),
        ("date:minute-in-hour('11:40:23')", "40"),
        ("date:second-in-minute('11:40:23.25')", "23.25"),
        ("date:hour-in-day('2001-06-03')", "NaN"),
        ("date:year(date:date-time()) >= 2025", "true"),
        ("date:date() = date:date(date:date-time())", "true"),
        ("date:year() = date:year(date:date())", "true"),
    ]);
}

#[test]
fn arithmetic_with_dates() {
    check(&[
        // The examples of XML Schema Part 2 §E.
        (
            "date:add('2000-01-12T12:13:14Z', 'P1Y3M5DT7H10M3.3S')",
            "2001-04-17T19:23:17.3Z",
        ),
        ("date:add('2000-01', '-P3M')", "1999-10"),
        ("date:add('2000-01-12', 'PT33H')", "2000-01-13"),
        (
            "date:add(date:add('2000-03-30', 'P1D'), 'P1M')",
            "2000-04-30",
        ),
        (
            "date:add(date:add('2000-03-30', 'P1M'), 'P1D')",
            "2000-05-01",
        ),
        ("date:add('2000', 'P18M')", "2001"),
        ("date:add('11:00:00', 'PT1H')", ""),
        ("date:add('2000-01-12', 'soon')", ""),
        ("date:difference('2001-06-03', '2001-06-05')", "P2D"),
        ("date:difference('2001-06-05', '2001-06-03')", "-P2D"),
        (
            "date:difference('2001-06-03T10:00:00Z', '2001-06-03T10:00:00-01:30')",
            "PT1H30M",
        ),
        // The less specific one decides.
        (
            "date:difference('2001-06-03T23:00:00', '2001-06-05')",
            "P2D",
        ),
        ("date:difference('2001-06-03', '2002-08')", "P1Y2M"),
        ("date:difference('2001-06-03', '2003')", "P2Y"),
        ("date:difference('2001-06-03', '2001-06-03')", "P0D"),
        ("date:difference('--06', '2001-06-03')", ""),
        ("date:add-duration('P1M', 'P11M')", "P1Y"),
        ("date:add-duration('P1D', '-PT12H')", "PT12H"),
        ("date:add-duration('P1M', '-P1D')", ""),
        ("date:sum(d)", "P2D"),
        ("date:sum(d | m)", ""),
        ("date:duration(90061)", "P1DT1H1M1S"),
        ("date:duration(-0.5)", "-PT0.5S"),
        ("date:duration('x')", ""),
        ("date:seconds('1970-01-02')", "86400"),
        ("date:seconds('1970-01-01T00:00:00+01:00')", "-3600"),
        ("date:seconds('PT1H')", "3600"),
        ("date:seconds('P1M')", "NaN"),
    ]);
}

#[test]
fn patterns_for_dates() {
    check(&[
        (
            "date:format-date('2001-07-04T12:08:56.235-07:00', \"yyyy.MM.dd G 'at' HH:mm:ss z\")",
            "2001.07.04 AD at 12:08:56 UTC-07:00",
        ),
        // The examples `SimpleDateFormat` documents.
        (
            "date:format-date('2001-07-04T12:08:56', \"EEE, MMM d, ''yy\")",
            "Wed, Jul 4, '01",
        ),
        (
            "date:format-date('2001-07-04T12:08:56', 'h:mm a')",
            "12:08 PM",
        ),
        (
            "date:format-date('2001-07-04T12:08:56', \"hh 'o''clock' a\")",
            "12 o'clock PM",
        ),
        (
            "date:format-date('2001-07-04T12:08:56.235', 'K:mm k S D F w EEEE MMMM')",
            "0:08 12 235 185 1 27 Wednesday July",
        ),
        ("date:format-date('2001-07-04', 'HH:mm')", "00:00"),
        ("date:format-date('nonsense', 'yyyy')", ""),
        (
            "date:parse-date('4 July 2001', 'd MMMM yyyy')",
            "2001-07-04",
        ),
        (
            "date:parse-date('20010704120856', 'yyyyMMddHHmmss')",
            "2001-07-04T12:08:56",
        ),
        ("date:parse-date('1:05 PM', 'h:mm a')", "13:05:00"),
        ("date:parse-date('12:05 AM', 'h:mm a')", "00:05:00"),
        ("date:parse-date('07/2001', 'MM/yyyy')", "2001-07"),
        ("date:parse-date('Jul 4', 'MMM d')", "--07-04"),
        ("date:parse-date('2001-02-30', 'yyyy-MM-dd')", ""),
        ("date:parse-date('2001', 'yyyy-MM-dd')", ""),
        // A zone has two digits for the hours and two for the minutes, a fraction three.
        ("date:parse-date('2001-01-01 -+5:+3', 'yyyy-MM-dd z')", ""),
        ("date:parse-date('2001-01-01 +05:75', 'yyyy-MM-dd z')", ""),
        (
            "date:parse-date('2001-01-01 10:00:00.1000', 'yyyy-MM-dd HH:mm:ss.S')",
            "",
        ),
        // A pattern may be longer than the width of a Rust format string can be.
        (
            "string-length(date:format-date('2001-01-01', str:padding(70000, 'y')))",
            "70000",
        ),
        (
            "substring(date:format-date('2001-01-01', str:padding(70000, 'y')), 69995)",
            "002001",
        ),
        (
            "date:parse-date('2001-07-04 UTC+02:00', 'yyyy-MM-dd z')",
            "2001-07-04+02:00",
        ),
    ]);
}

#[test]
fn what_is_left_out_is_refused() {
    assert_eq!(
        run(r#"<xsl:value-of select="function-available('dyn:evaluate')"/>"#).expect("runs"),
        "false"
    );
    // XSLT 3.0 §3.9.1: XTDE1425 for a function without an implementation.
    let error = value("dyn:evaluate('1 + 1')").expect_err("not implemented");
    assert_eq!(error.code(), Some("XTDE1425"));
    assert!(error.message().contains("evaluate"), "{error}");
    // XSLT 3.0 §24.2.3: XTDE1450 for an instruction without one. Nothing is written.
    let error = run(
        r#"<exsl:document href="out.xml" xsl:extension-element-prefixes="exsl"><a/></exsl:document>"#,
    );
    assert!(error.is_err());
    // Nothing is there unless the host asks for it.
    let plain = Stylesheet::compile_str(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:math="http://exslt.org/math"><xsl:output method="text"/><xsl:template match="/"><xsl:value-of select="function-available('math:max')"/></xsl:template></xsl:stylesheet>"#,
    )
    .expect("compiles");
    let source = Tree::parse_str("<a/>").expect("well-formed");
    assert_eq!(
        plain.transform_to_string(&source.root()).expect("runs"),
        "false"
    );
}
