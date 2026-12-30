//! Regression: an ordinary, well-formed but deeply nested document must not
//! overflow the native stack.
//!
//! `TreeBuilder::materialize`, the `descendant` axis and the string-value walk
//! all used to recurse once per tree level, so a document nested a few thousand
//! elements deep aborted the *process* (an uncatchable stack overflow, not a
//! panic) inside `Tree::parse_str` — taking down everything layered on the XDM
//! tree with it.

use oxixml_infoset::{
    AtomicValue, DEFAULT_MAX_DEPTH, Item, ParseOptions, Sequence, Tree, XdmArray, XdmError, XdmMap,
    XdmNode, deep_equal, descendants,
};

/// Deep enough to blow a default 8 MiB stack many times over with one frame per
/// level, but still a perfectly ordinary document.
const DEPTH: usize = 100_000;

fn deep_document(depth: usize) -> String {
    let mut xml = String::with_capacity(depth * 7 + 1);
    for _ in 0..depth {
        xml.push_str("<a>");
    }
    xml.push('x');
    for _ in 0..depth {
        xml.push_str("</a>");
    }
    xml
}

#[test]
fn a_deeply_nested_document_parses_without_overflowing_the_stack() -> Result<(), XdmError> {
    let tree = Tree::parse_str_with(
        &deep_document(DEPTH),
        ParseOptions::default().max_depth(DEPTH),
    )?;
    let root = tree.root();

    // The string value walks the whole subtree.
    assert_eq!(root.string_value(), "x");

    // So does the `descendant` axis: one element per level, plus the text node.
    assert_eq!(descendants(&root).len(), DEPTH + 1);
    Ok(())
}

#[test]
fn a_shallow_document_is_unaffected() -> Result<(), XdmError> {
    let tree = Tree::parse_str(&deep_document(3))?;
    assert_eq!(tree.root().string_value(), "x");
    assert_eq!(descendants(&tree.root()).len(), 4);
    Ok(())
}

#[test]
fn a_document_deeper_than_the_limit_is_refused() -> Result<(), XdmError> {
    assert!(Tree::parse_str(&deep_document(DEFAULT_MAX_DEPTH)).is_ok());
    let error = Tree::parse_str(&deep_document(DEFAULT_MAX_DEPTH + 1)).expect_err("one too many");
    assert!(error.to_string().contains("ParseOptions::max_depth"));

    let options = ParseOptions::default().max_depth(3);
    assert!(Tree::parse_str_with(&deep_document(3), options.clone()).is_ok());
    assert!(Tree::parse_str_with(&deep_document(4), options.clone()).is_err());

    // What an entity stands for nests in the place where it is referred to.
    let spliced = "<!DOCTYPE a [<!ENTITY e '<b><c/></b>'>]>";
    assert!(Tree::parse_str_with(&format!("{spliced}<a>&e;</a>"), options.clone()).is_ok());
    assert!(Tree::parse_str_with(&format!("{spliced}<a><a>&e;</a></a>"), options).is_err());
    Ok(())
}

#[test]
fn deeply_nested_documents_are_compared_without_overflowing_the_stack() -> Result<(), XdmError> {
    let parse = |xml: &str| {
        Tree::parse_str_with(xml, ParseOptions::default().max_depth(DEPTH))
            .map(|tree| Sequence::from(tree.root()))
    };
    let one = parse(&deep_document(DEPTH))?;
    assert!(deep_equal(&one, &parse(&deep_document(DEPTH))?)?);
    assert!(!deep_equal(&one, &parse(&deep_document(DEPTH - 1))?)?);
    Ok(())
}

/// `[[[… 1, 1], 1], 1]`, or the same of maps with one entry.
fn nested_values(depth: usize, wrap: impl Fn(Sequence) -> Item) -> Sequence {
    let one = || Sequence::from(AtomicValue::integer(1_i64));
    (0..depth).fold(one(), |inner, _| {
        Sequence::from_items([wrap(inner), AtomicValue::integer(1_i64).into()])
    })
}

/// `fold-left(1 to 100000, 1, function($a, $i) { [$a], 1 })` makes such a value without a call
/// that is deep.
#[test]
fn deeply_nested_arrays_and_maps_take_no_stack() -> Result<(), XdmError> {
    let array = |inner| Item::from(XdmArray::from_members([inner]));
    let map = |inner| Item::from(XdmMap::new().put(AtomicValue::string("k"), inner));

    let arrays = nested_values(DEPTH, array);
    assert_eq!(arrays.atomize()?.len(), DEPTH + 1);
    let outer = XdmArray::from_members([arrays.clone()]);
    assert_eq!(outer.flatten().len(), DEPTH + 1);
    assert!(deep_equal(&arrays, &nested_values(DEPTH, array))?);
    assert!(!deep_equal(&arrays, &nested_values(DEPTH - 1, array))?);

    let maps = nested_values(DEPTH, map);
    assert!(deep_equal(&maps, &nested_values(DEPTH, map))?);
    Ok(())
}

/// A copy of an array is an array of its own, though it shares the members at first.
#[test]
fn a_copy_of_an_array_is_not_changed_with_it() -> Result<(), XdmError> {
    let numbers = |range: std::ops::RangeInclusive<i64>| -> XdmArray {
        range.map(AtomicValue::integer).collect()
    };
    let one = || Sequence::from(AtomicValue::integer(1_i64));
    let original = numbers(1..=3);
    assert_eq!(original.clone().append(one()).len(), 4);
    assert_eq!(original.clone().remove(1)?, numbers(2..=3));
    assert_eq!(original.clone().put(3, one())?.get(3)?, &one());
    assert_eq!(original.clone().insert_before(1, one())?.len(), 4);
    assert_eq!(original.clone().reverse().get(3)?, &one());
    assert_eq!(original, numbers(1..=3));
    // However it came to be empty.
    assert_eq!(numbers(1..=1).remove(1)?, XdmArray::new());
    Ok(())
}
