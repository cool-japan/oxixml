//! Whatever a stylesheet reads, it asks the host for: XSLT 3.0 §2.3.3 and F&O 3.1 §14 leave it to
//! the implementation what is available, and this one leaves it to the
//! [`Resolver`](oxixml_xslt::Resolver).

use oxixml_infoset::{ExternalEntity, NodeRef, Tree};
use oxixml_xslt::{
    CompiledStylesheet, FileResolver, MemoryResolver, Parameters, Resolver, ResourceError,
    StaticOptions, Stylesheet, XsltError,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const SECRET: &str = "TOP-SECRET";

/// A directory with an entity and a document type definition, removed at the end of the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "oxixml-xslt-host-access-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).expect("a scratch directory");
        let directory = directory.canonicalize().expect("it is there");
        std::fs::write(directory.join("e.ent"), SECRET).expect("a scratch file");
        std::fs::write(
            directory.join("a.dtd"),
            format!("<!ENTITY d '{SECRET}'><!ATTLIST a b CDATA '{SECRET}'>"),
        )
        .expect("a scratch file");
        Self(directory)
    }

    fn base(&self) -> String {
        format!("file://{}/main.xsl", self.0.display())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A host that serves nothing and writes down what it is asked.
#[derive(Debug, Default)]
struct Closed(Mutex<Vec<String>>);

impl Closed {
    fn note(&self, what: &str, uri: &str) {
        self.0
            .lock()
            .expect("no panic")
            .push(format!("{what} {uri}"));
    }
}

impl Resolver for Closed {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.note("document", uri);
        None
    }

    fn stylesheet(&self, uri: &str) -> Option<NodeRef> {
        self.note("stylesheet", uri);
        None
    }

    fn unparsed_text(&self, uri: &str, _encoding: Option<&str>) -> Option<String> {
        self.note("text", uri);
        None
    }

    fn collection(&self, uri: Option<&str>) -> Option<Vec<NodeRef>> {
        self.note("collection", uri.unwrap_or_default());
        None
    }

    fn external_entity(
        &self,
        entity: &ExternalEntity<'_>,
    ) -> Result<Option<String>, ResourceError> {
        self.note("entity", &entity.location());
        Err(ResourceError::refused("the host is closed"))
    }
}

fn stylesheet(declarations: &str, select: &str) -> String {
    format!(
        "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         {declarations}<xsl:output method='text'/>\
         <xsl:template match='/'><xsl:value-of select=\"{select}\"/></xsl:template>\
         </xsl:stylesheet>"
    )
}

fn compile(
    text: &str,
    base: &str,
    resolver: Option<Arc<dyn Resolver>>,
) -> Result<CompiledStylesheet, XsltError> {
    let mut options = StaticOptions::new().with_base_uri(base);
    if let Some(resolver) = resolver {
        options = options.with_resolver(resolver);
    }
    Stylesheet::compile_str_with(text, options)
}

fn run(select: &str, base: &str, resolver: Option<Arc<dyn Resolver>>) -> Result<String, XsltError> {
    let source = Tree::parse_str("<in/>").expect("well-formed");
    compile(&stylesheet("", select), base, resolver)?.transform_to_string(&source.root())
}

/// The text of a document that refers to an entity, as an XPath string literal.
fn text(subset: &str, content: &str) -> String {
    format!("'&lt;!DOCTYPE a {subset}>&lt;a>{content}&lt;/a>'").replace(['\n', '\r'], " ")
}

fn entity() -> String {
    text("[&lt;!ENTITY e SYSTEM &quot;e.ent&quot;>]", "&amp;e;")
}

#[test]
fn parse_xml_reads_no_entity_without_a_host_that_gives_it() {
    let scratch = Scratch::new();
    let call = format!("parse-xml({})", entity());
    let hosts: [Option<Arc<dyn Resolver>>; 4] = [
        None,
        Some(Arc::new(MemoryResolver::new())),
        // It has not been told to read entities, although it may read the file.
        Some(Arc::new(FileResolver::new(&scratch.0))),
        Some(Arc::new(Closed::default())),
    ];
    for host in hosts {
        let error = run(&call, &scratch.base(), host).expect_err("nobody has allowed it");
        assert_eq!(error.code(), Some("FODC0006"), "{error}");
        assert!(!error.to_string().contains(SECRET), "{error}");
    }
}

#[test]
fn parse_xml_reads_the_entity_the_host_gives() {
    let scratch = Scratch::new();
    let call = format!("parse-xml({})", entity());
    let files = || Arc::new(FileResolver::new(&scratch.0).with_external_entities());
    assert_eq!(
        run(&call, &scratch.base(), Some(files())).expect("allowed"),
        SECRET
    );
    // The function item asks the same host.
    let call = format!("({}) ! parse-xml#1(.)", entity());
    assert_eq!(
        run(&call, &scratch.base(), Some(files())).expect("allowed"),
        SECRET
    );

    // The address is resolved against the static base URI of the call.
    let memory = MemoryResolver::new().with_text("http://example.com/e.ent", "&lt;b/>given");
    let call = format!("parse-xml({})", entity());
    let result = run(&call, "http://example.com/main.xsl", Some(Arc::new(memory)));
    assert_eq!(result.expect("allowed"), "<b/>given");
}

#[test]
fn the_host_hears_the_whole_address_and_says_why_not() {
    let host = Arc::new(Closed::default());
    let call = format!("parse-xml({})", entity());
    let error = run(&call, "file:///s/main.xsl", Some(host.clone())).expect_err("closed");
    assert!(error.message().contains("the host is closed"), "{error}");
    assert_eq!(
        *host.0.lock().expect("no panic"),
        ["entity file:///s/e.ent"]
    );
}

#[test]
fn the_external_subset_of_a_text_is_the_hosts_too() {
    let scratch = Scratch::new();
    let subset = text("SYSTEM &quot;a.dtd&quot;", "");
    let call = format!("concat('[', parse-xml({subset})/a/@b, ']')");
    let unread = run(
        &call,
        &scratch.base(),
        Some(Arc::new(MemoryResolver::new())),
    );
    assert_eq!(unread.expect("a subset may be left unread"), "[]");
    let files = Arc::new(FileResolver::new(&scratch.0).with_external_entities());
    let read = run(&call, &scratch.base(), Some(files));
    assert_eq!(read.expect("allowed"), format!("[{SECRET}]"));
}

/// The parameters of `transform()` that can name a place: none of them gives the inner stylesheet
/// a right of its own.
#[test]
fn a_nested_transformation_reads_through_the_host_only() {
    let scratch = Scratch::new();
    let inner = stylesheet("", &format!("parse-xml({})", entity()))
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    let base = scratch.base();
    let calls = [
        format!("'stylesheet-text': $inner, 'stylesheet-base-uri': '{base}'"),
        format!("'stylesheet-node': parse-xml($inner), 'stylesheet-base-uri': '{base}'"),
        "'stylesheet-text': $inner".to_owned(),
    ];
    for options in calls {
        let outer = stylesheet(
            &format!("<xsl:variable name='inner'>{inner}</xsl:variable>"),
            &format!("transform(map{{{options}, 'source-node': /}})?output"),
        );
        let source = Tree::parse_str("<in/>").expect("well-formed");
        for host in [
            None,
            Some(Arc::new(FileResolver::new(&scratch.0)) as Arc<dyn Resolver>),
        ] {
            let error = compile(&outer, &base, host)
                .expect("valid")
                .transform(&source.root())
                .expect_err("nobody has allowed it");
            assert_eq!(error.code(), Some("FODC0006"), "{options}: {error}");
        }
        let files = Arc::new(FileResolver::new(&scratch.0).with_external_entities());
        let result = compile(&outer, &base, Some(files))
            .expect("valid")
            .transform_to_string(&source.root());
        assert_eq!(result.expect("allowed"), SECRET, "{options}");
    }
}

/// A stylesheet given as a text may refer to entities, as one in a file may.
#[test]
fn the_entities_of_a_stylesheet_text_are_the_hosts() {
    let text = "<!DOCTYPE xsl:stylesheet [<!ENTITY body SYSTEM 'body.ent'>]>\
         <xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:output method='text'/>&body;</xsl:stylesheet>";
    let base = "urn:sheets:main";
    let base = base.replace("urn:sheets:", "http://example.com/");
    let error = compile(text, &base, None).expect_err("nobody gives the entity");
    assert_eq!(error.code(), Some("XTSE0165"), "{error}");
    let host = MemoryResolver::new().with_text(
        "http://example.com/body.ent",
        "<xsl:template match='/'>from the entity</xsl:template>",
    );
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let compiled = compile(text, &base, Some(Arc::new(host))).expect("the host gives it");
    let result = compiled.transform_to_string(&source.root());
    assert_eq!(result.expect("it runs"), "from the entity");
}

/// A host that keeps its modules under names of its own.
#[derive(Debug)]
struct Renaming(MemoryResolver);

impl Resolver for Renaming {
    fn document(&self, uri: &str) -> Option<NodeRef> {
        self.0.document(uri)
    }

    fn resolve_uri(&self, href: &str, _base: Option<&str>) -> String {
        format!("app:{href}")
    }
}

#[test]
fn a_nested_transformation_is_found_where_the_host_says() {
    let module = stylesheet("", "static-base-uri()");
    let host = Arc::new(Renaming(
        MemoryResolver::new().with_document("app:inner.xsl", &module),
    ));
    let call = "transform(map{'stylesheet-location': 'inner.xsl', 'source-node': /})?output";
    let result = run(call, "http://example.com/main.xsl", Some(host.clone()));
    assert_eq!(result.expect("the host has it"), "app:inner.xsl");
    let call = "transform(map{'stylesheet-location': 'inner.xsl', 'source-node': /, \
         'stylesheet-base-uri': 'there'})?output";
    let result = run(call, "http://example.com/main.xsl", Some(host));
    assert_eq!(result.expect("the host has it"), "app:there");
}

/// Every function and instruction that names a resource asks the host, and nobody else.
#[test]
fn everything_that_names_a_resource_asks_the_host() {
    let scratch = Scratch::new();
    let file = format!("file://{}/e.ent", scratch.0.display());
    for (call, asked, code) in [
        ("doc('FILE')", "document", "FODC0002"),
        ("document('FILE')", "document", "FODC0002"),
        ("collection('FILE')", "collection", "FODC0002"),
        ("uri-collection('FILE')", "collection", "FODC0002"),
        ("unparsed-text('FILE')", "text", "FOUT1170"),
        ("unparsed-text-lines('FILE')", "text", "FOUT1170"),
        ("json-doc('FILE')", "text", "FOUT1170"),
        (
            "transform(map{'stylesheet-location': 'FILE', 'source-node': /})?output",
            "stylesheet",
            "FOXT0002",
        ),
    ] {
        let host = Arc::new(Closed::default());
        let call = call.replace("FILE", &file);
        let error = run(&call, &scratch.base(), Some(host.clone())).expect_err("closed");
        assert_eq!(error.code(), Some(code), "{call}: {error}");
        assert!(!error.to_string().contains(SECRET), "{call}: {error}");
        let heard = host.0.lock().expect("no panic");
        let first = format!("{asked} {file}");
        assert_eq!(heard.first(), Some(&first), "{call}");
        assert!(run(&call, &scratch.base(), None).is_err(), "{call}");
    }
    for import in ["include", "import"] {
        let host = Arc::new(Closed::default());
        let text = stylesheet(&format!("<xsl:{import} href='{file}'/>"), "1");
        let error = compile(&text, &scratch.base(), Some(host.clone())).expect_err("closed");
        assert_eq!(error.code(), Some("XTSE0165"), "{error}");
        assert_eq!(
            *host.0.lock().expect("no panic"),
            [format!("stylesheet {file}")]
        );
    }
    // What is written goes to the host as well, not to a file.
    let written = scratch.0.join("out.txt");
    let result = format!(
        "<xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:template match='/'><xsl:result-document href='file://{}'><a/>\
         </xsl:result-document></xsl:template></xsl:stylesheet>",
        written.display()
    );
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let outcome = compile(&result, &scratch.base(), None)
        .expect("valid")
        .transform(&source.root())
        .expect("it runs");
    assert_eq!(outcome.secondary_results().len(), 1);
    assert!(!written.exists());
}

/// The outer transformation may go 20 deep, so one within it may not go deeper.
#[test]
fn a_nested_transformation_has_the_depth_that_is_left() {
    let inner = "&lt;xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         &lt;xsl:param name='n'/>&lt;xsl:template match='/'>\
         &lt;xsl:call-template name='down'>&lt;xsl:with-param name='n' select='$n'/>\
         &lt;/xsl:call-template>&lt;/xsl:template>\
         &lt;xsl:template name='down'>&lt;xsl:param name='n'/>&lt;d>&lt;xsl:if test='$n > 1'>\
         &lt;xsl:call-template name='down'>&lt;xsl:with-param name='n' select='$n - 1'/>\
         &lt;/xsl:call-template>&lt;/xsl:if>&lt;/d>&lt;/xsl:template>&lt;/xsl:stylesheet>";
    let outer = |depth: usize| {
        stylesheet(
            &format!("<xsl:variable name='inner'>{inner}</xsl:variable>"),
            &format!(
                "count(transform(map{{'stylesheet-text': $inner, 'source-node': /, \
                 'stylesheet-params': map{{QName('', 'n'): {depth}}}}})?output//d)"
            ),
        )
    };
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let run = |depth: usize, parameters: &Parameters| {
        compile(&outer(depth), "urn:x:y", None)
            .expect("valid")
            .transform_with(&source.root(), parameters)
            .map(|result| result.into_string())
    };
    let limited = Parameters::new().with_recursion_limit(20);
    assert_eq!(run(10, &limited).expect("within the limit"), "10");
    let error = run(30, &limited).expect_err("deeper than the host allows");
    assert_eq!(error.code(), Some("XTDE0640"), "{error}");
    assert_eq!(run(30, &Parameters::new()).expect("no limit was set"), "30");
}

/// A host that does not accept XSLT 1.0 does not accept it from `transform()` either
/// (XSLT 3.0 §27.4, XTDE0160).
#[test]
fn a_nested_transformation_is_held_to_the_same_language() {
    let inner = "&lt;xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         &lt;xsl:template match='/'>&lt;xsl:value-of select='1'/>&lt;/xsl:template>\
         &lt;/xsl:stylesheet>";
    let outer = stylesheet(
        &format!("<xsl:variable name='inner'>{inner}</xsl:variable>"),
        "transform(map{'stylesheet-text': $inner, 'source-node': /})?output",
    );
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let run = |options: StaticOptions| {
        Stylesheet::compile_str_with(&outer, options)
            .expect("valid")
            .transform_to_string(&source.root())
    };
    assert_eq!(run(StaticOptions::new()).expect("accepted"), "1");
    let error = run(StaticOptions::new().with_backwards_compatibility(false))
        .expect_err("XSLT 1.0 is not accepted");
    assert_eq!(error.code(), Some("XTDE0160"), "{error}");
}

/// The functions the host gives the outer stylesheet are there for one within it too.
#[test]
fn a_nested_transformation_has_the_functions_of_the_host() {
    let inner = "&lt;xsl:stylesheet version='3.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' \
         xmlns:str='http://exslt.org/strings'>&lt;xsl:template match='/'>\
         &lt;xsl:value-of select='str:padding(3, \"ab\")'/>&lt;/xsl:template>\
         &lt;/xsl:stylesheet>";
    let outer = stylesheet(
        &format!("<xsl:variable name='inner'>{inner}</xsl:variable>"),
        "transform(map{'stylesheet-text': $inner, 'source-node': /})?output",
    );
    let source = Tree::parse_str("<in/>").expect("well-formed");
    let run = |options: StaticOptions| {
        Stylesheet::compile_str_with(&outer, options)
            .expect("valid")
            .transform_to_string(&source.root())
    };
    let options = StaticOptions::new().with_functions(oxixml_fn::exslt::registry());
    assert_eq!(run(options).expect("the function is there"), "aba");
    assert!(run(StaticOptions::new()).is_err(), "the host gives none");
}
