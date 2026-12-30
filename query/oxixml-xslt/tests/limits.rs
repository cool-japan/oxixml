//! What a host can limit, stop, ask for and leave out.

use oxixml_infoset::{Tree, XdmNode};
use oxixml_xslt::{
    Cancellation, CompiledStylesheet, MemoryResolver, Parameters, StaticOptions, Stylesheet,
    XsltError,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const HEAD: &str = "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' \
     xmlns:xs='http://www.w3.org/2001/XMLSchema' xmlns:map='http://www.w3.org/2005/xpath-functions/map' \
     exclude-result-prefixes='#all'><xsl:output omit-xml-declaration='yes'/>";

fn compiled(body: &str) -> CompiledStylesheet {
    Stylesheet::compile_str(&format!("{HEAD}{body}</xsl:stylesheet>")).expect("it compiles")
}

fn template(body: &str) -> CompiledStylesheet {
    compiled(&format!("<xsl:template match='/'>{body}</xsl:template>"))
}

fn source() -> Tree {
    Tree::parse_str("<in/>").expect("well-formed")
}

fn run(stylesheet: &CompiledStylesheet, parameters: &Parameters) -> Result<String, XsltError> {
    stylesheet
        .transform_with(&source().root(), parameters)
        .map(|result| result.into_string())
}

fn code(stylesheet: &CompiledStylesheet, parameters: &Parameters) -> String {
    let error = run(stylesheet, parameters).expect_err("it is stopped");
    error.code().unwrap_or_default().to_owned()
}

/// Ways to build a thousand nodes, or a few more.
const BUILDERS: [&str; 7] = [
    "<xsl:for-each select='1 to 1000'><x/></xsl:for-each>",
    "<xsl:variable name='v'><xsl:for-each select='1 to 1000'><x/></xsl:for-each></xsl:variable>\
     <xsl:value-of select='count($v/x)'/>",
    "<xsl:variable name='v' as='node()*'><xsl:for-each select='1 to 1000'><x/></xsl:for-each>\
     </xsl:variable><xsl:value-of select='count($v)'/>",
    "<xsl:for-each select='1 to 100'><x a='1' b='2' c='3' d='4' e='5' f='6' g='7' h='8' i='9'/>\
     </xsl:for-each>",
    "<xsl:result-document href='other.xml'><y><xsl:for-each select='1 to 1000'><x/></xsl:for-each>\
     </y></xsl:result-document>",
    "<xsl:variable name='v'><xsl:for-each select='1 to 499'><x/></xsl:for-each></xsl:variable>\
     <xsl:copy-of select='$v'/>",
    "<xsl:message><xsl:for-each select='1 to 1000'><x/></xsl:for-each></xsl:message>",
];

#[test]
fn the_nodes_of_every_kind_of_tree_are_limited() {
    for body in BUILDERS {
        let stylesheet = template(body);
        assert_eq!(
            code(&stylesheet, &Parameters::new().with_node_limit(900)),
            "OXIXML0003",
            "{body}"
        );
        run(&stylesheet, &Parameters::new().with_node_limit(1_100)).expect("it is within bounds");
    }
}

#[test]
fn the_text_of_the_trees_is_limited() {
    for body in [
        "<xsl:for-each select='1 to 100'><x>0123456789</x></xsl:for-each>",
        "<x><xsl:value-of select=\"string-join((1 to 100) ! '0123456789')\"/></x>",
        "<x a=\"{string-join((1 to 100) ! '0123456789')}\"/>",
        "<xsl:variable name='v'><xsl:comment select=\"string-join((1 to 100) ! '0123456789')\"/>\
         </xsl:variable><xsl:value-of select='count($v)'/>",
    ] {
        let stylesheet = template(body);
        assert_eq!(
            code(&stylesheet, &Parameters::new().with_text_limit(900)),
            "OXIXML0003",
            "{body}"
        );
        run(&stylesheet, &Parameters::new().with_text_limit(1_100)).expect("it is within bounds");
    }
}

/// Ways to ask for more strings and items than there is memory for, without a tree of that size.
const DOUBLED: [&str; 9] = [
    "<xsl:sequence select=\"fold-left(1 to 60, 'x', function($t, $_) { $t || $t })\"/>",
    "<xsl:iterate select='1 to 60'><xsl:param name='t' select=\"'x'\"/><xsl:next-iteration>\
     <xsl:with-param name='t' select='concat($t, $t)'/></xsl:next-iteration></xsl:iterate>",
    "<xsl:iterate select='1 to 60'><xsl:param name='t' select='1'/><xsl:next-iteration>\
     <xsl:with-param name='t' as='item()*'><xsl:sequence select='$t'/><xsl:sequence select='$t'/>\
     </xsl:with-param></xsl:next-iteration></xsl:iterate>",
    "<xsl:variable name='v' as='xs:string*'><xsl:for-each select='1 to 100000'>\
     <xsl:sequence select=\"'0123456789012345678901234567890123456789' || .\"/></xsl:for-each>\
     </xsl:variable><xsl:value-of select='count($v)'/>",
    "<xsl:variable name='v' select=\"string-join((1 to 10000) ! '0123456789')\"/>\
     <x a='{(1 to 10000) ! $v}'/>",
    "<xsl:variable name='k' select='1 to 3'/>\
     <xsl:for-each-group select='1 to 30000' group-by='$k'><xsl:value-of select='.'/>\
     </xsl:for-each-group>",
    "<xsl:analyze-string select=\"string-join((1 to 20000) ! 'xy')\" regex='x'>\
     <xsl:matching-substring>m</xsl:matching-substring></xsl:analyze-string>",
    "<xsl:message select=\"fold-left(1 to 60, 'x', function($t, $_) { $t || $t })\"/>",
    "<xsl:variable name='m' as='map(*)'><xsl:map><xsl:for-each select='1 to 20000'>\
     <xsl:map-entry key='.' select='.'/></xsl:for-each></xsl:map></xsl:variable>\
     <xsl:value-of select='map:size($m)'/>",
];

/// XSLT 3.0 has no code for it; it is the one of the other limits of memory.
#[test]
fn the_strings_and_sequences_outside_of_trees_are_limited() {
    let limited = Parameters::new().with_value_limit(2_000_000);
    for body in DOUBLED {
        assert_eq!(code(&template(body), &limited), "OXIXML0003", "{body}");
        let tried = format!(
            "<xsl:try><xsl:variable name='x' as='item()*'>{body}</xsl:variable>\
             <xsl:value-of select='count($x)'/><xsl:catch>caught</xsl:catch></xsl:try>"
        );
        assert_eq!(code(&template(&tried), &limited), "OXIXML0003", "{tried}");
    }
}

#[test]
fn a_nested_transformation_holds_its_values_within_the_same_limit() {
    let inner = DOUBLED[0].replace('<', "&lt;");
    let head = HEAD.replace('<', "&lt;");
    let call = format!(
        "<xsl:variable name='inner'>{head}&lt;xsl:template match='/'>{inner}\
         &lt;/xsl:template>&lt;/xsl:stylesheet></xsl:variable>\
         <xsl:try><xsl:sequence select=\"transform(map{{'stylesheet-text': string($inner), \
         'source-node': /}})?output\"/><xsl:catch>caught</xsl:catch></xsl:try>"
    );
    let limited = Parameters::new().with_value_limit(2_000_000);
    assert_eq!(code(&template(&call), &limited), "OXIXML0003");
}

/// What the transformation holds beside its values and trees, or makes of a small one.
#[test]
fn what_an_instruction_keeps_is_limited() {
    const LONG: &str = "<xsl:variable name='long' \
         select=\"fold-left(1 to 13, 'b', function($t, $_) { $t || $t })\"/>";
    let limited = Parameters::new().with_value_limit(2_000_000);
    let map = format!(
        "<xsl:output use-character-maps='m'/><xsl:character-map name='m'>\
         <xsl:output-character character='a' string='{}'/></xsl:character-map>",
        "b".repeat(10_000)
    );
    let many = "<x><xsl:value-of select=\"string-join((1 to 1000) ! 'a')\"/></x>";
    for (declarations, body) in [
        // A character map writes any length for one character, wherever that stands.
        (map.as_str(), many.to_owned()),
        (
            map.as_str(),
            "<x y=\"{string-join((1 to 1000) ! 'a')}\"/>".to_owned(),
        ),
        (
            map.as_str(),
            format!("<xsl:result-document href='o'>{many}</xsl:result-document>"),
        ),
        // The compatibility decomposition of U+FDFA has 18 characters (UAX #15).
        (
            "<xsl:output normalization-form='NFKC'/>",
            "<x><xsl:value-of select=\"fold-left(1 to 16, '&#xFDFA;', \
             function($t, $_) { $t || $t })\"/></x>"
                .to_owned(),
        ),
        // Each element is indented by three characters more than the one around it.
        (
            "<xsl:output indent='yes'/>",
            "<xsl:copy-of select=\"parse-xml(string-join((1 to 1000) ! '&lt;x>') || \
             string-join((1 to 1000) ! '&lt;/x>'))\"/>"
                .to_owned(),
        ),
        (
            "",
            format!(
                "{LONG}<xsl:for-each select='1 to 1000'>\
                 <xsl:message select='$long'/></xsl:for-each>"
            ),
        ),
        (
            "",
            format!(
                "{LONG}<xsl:for-each select='1 to 1000'>\
                 <xsl:sort select='concat(., $long)' data-type='text'/></xsl:for-each>"
            ),
        ),
        (
            "",
            format!(
                "{LONG}<xsl:for-each select='1 to 1000'>\
                 <xsl:result-document href='{{.}}'><x><xsl:value-of select='$long'/></x>\
                 </xsl:result-document></xsl:for-each>"
            ),
        ),
        (
            "<xsl:function name='xs:f' cache='yes'><xsl:param name='a'/><xsl:param name='b'/>\
             <xsl:sequence select='1'/></xsl:function>",
            "<xsl:variable name='a' select='1 to 1000'/>\
             <xsl:for-each select='1 to 1000'><xsl:if test='xs:f($a, .) = 2'>x</xsl:if>\
             </xsl:for-each>"
                .replace("xs:f", "f:f"),
        ),
        (
            "<xsl:key name='k' match='x' use='@a'/>",
            "<xsl:for-each select='1 to 1000'><xsl:variable name='v'>\
             <xsl:for-each select='1 to 100'><x a='{.}'/></xsl:for-each></xsl:variable>\
             <xsl:if test=\"key('k', 'none', $v)\">x</xsl:if></xsl:for-each>"
                .to_owned(),
        ),
    ] {
        let declarations = declarations.replace(
            "<xsl:function name='xs:f'",
            "<xsl:function name='f:f' xmlns:f='urn:f'",
        );
        let body = format!("<xsl:template match='/' xmlns:f='urn:f'>{body}</xsl:template>");
        let stylesheet = compiled(&format!("{declarations}{body}"));
        assert_eq!(code(&stylesheet, &limited), "OXIXML0003", "{body}");
        let ample = Parameters::new().with_value_limit(200_000_000);
        run(&stylesheet, &ample).expect("it is within bounds");
    }
}

/// A stylesheet is computed like any other value, and is far larger once it is compiled.
#[test]
fn a_computed_stylesheet_is_limited() {
    let head = HEAD.replace('<', "&lt;");
    let limited = Parameters::new().with_value_limit(4_000_000);
    for part in [
        "&lt;x/>",
        "&lt;x a=\"1\" b=\"2\"/>",
        "&lt;x a=\"{1,1,1,1,1,1,1,1}\"/>",
        "&lt;p xmlns:p=\"urn:p\" xmlns:q=\"urn:q\" xmlns:r=\"urn:r\"/>",
        "&lt;p xml:base=\"http://example.org/p/\">&lt;q p=\"{1}\"/>&lt;/p>",
        "&lt;/xsl:template>&lt;xsl:template match=\"a\">",
        "&lt;/xsl:template>&lt;xsl:variable name=\"v{position()}\">",
    ] {
        let part = match part.contains("{position()}") {
            // Declarations of their own, which have no content.
            true => {
                "&lt;/xsl:template>&lt;xsl:key name=\"k\" match=\"a\" use=\"b\"/>\
                     &lt;xsl:template match=\"b\">"
            }
            false => part,
        };
        let call = format!(
            "<xsl:variable name='part' as='xs:string'>{part}</xsl:variable>\
             <xsl:variable name='inner'>{head}&lt;xsl:template name='m'/>\
             &lt;xsl:template match='c'><xsl:value-of select='(1 to 10000) ! $part' separator=''/>\
             &lt;/xsl:template>&lt;/xsl:stylesheet></xsl:variable>\
             <xsl:try><xsl:sequence select=\"transform(map{{'stylesheet-text': string($inner), \
             'initial-template': QName('', 'm')}})?output\"/><xsl:catch>caught</xsl:catch></xsl:try>"
        );
        let stylesheet = template(&call);
        assert_eq!(code(&stylesheet, &limited), "OXIXML0003", "{part}");
        let ample = Parameters::new().with_value_limit(400_000_000);
        assert_eq!(run(&stylesheet, &ample).expect("it is valid"), "", "{part}");
    }
}

/// A short stylesheet can say how often something long of it is wanted.
#[test]
fn what_a_stylesheet_multiplies_is_limited() {
    let long = "b".repeat(100_000);
    let words = |count: usize, word: &str| {
        let words: Vec<_> = (0..count).map(|index| format!("{word}{index}")).collect();
        words.join(" ")
    };
    let map = |attributes: &str, content: &str| {
        format!("<xsl:character-map name='{attributes}>{content}</xsl:character-map>")
    };
    let first = map(
        "m'",
        &format!("<xsl:output-character character='a' string='{long}'/>"),
    );
    let bindings: String = (0..500)
        .map(|index| format!(" xmlns:n{index}='urn:n{index}'"))
        .collect();
    let documents = |attributes: &str| {
        format!("<xsl:template match='/'>{}</xsl:template>", {
            format!("<xsl:result-document {attributes}/>").repeat(500)
        })
    };
    for text in [
        // A copy of the map for each instruction, named there or in the output definition.
        first.clone() + &documents("use-character-maps='m'"),
        format!("{first}<xsl:output use-character-maps='m'/>") + &documents(""),
        first.clone()
            + &map("n0' use-character-maps='m'", "")
            + &{
                let next = |index| {
                    map(
                        &format!("n{index}' use-character-maps='n{}'", index - 1),
                        "",
                    )
                };
                (1..500).map(next).collect::<String>()
            },
        format!("<xsl:output doctype-system='{long}'/>") + &documents(""),
        format!("<xsl:output name='o' item-separator='{long}'/>") + &documents("format='o'"),
        format!(
            "<xsl:output cdata-section-elements='{}'/>",
            words(2_000, "e")
        ) + &documents(""),
        // Every alternative of the pattern is a rule of every mode.
        format!(
            "<xsl:template match='{}' mode='{}'/>",
            words(2_000, "e").replace(' ', "|"),
            words(2_000, "m")
        ),
        // Every element has a node for every binding in scope.
        format!(
            "<xsl:template match='/'><x{bindings}>{}</x></xsl:template>",
            "<y/>".repeat(500)
        ),
    ] {
        let xsl = format!("{HEAD}{text}</xsl:stylesheet>");
        assert!(xsl.len() < 200_000);
        let options = StaticOptions::new().with_value_limit(12_000_000);
        let error = Stylesheet::compile_str_with(&xsl, options).expect_err("over the limit");
        assert_eq!(error.code(), Some("OXIXML0003"), "{error}");
        Stylesheet::compile_str(&xsl).expect("it is valid");
    }
}

/// [XSLT 3.0 §12.3](https://www.w3.org/TR/xslt-30/#number-formatting): the number of digits is at
/// least that of the picture, whatever that is.
#[test]
fn a_number_has_as_many_digits_as_its_picture() {
    let stylesheet =
        template("<xsl:number value='7' format=\"{string-join((1 to 70000) ! '0')}1\"/>");
    let text = run(&stylesheet, &Parameters::new()).expect("a number");
    assert_eq!(text, "0".repeat(70_000) + "7");
}

/// A transformation that uses far more than the limit over its time, and never at once.
#[test]
fn a_value_that_is_gone_does_not_count() {
    let stylesheet = template(
        "<xsl:for-each select='1 to 200'>\
         <xsl:variable name='v' select=\"string-join((1 to 5000) ! '0123456789')\"/>\
         <xsl:if test='string-length($v) = 0'>x</xsl:if></xsl:for-each>done",
    );
    let limited = Parameters::new().with_value_limit(2_000_000);
    assert_eq!(run(&stylesheet, &limited).expect("within bounds"), "done");
    assert_eq!(run(&stylesheet, &limited).expect("and again"), "done");
}

/// The limit is for what is held at a time: a variable that is out of scope no longer counts.
#[test]
fn a_tree_that_is_gone_does_not_count() {
    let stylesheet = template(
        "<xsl:for-each select='1 to 1000'><xsl:variable name='v'><a/><b/><c/></xsl:variable>\
         <xsl:if test='count($v/*) != 3'><wrong/></xsl:if></xsl:for-each>",
    );
    run(&stylesheet, &Parameters::new().with_node_limit(50)).expect("few at a time");
}

/// A stylesheet cannot get around what the host has set.
#[test]
fn no_try_catches_a_limit_and_a_nested_transformation_shares_it() {
    let nested = "<xsl:variable name='s'><xsl:element name='xsl:stylesheet' \
         namespace='http://www.w3.org/1999/XSL/Transform'><xsl:attribute name='version' select='3.0'/>\
         <xsl:element name='xsl:template' namespace='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:attribute name='name' select=\"'m'\"/>\
         <xsl:element name='xsl:for-each' namespace='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:attribute name='select' select=\"'1 to 100000'\"/><x/></xsl:element></xsl:element>\
         </xsl:element></xsl:variable><xsl:value-of select=\"map:size(transform(map{\
         'stylesheet-node': $s, 'initial-template': QName('', 'm')}))\"/>";
    let endless = "<xsl:for-each select='1 to 1000000'><x/></xsl:for-each>";
    for body in [endless, nested] {
        let stylesheet = template(&format!(
            "<xsl:try><out>{body}</out><xsl:catch><caught/></xsl:catch></xsl:try>"
        ));
        for (parameters, expected) in [
            (Parameters::new().with_node_limit(1_000), "OXIXML0003"),
            (Parameters::new().with_step_limit(1_000), "OXIXML0002"),
            (
                Parameters::new().with_cancellation(after(5_000)),
                "OXIXML0004",
            ),
        ] {
            assert_eq!(code(&stylesheet, &parameters), expected, "{body}");
        }
    }
}

/// Names, namespaces and base URIs can be made as large as any text.
#[test]
fn names_and_namespaces_count_as_text() {
    let long = "<xsl:variable name='long' select=\"string-join((1 to 100) ! 'abcdefghij')\"/>";
    let each = |content: &str| {
        format!("{long}<out><xsl:for-each select='1 to 100'>{content}</xsl:for-each></out>")
    };
    for body in [
        each("<xsl:element name='{$long}{.}'/>"),
        each("<x><xsl:attribute name='{$long}{.}'/></x>"),
        each("<xsl:processing-instruction name='{$long}{.}'/>"),
        each("<xsl:element name='x' namespace='{$long}{.}'/>"),
        format!(
            "{long}<out><xsl:for-each select='1 to 100'>\
             <xsl:namespace name='p{{.}}' select='$long || .'/></xsl:for-each></out>"
        ),
        each("<x xml:base='{$long}{.}/'/>"),
        // Every element is in the scope of a different set of a hundred namespaces.
        "<out><xsl:for-each select='1 to 100'><xsl:namespace name='p{.}' select='\"u:\" || .'/>\
         </xsl:for-each><xsl:for-each select='1 to 200'><x>\
         <xsl:namespace name='q{.}' select='\"u:\" || .'/></x></xsl:for-each></out>"
            .to_owned(),
    ] {
        let stylesheet = template(&body);
        let parameters = Parameters::new().with_text_limit(50_000);
        assert_eq!(code(&stylesheet, &parameters), "OXIXML0003", "{body}");
        run(&stylesheet, &Parameters::new().with_text_limit(400_000)).expect("within bounds");
    }
    // A name that many elements have is held once.
    let stylesheet = template(&format!(
        "{long}<out><xsl:for-each select='1 to 1000'><xsl:element name='{{$long}}'/>\
         </xsl:for-each></out>"
    ));
    run(&stylesheet, &Parameters::new().with_text_limit(5_000)).expect("within bounds");
}

/// Where the function that meets the limit has another way to say that there is no document
/// (F&O 3.1 §14.6.2, §14.6.1), the limit is reported all the same.
#[test]
fn a_document_that_is_too_large_once_stripped_is_not_a_missing_one() {
    let document = format!("<a>{}</a>", "<b> </b>".repeat(2_000));
    let resolver = Arc::new(MemoryResolver::new().with_document("urn:big", &document));
    for body in [
        "<xsl:value-of select=\"doc-available('urn:big')\"/>",
        "<xsl:try select=\"count(doc('urn:big')//b)\"><xsl:catch>caught</xsl:catch></xsl:try>",
        "<xsl:try select=\"doc-available('urn:big')\"><xsl:catch>caught</xsl:catch></xsl:try>",
        "<xsl:value-of select=\"count(document('urn:big')//b)\"/>",
    ] {
        let stylesheet = Stylesheet::compile_str_with(
            &format!(
                "{HEAD}<xsl:strip-space elements='*'/>\
                 <xsl:template match='/'>{body}</xsl:template></xsl:stylesheet>"
            ),
            StaticOptions::new().with_resolver(resolver.clone()),
        )
        .expect("it compiles");
        let parameters = Parameters::new().with_node_limit(1_000);
        assert_eq!(code(&stylesheet, &parameters), "OXIXML0003", "{body}");
        run(&stylesheet, &Parameters::new().with_node_limit(5_000)).expect("within bounds");
    }
}

/// A regular expression that is matched in time linear in the 4 million characters of its input,
/// but with many ways to go on at each of them.
const LONG_MATCH: &str = "<xsl:value-of select=\"matches(fold-left(1 to 21, 'ab', \
     function($text, $i) { $text || $text }), '((a|b)(a|b)?){40}c')\"/>";

/// A cancellation that says yes when it has been asked `times` times.
fn after(times: usize) -> Cancellation {
    let asked = AtomicUsize::new(0);
    Cancellation::new(move || asked.fetch_add(1, Ordering::Relaxed) >= times)
}

/// Each takes long if nothing stops it, most of it within one call or one instruction.
#[test]
fn work_within_a_function_or_an_instruction_is_cancelled() {
    let numbers = "for $i in 1 to 300000 return ($i * 7919) mod 300007";
    for body in [
        LONG_MATCH.to_owned(),
        // A sort whose comparisons are the work.
        format!(
            "<xsl:perform-sort select='{numbers}'><xsl:sort select='.' data-type='number'/>\
             </xsl:perform-sort><xsl:for-each select='1 to 1000000'><xsl:if test='. = 0'/>\
             </xsl:for-each>"
        ),
        format!(
            "<xsl:value-of select='count(sort({numbers}))'/>\
             <xsl:value-of select='count(for $i in 1 to 1000, $j in 1 to 5000 return ())'/>"
        ),
        "<xsl:value-of select='count(distinct-values(for $i in 1 to 1000, $j in 1 to 5000 return $j))'/>"
            .to_owned(),
        "<xsl:for-each-group select='1 to 2000000' group-by='. mod 1000'/>".to_owned(),
        // Many small groups, and none of them has any content.
        "<xsl:for-each-group select='1 to 2000000' group-adjacent='.'/>".to_owned(),
        "<xsl:for-each select='1 to 1000000'/>".to_owned(),
        "<xsl:iterate select='1 to 1000000'/>".to_owned(),
    ] {
        let stylesheet = template(&body);
        let started = Instant::now();
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancellation = Cancellation::from_flag(Arc::clone(&flag));
        let other = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            flag.store(true, Ordering::Relaxed);
        });
        let parameters = Parameters::new().with_cancellation(cancellation);
        assert_eq!(code(&stylesheet, &parameters), "OXIXML0004", "{body}");
        assert!(started.elapsed() < Duration::from_secs(20), "{body}");
        other.join().expect("no panic");
    }
}

/// A deadline ends a regular expression as well.
#[test]
fn a_deadline_ends_a_regular_expression() {
    let stylesheet = template(LONG_MATCH);
    let started = Instant::now();
    let parameters = Parameters::new().with_deadline(Instant::now() + Duration::from_millis(100));
    assert_eq!(code(&stylesheet, &parameters), "XPDY0130");
    assert!(started.elapsed() < Duration::from_secs(20));
}

/// The parameters are those of the declarations that are in force (XSLT 3.0 §9.5): of two with
/// one name, that of the higher import precedence.
#[test]
fn a_stylesheet_lists_its_parameters() {
    let resolver = MemoryResolver::new().with_document(
        "urn:base",
        &format!(
            "{HEAD}<xsl:param name='both' select='1' as='xs:integer'/>\
             <xsl:param name='imported' as='xs:string*'/></xsl:stylesheet>"
        ),
    );
    let stylesheet = Stylesheet::compile_str_with(
        &format!(
            "{HEAD}<xsl:import href='urn:base'/>\
             <xsl:param name='both' select=\"'x'\"/>\
             <xsl:param name='needed' required='yes' as='xs:date'/>\
             <xsl:param name='implied' as='xs:date'/>\
             <xsl:param name='fixed' static='yes' select='7' as='xs:integer'/>\
             <xsl:param name='p:named' xmlns:p='urn:p'/>\
             <xsl:variable name='variable' select='1'/>\
             <xsl:template match='/'><xsl:param name='local'/></xsl:template></xsl:stylesheet>"
        ),
        StaticOptions::new().with_resolver(Arc::new(resolver)),
    )
    .expect("it compiles");
    let mut parameters: Vec<_> = stylesheet
        .parameters()
        .map(|parameter| {
            (
                parameter.name().to_string(),
                parameter.is_required(),
                parameter.is_static(),
                parameter.sequence_type(),
            )
        })
        .collect();
    parameters.sort();
    let named = parameters
        .iter()
        .position(|(name, ..)| name.contains("urn:p"))
        .expect("the one in a namespace");
    let (name, required, is_static, sequence_type) = parameters.remove(named);
    assert!(name.ends_with("named"), "{name}");
    assert_eq!((required, is_static, sequence_type), (false, false, None));
    let expected = [
        ("both", false, false, None),
        ("fixed", false, true, Some("xs:integer")),
        // Without a default, and with a type that the empty sequence does not have, a value
        // has to be supplied (§9.2).
        ("implied", true, false, Some("xs:date")),
        ("imported", false, false, Some("xs:string*")),
        ("needed", true, false, Some("xs:date")),
    ];
    let listed: Vec<_> = parameters
        .iter()
        .map(|(name, required, is_static, sequence_type)| {
            (name.as_str(), *required, *is_static, *sequence_type)
        })
        .collect();
    assert_eq!(listed, expected);
}

#[test]
fn a_result_is_not_written_when_the_host_wants_the_tree() {
    let stylesheet = template("<a><b>c</b></a>");
    let result = stylesheet
        .transform_with(
            &source().root(),
            &Parameters::new().with_serialization(false),
        )
        .expect("it runs");
    assert_eq!(result.as_str(), "");
    assert_eq!(result.root().string_value(), "c");
    assert_eq!(result.root().children().len(), 1);

    // What can only fail when it is written does not fail.
    let stylesheet = compiled(
        "<xsl:output method='xml' encoding='no-such-encoding'/>\
         <xsl:template match='/'><a/></xsl:template>",
    );
    assert_eq!(code(&stylesheet, &Parameters::new()), "SESU0007");
    let parameters = Parameters::new().with_serialization(false);
    run(&stylesheet, &parameters).expect("there is nothing to encode");
}

/// Values that cannot be compared are an error, not a panic of the sort (XSLT 3.0 §13.1.2).
#[test]
fn keys_that_cannot_be_compared_are_an_error() {
    let keys = "for $i in 1 to 100 return if ($i mod 3 = 0) then xs:date('2020-01-01') else $i";
    let stylesheet = template(&format!(
        "<xsl:perform-sort select=\"{keys}\"><xsl:sort select='.'/></xsl:perform-sort>"
    ));
    assert_eq!(code(&stylesheet, &Parameters::new()), "XTDE1030");
    let stylesheet = template(&format!("<xsl:value-of select=\"sort({keys})\"/>"));
    assert_eq!(code(&stylesheet, &Parameters::new()), "XPTY0004");
}
