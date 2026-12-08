//! Start tags with many attributes, and elements built with many: a name given twice is
//! reported the same way however many attributes the element has, the attributes keep their
//! order and their positions, and an element being built keeps its own attributes while its
//! children are built.

use oxixml_dom::build::{self, BuilderOptions};
use oxixml_dom::{BuildError, Document, DocumentBuilder, NodeId, TextPosition};

/// The attribute counts on either side of the one past which the builder looks the names of an
/// element's attributes up in a set instead of comparing them one by one.
const COUNTS: [usize; 6] = [2, 31, 32, 33, 34, 100];

/// The qualified names of the attributes of `element`, in order.
fn attribute_names(doc: &Document, element: NodeId) -> Vec<String> {
    doc.attributes(element)
        .filter_map(|attribute| doc.attr(attribute).map(|data| data.qualified_name()))
        .collect()
}

/// A start tag `<e n0='v' n1='v' …/>` holding `names` in order, with where each name begins
/// in it, counted from the `e` as the parser reports it for a name given twice.
fn tag_of(names: &[String]) -> (String, Vec<usize>) {
    let mut content = String::from("e");
    let mut starts = Vec::new();
    for name in names {
        content.push(' ');
        starts.push(content.len());
        content.push_str(name);
        content.push_str("='v'");
    }
    (format!("<{content}/>"), starts)
}

fn error_of(xml: &str, options: &BuilderOptions) -> String {
    match build::parse_str_with(xml, options) {
        Ok(_) => format!("`{xml}` was accepted"),
        Err(error) => error.to_string(),
    }
}

/// A name given twice in one start tag is reported naming the same attribute, at the same
/// positions, whether the tag has a few attributes or many, with and without the
/// well-formedness check: with the second occurrence early, in the middle and last, and
/// repeating the first, a middle or the latest name before it. A tag of distinct names keeps
/// its attributes in their order.
#[test]
fn a_repeated_attribute_is_reported_alike_in_tags_of_any_width() -> Result<(), BuildError> {
    let checked = BuilderOptions::new().with_well_formedness_checks(true);
    for count in COUNTS {
        let names: Vec<String> = (0..count).map(|i| format!("a{i}")).collect();
        for options in [BuilderOptions::new(), checked.clone()] {
            let (xml, _) = tag_of(&names);
            let doc = build::parse_str_with(&xml, &options)?;
            let element = doc.document_element().expect("a document element");
            assert_eq!(attribute_names(&doc, element), names, "{count} attributes");
        }
        for at in [1, count / 2, count] {
            for of in [0, at / 2, at - 1] {
                let mut repeated = names.clone();
                repeated.insert(at, names[of].clone());
                let (xml, starts) = tag_of(&repeated);
                assert_eq!(
                    error_of(&xml, &BuilderOptions::new()),
                    format!(
                        "XML parse error: error while parsing attribute: position {}: \
                         duplicated attribute, previous declaration at position {}",
                        starts[at], starts[of]
                    ),
                    "{count} attributes, the one at {of} repeated at {at}"
                );
                assert_eq!(
                    error_of(&xml, &checked),
                    format!(
                        "XML parse error: not well-formed document: the attribute `{}` is \
                         specified more than once",
                        names[of]
                    ),
                    "{count} attributes, the one at {of} repeated at {at}, checked"
                );
            }
        }
    }
    Ok(())
}

/// Two attributes whose names differ but whose expanded names are the same, `a:x` and `b:x`
/// with `a` and `b` bound to one namespace name (Namespaces in XML 1.0 §6.3), are reported
/// naming the later of the two, with and without the well-formedness check, whether the tag has
/// a few attributes or many and wherever the two stand in it. Bound to different namespace
/// names, the two are both kept.
#[test]
fn attributes_with_one_expanded_name_are_reported_in_tags_of_any_width() -> Result<(), BuildError> {
    let checked = BuilderOptions::new().with_well_formedness_checks(true);
    for count in COUNTS {
        for (first, second) in [
            (0, 1),
            (0, count),
            (count / 2, count / 2 + 1),
            (count - 1, count),
        ] {
            for (b, duplicate) in [("urn:x", true), ("urn:y", false)] {
                let mut attributes: Vec<String> = (0..count).map(|i| format!("n{i}='v'")).collect();
                attributes.insert(second, "b:x='2'".to_owned());
                attributes.insert(first, "a:x='1'".to_owned());
                let xml = format!(
                    "<e xmlns:a='urn:x' xmlns:b='{b}' {}/>",
                    attributes.join(" ")
                );
                let context = format!("{count} attributes, the pair at {first} and {second}, {b}");
                if duplicate {
                    assert_eq!(
                        error_of(&xml, &BuilderOptions::new()),
                        "the attribute \"b:x\" repeats an expanded name already present on the \
                         same element",
                        "{context}"
                    );
                    assert_eq!(
                        error_of(&xml, &checked),
                        "XML parse error: not well-formed document: the attribute `b:x` is \
                         specified more than once",
                        "{context}, checked"
                    );
                } else {
                    for options in [BuilderOptions::new(), checked.clone()] {
                        let doc = build::parse_str_with(&xml, &options)?;
                        let element = doc.document_element().expect("a document element");
                        assert_eq!(doc.attributes(element).len(), count + 4, "{context}");
                    }
                }
            }
        }
    }
    Ok(())
}

/// Each attribute of a wide start tag is located at its name, as in a narrow one.
#[test]
fn the_attributes_of_a_wide_tag_are_located_at_their_names() -> Result<(), BuildError> {
    let names: Vec<String> = (0..100).map(|i| format!("a{i}")).collect();
    let (tag, starts) = tag_of(&names);
    let xml = format!("<r>\n{tag}</r>");
    let doc = build::parse_str_with(&xml, &BuilderOptions::new().with_source_positions(true))?;
    let root = doc.document_element().expect("a document element");
    let element = doc.children(root).last().expect("a child element");
    let positions: Vec<Option<TextPosition>> = doc
        .attributes(element)
        .map(|attribute| doc.source_position(attribute))
        .collect();
    let expected: Vec<Option<TextPosition>> = starts
        .iter()
        .map(|&start| {
            // The tag starts the second line, and `start` counts from the character after `<`.
            let column = u64::try_from(start + 1).ok()?;
            let offset = u64::try_from("<r>\n".len() + start + 1).ok()?;
            Some(TextPosition::new(1, column, offset))
        })
        .collect();
    assert_eq!(positions, expected);
    Ok(())
}

/// The builder refuses an attribute whose expanded name the current element already has,
/// naming it, however many attributes the element has: with the earlier one added before a
/// child of the element was built or after, and with the same local name and namespace under
/// another prefix counting as the same name. The child takes the same names as its parent
/// without complaint, and every element keeps its attributes in the order they were given.
#[test]
fn the_builder_refuses_a_repeated_attribute_however_many_the_element_has() -> Result<(), BuildError>
{
    for count in COUNTS {
        let name = |i: usize| match i % 2 {
            0 => (None, format!("a{i}")),
            _ => (Some("urn:p"), format!("p:a{i}")),
        };
        let mut builder = DocumentBuilder::new();
        let parent = builder.push_element_start(None, "parent")?;
        builder.push_attribute(Some("http://www.w3.org/2000/xmlns/"), "xmlns:p", "urn:p")?;
        let mut expected = vec!["xmlns:p".to_owned()];
        for i in 0..count {
            let (namespace, qualified_name) = name(i);
            builder.push_attribute(namespace, &qualified_name, "v")?;
            expected.push(qualified_name);
            if i == count / 2 {
                let child = builder.push_element_start(None, "child")?;
                for j in 0..count {
                    let (namespace, qualified_name) = name(j);
                    builder.push_attribute(namespace, &qualified_name, "child")?;
                }
                builder.push_element_end()?;
                let names: Vec<String> = (0..count).map(|j| name(j).1).collect();
                assert_eq!(attribute_names(builder.document(), child), names);
            }
        }
        for i in [0, 1, count / 2, count - 1] {
            let (namespace, qualified_name) = name(i);
            let again = match namespace {
                Some(_) => qualified_name.replacen("p:", "q:", 1),
                None => qualified_name,
            };
            let refused = builder.push_attribute(namespace, &again, "w");
            assert!(
                matches!(
                    &refused,
                    Err(BuildError::DuplicateAttribute { qualified_name }) if *qualified_name == again
                ),
                "{count} attributes, the one at {i} repeated: {refused:?}"
            );
        }
        builder.push_attribute(Some("urn:other"), "o:a0", "v")?;
        expected.push("o:a0".to_owned());
        builder.push_element_end()?;
        let doc = builder.finish()?;
        assert_eq!(
            attribute_names(&doc, parent),
            expected,
            "{count} attributes"
        );
    }
    Ok(())
}

#[test]
fn a_builder_prints_the_same_while_it_builds_an_element_with_many_attributes() {
    let render = || -> Result<String, BuildError> {
        let mut builder = DocumentBuilder::new();
        builder.push_element_start(None, "e")?;
        for i in 0..100 {
            builder.push_attribute(None, &format!("n{i}"), "v")?;
        }
        Ok(format!("{builder:?}"))
    };
    let first = render().map_err(|error| error.to_string());
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(first, render().map_err(|error| error.to_string()));
}
