//! What the attribute-list declarations of the internal subset tell the parser about one start
//! tag: the attributes their defaults supply, and the type each written attribute was declared
//! with.
//!
//! Both answers are looked up for every attribute of every start tag, so they take about the
//! same time per attribute however many attributes the tag writes and however many the element
//! type declares: past a small number of names, the lookups go through hash tables instead of
//! comparing names one by one.

use std::collections::{HashMap, HashSet};

use super::dtd::{AttributeDeclaration, DeclaredType};
use oxixml_xml::events::BytesStart;
use oxixml_xml::events::attributes::AttrError;

/// Number of names past which a lookup among the attributes of a start tag, or among the
/// attribute-list declarations of an element type, goes through a hash table instead of
/// comparing names one by one.
const SMALL_NAME_COUNT: usize = 32;

/// The attribute-list declarations of one element type, with what a start tag needs to look up
/// in them: which declarations supply a default value, and, when there are many declarations,
/// where the declaration of each name is.
pub(super) struct DeclaredAttributes {
    /// The declarations, in declaration order.
    list: Vec<AttributeDeclaration>,
    /// Where in `list` the declarations that supply a default value are, in declaration order.
    with_default: Vec<usize>,
    /// Where in `list` the first declaration of each name is, when there are more than
    /// [`SMALL_NAME_COUNT`] declarations.
    by_name: Option<HashMap<Vec<u8>, usize>>,
}

impl DeclaredAttributes {
    pub(super) fn new(list: Vec<AttributeDeclaration>) -> Self {
        let with_default = list
            .iter()
            .enumerate()
            .filter(|(_, declaration)| declaration.default.is_some())
            .map(|(position, _)| position)
            .collect();
        let by_name = (list.len() > SMALL_NAME_COUNT).then(|| {
            let mut by_name = HashMap::with_capacity(list.len());
            for (position, declaration) in list.iter().enumerate() {
                by_name
                    .entry(declaration.name.as_bytes().to_vec())
                    .or_insert(position);
            }
            by_name
        });
        Self {
            list,
            with_default,
            by_name,
        }
    }
}

/// The attributes the declarations of an element supply for a start tag that left them out:
/// the ones with a default value whose name the tag did not write, in declaration order.
///
/// Fails when the attributes of the start tag cannot be read, for an element type with any
/// declaration.
pub(super) fn defaulted_attributes(
    declared: Option<&DeclaredAttributes>,
    start: &BytesStart<'_>,
) -> Result<Vec<AttributeDeclaration>, AttrError> {
    let Some(declared) = declared.filter(|declared| !declared.list.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut written: Vec<&[u8]> = Vec::new();
    for attribute in start.attributes() {
        written.push(attribute?.key.into_inner());
    }
    let written_set: Option<HashSet<&[u8]>> =
        (written.len() > SMALL_NAME_COUNT).then(|| written.iter().copied().collect());
    let is_written = |name: &[u8]| match &written_set {
        Some(set) => set.contains(name),
        None => written.contains(&name),
    };
    Ok(declared
        .with_default
        .iter()
        .filter_map(|&position| declared.list.get(position))
        .filter(|declaration| !is_written(declaration.name.as_bytes()))
        .cloned()
        .collect())
}

/// The type `<!ATTLIST …>` declared for the attribute written as `key`, or `CDATA` when nothing
/// declared it.
///
/// The match is lexical, as [XML 1.0 §3.3](https://www.w3.org/TR/xml/#attdecls) writes it: a
/// declaration of `id` says nothing about an attribute written `p:id`, even where the prefix is
/// bound to no namespace.
pub(super) fn declared_type_of(declared: Option<&DeclaredAttributes>, key: &[u8]) -> DeclaredType {
    let Some(declared) = declared else {
        return DeclaredType::String;
    };
    let declaration = match &declared.by_name {
        Some(by_name) => by_name
            .get(key)
            .and_then(|&position| declared.list.get(position)),
        None => declared
            .list
            .iter()
            .find(|declaration| declaration.name.as_bytes() == key),
    };
    declaration.map_or(DeclaredType::String, |declaration| {
        declaration.declared_type
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `count` declarations `a0`, `a1`, …: every third one an ID, every other one with a
    /// default value.
    fn declarations(count: usize) -> Vec<AttributeDeclaration> {
        (0..count)
            .map(|i| AttributeDeclaration {
                name: format!("a{i}"),
                declared_type: match i % 3 {
                    0 => DeclaredType::Id,
                    1 => DeclaredType::Tokenized,
                    _ => DeclaredType::String,
                },
                default: (i % 2 == 0).then(|| format!("d{i}")),
            })
            .collect()
    }

    fn start_tag(names: &[String]) -> BytesStart<'static> {
        let attributes: String = names.iter().map(|name| format!(" {name}='v'")).collect();
        BytesStart::from_content(format!("e{attributes}"), 1)
    }

    /// The counts on either side of the one past which lookups are hashed.
    fn counts() -> [usize; 6] {
        [
            1,
            SMALL_NAME_COUNT - 1,
            SMALL_NAME_COUNT,
            SMALL_NAME_COUNT + 1,
            SMALL_NAME_COUNT + 2,
            4 * SMALL_NAME_COUNT,
        ]
    }

    /// The declared type of each name is the one of the first declaration of that name, found by
    /// comparing names one by one, whether or not the declarations are many enough to be looked
    /// up by hash; a name nothing declared, or one written with a prefix the declaration did not
    /// write, is `CDATA`.
    #[test]
    fn declared_types_are_those_of_the_first_declaration_of_each_name() {
        for count in counts() {
            let list = declarations(count);
            let declared = DeclaredAttributes::new(list.clone());
            assert_eq!(declared.by_name.is_some(), count > SMALL_NAME_COUNT);
            for i in 0..count + 2 {
                for key in [format!("a{i}"), format!("p:a{i}")] {
                    let expected = list
                        .iter()
                        .find(|declaration| declaration.name == key)
                        .map_or(DeclaredType::String, |declaration| {
                            declaration.declared_type
                        });
                    assert_eq!(
                        declared_type_of(Some(&declared), key.as_bytes()),
                        expected,
                        "{count} declarations, {key}"
                    );
                }
            }
        }
        assert_eq!(declared_type_of(None, b"a0"), DeclaredType::String);
    }

    /// Of two declarations of one name, which the internal subset never keeps but a list built
    /// by hand may hold, the first decides the type either way.
    #[test]
    fn the_first_of_two_declarations_of_a_name_decides_its_type() {
        for count in [SMALL_NAME_COUNT - 1, SMALL_NAME_COUNT + 1] {
            let mut list = declarations(count);
            list.push(AttributeDeclaration {
                name: "a0".to_owned(),
                declared_type: DeclaredType::IdRef,
                default: None,
            });
            let declared = DeclaredAttributes::new(list);
            assert_eq!(
                declared_type_of(Some(&declared), b"a0"),
                DeclaredType::Id,
                "{count} declarations"
            );
        }
    }

    /// The attributes the declarations supply are those with a default value that the start
    /// tag left out, in declaration order, however many the tag writes and the element type
    /// declares, with the written names among the declared ones, past them, or both.
    #[test]
    fn defaults_are_supplied_for_the_declared_attributes_a_tag_leaves_out() -> Result<(), AttrError>
    {
        for count in counts() {
            let list = declarations(count);
            let declared = DeclaredAttributes::new(list.clone());
            for written_count in counts() {
                for offset in [0, count / 2, count] {
                    let written: Vec<String> = (offset..offset + written_count)
                        .map(|i| format!("a{i}"))
                        .collect();
                    let expected: Vec<AttributeDeclaration> = list
                        .iter()
                        .filter(|declaration| {
                            declaration.default.is_some() && !written.contains(&declaration.name)
                        })
                        .cloned()
                        .collect();
                    assert_eq!(
                        defaulted_attributes(Some(&declared), &start_tag(&written))?,
                        expected,
                        "{count} declared, {written_count} written from {offset}"
                    );
                }
            }
        }
        Ok(())
    }

    /// A start tag whose attributes cannot be read is reported when its element type has
    /// declarations, the name given twice being reported however many attributes the tag has,
    /// and passed over when it has none.
    #[test]
    fn an_unreadable_start_tag_is_reported_only_where_declarations_apply() {
        for written_count in [SMALL_NAME_COUNT - 1, SMALL_NAME_COUNT + 1] {
            let mut written: Vec<String> = (0..written_count).map(|i| format!("w{i}")).collect();
            written.push("w0".to_owned());
            let start = start_tag(&written);
            let declared = DeclaredAttributes::new(declarations(3));
            assert!(
                matches!(
                    defaulted_attributes(Some(&declared), &start),
                    Err(AttrError::Duplicated(..))
                ),
                "{written_count} attributes"
            );
            assert_eq!(defaulted_attributes(None, &start), Ok(Vec::new()));
            let none = DeclaredAttributes::new(Vec::new());
            assert_eq!(defaulted_attributes(Some(&none), &start), Ok(Vec::new()));
        }
    }
}
