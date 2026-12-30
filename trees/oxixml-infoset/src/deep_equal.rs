//! [`deep_equal`] — the `fn:deep-equal` relation of
//! [XPath and XQuery Functions and Operators 3.1 §14.2.3](https://www.w3.org/TR/xpath-functions-31/#func-deep-equal).

use crate::atomic::{AtomicValue, atomic_equal_with_collation, compare_strings};
use crate::error::{ErrorCode, XdmError};
use crate::item::Item;
use crate::node::{NodeKind, NodeRef, XdmNode};
use crate::sequence::Sequence;
use std::cmp::Ordering;

/// `fn:deep-equal` on two sequences, under the default (codepoint) collation.
///
/// See [`deep_equal_with_collation`] for the rules.
///
/// # Errors
///
/// Propagates whatever [`XdmNode::typed_value`] raises while atomizing an attribute.
pub fn deep_equal(left: &Sequence, right: &Sequence) -> Result<bool, XdmError> {
    deep_equal_with_collation(left, right, None)
}

/// `fn:deep-equal` on two sequences.
///
/// Two sequences are deep-equal when they have the same length and their items are pairwise
/// deep-equal. Two items are deep-equal according to their kinds:
///
/// * **two atomic values** — when `eq` says they are equal, or when both are `NaN`. Values whose
///   types are not comparable are simply *not* deep-equal; unlike `eq`, this function never
///   raises a type error for them. `xs:untypedAtomic` compares as `xs:string`.
/// * **two elements** — when their names match, their attributes match as *sets* (each
///   attribute of one having a same-named, deep-equal counterpart in the other), their `nilled`
///   properties match, and their children — **ignoring comments and processing instructions** —
///   are pairwise deep-equal. Namespace nodes, base URIs, and type annotations are not
///   compared.
/// * **two documents** — like elements, but with no name and no attributes.
/// * **two attributes** — when their names match and their typed values are deep-equal.
/// * **two processing instructions** — when their targets and their contents match.
/// * **two texts or two comments** — when their string values match under the collation.
/// * **two namespace nodes** — when their prefixes match and their URIs match under the
///   collation.
/// * **two arrays** — when they have the same size and their members are pairwise deep-equal.
/// * **two maps** — when they have the same size and every key of one is a key of the other
///   (in the [`same_key`](crate::same_key) sense) bound to a deep-equal value.
/// * **items of different kinds** — never.
///
/// # Errors
///
/// Propagates whatever [`XdmNode::typed_value`] raises while atomizing an attribute — for a
/// schema-aware store, [`ErrorCode::Foty0012`].
///
/// # Examples
///
/// ```
/// use oxixml_infoset::{deep_equal, Sequence, Tree, XdmNode};
///
/// // Comments and processing instructions are ignored inside elements...
/// let plain = Tree::parse_str("<a><b>x</b></a>")?;
/// let noisy = Tree::parse_str("<a><!--note--><b>x</b><?pi data?></a>")?;
/// assert!(deep_equal(
///     &Sequence::from(plain.document_element().expect("root")),
///     &Sequence::from(noisy.document_element().expect("root")),
/// )?);
///
/// // ...but attribute order is not significant, and attribute values are.
/// let one = Tree::parse_str(r#"<a p="1" q="2"/>"#)?;
/// let two = Tree::parse_str(r#"<a q="2" p="1"/>"#)?;
/// let three = Tree::parse_str(r#"<a q="2" p="9"/>"#)?;
/// assert!(deep_equal(
///     &Sequence::from(one.document_element().expect("root")),
///     &Sequence::from(two.document_element().expect("root")),
/// )?);
/// assert!(!deep_equal(
///     &Sequence::from(one.document_element().expect("root")),
///     &Sequence::from(three.document_element().expect("root")),
/// )?);
/// # Ok::<(), oxixml_infoset::XdmError>(())
/// ```
pub fn deep_equal_with_collation(
    left: &Sequence,
    right: &Sequence,
    collation: Option<&str>,
) -> Result<bool, XdmError> {
    Comparison::new(collation).run(|comparison| Ok(comparison.sequences(left, right)))
}

/// `fn:deep-equal` on two single items.
///
/// # Errors
///
/// Propagates whatever [`XdmNode::typed_value`] raises while atomizing an attribute.
pub fn deep_equal_items(
    left: &Item,
    right: &Item,
    collation: Option<&str>,
) -> Result<bool, XdmError> {
    Comparison::new(collation).run(|comparison| comparison.items(left, right))
}

/// A comparison in progress. Trees, arrays and maps can be nested as deep as their maker likes, so
/// what is being compared is kept here and not on the stack.
struct Comparison<'a> {
    collation: Option<&'a str>,
    open: Vec<Pairs<'a>>,
}

/// Values that are compared one with one.
enum Pairs<'a> {
    Items(std::iter::Zip<std::slice::Iter<'a, Item>, std::slice::Iter<'a, Item>>),
    Sequences(std::vec::IntoIter<(&'a Sequence, &'a Sequence)>),
    Nodes(std::iter::Zip<std::vec::IntoIter<NodeRef>, std::vec::IntoIter<NodeRef>>),
}

impl<'a> Comparison<'a> {
    fn new(collation: Option<&'a str>) -> Self {
        Self {
            collation,
            open: Vec::new(),
        }
    }

    /// Makes the comparison `start` and those it leads to. Every method that compares answers
    /// `false` when the values differ, and otherwise leaves what they hold in [`Self::open`].
    fn run(
        mut self,
        start: impl FnOnce(&mut Self) -> Result<bool, XdmError>,
    ) -> Result<bool, XdmError> {
        if !start(&mut self)? {
            return Ok(false);
        }
        while let Some(pairs) = self.open.last_mut() {
            let equal = match pairs {
                Pairs::Items(pairs) => pairs.next().map(|(a, b)| self.items(a, b)),
                Pairs::Sequences(pairs) => pairs.next().map(|(a, b)| Ok(self.sequences(a, b))),
                Pairs::Nodes(pairs) => pairs.next().map(|(a, b)| self.nodes(&a, &b)),
            };
            match equal {
                Some(Ok(true)) => {}
                Some(other) => return other,
                None => drop(self.open.pop()),
            }
        }
        Ok(true)
    }

    fn sequences(&mut self, left: &'a Sequence, right: &'a Sequence) -> bool {
        if left.len() != right.len() {
            return false;
        }
        let pairs = left.as_slice().iter().zip(right.as_slice());
        self.open.push(Pairs::Items(pairs));
        true
    }

    fn items(&mut self, left: &'a Item, right: &'a Item) -> Result<bool, XdmError> {
        match (left, right) {
            (Item::Atomic(a), Item::Atomic(b)) => Ok(deep_equal_atomic(a, b, self.collation)),
            (Item::Node(a), Item::Node(b)) => self.nodes(a, b),
            (Item::Array(a), Item::Array(b)) => {
                if a.len() != b.len() {
                    return Ok(false);
                }
                let members: Vec<_> = a.members().zip(b.members()).collect();
                self.open.push(Pairs::Sequences(members.into_iter()));
                Ok(true)
            }
            (Item::Map(a), Item::Map(b)) => {
                if a.len() != b.len() {
                    return Ok(false);
                }
                let values: Option<Vec<_>> = a
                    .entries()
                    .map(|(key, value)| Some((value, b.get(key)?)))
                    .collect();
                let Some(values) = values else {
                    return Ok(false);
                };
                self.open.push(Pairs::Sequences(values.into_iter()));
                Ok(true)
            }
            // F&O 3.1 §14.1.4: a function item that is neither a map nor an array has no
            // equality to test, so `fn:deep-equal` raises rather than answering `false`.
            (Item::Function(_), _) | (_, Item::Function(_)) => Err(XdmError::new(
                ErrorCode::Foty0015,
                "fn:deep-equal cannot compare a function item",
            )),
            _ => Ok(false),
        }
    }

    fn nodes(&mut self, left: &NodeRef, right: &NodeRef) -> Result<bool, XdmError> {
        let kind = left.node_kind();
        if kind != right.node_kind() {
            return Ok(false);
        }
        match kind {
            NodeKind::Document => {}
            NodeKind::Element => {
                if left.node_name() != right.node_name()
                    || left.nilled() != right.nilled()
                    || !deep_equal_attributes(left, right, self.collation)?
                {
                    return Ok(false);
                }
            }
            NodeKind::Attribute => {
                return Ok(left.node_name() == right.node_name()
                    && same_typed_value(left, right, self.collation)?);
            }
            NodeKind::ProcessingInstruction | NodeKind::Namespace => {
                return Ok(left.node_name() == right.node_name()
                    && same_string(&left.string_value(), &right.string_value(), self.collation)?);
            }
            NodeKind::Text | NodeKind::Comment => {
                return same_string(&left.string_value(), &right.string_value(), self.collation);
            }
        }
        let (left, right) = (content(left), content(right));
        if left.len() != right.len() {
            return Ok(false);
        }
        self.open.push(Pairs::Nodes(left.into_iter().zip(right)));
        Ok(true)
    }
}

fn deep_equal_atomic(left: &AtomicValue, right: &AtomicValue, collation: Option<&str>) -> bool {
    if left.is_nan() && right.is_nan() {
        return true;
    }
    // A type error from `eq` means "not comparable", which deep-equal reports as `false`
    // rather than propagating.
    atomic_equal_with_collation(left, right, collation).unwrap_or(false)
}

/// Whether a child participates in an element's or document's content comparison: comments and
/// processing instructions are skipped, per the specification.
fn is_significant_child(node: &NodeRef) -> bool {
    !matches!(
        node.node_kind(),
        NodeKind::Comment | NodeKind::ProcessingInstruction
    )
}

/// The children that take part in the comparison.
fn content(node: &NodeRef) -> Vec<NodeRef> {
    let mut children = node.children();
    children.retain(is_significant_child);
    children
}

/// Compares the typed values of two attributes, which hold nothing but atomic values.
fn same_typed_value(
    left: &NodeRef,
    right: &NodeRef,
    collation: Option<&str>,
) -> Result<bool, XdmError> {
    deep_equal_with_collation(&left.typed_value()?, &right.typed_value()?, collation)
}

/// Compares two string values under `collation`, which is what the specification's
/// "have the same string value" clauses mean.
fn same_string(left: &str, right: &str, collation: Option<&str>) -> Result<bool, XdmError> {
    Ok(compare_strings(left, right, collation)? == Ordering::Equal)
}

fn deep_equal_attributes(
    left: &NodeRef,
    right: &NodeRef,
    collation: Option<&str>,
) -> Result<bool, XdmError> {
    let left_attributes = left.attributes();
    let right_attributes = right.attributes();
    if left_attributes.len() != right_attributes.len() {
        return Ok(false);
    }
    for attribute in &left_attributes {
        let name = attribute.node_name();
        let Some(counterpart) = right_attributes
            .iter()
            .find(|candidate| candidate.node_name() == name)
        else {
            return Ok(false);
        };
        if !same_typed_value(attribute, counterpart, collation)? {
            return Ok(false);
        }
    }
    Ok(true)
}
