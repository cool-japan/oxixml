//! Start tags with many attributes, read with namespace processing: a name given twice is
//! reported the same way however many attributes the tag has, and the attributes are reported
//! in their order with the names they resolve to.

use oxixml_sax::{Attributes, ContentHandler, Handlers, SaxError, XMLReader};

/// Counts on either side of the one past which names are looked up by hash instead of being
/// compared one by one.
const COUNTS: [usize; 6] = [2, 31, 32, 33, 34, 100];

/// Records each attribute of the document element as `{uri}local qname`.
#[derive(Default)]
struct AttributeRecorder(Vec<String>);

impl ContentHandler for AttributeRecorder {
    fn start_element(
        &mut self,
        _uri: Option<&str>,
        _local_name: &str,
        _qname: &str,
        attributes: &Attributes,
    ) -> Result<(), SaxError> {
        if self.0.is_empty() {
            for attribute in attributes.iter() {
                self.0.push(format!(
                    "{{{}}}{} {}",
                    attribute.uri.as_deref().unwrap_or_default(),
                    attribute.local_name,
                    attribute.qname
                ));
            }
        }
        Ok(())
    }
}

/// Reads `xml`, with or without the well-formedness check, returning the attributes of the
/// document element or the error that ended the parse.
fn read(xml: &str, checked: bool) -> Result<Vec<String>, String> {
    let mut reader = XMLReader::new();
    reader.xml_config_mut().check_well_formedness = checked;
    let mut recorder = AttributeRecorder::default();
    let mut handlers = Handlers::new().with_content(&mut recorder);
    reader
        .parse_str(xml, &mut handlers)
        .map_err(|error| error.to_string())?;
    Ok(recorder.0)
}

/// A name given twice in one start tag is reported naming the same attribute, at the same
/// positions, whether the tag has a few attributes or many, with and without the
/// well-formedness check: with the second occurrence early, in the middle and last, and
/// repeating the first, a middle or the latest name before it. A tag of distinct names has its
/// attributes reported in their order.
#[test]
fn a_repeated_attribute_is_reported_alike_in_tags_of_any_width() {
    for count in COUNTS {
        let names: Vec<String> = (0..count).map(|i| format!("a{i}")).collect();
        let tag = |names: &[String]| {
            let mut content = String::from("e");
            let mut starts = Vec::new();
            for name in names {
                content.push(' ');
                starts.push(content.len());
                content.push_str(name);
                content.push_str("='v'");
            }
            (format!("<{content}/>"), starts)
        };
        let (xml, _) = tag(&names);
        let expected: Vec<String> = names
            .iter()
            .map(|name| format!("{{}}{name} {name}"))
            .collect();
        for checked in [false, true] {
            assert_eq!(
                read(&xml, checked),
                Ok(expected.clone()),
                "{count} attributes"
            );
        }
        for at in [1, count / 2, count] {
            for of in [0, at / 2, at - 1] {
                let mut repeated = names.clone();
                repeated.insert(at, names[of].clone());
                let (xml, starts) = tag(&repeated);
                let context = format!("{count} attributes, the one at {of} repeated at {at}");
                let unchecked = read(&xml, false);
                let duplicated = format!(
                    "position {}: duplicated attribute, previous declaration at position {}",
                    starts[at], starts[of]
                );
                assert!(
                    unchecked
                        .as_ref()
                        .is_err_and(|error| error.contains(&duplicated)),
                    "{context}: {unchecked:?}"
                );
                let checked = read(&xml, true);
                let repeated = format!("the attribute `{}` is specified more than once", names[of]);
                assert!(
                    checked
                        .as_ref()
                        .is_err_and(|error| error.contains(&repeated)),
                    "{context}, checked: {checked:?}"
                );
            }
        }
    }
}

/// With the well-formedness check, two attributes whose names differ but whose expanded names
/// are the same, `a:x` and `b:x` with `a` and `b` bound to one namespace name (Namespaces in
/// XML 1.0 §6.3), are reported naming the later of the two, whether the tag has a few
/// attributes or many and wherever the two stand in it. Bound to different namespace names, the
/// two are reported in their place with the namespace names they resolve to.
#[test]
fn attributes_with_one_expanded_name_are_reported_in_tags_of_any_width() {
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
                let checked = read(&xml, true);
                if duplicate {
                    assert!(
                        checked.as_ref().is_err_and(|error| error
                            .contains("the attribute `b:x` is specified more than once")),
                        "{context}: {checked:?}"
                    );
                } else {
                    let mut expected: Vec<String> =
                        (0..count).map(|i| format!("{{}}n{i} n{i}")).collect();
                    expected.insert(second, "{urn:y}x b:x".to_owned());
                    expected.insert(first, "{urn:x}x a:x".to_owned());
                    assert_eq!(checked, Ok(expected), "{context}");
                }
            }
        }
    }
}
