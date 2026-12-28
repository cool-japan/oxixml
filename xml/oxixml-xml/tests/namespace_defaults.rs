//! Namespace declarations that a document type declaration supplies.
//!
//! XML 1.0 §3.3.2 has a processor act as if a start tag had written each
//! attribute with a declared default that it leaves out, and Namespaces in XML
//! §3 lets a namespace declaration be provided "directly or by default". The
//! internal subset is read by [`NsReader`] itself while it checks
//! well-formedness; what an external subset declares is supplied by the program
//! through [`NamespaceResolver::add_default`].

use oxixml_xml::errors::Error;
use oxixml_xml::events::{BytesStart, Event};
use oxixml_xml::name::{
    Namespace, NamespaceError, NamespaceResolver, PrefixDeclaration, QName, ResolveResult,
};
use oxixml_xml::reader::NsReader;

type TestResult = Result<(), Error>;

/// The name and namespace of every element of `document`, in document order.
/// `supply` is run on the resolver after the document type declaration.
fn elements(
    document: &str,
    checked: bool,
    supply: impl Fn(&mut NamespaceResolver) -> Result<(), NamespaceError>,
) -> Result<Vec<(String, String)>, Error> {
    let mut reader = NsReader::from_str(document);
    reader.config_mut().check_well_formedness = checked;
    let mut found = Vec::new();
    loop {
        let (namespace, event) = reader.read_resolved_event()?;
        let namespace = match namespace {
            ResolveResult::Bound(Namespace(uri)) => String::from_utf8_lossy(uri).into_owned(),
            other => format!("{other:?}"),
        };
        match event {
            Event::DocType(_) => supply(reader.resolver_mut())?,
            Event::Start(e) | Event::Empty(e) => {
                found.push((String::from_utf8_lossy(e.name().0).into_owned(), namespace));
            }
            Event::Eof => {
                assert_eq!(reader.resolver().level(), 0);
                return Ok(found);
            }
            _ => {}
        }
    }
}

/// Supplies nothing.
fn nothing(_: &mut NamespaceResolver) -> Result<(), NamespaceError> {
    Ok(())
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |&(name, uri): &(&str, &str)| (name.to_owned(), uri.to_owned());
    expected.iter().map(owned).collect()
}

#[test]
fn a_declaration_of_the_internal_subset_binds_its_prefix() -> TestResult {
    let document = r#"<!DOCTYPE fo:root [
        <!ATTLIST fo:root xmlns:fo CDATA #FIXED "urn:fo" xmlns CDATA 'urn:d'>
    ]><fo:root><fo:a/><b/></fo:root>"#;
    assert_eq!(
        elements(document, true, nothing)?,
        pairs(&[("fo:root", "urn:fo"), ("fo:a", "urn:fo"), ("b", "urn:d")])
    );
    Ok(())
}

/// XML 1.0 §3.3: "When more than one definition is provided for the same
/// attribute of a given element type, the first declaration is binding"; one
/// without a default value counts as well.
#[test]
fn the_first_declaration_holds() -> TestResult {
    let document = r#"<!DOCTYPE a [
        <!ATTLIST a xmlns CDATA "urn:first" xmlns:p CDATA #IMPLIED>
        <!ATTLIST a xmlns CDATA "urn:second" xmlns:p CDATA "urn:p">
    ]><a/>"#;
    assert_eq!(
        elements(document, true, nothing)?,
        pairs(&[("a", "urn:first")])
    );
    let prefixed = document.replace("<a/>", "<a><p:b/></a>");
    assert!(matches!(
        elements(&prefixed, true, nothing),
        Err(Error::Namespace(NamespaceError::UnknownPrefix(prefix))) if prefix == b"p"
    ));
    Ok(())
}

/// XML 1.0 §3.3.3: the value of an attribute of a type other than `CDATA` has
/// the white space around it dropped, and references are replaced in any.
#[test]
fn the_value_is_normalized() -> TestResult {
    let document = r#"<!DOCTYPE a [
        <!ATTLIST a xmlns NMTOKEN "  urn:&#x61; ">
        <!ATTLIST b xmlns CDATA "urn:&amp;b">
    ]><a><b/></a>"#;
    assert_eq!(
        elements(document, true, nothing)?,
        pairs(&[("a", "urn:a"), ("b", "urn:&b")])
    );
    Ok(())
}

#[test]
fn a_program_supplies_the_declarations_of_an_external_subset() -> TestResult {
    let document = "<!DOCTYPE fo:root SYSTEM 'fo.dtd'><fo:root><fo:a x='1'/></fo:root>";
    assert!(matches!(
        elements(document, true, nothing),
        Err(Error::Namespace(NamespaceError::UnknownPrefix(prefix))) if prefix == b"fo"
    ));
    let supply = |resolver: &mut NamespaceResolver| {
        resolver.add_default(
            QName(b"fo:root"),
            PrefixDeclaration::Named(b"fo"),
            Namespace(b"urn:fo"),
        )
    };
    for checked in [true, false] {
        assert_eq!(
            elements(document, checked, supply)?,
            pairs(&[("fo:root", "urn:fo"), ("fo:a", "urn:fo")])
        );
    }
    Ok(())
}

/// What is supplied can be asked for, by the name of the element.
#[test]
fn the_defaults_of_an_element_are_listed_in_order() -> TestResult {
    let mut resolver = NamespaceResolver::default();
    for (element, prefix, uri) in [("a", "p", "urn:1"), ("b", "p", "urn:2"), ("a", "q", "")] {
        resolver.add_default(
            QName(element.as_bytes()),
            PrefixDeclaration::Named(prefix.as_bytes()),
            Namespace(uri.as_bytes()),
        )?;
    }
    let of = |element: &str| {
        resolver
            .defaults_of(QName(element.as_bytes()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of("a"),
        [
            (PrefixDeclaration::Named(b"p"), Namespace(b"urn:1")),
            (PrefixDeclaration::Named(b"q"), Namespace(b"")),
        ]
    );
    assert_eq!(
        of("b"),
        [(PrefixDeclaration::Named(b"p"), Namespace(b"urn:2"))]
    );
    assert_eq!(of("c"), []);
    Ok(())
}

/// The internal subset is read before the external one, so its declarations are
/// the first (XML 1.0 §2.8).
#[test]
fn the_internal_subset_wins_over_what_is_supplied() -> TestResult {
    let document = "<!DOCTYPE a SYSTEM 'a.dtd' [<!ATTLIST a xmlns CDATA 'urn:internal'>]><a/>";
    let supply = |resolver: &mut NamespaceResolver| {
        resolver.add_default(
            QName(b"a"),
            PrefixDeclaration::Default,
            Namespace(b"urn:external"),
        )
    };
    assert_eq!(
        elements(document, true, supply)?,
        pairs(&[("a", "urn:internal")])
    );
    Ok(())
}

#[test]
fn a_written_declaration_wins_over_a_default() -> TestResult {
    let document = r#"<!DOCTYPE a [<!ATTLIST a xmlns:p CDATA "urn:default" xmlns CDATA "urn:d">]>
        <a><a xmlns:p="urn:written"><p:b/></a><p:b/><a xmlns=""><c/></a></a>"#;
    assert_eq!(
        elements(document, true, nothing)?,
        pairs(&[
            ("a", "urn:d"),
            ("a", "urn:d"),
            ("p:b", "urn:written"),
            ("p:b", "urn:default"),
            ("a", "Unbound"),
            ("c", "Unbound"),
        ])
    );
    Ok(())
}

/// Attributes resolve through a supplied prefix, and two that it makes the same
/// are a duplicate (Namespaces in XML §6.3).
#[test]
fn attributes_see_a_default() {
    let document = r#"<!DOCTYPE a [
        <!ATTLIST a xmlns:p CDATA "urn:p" xmlns:q CDATA "urn:p">
    ]><a p:x="1" q:x="2"/>"#;
    assert!(matches!(
        elements(document, true, nothing),
        Err(Error::NotWellFormed(
            oxixml_xml::errors::WellFormedError::DuplicateAttribute(name)
        )) if name == "q:x"
    ));
}

/// The bindings of elements that are open when a default is supplied stay what
/// they were, and so do those of the element after them.
#[test]
fn supplying_inside_a_document_moves_no_binding() -> TestResult {
    let mut resolver = NamespaceResolver::default();
    resolver.push(&BytesStart::from_content("r xmlns:o='urn:open'", 1))?;
    resolver.add_default(
        QName(b"e"),
        PrefixDeclaration::Named(b"p"),
        Namespace(b"urn:p"),
    )?;
    let bound = |resolver: &NamespaceResolver, prefix: &str| {
        let name = format!("{prefix}:x");
        format!("{:?}", resolver.resolve_element(QName(name.as_bytes())).0)
    };
    assert_eq!(bound(&resolver, "o"), r#"Bound(Namespace("urn:open"))"#);
    assert_eq!(bound(&resolver, "p"), r#"Unknown("p")"#);
    for _ in 0..2 {
        resolver.push(&BytesStart::from_content("e xmlns:w='urn:w'", 1))?;
        assert_eq!(bound(&resolver, "o"), r#"Bound(Namespace("urn:open"))"#);
        assert_eq!(bound(&resolver, "p"), r#"Bound(Namespace("urn:p"))"#);
        assert_eq!(bound(&resolver, "w"), r#"Bound(Namespace("urn:w"))"#);
        resolver.pop();
        assert_eq!(bound(&resolver, "p"), r#"Unknown("p")"#);
        assert_eq!(bound(&resolver, "o"), r#"Bound(Namespace("urn:open"))"#);
    }
    Ok(())
}

/// Defaults count towards the declarations one start tag may make, as they
/// would written out; those a tag overrides count once.
#[test]
fn defaults_count_towards_the_limit_on_declarations() -> TestResult {
    let declared: String = (0..256)
        .map(|n| format!(" xmlns:p{n} CDATA 'urn:{n}'"))
        .collect();
    let document = |tag: &str| format!("<!DOCTYPE a [<!ATTLIST a{declared}>]><{tag}/>");
    assert_eq!(
        elements(&document("a xmlns:p0='urn:w'"), true, nothing)?,
        pairs(&[("a", "Unbound")])
    );
    assert!(matches!(
        elements(&document("a xmlns:q='urn:w'"), true, nothing),
        Err(Error::Namespace(NamespaceError::TooManyDeclarations(256)))
    ));
    Ok(())
}

#[test]
fn a_default_may_not_bind_a_reserved_name() {
    let document = |declaration: &str| format!("<!DOCTYPE a [<!ATTLIST a {declaration}>]><a/>");
    assert!(matches!(
        elements(&document("xmlns:xml CDATA 'urn:a'"), true, nothing),
        Err(Error::Namespace(NamespaceError::InvalidXmlPrefixBind(uri))) if uri == b"urn:a"
    ));
    assert!(matches!(
        elements(&document("xmlns:xmlns CDATA 'urn:a'"), true, nothing),
        Err(Error::Namespace(NamespaceError::InvalidXmlnsPrefixBind(uri))) if uri == b"urn:a"
    ));
    assert!(matches!(
        elements(
            &document("xmlns:p CDATA 'http://www.w3.org/2000/xmlns/'"),
            true,
            nothing
        ),
        Err(Error::Namespace(NamespaceError::InvalidPrefixForXmlns(prefix))) if prefix == b"p"
    ));
}

/// Nesting is bounded as it was, on the 2 MiB stack of a thread, and closing the
/// scopes gives the memory of the shared bindings back once.
#[test]
fn nested_elements_with_defaults_stay_bounded() -> Result<(), String> {
    let deep = |levels: usize| {
        format!(
            "<!DOCTYPE a [<!ATTLIST a xmlns:p CDATA 'urn:p'>]>{}{}",
            "<a>".repeat(levels),
            "</a>".repeat(levels)
        )
    };
    let run = move || {
        let allowed = elements(&deep(1_024), true, nothing).map(|found| found.len());
        let refused = elements(&deep(1_025), true, nothing).map(|found| found.len());
        (
            allowed.map_err(|error| error.to_string()),
            matches!(
                refused,
                Err(Error::Namespace(NamespaceError::TooDeeplyNested(1_024)))
            ),
        )
    };
    let outcome = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(run)
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_| "the thread panicked".to_owned())?;
    assert_eq!(outcome, (Ok(1_024), true));
    Ok(())
}
