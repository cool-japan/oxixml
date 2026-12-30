//! When a result is indented, and where the line breaks go.
//!
//! The first half is about the default of `indent`, which follows from the output method
//! ([XSLT 3.0 §26](https://www.w3.org/TR/xslt-30/#serialization)); the second about the white space
//! that the `html` and `xhtml` methods may add
//! ([Serialization 3.1 §7.4.3 and §6.1.4](https://www.w3.org/TR/xslt-xquery-serialization-31/#HTML_INDENT)),
//! which must not change what a browser shows.

use oxixml_infoset::Tree;
use oxixml_xslt::{
    MemoryResolver, OutputMethod, OutputProperties, Parameters, StaticOptions, Stylesheet,
    Transformation, XsltError, serialize,
};
use std::sync::Arc;

/// A stylesheet of `version` with `body` as its declarations.
fn stylesheet(version: &str, body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="{version}" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
             xmlns:xs="http://www.w3.org/2001/XMLSchema"
             xmlns:f="urn:f" exclude-result-prefixes="xs f">
             {body}
           </xsl:stylesheet>"#
    )
}

/// Transforms `source` with `xsl`, which can import `modules`.
fn transform(
    xsl: &str,
    modules: &[(&str, &str)],
    source: &str,
) -> Result<Transformation, XsltError> {
    let mut resolver = MemoryResolver::new();
    for (uri, text) in modules {
        resolver = resolver.with_document(*uri, text);
    }
    let options = StaticOptions::new()
        .with_base_uri("http://example.com/main.xsl")
        .with_resolver(Arc::new(resolver));
    let source = Tree::parse_str(source).expect("the source parses");
    Stylesheet::compile_str_with(xsl, options)?.transform(&source.root())
}

/// What `xsl` makes of `source`, with `modules` to import.
fn transformed(xsl: &str, modules: &[(&str, &str)], source: &str) -> Transformation {
    transform(xsl, modules, source).unwrap_or_else(|error| panic!("{error}: {xsl}"))
}

/// The text of the principal result of a stylesheet with `body` as its declarations.
fn text(body: &str) -> String {
    transformed(&stylesheet("3.0", body), &[], "<in/>").into_string()
}

/// `content`, written with the attributes `output` of an `xsl:output`.
///
/// It is copied from the source, so that the white space in it reaches the result.
fn written(output: &str, content: &str) -> String {
    let xsl = stylesheet(
        "3.0",
        &format!(
            r#"<xsl:output omit-xml-declaration="yes" {output}/>
               <xsl:template match="/"><xsl:copy-of select="in/node()" copy-namespaces="no"/></xsl:template>"#
        ),
    );
    transformed(&xsl, &[], &format!("<in>{content}</in>")).into_string()
}

/// Compares what `output` makes of each content with what is expected.
fn check(output: &str, cases: &[(&str, &str)]) {
    for (content, expected) in cases {
        assert_eq!(written(output, content), *expected, "{output}: {content}");
    }
}

/// A template that makes an HTML list, and the list as it is written with and without indentation.
const LIST: &str = r#"<xsl:template match="/"><ul><li>one</li><li>two</li></ul></xsl:template>"#;
const INDENTED: &str = "<ul>\n   <li>one</li>\n   <li>two</li>\n</ul>\n";
const PLAIN: &str = "<ul><li>one</li><li>two</li></ul>";

// === The default of `indent` ==================================================================

/// Issue 9: the default of `indent` "is yes in the case of the html and xhtml output methods" in
/// XSLT 2.0 §20 and 3.0 §26, and in XSLT 1.0 §16.2 for `html`.
#[test]
fn html_and_xhtml_are_indented_when_the_stylesheet_does_not_say() {
    for version in ["1.0", "2.0", "3.0"] {
        for method in ["html", "xhtml"] {
            let xsl = stylesheet(
                version,
                &format!(r#"<xsl:output method="{method}" omit-xml-declaration="yes"/>{LIST}"#),
            );
            let result = transformed(&xsl, &[], "<in/>");
            assert_eq!(result.as_str(), INDENTED, "{method}, version {version}");
            assert!(result.output_properties().indent, "{method}");
        }
    }
}

/// A whole page, as in issue 9: the `meta` that the method adds is on a line of its own as well.
#[test]
fn a_page_is_laid_out_without_being_asked_to() {
    let page = r#"<xsl:template match="/">
        <html>
          <head><title>List</title></head>
          <body><ul><li>one</li><li>two</li></ul></body>
        </html>
      </xsl:template>"#;
    assert_eq!(
        text(&format!(r#"<xsl:output method="html"/>{page}"#)),
        concat!(
            "<html>\n",
            "   <head>\n",
            "      <meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\">\n",
            "      <title>List</title>\n",
            "   </head>\n",
            "   <body>\n",
            "      <ul>\n",
            "         <li>one</li>\n",
            "         <li>two</li>\n",
            "      </ul>\n",
            "   </body>\n",
            "</html>\n",
        )
    );
    assert_eq!(
        text(&format!(r#"<xsl:output method="html" indent="no"/>{page}"#)),
        concat!(
            "<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\">",
            "<title>List</title></head><body><ul><li>one</li><li>two</li></ul></body></html>",
        )
    );
}

#[test]
fn an_indent_that_is_stated_holds() {
    for (output, expected) in [
        (r#"method="html" indent="no""#, PLAIN),
        (r#"method="xhtml" indent="no""#, PLAIN),
        (r#"method="html" indent="false""#, PLAIN),
        (r#"method="html" indent=" 0 ""#, PLAIN),
        (r#"method="html" indent="yes""#, INDENTED),
        (r#"method="xml" indent="yes""#, INDENTED),
    ] {
        let declaration = format!(r#"<xsl:output omit-xml-declaration="yes" {output}/>{LIST}"#);
        let result = transformed(&stylesheet("3.0", &declaration), &[], "<in/>");
        assert_eq!(result.as_str(), expected, "{output}");
        assert_eq!(
            result.output_properties().indent,
            expected == INDENTED,
            "{output}"
        );
    }
}

#[test]
fn the_other_methods_are_not_indented_unless_they_are_asked_to() {
    let declared = |output: &str, body: &str| {
        text(&format!(
            r#"<xsl:output omit-xml-declaration="yes" {output}/>
               <xsl:template match="/">{body}</xsl:template>"#
        ))
    };
    let list = "<ul><li>one</li><li>two</li></ul>";
    assert_eq!(declared("", list), PLAIN);
    assert_eq!(declared(r#"method="xml""#, list), PLAIN);
    assert_eq!(declared(r#"method="text""#, list), "onetwo");
    assert_eq!(declared(r#"method="adaptive""#, list), PLAIN);
    assert_eq!(
        declared(
            r#"method="json""#,
            r#"<xsl:sequence select="map{'a': [1, map{'b': 2}]}"/>"#
        ),
        r#"{"a":[1,{"b":2}]}"#
    );
}

/// With `build-tree="no"` another serializer writes the result, that of `fn:serialize`, whose line
/// breaks do not heed inline elements. It adds none unless the stylesheet asks for them.
#[test]
fn a_result_that_is_not_made_into_a_tree_is_written_as_it_is() {
    let paragraph = "<p><b>a</b><i>b</i></p>";
    let result = transformed(
        &stylesheet(
            "3.0",
            &format!(
                r#"<xsl:output method="html" build-tree="no"/>
                   <xsl:template match="/">{paragraph}</xsl:template>"#
            ),
        ),
        &[],
        "<in/>",
    );
    assert_eq!(result.as_str(), paragraph);
    assert!(!result.output_properties().indent);
}

/// XSLT 3.0 §26: without a `method` the result decides on it, and with it on `indent`.
#[test]
fn indentation_follows_the_method_that_the_result_selects() {
    let page = |start: &str, end: &str| {
        format!("<xsl:template match='/'>{start}<body><p>a</p><p>b</p></body>{end}</xsl:template>")
    };
    let laid_out = "<body>\n      <p>a</p>\n      <p>b</p>\n   </body>\n";
    let as_it_is = "<body><p>a</p><p>b</p></body>";
    for version in ["2.0", "3.0"] {
        for (start, end, indented) in [
            ("<html>", "</html>", true),
            ("<HTML>", "</HTML>", true),
            (
                "<html xmlns='http://www.w3.org/1999/xhtml'>",
                "</html>",
                true,
            ),
            ("<doc>", "</doc>", false),
            ("<html xmlns='urn:other'>", "</html>", false),
            // In the XHTML namespace the name has to be in lower case.
            (
                "<HTML xmlns='http://www.w3.org/1999/xhtml'>",
                "</HTML>",
                false,
            ),
        ] {
            let page = page(start, end);
            let result = transformed(&stylesheet(version, &page), &[], "<in/>");
            let expected = if indented { laid_out } else { as_it_is };
            assert!(result.as_str().contains(expected), "{}", result.as_str());
            assert_eq!(result.output_properties().indent, indented, "{start}");

            // It stays off, or on, where the stylesheet says so.
            for (value, expected) in [("no", as_it_is), ("yes", laid_out)] {
                let stated = format!("<xsl:output indent='{value}'/>{page}");
                let result = transformed(&stylesheet(version, &stated), &[], "<in/>");
                assert!(result.as_str().contains(expected), "{}", result.as_str());
                assert_eq!(result.output_properties().indent, value == "yes");
            }
        }
    }
}

/// XSLT 3.0 §26: "if the effective version of the outermost element of the principal stylesheet
/// module in the top-level package has the value 1.0, and if the result tree is generated
/// implicitly (rather than by an explicit `xsl:result-document` instruction), then the default
/// output method in this situation is `xml`". XSLT 1.0 has no `xhtml` method.
#[test]
fn a_stylesheet_of_version_1_0_writes_an_xhtml_page_as_xml() {
    let page = "<html xmlns='http://www.w3.org/1999/xhtml'><body><br/><p/></body></html>";
    let implicit = format!("<xsl:template match='/'>{page}</xsl:template>");
    let result = transformed(&stylesheet("1.0", &implicit), &[], "<in/>");
    assert_eq!(
        result.as_str(),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <html xmlns=\"http://www.w3.org/1999/xhtml\"><body><br/><p/></body></html>"
    );
    assert_eq!(result.output_properties().method, OutputMethod::Xml);
    assert!(!result.output_properties().indent);
    // The properties write the same text again.
    assert_eq!(
        serialize(result.tree(), result.output_properties()),
        result.as_str()
    );

    let xhtml = "<br /><p></p>";
    let explicit = format!(
        "<xsl:template match='/'><xsl:result-document>{page}</xsl:result-document></xsl:template>"
    );
    for (version, body) in [("1.0", &explicit), ("2.0", &implicit), ("3.0", &implicit)] {
        let result = transformed(&stylesheet(version, body), &[], "<in/>");
        let squeezed = result.as_str().replace(['\n', ' '], "");
        assert!(
            squeezed.contains(&xhtml.replace(' ', "")),
            "version {version}: {}",
            result.as_str()
        );
    }
    // The version is that of the principal module, whatever a simplified stylesheet says that it
    // includes.
    for (principal, included, indented) in [("1.0", "3.0", false), ("3.0", "1.0", true)] {
        let page = format!(
            "<html xsl:version='{included}' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' \
             xmlns='http://www.w3.org/1999/xhtml'><body/></html>"
        );
        for declaration in ["include", "import"] {
            let result = transformed(
                &stylesheet(principal, &format!("<xsl:{declaration} href='page.xsl'/>")),
                &[("http://example.com/page.xsl", &page)],
                "<in/>",
            );
            assert_eq!(
                result.output_properties().indent,
                indented,
                "{declaration} of {included} in {principal}: {}",
                result.as_str()
            );
        }
    }
    // An `html` element in no namespace selects `html` in every version.
    let html = "<xsl:template match='/'><html><body><br/><p/></body></html></xsl:template>";
    let result = transformed(&stylesheet("1.0", html), &[], "<in/>");
    assert!(
        result.as_str().contains("<br><p></p>"),
        "{}",
        result.as_str()
    );
}

/// Several declarations make one output definition, and a default takes no part in that: one that
/// states `indent` decides on it, wherever `method` is stated (XSLT 3.0 §26).
#[test]
fn a_default_does_not_beat_a_declaration_that_states_indent() {
    let method = r#"<xsl:output method="html"/>"#;
    let no = r#"<xsl:output indent="no"/>"#;
    let yes = r#"<xsl:output indent="yes"/>"#;
    let xml = r#"<xsl:output method="xml"/>"#;
    let module = |declarations: &str| stylesheet("3.0", declarations);
    let import = r#"<xsl:import href="imported.xsl"/>"#;
    for (imported, own, expected) in [
        // In one module, in either order.
        ("", format!("{method}{no}"), PLAIN),
        ("", format!("{no}{method}"), PLAIN),
        ("", format!("{method}{method}"), INDENTED),
        // The importing module takes precedence only in what it states.
        (no, method.to_owned(), PLAIN),
        (method, no.to_owned(), PLAIN),
        (method, String::new(), INDENTED),
        (no, format!("{method}{yes}"), INDENTED),
        (yes, format!("{method}{no}"), PLAIN),
        // The method that counts is the one of the merged definition.
        (method, xml.to_owned(), PLAIN),
        (xml, method.to_owned(), INDENTED),
    ] {
        for name in ["", r#"name="n""#] {
            let declare = |declarations: &str| {
                declarations.replace("<xsl:output", &format!("<xsl:output {name}"))
            };
            let rule = if name.is_empty() {
                format!(r#"<xsl:output omit-xml-declaration="yes"/>{LIST}"#)
            } else {
                r#"<xsl:output name="n" omit-xml-declaration="yes"/>
                   <xsl:template match="/"><xsl:result-document format="n">
                     <ul><li>one</li><li>two</li></ul>
                   </xsl:result-document></xsl:template>"#
                    .to_owned()
            };
            let xsl = module(&format!("{import}{}{rule}", declare(&own)));
            let imported = module(&declare(imported));
            let result = transformed(
                &xsl,
                &[("http://example.com/imported.xsl", &imported)],
                "<in/>",
            );
            assert_eq!(result.as_str(), expected, "{imported} imported by {xsl}");
        }
    }
}

/// XSLT 3.0 §25.1: what an `xsl:result-document` states is applied over an output definition, and
/// the default of `indent` is that of the method which comes out.
#[test]
fn a_result_document_is_indented_as_its_own_method_has_it() {
    let declarations = r#"
        <xsl:output name="page" method="html" omit-xml-declaration="yes"/>
        <xsl:output name="narrow" method="html" indent="no"/>
        <xsl:output name="data" method="xml" omit-xml-declaration="yes"/>
        <xsl:param name="html" select="'html'"/>
        <xsl:param name="page" select="'page'"/>
        <xsl:param name="narrow" select="'narrow'"/>
        <xsl:param name="no" select="'no'"/>"#;
    for (unnamed, attributes, expected) in [
        ("xml", r#"method="html""#, INDENTED),
        ("xml", r#"method="xhtml""#, INDENTED),
        ("html", r#"method="xml""#, PLAIN),
        ("html", "", INDENTED),
        ("xml", "", PLAIN),
        ("xml", r#"method="html" indent="no""#, PLAIN),
        ("html", r#"indent="no""#, PLAIN),
        // With a named definition.
        ("xml", r#"format="page""#, INDENTED),
        ("xml", r#"format="narrow""#, PLAIN),
        ("xml", r#"format="narrow" indent="yes""#, INDENTED),
        ("html", r#"format="data""#, PLAIN),
        ("html", r#"format="data" method="html""#, INDENTED),
        ("html", r#"format="page" method="xml""#, PLAIN),
        // With what is known when the instruction runs.
        ("xml", r#"method="{$html}""#, INDENTED),
        ("html", r#"method="{lower-case('XML')}""#, PLAIN),
        ("xml", r#"method="{$html}" indent="{$no}""#, PLAIN),
        ("xml", r#"format="{$page}""#, INDENTED),
        ("xml", r#"format="{$narrow}""#, PLAIN),
        ("xml", r#"format="{$narrow}" indent="yes""#, INDENTED),
        ("html", r#"format="{$page}" method="xml""#, PLAIN),
    ] {
        for href in ["", r#"href="out""#] {
            let xsl = stylesheet(
                "3.0",
                &format!(
                    r#"{declarations}<xsl:output method="{unnamed}" omit-xml-declaration="yes"/>
                       <xsl:template match="/"><xsl:result-document {href} {attributes}>
                         <ul><li>one</li><li>two</li></ul>
                       </xsl:result-document></xsl:template>"#
                ),
            );
            let result = transformed(&xsl, &[], "<in/>");
            let written = match result.secondary_results() {
                [] => result.as_str(),
                [(_, text)] => text.as_str(),
                more => panic!("{more:?}"),
            };
            assert_eq!(written, expected, "{unnamed} and {href} {attributes}");
        }
    }
}

/// The document element of a result document selects its method, and the indentation with it.
#[test]
fn a_result_document_without_a_method_follows_its_own_root() {
    let result = transformed(
        &stylesheet(
            "3.0",
            r#"<xsl:template match="/">
                 <xsl:result-document href="page"><html><p>a</p><p>b</p></html></xsl:result-document>
                 <xsl:result-document href="data"><doc><p>a</p><p>b</p></doc></xsl:result-document>
                 <xsl:result-document href="narrow" indent="no">
                   <html><p>a</p><p>b</p></html>
                 </xsl:result-document>
               </xsl:template>"#,
        ),
        &[],
        "<in/>",
    );
    let texts: Vec<&str> = result
        .secondary_results()
        .iter()
        .map(|(_, text)| text.as_str())
        .collect();
    assert_eq!(
        texts,
        [
            "<html>\n   <p>a</p>\n   <p>b</p>\n</html>\n",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><doc><p>a</p><p>b</p></doc>",
            "<html><p>a</p><p>b</p></html>",
        ]
    );
}

/// The result of a function that starts the transformation goes through the same serializer.
#[test]
fn the_result_of_an_initial_function_has_the_same_default() {
    let compiled = Stylesheet::compile_str(&stylesheet(
        "3.0",
        r#"<xsl:output method="html"/>
           <xsl:function name="f:list"><ul><li>one</li><li>two</li></ul></xsl:function>"#,
    ))
    .expect("it compiles");
    let result = compiled
        .transform_optional(
            None,
            &Parameters::new().with_initial_function("{urn:f}list"),
        )
        .expect("it runs");
    assert_eq!(result.as_str(), INDENTED);
}

/// A caller of the library sees the indentation that was used, and can use it again.
#[test]
fn the_output_properties_say_whether_the_result_was_indented() {
    let xsl = stylesheet("3.0", &format!(r#"<xsl:output method="html"/>{LIST}"#));
    let compiled = Stylesheet::compile_str(&xsl).expect("it compiles");
    assert!(compiled.output_properties().indent);
    let result = transformed(&xsl, &[], "<in/>");
    assert_eq!(
        serialize(result.tree(), result.output_properties()),
        INDENTED
    );

    // Without a method, only the result knows.
    let page = "<xsl:template match='/'><html><p>a</p></html></xsl:template>";
    let compiled = Stylesheet::compile_str(&stylesheet("3.0", page)).expect("it compiles");
    assert!(!compiled.output_properties().indent);
    let result = transformed(&stylesheet("3.0", page), &[], "<in/>");
    assert!(result.output_properties().indent);
    assert_eq!(
        serialize(result.tree(), result.output_properties()),
        "<html>\n   <p>a</p>\n</html>\n"
    );

    // Properties that a program makes are what it says they are.
    let own = OutputProperties {
        method: OutputMethod::Html,
        method_specified: true,
        ..OutputProperties::default()
    };
    assert_eq!(serialize(result.tree(), &own), "<html><p>a</p></html>");
}

/// F&O 3.1 §14.7.3: `fn:serialize` has a default of its own, "no", whatever the method.
#[test]
fn fn_serialize_keeps_its_own_default() {
    let call = |options: &str| {
        text(&format!(
            r#"<xsl:output method="text"/>
               <xsl:variable name="list"><ul><li>one</li><li>two</li></ul></xsl:variable>
               <xsl:template match="/">
                 <xsl:value-of select="serialize($list, map{{{options}}})"/>
               </xsl:template>"#
        ))
    };
    assert_eq!(call("'method': 'html'"), PLAIN);
    assert_eq!(
        call("'method': 'xhtml', 'omit-xml-declaration': true()"),
        PLAIN
    );
}

// === `fn:transform` ===========================================================================

/// What a stylesheet that hands `inner` to `fn:transform`, with `options`, `select`s from what that
/// returns.
fn nested(inner: &str, options: &str, select: &str) -> Result<String, XsltError> {
    let xsl = stylesheet(
        "3.0",
        &format!(
            r#"<xsl:output method="text"/>
               <xsl:template match="/">
                 <xsl:variable name="result" select="transform(map{{
                   'stylesheet-location': 'inner.xsl', 'source-node': /,
                   'base-output-uri': 'http://example.com/', {options}}})"/>
                 <xsl:value-of select="{select}"/>
               </xsl:template>"#
        ),
    );
    let inner = stylesheet("3.0", inner);
    let result = transform(&xsl, &[("http://example.com/inner.xsl", &inner)], "<in/>")?;
    Ok(result.into_string())
}

#[test]
fn fn_transform_serializes_with_the_same_default() -> Result<(), XsltError> {
    let inner = |attributes: &str| {
        format!(
            r#"<xsl:output method="html" {attributes}/>
               <xsl:template match="/"><ul><li>one</li><li>two</li></ul>
                 <xsl:result-document href="list"><ul><li>one</li><li>two</li></ul></xsl:result-document>
               </xsl:template>"#
        )
    };
    let serialized = "'delivery-format': 'serialized'";
    for select in ["$result?output", "$result('http://example.com/list')"] {
        assert_eq!(nested(&inner(""), serialized, select)?, INDENTED);
        assert_eq!(nested(&inner(r#"indent="no""#), serialized, select)?, PLAIN);
    }
    Ok(())
}

/// F&O 3.1 §16.3.2: what `serialization-params` state goes over the unnamed `xsl:output`
/// declaration, and an empty value stands for the default.
#[test]
fn an_indent_that_the_caller_of_fn_transform_states_holds() -> Result<(), XsltError> {
    let list = "<ul><li>one</li><li>two</li></ul>";
    let implicit = format!(r#"<xsl:template match="/">{list}</xsl:template>"#);
    let explicit = |indent: &str| {
        format!(
            r#"<xsl:template match="/">
                 <xsl:result-document {indent}>{list}</xsl:result-document>
               </xsl:template>"#
        )
    };
    let written = |output: &str, template: &str, indent: &str| {
        nested(
            &format!(r#"<xsl:output omit-xml-declaration="yes" {output}/>{template}"#),
            &format!(
                "'delivery-format': 'serialized', 'serialization-params': map{{'indent': {indent}}}"
            ),
            "$result?output",
        )
    };
    for (output, indent, expected) in [
        (r#"method="html""#, "false()", PLAIN),
        (r#"method="html""#, "true()", INDENTED),
        (r#"method="html""#, "()", INDENTED),
        (r#"method="html" indent="yes""#, "false()", PLAIN),
        (r#"method="html" indent="no""#, "true()", INDENTED),
        (r#"method="html" indent="no""#, "()", INDENTED),
        (r#"method="html""#, "xs:untypedAtomic('false')", PLAIN),
        (r#"method="xml""#, "true()", INDENTED),
        (r#"method="xml" indent="yes""#, "()", PLAIN),
    ] {
        assert_eq!(
            written(output, &implicit, indent)?,
            expected,
            "{output} and {indent}"
        );
    }
    // An `xsl:result-document` that writes the principal result has the last word.
    let html = r#"method="html""#;
    assert_eq!(written(html, &explicit(""), "false()")?, PLAIN);
    assert_eq!(
        written(html, &explicit(r#"indent="yes""#), "false()")?,
        INDENTED
    );
    // As for `fn:serialize`, a string is no boolean.
    let error = written(html, &implicit, "'no'").expect_err("it is a type error");
    assert_eq!(error.code(), Some("XPTY0004"));
    Ok(())
}

/// A secondary result that is delivered as a document is the tree the instruction built. It was
/// read back from the text, with the white space and the `meta` that serialization adds to it, and
/// was `FOXT0003` where the text was no XML.
#[test]
fn fn_transform_delivers_secondary_results_as_they_were_built() -> Result<(), XsltError> {
    let inner = r#"<xsl:output method="html"/>
        <xsl:template match="/">
          <xsl:result-document href="page">
            <html><head><title>t</title></head><body><p>a<br/>b</p><p>c</p></body></html>
          </xsl:result-document>
        </xsl:template>"#;
    let page = "$result('http://example.com/page')";
    for format in ["document", "raw"] {
        for (select, expected) in [
            (format!("count({page}//node())"), "11"),
            (
                format!("count({page}//text()[not(normalize-space())])"),
                "0",
            ),
            (
                format!("{page} instance of document-node(element(html))"),
                "true",
            ),
            (format!("exists({page}//meta)"), "false"),
            // XSLT 3.0 §25.1: the URI it is written to is the base URI of the tree.
            (format!("base-uri({page})"), "http://example.com/page"),
            (
                format!("base-uri({page}//title)"),
                "http://example.com/page",
            ),
        ] {
            let options = format!("'delivery-format': '{format}'");
            assert_eq!(
                nested(inner, &options, &select)?,
                expected,
                "{format}: {select}"
            );
        }
    }
    Ok(())
}

// === Where the line breaks go =================================================================

/// What stands on lines of its own, in a page with something of everything.
#[test]
fn a_page_is_laid_out_by_its_blocks() {
    let page = concat!(
        "<html><head><title>t</title><base href=\"b/\"/><link rel=\"stylesheet\" href=\"a.css\"/>",
        "<script src=\"a.js\"/><style>p { margin: 0 }</style><meta name=\"a\" content=\"b\"/></head>",
        "<body><!--top--><h1>Title</h1><!--menu--><nav><a href=\"#a\">A</a><a href=\"#b\">B</a></nav>",
        "<p>Some <b>bold</b> text</p>",
        "<ul><li>one</li><li><p>two</p><p>three</p></li><li>four<ul><li>five</li></ul></li></ul>",
        "<dl><dt>a</dt><dd>b</dd></dl>",
        "<table><caption>c</caption><colgroup><col/><col/></colgroup>",
        "<thead><tr><th>x</th></tr></thead><tbody><tr><td/></tr></tbody></table>",
        "<form><fieldset><legend>l</legend><label>Name</label><input name=\"n\"/></fieldset></form>",
        "<div><div><div>deep</div></div></div><hr/><script>run()</script></body></html>",
    );
    assert_eq!(
        written(r#"method="html" include-content-type="no""#, page),
        concat!(
            "<html>\n",
            "   <head>\n",
            "      <title>t</title>\n",
            "      <base href=\"b/\">\n",
            "      <link rel=\"stylesheet\" href=\"a.css\"><script src=\"a.js\"></script><style>p { margin: 0 }</style>\n",
            "      <meta name=\"a\" content=\"b\">\n",
            "   </head>\n",
            "   <body><!--top-->\n",
            "      <h1>Title</h1>\n",
            "      <!--menu-->\n",
            "      <nav><a href=\"#a\">A</a><a href=\"#b\">B</a></nav>\n",
            "      <p>Some <b>bold</b> text</p>\n",
            "      <ul>\n",
            "         <li>one</li>\n",
            "         <li>\n",
            "            <p>two</p>\n",
            "            <p>three</p>\n",
            "         </li>\n",
            "         <li>four<ul>\n",
            "               <li>five</li>\n",
            "            </ul></li>\n",
            "      </ul>\n",
            "      <dl>\n",
            "         <dt>a</dt>\n",
            "         <dd>b</dd>\n",
            "      </dl>\n",
            "      <table>\n",
            "         <caption>c</caption>\n",
            "         <colgroup>\n",
            "            <col>\n",
            "            <col>\n",
            "         </colgroup>\n",
            "         <thead>\n",
            "            <tr>\n",
            "               <th>x</th>\n",
            "            </tr>\n",
            "         </thead>\n",
            "         <tbody>\n",
            "            <tr>\n",
            "               <td></td>\n",
            "            </tr>\n",
            "         </tbody>\n",
            "      </table>\n",
            "      <form>\n",
            "         <fieldset>\n",
            "            <legend>l</legend><label>Name</label><input name=\"n\"></fieldset>\n",
            "      </form>\n",
            "      <div>\n",
            "         <div>\n",
            "            <div>deep</div>\n",
            "         </div>\n",
            "      </div>\n",
            "      <hr><script>run()</script></body>\n",
            "</html>\n",
        )
    );
}

/// "Whitespace MUST NOT be added or removed adjacent to an inline element": a browser would show a
/// space where there was none.
#[test]
fn nothing_is_added_next_to_an_inline_element() {
    for method in ["html", "xhtml"] {
        for content in [
            "<b>a</b><i>b</i>",
            "<a href=\"a\">a</a><a href=\"b\">b</a>",
            "<span><b>a</b><b>b</b></span>",
            "<button>a</button><label>b</label><object>c</object>",
            "<ins>a</ins><del>b</del>",
            "<ins><b>a</b></ins><del><b>b</b></del>",
            "<script>a</script><script>b</script>",
            "<ruby><rb>a</rb><rp>(</rp><rt>b</rt><rp>)</rp></ruby>",
            "<mark>a</mark><time>b</time><output>c</output><meter>d</meter>",
            "<noscript>a</noscript><template>b</template>",
            // What HTML does not know is treated like a `span`.
            "<unknown>a</unknown><unknown>b</unknown>",
            "<my-element>a</my-element><my-element>b</my-element>",
            // An element that shows nothing does not keep apart what is on its two sides.
            "<b>a</b><style>x</style><style>y</style><b>b</b>",
            "<b>a</b><dialog>x</dialog><dialog>y</dialog><b>b</b>",
            "<b>a</b><!--x--><!--y--><b>b</b>",
        ] {
            let paragraph = format!("<p>{content}</p>");
            assert_eq!(
                written(&format!(r#"method="{method}""#), &paragraph),
                format!("{paragraph}\n"),
                "{method}"
            );
        }
    }
    check(
        r#"method="html""#,
        &[
            ("<p><br/><br/></p>", "<p><br><br></p>\n"),
            (
                "<p><img src=\"a\"/><img src=\"b\"/><input name=\"c\"/></p>",
                "<p><img src=\"a\"><img src=\"b\"><input name=\"c\"></p>\n",
            ),
            (
                "<p><picture><source srcset=\"a\"/><source srcset=\"b\"/><img src=\"c\"/></picture></p>",
                "<p><picture><source srcset=\"a\"><source srcset=\"b\"><img src=\"c\"></picture></p>\n",
            ),
            (
                "<p><b>a</b><meta itemprop=\"b\" content=\"c\"/><link itemprop=\"d\" href=\"e\"/><b>f</b></p>",
                "<p><b>a</b><meta itemprop=\"b\" content=\"c\"><link itemprop=\"d\" href=\"e\"><b>f</b></p>\n",
            ),
            (
                "<p><b>a</b><?x y?><b>b</b></p>",
                "<p><b>a</b><?x y><b>b</b></p>\n",
            ),
            // The names are compared without regard to case.
            ("<P><B>a</B><I>b</I></P>", "<P><B>a</B><I>b</I></P>\n"),
            // The options are not part of the line that the list stands in.
            (
                "<p><b>a</b><select><option>b</option><option>c</option></select></p>",
                concat!(
                    "<p><b>a</b><select>\n",
                    "      <option>b</option>\n",
                    "      <option>c</option>\n",
                    "   </select></p>\n",
                ),
            ),
            // A block between inline elements touches them.
            (
                "<div><b>a</b><p>b</p><p>c</p><b>d</b><p>e</p></div>",
                "<div><b>a</b><p>b</p>\n   <p>c</p><b>d</b><p>e</p>\n</div>\n",
            ),
        ],
    );
}

/// White space that is there already stays next to inline elements and text, and makes room for the
/// layout elsewhere.
#[test]
fn white_space_of_the_result_is_kept_where_it_shows() {
    check(
        r#"method="html""#,
        &[
            (
                "<p> <b>a</b> <i>b</i>  </p>",
                "<p> <b>a</b> <i>b</i>  </p>\n",
            ),
            (
                "<p>\n<b>a</b>\n<i>b</i>\n</p>",
                "<p>\n<b>a</b>\n<i>b</i>\n</p>\n",
            ),
            (
                "<div> <p>a</p> <p>b</p> </div>",
                "<div>\n   <p>a</p>\n   <p>b</p>\n</div>\n",
            ),
            (
                "<div> <p>a</p> <b>b</b> <p>c</p> </div>",
                "<div>\n   <p>a</p> <b>b</b> <p>c</p>\n</div>\n",
            ),
            (
                "<div> <!--a--> <p>b</p> <!--c--> </div>",
                "<div>\n   <!--a-->\n   <p>b</p>\n   <!--c-->\n</div>\n",
            ),
            // White space that is the whole content.
            (
                "<table><tr><td> </td><td/></tr></table>",
                "<table>\n   <tr>\n      <td> </td>\n      <td></td>\n   </tr>\n</table>\n",
            ),
            ("<p> <!--a--> </p>", "<p> <!--a--> </p>\n"),
            // Text on either side of a block.
            (
                "<div>a<p>b</p> <p>c</p></div>",
                "<div>a<p>b</p> <p>c</p></div>\n",
            ),
            // A no-break space is no white space.
            (
                "<div><p>a</p>&#160;<p>b</p></div>",
                "<div><p>a</p>\u{a0}<p>b</p></div>\n",
            ),
        ],
    );
}

/// Outside of all elements the same holds: a result that is part of a line stays one.
#[test]
fn a_result_without_a_root_element_is_laid_out_like_any_content() {
    check(
        r#"method="html""#,
        &[
            ("<b>a</b><i>b</i>", "<b>a</b><i>b</i>"),
            ("<b>a</b> <i>b</i> ", "<b>a</b> <i>b</i> "),
            ("a<p>b</p>", "a<p>b</p>"),
            ("text", "text"),
            ("<p>a</p><p>b</p>", "<p>a</p>\n<p>b</p>\n"),
            ("<p>a</p><b>b</b>", "<p>a</p><b>b</b>"),
            ("<!--a--><p>b</p>", "<!--a-->\n<p>b</p>\n"),
            ("", ""),
        ],
    );
}

/// "Whitespace MUST NOT be added or removed inside a formatted element."
#[test]
fn preformatted_content_is_written_as_it_is() {
    check(
        r#"method="html""#,
        &[
            (
                "<div><pre>\n a\n  b</pre><pre>  </pre></div>",
                "<div>\n   <pre>\n a\n  b</pre>\n   <pre>  </pre>\n</div>\n",
            ),
            (
                "<pre><b>a</b><p>b</p> <div><p>c</p><p>d</p></div></pre>",
                "<pre><b>a</b><p>b</p> <div><p>c</p><p>d</p></div></pre>\n",
            ),
            (
                "<div><textarea>  </textarea></div>",
                "<div><textarea>  </textarea></div>\n",
            ),
            (
                "<script><p>a</p><p>b</p></script>",
                "<script><p>a</p><p>b</p></script>",
            ),
            (
                "<div><xmp><p>a</p><p>b</p></xmp></div>",
                "<div>\n   <xmp><p>a</p><p>b</p></xmp>\n</div>\n",
            ),
        ],
    );
    check(
        r#"method="xhtml""#,
        &[(
            "<div xmlns=\"http://www.w3.org/1999/xhtml\"><pre><p>a</p><p>b</p></pre></div>",
            "<div xmlns=\"http://www.w3.org/1999/xhtml\">\n   <pre><p>a</p><p>b</p></pre>\n</div>\n",
        )],
    );
}

/// `xml:space="preserve"` holds for everything below, until an element says `default`
/// (XML 1.0 §2.10), for the `xml` method as for the others (Serialization 3.1 §5.1.4).
#[test]
fn content_under_xml_space_preserve_is_written_as_it_is() {
    let content = concat!(
        "<div><div xml:space=\"preserve\"> <p>a</p><div><p>b</p><p>c</p></div>",
        "<div xml:space=\"default\"><p>d</p> <p>e</p></div></div><p>f</p></div>",
    );
    let expected = concat!(
        "<div>\n",
        "   <div xml:space=\"preserve\"> <p>a</p><div><p>b</p><p>c</p></div>",
        "<div xml:space=\"default\">\n",
        "         <p>d</p>\n",
        "         <p>e</p>\n",
        "      </div></div>\n",
        "   <p>f</p>\n",
        "</div>\n",
    );
    for output in [
        r#"method="html""#,
        r#"method="xhtml""#,
        r#"method="xml" indent="yes""#,
    ] {
        assert_eq!(written(output, content), expected, "{output}");
    }
}

/// `suppress-indentation` keeps the content of an element as it is, white space included, and the
/// names of HTML elements are compared without regard to case, in the XHTML namespace or in none.
#[test]
fn content_under_suppress_indentation_is_written_as_it_is() {
    let content = "<div><div class=\"a\"/><li> <p>a</p><div><p>b</p><p>c</p></div></li></div>";
    let kept = "<li> <p>a</p><div><p>b</p><p>c</p></div></li>";
    for (output, content) in [
        (r#"method="html" suppress-indentation="li""#, content),
        (r#"method="html" suppress-indentation="LI""#, content),
        (r#"method="xhtml" suppress-indentation="td Li""#, content),
        (
            r#"method="html" suppress-indentation="Q{http://www.w3.org/1999/xhtml}li""#,
            content,
        ),
        (
            r#"method="xml" indent="yes" suppress-indentation="li""#,
            content,
        ),
    ] {
        let text = written(output, content);
        assert!(text.contains(&format!("\n   {kept}\n</div>\n")), "{text}");
    }
    // The `xml` method compares names as they are.
    let text = written(
        r#"method="xml" indent="yes" suppress-indentation="LI""#,
        content,
    );
    assert!(text.contains("<li>\n      <p>a</p>\n"), "{text}");
}

/// Serialization 3.1 §7.1: an element that HTML does not know is written "in the same way as a
/// non-empty, inline element such as `span`". For one in another namespace the method "MUST apply
/// the same rules (for example, indentation rules) as when serializing a `div` element", although a
/// browser shows it within the line. What is within them is laid out by its own elements.
#[test]
fn elements_that_html_does_not_know_are_inline() {
    check(
        r#"method="html""#,
        &[
            (
                "<body><my-app><header>a</header><main>b</main></my-app><p>c</p></body>",
                concat!(
                    "<body><my-app>\n",
                    "      <header>a</header>\n",
                    "      <main>b</main>\n",
                    "   </my-app><p>c</p>\n",
                    "</body>\n",
                ),
            ),
            (
                "<body><x:a xmlns:x=\"urn:x\"><x:b>1</x:b><x:c/></x:a><p>c</p></body>",
                concat!(
                    "<body>\n",
                    "   <x:a>\n",
                    "      <x:b>1</x:b>\n",
                    "      <x:c></x:c>\n",
                    "   </x:a>\n",
                    "   <p>c</p>\n",
                    "</body>\n",
                ),
            ),
        ],
    );
}

/// HTML5 counts `svg` and `math` among the phrasing elements. Within them line breaks show nowhere
/// but in text, which has the `tspan` elements of SVG and the tokens of MathML in it.
#[test]
fn an_embedded_drawing_or_formula_is_part_of_its_line() {
    check(
        r#"method="html" html-version="5""#,
        &[
            (
                concat!(
                    "<p><b>a</b><svg xmlns=\"http://www.w3.org/2000/svg\"><title>t</title>",
                    "<g><rect/><text><tspan>x</tspan><tspan>y</tspan></text></g></svg><b>b</b></p>",
                ),
                concat!(
                    "<p><b>a</b><svg xmlns=\"http://www.w3.org/2000/svg\">\n",
                    "      <title>t</title>\n",
                    "      <g>\n",
                    "         <rect></rect>\n",
                    "         <text><tspan>x</tspan><tspan>y</tspan></text>\n",
                    "      </g>\n",
                    "   </svg><b>b</b></p>\n",
                ),
            ),
            (
                concat!(
                    "<p><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mi>a</mi><mo>+</mo>",
                    "<mi><mglyph/><mglyph/></mi></mrow></math><i>b</i></p>",
                ),
                concat!(
                    "<p><math xmlns=\"http://www.w3.org/1998/Math/MathML\">\n",
                    "      <mrow>\n",
                    "         <mi>a</mi>\n",
                    "         <mo>+</mo>\n",
                    "         <mi><mglyph></mglyph><mglyph></mglyph></mi>\n",
                    "      </mrow>\n",
                    "   </math><i>b</i></p>\n",
                ),
            ),
            // In no namespace, as HTML itself is written, they are elements like any other.
            (
                "<p><svg><g><path/><path/></g></svg><i>b</i></p>",
                "<p><svg><g><path></path><path></path></g></svg><i>b</i></p>\n",
            ),
        ],
    );
}

/// A character map turns white space into something else, which is then no white space to replace.
#[test]
fn white_space_that_a_character_map_replaces_is_kept() {
    let written = text(
        r##"<xsl:output method="html" use-character-maps="m"/>
           <xsl:character-map name="m">
             <xsl:output-character character=" " string="&amp;nbsp;"/>
           </xsl:character-map>
           <xsl:template match="/">
             <div><p>a</p><xsl:text> </xsl:text><p>b</p></div>
           </xsl:template>"##,
    );
    assert_eq!(written, "<div><p>a</p>&nbsp;<p>b</p></div>\n");
}

/// The `xml` method lays out every element that has element children and no text, and leaves the
/// content of the others alone, comments and processing instructions included: white space may be
/// added "in the immediate content of an element … that has element node children" (Serialization
/// 3.1 §5.1.4).
#[test]
fn the_xml_method_leaves_content_without_elements_alone() {
    check(
        r#"method="xml" indent="yes""#,
        &[
            (
                "<a><b>1</b><i>2</i><!--c--><!--d--></a>",
                "<a>\n   <b>1</b>\n   <i>2</i>\n   <!--c-->\n   <!--d-->\n</a>\n",
            ),
            ("<a><b> </b></a>", "<a>\n   <b> </b>\n</a>\n"),
            (
                "<a><b><!--c--><!--d--></b><b><?e f?><?g h?></b></a>",
                "<a>\n   <b><!--c--><!--d--></b>\n   <b><?e f?><?g h?></b>\n</a>\n",
            ),
            ("text", "text"),
        ],
    );
}

/// The indentation of a page grows with its depth, and what a stylesheet did not ask for must not
/// take more than its result does: it stops growing where no page is that deep.
#[test]
fn the_indentation_of_a_very_deep_page_stays_in_proportion() {
    let page = |levels: usize| {
        written(
            r#"method="html""#,
            &format!("{}{}", "<div>".repeat(levels), "</div>".repeat(levels)),
        )
    };
    let (shallow, deep) = (page(1_000), page(2_000));
    assert!(shallow.contains("\n   <div>\n      <div>\n"));
    assert!(deep.len() < 21 * shallow.len() / 10, "{}", deep.len());
}
