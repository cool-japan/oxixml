//! Which element of which schema document a component was written as, so that
//! a constraint that is checked on the finished components is reported there.

use std::collections::HashMap;

use oxixml_dom::NodeId;

use crate::components::{AttrGroupId, AttributeId, ElementId, IdcId, TypeId};
use crate::error::SchemaError;

use super::{Compiler, DocInfo, Source};

/// A component of the schema being assembled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Component {
    Type(TypeId),
    Element(ElementId),
    Attribute(AttributeId),
    AttributeGroup(AttrGroupId),
    Constraint(IdcId),
}

/// The document and the element that declare each component the source maps of
/// [`Compiler`] do not list, which are those that are built where they are
/// written rather than registered first.
#[derive(Debug, Default)]
pub(crate) struct Origins(HashMap<Component, (usize, NodeId)>);

impl DocInfo {
    /// Locates `error` in this document, at `node`, unless it says where it is
    /// already.
    pub(crate) fn locate(&self, error: SchemaError, node: NodeId) -> SchemaError {
        error.within(&self.doc, node, &self.uri)
    }
}

impl Compiler {
    /// Records that `component` was built from `node` of the document `info`.
    pub(crate) fn record_origin(&mut self, component: Component, info: &DocInfo, node: NodeId) {
        self.origins.0.insert(component, (info.index, node));
    }

    /// Locates `error` where `component` is written, unless it says where it is
    /// already. A built-in component is written nowhere.
    pub(crate) fn locate(&self, error: SchemaError, component: Component) -> SchemaError {
        let source = match component {
            Component::Type(id) => self.type_source.get(&id.0),
            Component::Element(id) => self.element_source.get(&id.0),
            Component::Attribute(id) => self.attribute_source.get(&id.0),
            Component::AttributeGroup(id) => self.attr_group_source.get(&id.0),
            Component::Constraint(_) => None,
        };
        let origin = source
            .map(|Source { doc, node, .. }| (*doc, *node))
            .or_else(|| self.origins.0.get(&component).copied());
        match origin.and_then(|(index, node)| Some((self.docs.get(index)?, node))) {
            Some((info, node)) => info.locate(error, node),
            None => error,
        }
    }
}
