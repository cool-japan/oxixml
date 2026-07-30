//! Unit tests for [`builtins`] — one function per registered name and arity, called
//! through the registry exactly as the evaluator would, not the bare Rust function.

use super::*;
use oxixml_infoset::{Tree, XdmNode};

fn call(local: &str, arguments: &[Sequence]) -> FnResult<Sequence> {
    let registry = builtins();
    let context = FnContext::new();
    let name = ExpandedName::new(Some(FN_NAMESPACE), local);
    let function = registry
        .lookup(&name, arguments.len())
        .ok_or_else(|| type_error(&format!("{local}#{} is not registered", arguments.len())))?;
    function.call(&context, arguments)
}

fn rendered(sequence: &Sequence) -> String {
    sequence
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn the_catalogue_is_populated() {
    let registry = builtins();
    assert!(!registry.is_empty());
    assert!(registry.len() > 100);
    assert!(registry.contains(&ExpandedName::new(Some(FN_NAMESPACE), "abs"), 1));
    assert!(!registry.contains(&ExpandedName::new(Some(FN_NAMESPACE), "abs"), 2));
    assert!(registry.names().count() == registry.len());
}

#[test]
fn lookup_returns_a_callable_function_item() -> FnResult<()> {
    let registry = builtins();
    let context = FnContext::new();
    let abs = registry
        .lookup(&ExpandedName::new(Some(FN_NAMESPACE), "abs"), 1)
        .ok_or_else(|| type_error("fn:abs#1"))?;
    assert_eq!(abs.arity(), 1);
    let result = abs.call(&context, &[Sequence::from(AtomicValue::integer(-3_i64))])?;
    assert_eq!(rendered(&result), "3");
    Ok(())
}

#[test]
fn string_functions_through_the_registry() -> FnResult<()> {
    assert_eq!(
        rendered(&call(
            "concat",
            &[
                Sequence::from(AtomicValue::string("a")),
                Sequence::from(AtomicValue::string("b")),
            ]
        )?),
        "ab"
    );
    assert_eq!(
        rendered(&call(
            "upper-case",
            &[Sequence::from(AtomicValue::string("abc"))]
        )?),
        "ABC"
    );
    assert_eq!(
        rendered(&call(
            "substring",
            &[
                Sequence::from(AtomicValue::string("metadata")),
                Sequence::from(AtomicValue::integer(4_i64)),
                Sequence::from(AtomicValue::integer(3_i64)),
            ]
        )?),
        "ada"
    );
    assert_eq!(
        rendered(&call(
            "tokenize",
            &[Sequence::from(AtomicValue::string(" a  b "))]
        )?),
        "a,b"
    );
    Ok(())
}

#[test]
fn sequence_functions_through_the_registry() -> FnResult<()> {
    let items = Sequence::from_iter([1_i64, 2, 3].map(AtomicValue::integer));
    assert_eq!(rendered(&call("count", std::slice::from_ref(&items))?), "3");
    assert_eq!(
        rendered(&call("reverse", std::slice::from_ref(&items))?),
        "3,2,1"
    );
    assert_eq!(rendered(&call("sum", std::slice::from_ref(&items))?), "6");
    assert_eq!(rendered(&call("avg", std::slice::from_ref(&items))?), "2");
    assert_eq!(rendered(&call("max", &[items])?), "3");
    Ok(())
}

#[test]
fn node_functions_through_the_registry() -> Result<(), Box<dyn std::error::Error>> {
    let tree = Tree::parse_str("<a><b/></a>")?;
    let root = Sequence::from(tree.document_element().ok_or("no root")?);
    assert_eq!(
        rendered(&call("local-name", std::slice::from_ref(&root))?),
        "a"
    );
    assert_eq!(
        rendered(&call("has-children", std::slice::from_ref(&root))?),
        "true"
    );
    assert_eq!(rendered(&call("serialize", &[root])?), "<a><b/></a>");
    Ok(())
}

#[test]
fn map_and_array_functions_through_the_registry() -> FnResult<()> {
    let registry = builtins();
    let context = FnContext::new();
    let map = XdmMap::new().put(
        AtomicValue::string("k"),
        Sequence::from(AtomicValue::integer(1_i64)),
    );
    let size = registry
        .lookup(&ExpandedName::new(Some(maps::MAP_NAMESPACE), "size"), 1)
        .ok_or_else(|| type_error("map:size#1"))?;
    assert_eq!(
        rendered(&size.call(&context, &[Sequence::singleton(Item::from(map))])?),
        "1"
    );

    let array = XdmArray::from_iter([AtomicValue::integer(1_i64), AtomicValue::integer(2_i64)]);
    let get = registry
        .lookup(&ExpandedName::new(Some(arrays::ARRAY_NAMESPACE), "get"), 2)
        .ok_or_else(|| type_error("array:get#2"))?;
    assert_eq!(
        rendered(&get.call(
            &context,
            &[
                Sequence::singleton(Item::from(array)),
                Sequence::from(AtomicValue::integer(2_i64)),
            ]
        )?),
        "2"
    );
    Ok(())
}

#[test]
fn fn_error_always_raises() {
    let raised = call("error", &[]).expect_err("fn:error raises");
    assert!(raised.is(FnErrorCode::Foer0000));
}

#[test]
fn parse_xml_and_serialize_round_trip() -> FnResult<()> {
    let parsed = call(
        "parse-xml",
        &[Sequence::from(AtomicValue::string("<a b='1'/>"))],
    )?;
    assert_eq!(rendered(&call("serialize", &[parsed])?), r#"<a b="1"/>"#);
    Ok(())
}

#[test]
fn copy_of_maps_a_mixed_sequence_leaving_atomic_values_untouched()
-> Result<(), Box<dyn std::error::Error>> {
    // copy-of-010 (nodes) / copy-of-011 (an atomic value), through the actual registered
    // one-argument fn:copy-of, not just the bare `nodes::copy_of` helper.
    let tree = Tree::parse_str("<r><a x='1'/><a x='2'/></r>")?;
    let root = tree.document_element().ok_or("no root")?;
    let originals = root.children();
    let mixed = Sequence::from_items(
        originals
            .iter()
            .cloned()
            .map(Item::Node)
            .chain([Item::from(AtomicValue::integer(17_i64))]),
    );

    let copied = call("copy-of", std::slice::from_ref(&mixed))?;
    assert_eq!(copied.len(), 3);
    // The trailing atomic value passes straight through (`rendered` prints each item's
    // string value, empty for a childless, text-less element — the two node items).
    assert_eq!(rendered(&copied), ",,17");

    for (index, original) in originals.iter().enumerate() {
        let Some(Item::Node(copy)) = copied.iter().nth(index).cloned() else {
            return Err(format!("item {index} of the copy is not a node").into());
        };
        assert_ne!(&copy, original, "copy-of gives every node a fresh identity");
        assert_eq!(
            copy.attributes()[0].string_value(),
            original.attributes()[0].string_value()
        );
    }
    Ok(())
}

#[test]
fn copy_of_zero_length_sequence_and_arity_are_registered() {
    let registry = builtins();
    for local in ["copy-of", "snapshot"] {
        assert!(
            registry.contains(&ExpandedName::new(Some(FN_NAMESPACE), local), 1),
            "fn:{local}#1 should be registered"
        );
    }
    // Neither has a zero-argument entry *here*: that form needs the dynamic context, and is
    // registered by whichever host (this crate's only one is `oxixml-xslt`) supplies it.
    for local in ["copy-of", "snapshot"] {
        assert!(
            !registry.contains(&ExpandedName::new(Some(FN_NAMESPACE), local), 0),
            "fn:{local}#0 should not be registered in the context-free library"
        );
    }
}

#[test]
fn snapshot_through_the_registry_keeps_the_ancestor_path() -> Result<(), Box<dyn std::error::Error>>
{
    let tree = Tree::parse_str("<a x='1'><b/><c/></a>")?;
    let root = tree.document_element().ok_or("no root")?;
    let c = root.children()[1].clone();

    let copied = call("snapshot", &[Sequence::from(c.clone())])?;
    let Some(Item::Node(copy)) = copied.first() else {
        return Err("expected a single node".into());
    };
    assert_ne!(copy, &c);
    let parent = copy.parent().ok_or("the ancestor was kept")?;
    assert_eq!(parent.attributes()[0].string_value(), "1");
    assert_eq!(parent.children().len(), 1, "b is excluded");
    Ok(())
}
