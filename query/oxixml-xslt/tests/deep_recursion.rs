//! Stylesheets that recurse, on a thread with the 2 MiB of stack that `std::thread::spawn` gives
//! it and with default parameters.

use oxixml_infoset::Tree;
use oxixml_xslt::{Parameters, Stylesheet, XsltResult};

const STACK: usize = 2 * 1024 * 1024;

/// Transforms `source` with a stylesheet holding `body`, on a thread of [`STACK`].
fn transformed(body: &str, source: &str, parameters: Parameters) -> XsltResult<String> {
    let stylesheet = format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    );
    let source = source.to_owned();
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let compiled = Stylesheet::compile_str(&stylesheet)?;
            let tree = Tree::parse_str(&source).expect("the source parses");
            Ok(compiled
                .transform_with(&tree.root(), &parameters)?
                .as_str()
                .to_owned())
        })
        .expect("the thread starts")
        .join()
        .expect("the thread finishes")
}

/// Calls `t` with `n` = `count` from the initial template rule.
fn calling(count: usize, template: &str) -> String {
    format!(
        r#"<xsl:template match="/">
             <out><xsl:call-template name="t">
               <xsl:with-param name="n" select="{count}"/>
             </xsl:call-template></out>
           </xsl:template>
           <xsl:template name="t">{template}</xsl:template>"#
    )
}

/// A running total, the way XSLT 1.0 has to write one: 20000 times 3 is 60000.
#[test]
fn a_template_that_ends_in_calling_itself_does_not_use_the_stack_up() {
    let body = calling(
        20_000,
        r#"<xsl:param name="n"/>
           <xsl:param name="total" select="0"/>
           <xsl:choose>
             <xsl:when test="$n = 0"><xsl:value-of select="$total"/></xsl:when>
             <xsl:otherwise>
               <xsl:variable name="next" select="$n - 1"/>
               <xsl:call-template name="t">
                 <xsl:with-param name="n" select="$next"/>
                 <xsl:with-param name="total" select="$total + 3"/>
               </xsl:call-template>
             </xsl:otherwise>
           </xsl:choose>"#,
    );
    let out = transformed(&body, "<r/>", Parameters::new()).expect("the recursion ends");
    assert_eq!(out, "<out>60000</out>");
}

/// What a template writes before the call stays before what the call writes, and the focus, the
/// tunnel parameters and the current template rule are those of the caller.
#[test]
fn the_last_call_is_made_as_any_other() {
    let body = r#"
        <xsl:template match="/">
          <out><xsl:apply-templates select="r/i"/></out>
        </xsl:template>
        <xsl:template match="i">
          <xsl:text>[</xsl:text>
          <xsl:call-template name="t"/>
        </xsl:template>
        <xsl:template name="t">
          <xsl:param name="n" select="2"/>
          <xsl:value-of select="concat(@id, position(), '/', last(), ' ')"/>
          <xsl:if test="$n &gt; 0">
            <xsl:call-template name="t">
              <xsl:with-param name="n" select="$n - 1"/>
            </xsl:call-template>
          </xsl:if>
        </xsl:template>"#;
    let out = transformed(body, r#"<r><i id="a"/><i id="b"/></r>"#, Parameters::new());
    assert_eq!(
        out.expect("the transformation runs"),
        "<out>[a1/2 a1/2 a1/2 [b2/2 b2/2 b2/2 </out>"
    );
}

/// The other way to go through a list: each item applies templates to the next.
#[test]
fn a_rule_that_ends_in_applying_templates_does_not_use_the_stack_up() {
    let body = r#"
        <xsl:template match="/"><out><xsl:apply-templates select="r/i[1]"/></out></xsl:template>
        <xsl:template match="i">
          <xsl:param name="total" select="0"/>
          <xsl:if test="not(following-sibling::i)"><xsl:value-of select="$total + ."/></xsl:if>
          <xsl:apply-templates select="following-sibling::i[1]">
            <xsl:with-param name="total" select="$total + ."/>
          </xsl:apply-templates>
        </xsl:template>"#;
    let source = format!("<r>{}</r>", "<i>3</i>".repeat(2_000));
    let out = transformed(body, &source, Parameters::new()).expect("the recursion ends");
    assert_eq!(out, "<out>6000</out>");
}

/// A call with something behind it has to come back, and takes stack. How much there is of it is
/// the thread's affair; that it goes as deep as this in a build without optimization is ours.
#[test]
fn calls_that_have_to_come_back_go_forty_deep() {
    let body = calling(
        40,
        r#"<xsl:param name="n"/>
           <xsl:if test="$n &gt; 0">
             <xsl:call-template name="t">
               <xsl:with-param name="n" select="$n - 1"/>
             </xsl:call-template>
             <xsl:text>x</xsl:text>
           </xsl:if>"#,
    );
    let out = transformed(&body, "<r/>", Parameters::new()).expect("forty levels fit");
    assert_eq!(out, format!("<out>{}</out>", "x".repeat(40)));
}

/// A call that never ends is still an error, at the limit the caller gives as at the default.
#[test]
fn a_template_that_calls_itself_for_ever_is_stopped() {
    let body = calling(1, r#"<xsl:call-template name="t"/>"#);
    let limited = Parameters::new().with_recursion_limit(5_000);
    let error = transformed(&body, "<r/>", limited).expect_err("it never ends");
    assert_eq!(error.code(), Some("XTDE0640"));
    // The call is where the error is.
    let location = error.location().expect("the error has a location");
    assert_eq!(location.line(), Some(8));
    let error = transformed(&body, "<r/>", Parameters::new()).expect_err("it never ends");
    assert_eq!(error.code(), Some("XTDE0640"));
}

/// An error in a template that was called last is where it is written, and one that is about the
/// call itself is where the call is.
#[test]
fn errors_behind_a_last_call_are_located() {
    let body = r#"<xsl:template match="/">
<xsl:call-template name="a"/>
</xsl:template>
<xsl:template name="a">
<xsl:call-template name="b"/>
</xsl:template>
<xsl:template name="b">
<xsl:value-of select="document('a', 1)"/>
</xsl:template>"#;
    let error = transformed(body, "<r/>", Parameters::new()).expect_err("`1` is not a node-set");
    let location = error.location().expect("the error has a location");
    assert_eq!(location.line(), Some(10));
}

/// A stylesheet is compiled in a few functions for each level it nests, whose frames count.
#[test]
fn a_stylesheet_that_nests_deeply_compiles_on_a_small_stack() {
    // Without optimization a level took 90 KiB.
    let levels = 58;
    let nested =
        |open: &str, close: &str| format!("{}x{}", open.repeat(levels), close.repeat(levels));
    let bodies = [
        nested("<x>", "</x>"),
        nested("<xsl:if test='true()'>", "</xsl:if>"),
        nested("<xsl:element name='x'>", "</xsl:element>"),
        nested("<xsl:for-each select='.'>", "</xsl:for-each>"),
    ];
    let compiled = std::thread::Builder::new()
        .stack_size(4 * 1024 * 1024)
        .spawn(move || {
            bodies.map(|body| {
                let source = Tree::parse_str("<in/>").expect("well-formed");
                Stylesheet::compile_str(&format!(
                    "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'>{body}</xsl:template></xsl:stylesheet>"
                ))
                .expect("compiles")
                .transform_to_string(&source.root())
                .expect("runs")
            })
        })
        .expect("a thread")
        .join()
        .expect("no panic");
    let elements = format!("{}x{}", "<x>".repeat(levels), "</x>".repeat(levels));
    assert_eq!(compiled, [&*elements, "x", &*elements, "x"]);
}
