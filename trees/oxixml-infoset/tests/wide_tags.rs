//! Start tags with many attributes, element types with many declared attributes and elements
//! with many namespace declarations: the same documents are accepted and rejected, with the
//! same messages, and the same nodes result, however many there are.

use oxixml_infoset::{NodeRef, Tree, XdmError, XdmNode};

/// Counts on either side of the one past which names are looked up by hash instead of being
/// compared one by one.
const COUNTS: [usize; 6] = [2, 31, 32, 33, 34, 100];

/// The document element of a parsed document.
fn root(xml: &str) -> Result<NodeRef, XdmError> {
    let tree = Tree::parse_str(xml)?;
    tree.document_element()
        .ok_or_else(|| XdmError::new(oxixml_infoset::ErrorCode::Fodc0006, "no document element"))
}

fn error_of(xml: &str) -> String {
    match Tree::parse_str(xml) {
        Ok(_) => format!("`{xml}` was accepted"),
        Err(error) => error.to_string(),
    }
}

/// The attributes of `node` as `(name, value, is_idref)`, the name in Clark notation.
fn attributes(node: &NodeRef) -> Vec<(String, String, bool)> {
    node.attributes()
        .iter()
        .map(|attribute| {
            (
                attribute
                    .node_name()
                    .map_or_else(String::new, |name| name.to_string()),
                attribute.string_value(),
                attribute.is_idref(),
            )
        })
        .collect()
}

/// The namespace nodes of `node` as `(prefix, namespace name)`.
fn namespaces(node: &NodeRef) -> Vec<(String, String)> {
    node.namespaces()
        .iter()
        .map(|namespace| {
            (
                namespace
                    .node_name()
                    .map_or_else(String::new, |name| name.local_name().to_owned()),
                namespace.string_value(),
            )
        })
        .collect()
}

/// A name given twice in one start tag is reported naming it whether the tag has a few
/// attributes or many: with the second occurrence early, in the middle and last, and repeating
/// the first, a middle or the latest name before it. A tag of distinct names keeps its
/// attributes in their order.
#[test]
fn a_repeated_attribute_is_reported_alike_in_tags_of_any_width() -> Result<(), XdmError> {
    for count in COUNTS {
        let names: Vec<String> = (0..count).map(|i| format!("a{i}")).collect();
        let tag = |names: &[String]| {
            let attributes: String = names.iter().map(|name| format!(" {name}='v'")).collect();
            format!("<e{attributes}/>")
        };
        let kept: Vec<String> = attributes(&root(&tag(&names))?)
            .into_iter()
            .map(|(name, _, _)| name)
            .collect();
        assert_eq!(kept, names, "{count} attributes");
        for at in [1, count / 2, count] {
            for of in [0, at / 2, at - 1] {
                let mut repeated = names.clone();
                repeated.insert(at, names[of].clone());
                assert_eq!(
                    error_of(&tag(&repeated)),
                    format!(
                        "[FODC0006] not well-formed document: the attribute `{}` is specified \
                         more than once",
                        names[of]
                    ),
                    "{count} attributes, the one at {of} repeated at {at}"
                );
            }
        }
    }
    Ok(())
}

/// Two attributes whose names differ but whose expanded names are the same, `a:x` and `b:x`
/// with `a` and `b` bound to one namespace name (Namespaces in XML 1.0 §6.3), are reported
/// whether the tag has a few attributes or many and wherever the two stand in it. Bound to
/// different namespace names, the two are both kept.
#[test]
fn attributes_with_one_expanded_name_are_reported_in_tags_of_any_width() -> Result<(), XdmError> {
    for count in COUNTS {
        for (first, second) in [
            (0, 1),
            (0, count),
            (count / 2, count / 2 + 1),
            (count - 1, count),
        ] {
            for (b, duplicate) in [("urn:x", true), ("urn:y", false)] {
                let mut written: Vec<String> = (0..count).map(|i| format!("n{i}='v'")).collect();
                written.insert(second, "b:x='2'".to_owned());
                written.insert(first, "a:x='1'".to_owned());
                let xml = format!("<e xmlns:a='urn:x' xmlns:b='{b}' {}/>", written.join(" "));
                let context = format!("{count} attributes, the pair at {first} and {second}, {b}");
                if duplicate {
                    assert_eq!(
                        error_of(&xml),
                        "[FODC0006] the element already has an attribute named `{urn:x}x`",
                        "{context}"
                    );
                } else {
                    assert_eq!(attributes(&root(&xml)?).len(), count + 2, "{context}");
                }
            }
        }
    }
    Ok(())
}

/// The attributes an element type declares supply their defaults to a start tag that leaves
/// them out, after the attributes it writes, in declaration order, and the declared type of
/// each attribute decides how its value is normalized and whether it refers to an ID, whether
/// the element type declares a few attributes or many and the tag writes a few or many, among
/// the declared ones, past them, or both.
#[test]
fn declarations_apply_alike_however_many_attributes_are_declared() -> Result<(), XdmError> {
    // Every third attribute an `IDREF`, every third one an `NMTOKEN`, the rest `CDATA`; every
    // other one with a default value.
    let declared_type = |i: usize| match i % 3 {
        0 => "IDREF",
        1 => "NMTOKEN",
        _ => "CDATA",
    };
    let normalized = |i: usize, value: &str, declared: bool| match declared && i % 3 != 2 {
        true => value
            .split(' ')
            .filter(|token| !token.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
        false => value.to_owned(),
    };
    for declared_count in COUNTS {
        let mut doctype = String::from("<!DOCTYPE e [<!ATTLIST e");
        for i in 0..declared_count {
            let default = match i % 2 {
                0 => format!("' d{i}  x '"),
                _ => "#IMPLIED".to_owned(),
            };
            doctype.push_str(&format!(" a{i} {} {default}", declared_type(i)));
        }
        doctype.push_str(">]>");
        for written_count in COUNTS {
            for offset in [0, declared_count / 2, declared_count] {
                let written: Vec<usize> = (offset..offset + written_count).collect();
                let tag: String = written
                    .iter()
                    .map(|i| format!(" a{i}=' w{i}  v '"))
                    .collect();
                let xml = format!("{doctype}<e{tag}/>");
                let mut expected: Vec<(String, String, bool)> = written
                    .iter()
                    .map(|&i| {
                        let declared = i < declared_count;
                        (
                            format!("a{i}"),
                            normalized(i, &format!(" w{i}  v "), declared),
                            declared && i % 3 == 0,
                        )
                    })
                    .collect();
                expected.extend(
                    (0..declared_count)
                        .filter(|i| i % 2 == 0 && !written.contains(i))
                        .map(|i| {
                            (
                                format!("a{i}"),
                                normalized(i, &format!(" d{i}  x "), true),
                                i % 3 == 0,
                            )
                        }),
                );
                assert_eq!(
                    attributes(&root(&xml)?),
                    expected,
                    "{declared_count} declared, {written_count} written from {offset}"
                );
            }
        }
    }
    Ok(())
}

/// The namespace bindings in scope on an element with many namespace declarations are those its
/// declarations leave when applied one after another to the ones it inherits: rebinding
/// inherited prefixes, adding new ones, and undeclaring the default namespace, whether the
/// element makes a few declarations or many.
#[test]
fn many_namespace_declarations_leave_the_bindings_applied_one_by_one() -> Result<(), XdmError> {
    let inherited_count = 40;
    let parent: String = (0..inherited_count)
        .map(|i| format!(" xmlns:p{i}='urn:parent:{i}'"))
        .collect();
    for count in COUNTS {
        let child: String = (0..count)
            .map(|i| format!(" xmlns:p{}='urn:child:{i}'", 2 * i))
            .collect();
        let xml = format!("<r xmlns='urn:default'{parent}><c xmlns=''{child}/></r>");
        let mut expected: Vec<(String, String)> = (0..inherited_count)
            .filter(|i| i % 2 == 1 || *i >= 2 * count)
            .map(|i| (format!("p{i}"), format!("urn:parent:{i}")))
            .collect();
        expected.extend((0..count).map(|i| (format!("p{}", 2 * i), format!("urn:child:{i}"))));
        expected.push((
            "xml".to_owned(),
            "http://www.w3.org/XML/1998/namespace".to_owned(),
        ));
        expected.sort();
        let r = root(&xml)?;
        let c = r.children().into_iter().next().expect("a child element");
        assert_eq!(namespaces(&c), expected, "{count} declarations");
    }
    Ok(())
}
