//! `DocumentBuilder::push_attribute` takes the empty namespace name for no
//! namespace, as the attribute it adds does: an attribute pushed with one and
//! an attribute of the same local name pushed with none are the same
//! attribute, in either order, however many attributes the element has and
//! wherever among them the first of the two is.

use oxixml_dom::{BuildError, DocumentBuilder};

/// Pushes `before` other attributes, then `a` with `first`, then `after` other
/// attributes, then `a` again with `second`; returns what the last push gave
/// and the names of the attributes of the finished element.
fn push_twice(
    before: usize,
    after: usize,
    first: Option<&str>,
    second: Option<&str>,
) -> Result<(Result<(), BuildError>, Vec<String>), BuildError> {
    let mut builder = DocumentBuilder::new();
    builder.push_element_start(None, "e")?;
    for i in 0..before {
        builder.push_attribute(None, &format!("b{i}"), "v")?;
    }
    builder.push_attribute(first, "a", "1")?;
    for i in 0..after {
        builder.push_attribute(Some("urn:other"), &format!("c{i}"), "v")?;
    }
    let last = builder.push_attribute(second, "a", "2").map(|_| ());
    builder.push_element_end()?;
    let doc = builder.finish()?;
    let element = doc
        .document_element()
        .ok_or(BuildError::NoDocumentElement)?;
    let names = doc
        .attributes(element)
        .filter_map(|id| doc.attr(id))
        .map(|data| format!("{:?} {}", data.namespace_uri(), data.qualified_name()))
        .collect();
    Ok((last, names))
}

#[test]
fn no_namespace_and_the_empty_namespace_name_are_one() -> Result<(), BuildError> {
    // Below 32 attributes the names are compared one by one; from 33 on, those
    // after the first 32 are looked up in a table, which from 128 on holds the
    // first 32 too. The first `a` is among the first 32, or after them.
    let layouts = [
        (0, 0),
        (0, 10),
        (10, 20),
        (31, 0),
        (0, 40),
        (40, 5),
        (32, 0),
        (0, 140),
        (100, 40),
        (130, 0),
        (127, 0),
    ];
    for (before, after) in layouts {
        for (first, second) in [(None, Some("")), (Some(""), None), (Some(""), Some(""))] {
            let (last, names) = push_twice(before, after, first, second)?;
            assert!(
                matches!(
                    last,
                    Err(BuildError::DuplicateAttribute { ref qualified_name }) if qualified_name == "a"
                ),
                "{before}/{after} {first:?} then {second:?}: {last:?}"
            );
            assert_eq!(names.len(), before + after + 1);
            assert_eq!(
                names.iter().filter(|name| *name == "None a").count(),
                1,
                "{before}/{after} {first:?} then {second:?}"
            );
        }
        // A namespace name that is not empty is another attribute.
        let (last, names) = push_twice(before, after, Some(""), Some("urn:a"))?;
        assert!(last.is_ok(), "{before}/{after}: {last:?}");
        assert_eq!(names.len(), before + after + 2);
    }
    Ok(())
}
