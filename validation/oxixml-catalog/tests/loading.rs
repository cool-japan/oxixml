//! What a catalog does with the catalogs that it names: each is loaded once, and one that cannot
//! be used is reported.

use std::cell::RefCell;
use std::collections::HashMap;

use oxixml_catalog::{
    Catalog, CatalogError, CatalogLoader, MAX_CATALOGS, MAX_DELEGATE_DEPTH, UnusableCatalog,
};

const ROOT: &str = "http://example.org/catalog.xml";

fn catalog(entries: &str) -> String {
    format!(r#"<catalog xmlns="urn:oasis:names:tc:entity:xmlns:xml:catalog">{entries}</catalog>"#)
}

/// Serves `documents`, and records what it is asked and told.
#[derive(Default)]
struct Recorder {
    documents: HashMap<&'static str, String>,
    requested: RefCell<Vec<String>>,
    unusable: RefCell<Vec<String>>,
}

impl CatalogLoader for Recorder {
    fn load(&self, uri: &str) -> Option<String> {
        self.requested.borrow_mut().push(uri.to_owned());
        self.documents.get(uri).cloned()
    }

    fn unusable(&self, uri: &str, reason: &UnusableCatalog) {
        self.unusable.borrow_mut().push(format!("{uri}: {reason}"));
    }
}

#[test]
fn a_catalog_that_another_one_names_is_loaded_once() -> Result<(), CatalogError> {
    let loader = Recorder {
        documents: HashMap::from([
            (
                "http://example.org/next.xml",
                catalog(r#"<uri name="urn:a" uri="a.xml"/>"#),
            ),
            (
                "http://example.org/delegate.xml",
                catalog(r#"<uri name="urn:d:b" uri="b.xml"/>"#),
            ),
        ]),
        ..Recorder::default()
    };
    let root = Catalog::parse(
        &catalog(
            r#"<nextCatalog catalog="next.xml"/>
               <delegateURI uriStartString="urn:d:" catalog="delegate.xml"/>"#,
        ),
        ROOT,
    )?;
    let copy = root.clone();
    for catalog in [&root, &copy, &root] {
        for (uri, expected) in [
            ("urn:a", Some("http://example.org/a.xml")),
            ("urn:d:b", Some("http://example.org/b.xml")),
            ("urn:c", None),
        ] {
            assert_eq!(
                catalog.resolve_uri_with(uri, Some(&loader)).as_deref(),
                expected
            );
        }
    }
    let once = [
        "http://example.org/next.xml",
        "http://example.org/delegate.xml",
    ];
    assert_eq!(*loader.requested.borrow(), once);
    assert!(loader.unusable.borrow().is_empty());
    // Without a loader nothing but the catalog itself is consulted, loaded or not.
    assert_eq!(root.resolve_uri("urn:a"), None);

    copy.forget_loaded();
    assert!(root.resolve_uri_with("urn:a", Some(&loader)).is_some());
    assert_eq!(loader.requested.borrow().len(), 3);
    Ok(())
}

#[test]
fn a_catalog_that_cannot_be_used_is_reported_and_passed_over() -> Result<(), CatalogError> {
    let loader = Recorder {
        documents: HashMap::from([
            ("http://example.org/broken.xml", "<catalog".to_owned()),
            ("http://example.org/other.xml", "<other/>".to_owned()),
            (
                "http://example.org/good.xml",
                catalog(r#"<system systemId="urn:a" uri="a.dtd"/>"#),
            ),
        ]),
        ..Recorder::default()
    };
    let root = Catalog::parse(
        &catalog(
            r#"<nextCatalog catalog="missing.xml"/><nextCatalog catalog="broken.xml"/>
               <nextCatalog catalog="other.xml"/><nextCatalog catalog="good.xml"/>"#,
        ),
        ROOT,
    )?;
    for lookup in 1..=2 {
        assert_eq!(
            root.resolve_system_with("urn:a", Some(&loader)).as_deref(),
            Some("http://example.org/a.dtd")
        );
        let unusable = loader.unusable.borrow();
        assert_eq!(unusable.len(), 3 * lookup);
        for (told, start) in unusable.iter().skip(3 * (lookup - 1)).zip([
            "http://example.org/missing.xml: it is not available",
            "http://example.org/broken.xml: it is not a catalog: malformed catalog XML: ",
            "http://example.org/other.xml: it is not a catalog: the document has no `catalog`",
        ]) {
            assert!(told.starts_with(start), "{told}");
        }
    }
    // What is not there may be there next time. What is malformed has been loaded.
    let asked = |name: &str| {
        let requested = loader.requested.borrow();
        requested.iter().filter(|uri| uri.ends_with(name)).count()
    };
    assert_eq!(asked("missing.xml"), 2);
    assert_eq!(asked("broken.xml"), 1);
    assert_eq!(asked("good.xml"), 1);
    Ok(())
}

/// Answers for every `chain:N` with a catalog whose `entry` names `chain:N+1`.
struct Chain {
    entry: &'static str,
    unusable: RefCell<Vec<String>>,
}

impl CatalogLoader for Chain {
    fn load(&self, uri: &str) -> Option<String> {
        let index: usize = uri.strip_prefix("chain:")?.parse().ok()?;
        Some(catalog(
            &self.entry.replace("NEXT", &format!("chain:{}", index + 1)),
        ))
    }

    fn unusable(&self, uri: &str, reason: &UnusableCatalog) {
        self.unusable.borrow_mut().push(format!("{uri}: {reason}"));
    }
}

#[test]
fn a_chain_without_an_end_is_given_up_and_reported() -> Result<(), CatalogError> {
    for (entry, last, reason) in [
        (
            r#"<nextCatalog catalog="NEXT"/>"#,
            MAX_CATALOGS - 1,
            format!("one lookup considers no more than {MAX_CATALOGS} catalogs"),
        ),
        (
            r#"<delegateURI uriStartString="urn:" catalog="NEXT"/>"#,
            MAX_DELEGATE_DEPTH,
            format!("one lookup follows no more than {MAX_DELEGATE_DEPTH} delegations"),
        ),
    ] {
        let loader = Chain {
            entry,
            unusable: RefCell::default(),
        };
        let root = Catalog::parse(&catalog(&entry.replace("NEXT", "chain:0")), ROOT)?;
        assert_eq!(root.resolve_uri_with("urn:a", Some(&loader)), None);
        assert_eq!(
            *loader.unusable.borrow(),
            [format!("chain:{last}: {reason}")]
        );
    }
    Ok(())
}
