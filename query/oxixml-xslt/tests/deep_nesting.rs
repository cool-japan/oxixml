//! Stylesheets, sources and temporary trees that nest deeply, on a thread with the 2 MiB of stack
//! that `std::thread::spawn` gives it.

use oxixml_infoset::{ParseOptions, Tree, XdmNode};
use oxixml_xslt::{CompiledStylesheet, Parameters, StaticOptions, Stylesheet, XsltResult};

const STACK: usize = 2 * 1024 * 1024;

/// Runs `body` on a thread of `stack` bytes. A stack that is used up aborts the test run.
fn on_a_stack_of<T: Send + 'static>(stack: usize, body: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(body)
        .expect("a thread")
        .join()
        .expect("no panic")
}

fn stylesheet(body: &str) -> String {
    format!(
        "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
           <xsl:output omit-xml-declaration='yes'/>{body}</xsl:stylesheet>"
    )
}

/// `levels` elements in each other around an `x`.
fn document(levels: usize) -> String {
    format!("{}x{}", "<a>".repeat(levels), "</a>".repeat(levels))
}

fn source(levels: usize) -> Tree {
    Tree::parse_str_with(&document(levels), ParseOptions::default().max_depth(levels))
        .expect("the source parses")
}

/// Every instruction that holds a sequence constructor, with what closes it.
const CONTAINERS: [(&str, &str); 20] = [
    ("<x>", "</x>"),
    ("<xsl:if test='true()'>", "</xsl:if>"),
    ("<xsl:element name='x'>", "</xsl:element>"),
    ("<xsl:for-each select='.'>", "</xsl:for-each>"),
    (
        "<xsl:choose><xsl:when test='1'>",
        "</xsl:when></xsl:choose>",
    ),
    ("<xsl:variable name='a'>", "</xsl:variable>"),
    ("<xsl:variable name='a'/><x>", "</x>"),
    (
        "<xsl:call-template name='t'><xsl:with-param name='p'>",
        "</xsl:with-param></xsl:call-template>",
    ),
    ("<xsl:iterate select='.'>", "</xsl:iterate>"),
    (
        "<xsl:for-each-group select='.' group-by='.'>",
        "</xsl:for-each-group>",
    ),
    ("<xsl:try><x>", "</x><xsl:catch/></xsl:try>"),
    (
        "<xsl:analyze-string select='\"a\"' regex='a'><xsl:matching-substring>",
        "</xsl:matching-substring></xsl:analyze-string>",
    ),
    ("<xsl:where-populated>", "</xsl:where-populated>"),
    ("<xsl:result-document>", "</xsl:result-document>"),
    ("<xsl:copy>", "</xsl:copy>"),
    ("<xsl:document>", "</xsl:document>"),
    ("<xsl:message>", "</xsl:message>"),
    ("<xsl:attribute name='a'>", "</xsl:attribute>"),
    (
        "<xsl:perform-sort select='.'><xsl:sort>",
        "</xsl:sort></xsl:perform-sort>",
    ),
    (
        "<x xsl:version='4.0'><xsl:unknown><xsl:fallback>",
        "</xsl:fallback></xsl:unknown></x>",
    ),
];

/// A stylesheet that nests `levels` of `(open, close)` around `inner`.
fn nested((open, close): (&str, &str), levels: usize, inner: &str) -> String {
    stylesheet(&format!(
        "<xsl:template name='t'><xsl:param name='p'/></xsl:template>\
         <xsl:template match='/'>{}{inner}{}</xsl:template>",
        open.repeat(levels),
        close.repeat(levels)
    ))
}

fn compiled(text: &str, stack: usize) -> XsltResult<CompiledStylesheet> {
    Stylesheet::compile_str_with(text, StaticOptions::new().with_stack_size(stack))
}

/// Whatever nests, a stylesheet is refused before the stack is used up. The most levels that are
/// accepted leave room for an expression that nests as deep as an expression may.
#[test]
fn a_stylesheet_that_nests_too_deeply_is_an_error() {
    // Parentheses are counted with what is around them, and 60 is near the most that are allowed.
    let expression = format!("{}1{}", "(".repeat(60), ")".repeat(60));
    let inner = format!("<xsl:sequence select='{expression}'/>");
    for container in CONTAINERS {
        let inner = inner.clone();
        on_a_stack_of(STACK, move || {
            let compile = |levels| Stylesheet::compile_str(&nested(container, levels, &inner));
            let error = compile(3_000).expect_err("it nests too deeply");
            assert_eq!(error.code(), Some("OXIXML0005"), "{}", container.0);
            assert!(error.message().contains("StaticOptions::with_stack_size"));
            assert!(error.location().is_some());

            let (mut accepted, mut refused) = (0, 3_000);
            while accepted + 1 < refused {
                let levels = (accepted + refused) / 2;
                match compile(levels) {
                    Ok(_) => accepted = levels,
                    // `XPDY0130` is that of the expression in the innermost element.
                    Err(error) => {
                        assert!(
                            matches!(error.code(), Some("OXIXML0005" | "XPDY0130")),
                            "{}: {error}",
                            container.0
                        );
                        refused = levels;
                    }
                }
            }
            // In a build without optimization `xsl:try` takes the most.
            assert!(accepted >= 20, "{} levels of {}", accepted, container.0);
        });
    }
}

/// A stylesheet compiled on a large stack may run on a small one, and be dropped there.
/// A build with optimization has room for more than 1,000 levels on the small one.
#[test]
fn a_stylesheet_that_nests_deeper_than_the_stack_it_runs_on_is_an_error() {
    const LARGE: usize = 1024 * 1024 * 1024;
    const LEVELS: usize = 4_000;
    for container in [CONTAINERS[0], CONTAINERS[1], CONTAINERS[3], CONTAINERS[4]] {
        let stylesheet = on_a_stack_of(LARGE, move || {
            compiled(&nested(container, LEVELS, "x"), LARGE).expect("it compiles")
        });
        let error = on_a_stack_of(STACK, move || {
            stylesheet
                .transform(&source(1).root())
                .expect_err("it nests too deeply")
        });
        assert_eq!(error.code(), Some("XTDE0640"), "{}", container.0);
    }
    // With a stack that is large enough it runs.
    let text = on_a_stack_of(LARGE, || {
        compiled(&nested(CONTAINERS[0], LEVELS, "x"), LARGE)?
            .transform_with(&source(1).root(), &Parameters::new().with_stack_size(LARGE))
            .map(|result| result.into_string())
    });
    assert_eq!(text.expect("it runs"), document(LEVELS).replace("a>", "x>"));
}

/// What is done with a tree takes no stack, whoever built it: the parser, a transformation that
/// copies and strips it, or `parse-xml`.
#[test]
fn trees_of_any_depth_are_copied_stripped_compared_and_written() {
    const LEVELS: usize = 50_000;
    on_a_stack_of(STACK, || {
        let source = source(LEVELS);
        let expected = document(LEVELS);
        for body in [
            "<xsl:template match='/'><xsl:copy-of select='.'/></xsl:template>",
            "<xsl:strip-space elements='*'/>\
             <xsl:template match='/'><xsl:sequence select='.'/></xsl:template>",
            "<xsl:template match='/'><xsl:variable name='v'><xsl:copy-of select='.'/>\
             </xsl:variable><xsl:if test='deep-equal($v, .)'><xsl:sequence select='$v'/></xsl:if>\
             </xsl:template>",
            "<xsl:template match='/'><xsl:where-populated><xsl:sequence select='copy-of(.)'/>\
             </xsl:where-populated></xsl:template>",
            "<xsl:output method='xhtml' omit-xml-declaration='yes'/>\
             <xsl:template match='/'><xsl:sequence select='snapshot(a/a)/..'/></xsl:template>",
            "<xsl:key name='k' match='text()' use='.'/><xsl:template match='/'>\
             <xsl:if test=\"key('k', 'x')\"><xsl:copy-of select='.'/></xsl:if></xsl:template>",
        ] {
            let result = Stylesheet::compile_str(&stylesheet(body))
                .expect("it compiles")
                .transform(&source.root())
                .expect("it runs");
            assert!(result.as_str() == expected, "{body}");
            assert_eq!(result.root().string_value(), "x");
        }
    });
}

/// `parse-xml` keeps to the depth a document may have, and what it returns can be used as any
/// other tree.
#[test]
fn a_tree_that_parse_xml_returns_is_as_good_as_any() {
    let body = |levels: usize| {
        stylesheet(&format!(
            "<xsl:template match='/'>\
               <xsl:variable name='text' select=\"string-join((for $i in 1 to {levels} return \
                 '&lt;a&gt;', 'x', for $i in 1 to {levels} return '&lt;/a&gt;'))\"/>\
               <xsl:variable name='one' select='parse-xml($text)'/>\
               <xsl:variable name='two' select='parse-xml-fragment($text)'/>\
               <xsl:if test='deep-equal($one, $two)'><xsl:copy-of select='$two'/></xsl:if>\
             </xsl:template>"
        ))
    };
    on_a_stack_of(STACK, move || {
        let run = |levels| {
            Stylesheet::compile_str(&body(levels))
                .expect("it compiles")
                .transform_to_string(&source(1).root())
        };
        assert_eq!(run(5_000).expect("it runs"), document(5_000));
        let error = run(10_001).expect_err("one level too many");
        assert_eq!(error.code(), Some("FODC0006"));
    });
}

/// Arrays that hold each other take no stack when they are dropped.
#[test]
fn arrays_of_any_depth_can_be_dropped() {
    let text = on_a_stack_of(STACK, || {
        Stylesheet::compile_str(&stylesheet(
            "<xsl:template match='/'>\
               <xsl:variable name='nested' \
                 select='fold-left(1 to 100000, [], function($a, $i) { [$a, $i] })'/>\
               <xsl:value-of select='array:size($nested)' \
                 xmlns:array='http://www.w3.org/2005/xpath-functions/array'/>\
             </xsl:template>",
        ))
        .expect("it compiles")
        .transform_to_string(&source(1).root())
        .expect("it runs")
    });
    assert_eq!(text, "2");
}

/// Where no template and no nested instruction is involved, the stack is watched as well: in the
/// built-in rules (XSLT 3.0 §6.7), which go down a tree or an array, and in attribute sets that
/// use each other (§10.2).
#[test]
fn built_in_rules_and_attribute_sets_stay_within_the_stack() {
    let sets = |levels: usize| {
        let chain: String = (0..levels)
            .map(|n| {
                let next = n + 1;
                format!("<xsl:attribute-set name='s{n}' use-attribute-sets='s{next}'/>")
            })
            .collect();
        format!(
            "{chain}<xsl:attribute-set name='s{levels}'><xsl:attribute name='a' select='1'/>\
             </xsl:attribute-set>\
             <xsl:template match='/'><x xsl:use-attribute-sets='s0'/></xsl:template>"
        )
    };
    let array = |levels: usize| {
        format!(
            "<xsl:template match='/'><xsl:apply-templates \
             select='fold-left(1 to {levels}, [], function($a, $i) {{ [$a] }})'/></xsl:template>"
        )
    };
    let mode = |policy: &str| format!("<xsl:mode on-no-match='{policy}'/>");
    let run = |body: String, levels: usize| {
        on_a_stack_of(STACK, move || {
            Stylesheet::compile_str(&stylesheet(&body))
                .expect("it compiles")
                .transform_to_string(&source(levels).root())
        })
    };
    for (few, many, levels, expected) in [
        (
            mode("shallow-copy"),
            mode("shallow-copy"),
            20_000,
            document(20),
        ),
        (
            mode("shallow-skip"),
            mode("shallow-skip"),
            20_000,
            String::new(),
        ),
        (String::new(), String::new(), 20_000, "x".to_owned()),
        (sets(20), sets(20_000), 20, "<x a=\"1\"/>".to_owned()),
        (array(20), array(20_000), 20, String::new()),
    ] {
        assert_eq!(run(few, 20).expect("it runs"), expected);
        let error = run(many, levels).expect_err("it goes too deep");
        assert_eq!(error.code(), Some("XTDE0640"), "{expected}");
    }
}

/// A transformation that `fn:transform` starts is on the stack of the one that called it.
#[test]
fn a_transformation_that_starts_itself_stays_within_the_stack() {
    let error = on_a_stack_of(STACK, || {
        let text = stylesheet(
            "<xsl:param name='s'/><xsl:template match='/' name='t'><xsl:sequence \
             select=\"transform(map{'stylesheet-text': $s, 'initial-template': QName('', 't'), \
             'stylesheet-params': map{QName('', 's'): $s}})?output\"/></xsl:template>",
        );
        let own = oxixml_xpath::XpathValue::from(oxixml_infoset::AtomicValue::string(&*text));
        Stylesheet::compile_str(&text)
            .expect("it compiles")
            .transform_with(
                &source(1).root(),
                &Parameters::new().with_parameter("s", own),
            )
            .map(|result| result.into_string())
            .expect_err("it never ends")
    });
    assert!(
        matches!(error.code(), Some("XTDE0640" | "XPDY0130" | "FOXT0002")),
        "{error}"
    );
}
