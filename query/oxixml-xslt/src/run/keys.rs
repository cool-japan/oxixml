//! `xsl:key` and the `key()` function.
//!
//! [XSLT 3.0 §17](https://www.w3.org/TR/xslt-30/#keys) makes a key a three-part declaration:
//! a name, a pattern saying which nodes the key applies to, and a `use` expression giving the
//! values under which each of those nodes is filed. The index is built lazily, once per
//! `(key name, document)` pair, by walking the whole document; a stylesheet that never calls
//! `key()` therefore pays nothing.
//!
//! Several `xsl:key` declarations may share a name, in which case their indexes are merged.

use super::{Context, Transformer};
use crate::error::{XsltError, XsltResult};
use oxixml_fn::Collation;
use oxixml_infoset::{ExpandedName, Item, NodeRef, XdmNode};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// A key index: the nodes each key value selects, in document order.
///
/// XSLT 3.0 §17.3 compares a key value with the *key's own* collation, and `composite="yes"`
/// makes the whole atomized `use` sequence one key rather than filing the node once per item.
/// The index therefore holds a vector of strings per entry and consults the collation, with a
/// hashed fast path for the code point collation, under which collation equality *is* string
/// equality.
pub(crate) struct KeyIndex {
    collation: Arc<dyn Collation>,
    /// Whether the declarations of this key name said `composite="yes"`.
    composite: bool,
    hashed: Option<HashMap<Vec<String>, Vec<NodeRef>>>,
    scanned: Vec<(Vec<String>, Vec<NodeRef>)>,
}

impl KeyIndex {
    fn new(collation: Arc<dyn Collation>, composite: bool) -> Self {
        let hashed = (collation.uri() == oxixml_fn::CODEPOINT_COLLATION).then(HashMap::new);
        Self {
            collation,
            composite,
            hashed,
            scanned: Vec::new(),
        }
    }

    /// Whether a lookup argument is one composite key rather than a list of keys.
    pub(crate) const fn is_composite(&self) -> bool {
        self.composite
    }

    fn insert(&mut self, key: Vec<String>, node: NodeRef) {
        if let Some(hashed) = self.hashed.as_mut() {
            hashed.entry(key).or_default().push(node);
            return;
        }
        if let Some(index) = self
            .scanned
            .iter()
            .position(|(candidate, _)| equal_keys(candidate, &key, &self.collation))
        {
            if let Some((_, nodes)) = self.scanned.get_mut(index) {
                nodes.push(node);
            }
            return;
        }
        self.scanned.push((key, vec![node]));
    }

    /// The nodes filed under `key`, if any.
    pub(crate) fn get(&self, key: &[String]) -> Option<&Vec<NodeRef>> {
        if let Some(hashed) = self.hashed.as_ref() {
            return hashed.get(key);
        }
        self.scanned
            .iter()
            .find(|(candidate, _)| equal_keys(candidate, key, &self.collation))
            .map(|(_, nodes)| nodes)
    }
}

/// Whether two key values are equal under `collation`, component by component.
fn equal_keys(left: &[String], right: &[String], collation: &Arc<dyn Collation>) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(a, b)| collation.equal(a.as_str(), b.as_str()))
}

impl Transformer {
    /// The nodes `key(name, value)` selects in the document containing `origin`.
    ///
    /// # Errors
    ///
    /// `XTDE1260` when no key of that name is declared, plus any dynamic error the `use`
    /// expression raises.
    pub(crate) fn key_lookup(
        &mut self,
        name: &ExpandedName,
        values: &[String],
        origin: &NodeRef,
    ) -> XsltResult<Vec<NodeRef>> {
        let index = self.key_index(name, origin)?;
        let mut out: Vec<NodeRef> = Vec::new();
        // With `composite="yes"` the whole argument sequence is one key; otherwise each item of
        // it is a key of its own and the results are unioned.
        let mut push = |nodes: Option<&Vec<NodeRef>>| {
            for node in nodes.into_iter().flatten() {
                if !out.contains(node) {
                    out.push(node.clone());
                }
            }
        };
        if index.is_composite() {
            push(index.get(values));
        } else {
            for value in values {
                push(index.get(std::slice::from_ref(value)));
            }
        }
        oxixml_infoset::sort_document_order(&mut out);
        Ok(out)
    }

    /// The index for `name` over the document containing `origin`, building it if needed.
    ///
    /// # Errors
    ///
    /// `XTDE1260` when no key of that name is declared.
    pub(crate) fn key_index(
        &mut self,
        name: &ExpandedName,
        origin: &NodeRef,
    ) -> XsltResult<Rc<KeyIndex>> {
        let root = origin.root();
        // XSLT 3.0 §18.3: `fn:key` searches a document, so the tree the node it is given
        // belongs to has to be rooted at a document node.
        if root.node_kind() != oxixml_infoset::NodeKind::Document {
            return Err(XsltError::dynamic(
                "XTDE1270",
                "fn:key was called with a node whose root is not a document node",
            ));
        }
        let document = root.document_order_key().tree;
        if let Some(index) = self.runtime.keys.borrow().get(&(name.clone(), document)) {
            return Ok(Rc::clone(index));
        }
        if self
            .runtime
            .keys_in_progress
            .borrow()
            .contains(&(name.clone(), document))
        {
            return Err(XsltError::dynamic(
                "XTDE0640",
                format!("the definition of the key `{name}` is circular"),
            ));
        }
        let ir = Arc::clone(&self.runtime.ir);
        let definitions: Vec<usize> = ir
            .keys
            .iter()
            .enumerate()
            .filter(|(_, definition)| definition.name == *name)
            .map(|(index, _)| index)
            .collect();
        if definitions.is_empty() {
            return Err(XsltError::dynamic(
                "XTDE1260",
                format!("no xsl:key named `{name}` is declared"),
            ));
        }
        self.runtime
            .keys_in_progress
            .borrow_mut()
            .push((name.clone(), document));
        let built = self.build_index(&definitions, &root);
        self.runtime.keys_in_progress.borrow_mut().pop();
        let index = Rc::new(built?);
        self.runtime
            .keys
            .borrow_mut()
            .insert((name.clone(), document), Rc::clone(&index));
        Ok(index)
    }

    /// Walks the document once, filing every node the definitions match.
    fn build_index(&mut self, definitions: &[usize], root: &NodeRef) -> XsltResult<KeyIndex> {
        let ir = Arc::clone(&self.runtime.ir);
        // Every declaration of one key name agrees about the collation and about `composite`
        // (the compiler rejects a disagreement), so the first one settles both.
        let (collation, composite) = match definitions.first().and_then(|at| ir.keys.get(*at)) {
            Some(definition) => (
                self.key_collation(definition.collation.as_deref())?,
                definition.composite,
            ),
            None => (
                Arc::clone(self.runtime.fn_context.default_collation()),
                false,
            ),
        };
        let mut index = KeyIndex::new(collation, composite);
        let mut nodes = Vec::new();
        collect(root, &mut nodes);
        for definition_index in definitions.iter().copied() {
            let Some(definition) = ir.keys.get(definition_index) else {
                continue;
            };
            let dynamic = self.pattern_context_for(&Context::new(None));
            for node in &nodes {
                if !definition.pattern.matches(node, &dynamic)? {
                    continue;
                }
                let context = Context::new(Some(Item::Node(node.clone())));
                let values = match &definition.use_expression {
                    Some(use_expression) => {
                        let sequence = self.evaluate(use_expression, &context)?.into_sequence()?;
                        let mut out = Vec::with_capacity(sequence.len());
                        for item in sequence.iter() {
                            out.push(item.string_value()?);
                        }
                        out
                    }
                    None => vec![
                        self.run_to_tree(&definition.content, &context)?
                            .root()
                            .string_value(),
                    ],
                };
                if composite {
                    index.insert(values, node.clone());
                } else {
                    for value in values {
                        index.insert(vec![value], node.clone());
                    }
                }
            }
        }
        Ok(index)
    }
}

impl Transformer {
    /// Resolves an `xsl:key` collation URI, falling back on the stylesheet's default.
    ///
    /// # Errors
    ///
    /// `XTSE1220` for a collation this processor does not recognize — which the compiler
    /// normally rejects first.
    fn key_collation(&self, uri: Option<&str>) -> XsltResult<Arc<dyn Collation>> {
        match uri {
            Some(uri) => oxixml_fn::Collations::new().resolve(uri).map_err(|_| {
                XsltError::dynamic(
                    "XTSE1220",
                    format!("`{uri}` is not a collation this processor recognizes"),
                )
            }),
            None => Ok(Arc::clone(self.runtime.fn_context.default_collation())),
        }
    }
}

/// Every node of a tree that a key may apply to, in document order.
fn collect(node: &NodeRef, out: &mut Vec<NodeRef>) {
    out.push(node.clone());
    for attribute in node.attributes() {
        out.push(attribute);
    }
    for child in node.children() {
        collect(&child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::Tree;

    #[test]
    fn collection_visits_attributes_and_children() -> Result<(), oxixml_infoset::XdmError> {
        let tree = Tree::parse_str(r#"<a x="1"><b/></a>"#)?;
        let mut nodes = Vec::new();
        collect(&tree.root(), &mut nodes);
        // Document, <a>, @x, <b>.
        assert_eq!(nodes.len(), 4);
        Ok(())
    }
}
