//! Content-model checks: [`check_content_model`] validates one element's
//! *direct* children against [`crate::names::content::allows_child`] and
//! [`crate::names::content::allows_character_data`].

use std::fmt;

use oxixml_dom::{Document, NodeId, NodeKind};

use crate::lint::diagnostic::{Diagnostic, codes};
use crate::names::content::{allows_character_data, allows_child};
use crate::names::elements::ElementId;
use crate::ns::SVG_NAMESPACE;

/// Checks every direct child of `parent` (a known-kind SVG element)
/// against its content model: an SVG-namespace child element
/// [`allows_child`] rejects is [`codes::CONTENT_MODEL_VIOLATION`]
/// (attached to the *child*, not `parent`); non-whitespace character data
/// where [`allows_character_data`] is `false` is
/// [`codes::CHARACTER_DATA_NOT_ALLOWED`] (attached to the text node).
///
/// A child in a foreign namespace (or an unknown SVG-namespace element,
/// which [`super::Walker::walk`] already reports under
/// [`codes::UNKNOWN_ELEMENT`]) cannot be checked against a content model
/// this crate's [`ElementId`] catalog does not have an entry for, and is
/// silently skipped here. Comment and processing-instruction children are
/// never checked: a comment is legal everywhere regardless of content
/// model.
pub(super) fn check_content_model(
    doc: &Document,
    parent: NodeId,
    model: ContentModel,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for child in doc.children(parent) {
        match doc.kind(child) {
            Some(NodeKind::Element) => {
                check_child_element(doc, model, child, diagnostics);
            }
            Some(NodeKind::Text | NodeKind::CdataSection) => {
                check_character_data(doc, model, child, diagnostics);
            }
            _ => {}
        }
    }
}

/// What the children of one element are checked against.
///
/// Usually that is the element itself. An `a` additionally takes "any
/// element or text allowed by its parent's content model" (SVG 2 §16.2), so
/// for it the nearest ancestor that is not an `a` counts as well: character
/// data and a `tspan` are right in `<text><a>` and wrong in `<g><a>`.
#[derive(Debug, Clone, Copy)]
pub(super) struct ContentModel {
    parent: ElementId,
    around: Option<ElementId>,
}

impl ContentModel {
    /// The model for the children of a `parent` element. `around` is the
    /// nearest ancestor of it that is not an `a`, or `None` if this crate
    /// does not know that element; then nothing in an `a` can be judged.
    pub(super) const fn new(parent: ElementId, around: Option<ElementId>) -> Self {
        Self { parent, around }
    }

    fn allows_child(self, child: ElementId) -> bool {
        allows_child(self.parent, child) || self.takes_over(|around| allows_child(around, child))
    }

    fn allows_character_data(self) -> bool {
        allows_character_data(self.parent) || self.takes_over(allows_character_data)
    }

    /// Whether the element is an `a` whose surroundings `allow` it.
    fn takes_over(self, allow: impl FnOnce(ElementId) -> bool) -> bool {
        self.parent == ElementId::A && self.around.is_none_or(allow)
    }
}

impl fmt::Display for ContentModel {
    /// `` `<g>` ``, or `` `<a>` in `<g>` ``.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`<{}>`", self.parent.as_str())?;
        match self.around {
            Some(around) if self.parent == ElementId::A => {
                write!(f, " in `<{}>`", around.as_str())
            }
            _ => Ok(()),
        }
    }
}

fn check_child_element(
    doc: &Document,
    model: ContentModel,
    child: NodeId,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(element) = doc.element(child) else {
        return;
    };
    if element.namespace_uri() != Some(SVG_NAMESPACE) {
        return;
    }
    let Some(child_kind) = ElementId::from_name(element.local_name()) else {
        return;
    };
    if !model.allows_child(child_kind) {
        diagnostics.push(Diagnostic::warning(
            codes::CONTENT_MODEL_VIOLATION,
            format!(
                "`<{}>` is not a valid child of {model}",
                child_kind.as_str()
            ),
            child,
        ));
    }
}

fn check_character_data(
    doc: &Document,
    model: ContentModel,
    child: NodeId,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if model.allows_character_data() {
        return;
    }
    let text = doc.character_data(child).unwrap_or_default();
    if text.trim().is_empty() {
        return;
    }
    diagnostics.push(Diagnostic::warning(
        codes::CHARACTER_DATA_NOT_ALLOWED,
        format!("character data is not allowed inside {model}"),
        child,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_dom::build::parse_str;

    fn model(parent: ElementId) -> ContentModel {
        ContentModel::new(parent, None)
    }

    fn children_of_root(doc: &Document) -> NodeId {
        doc.document_element().expect("document element")
    }

    #[test]
    fn rect_in_rect_is_a_content_model_violation() {
        let doc =
            parse_str(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect><rect/></rect></svg>"##)
                .expect("well-formed");
        let root = children_of_root(&doc);
        let rect = doc.first_child(root).expect("outer rect");
        let mut diagnostics = Vec::new();
        check_content_model(&doc, rect, model(ElementId::Rect), &mut diagnostics);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code(), codes::CONTENT_MODEL_VIOLATION);
    }

    #[test]
    fn rect_in_g_does_not_fire() {
        let doc = parse_str(r##"<svg xmlns="http://www.w3.org/2000/svg"><g><rect/></g></svg>"##)
            .expect("well-formed");
        let root = children_of_root(&doc);
        let g = doc.first_child(root).expect("g");
        let mut diagnostics = Vec::new();
        check_content_model(&doc, g, model(ElementId::G), &mut diagnostics);
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn whitespace_only_text_in_g_is_fine() {
        let doc = parse_str("<svg xmlns=\"http://www.w3.org/2000/svg\"><g>\n  </g></svg>")
            .expect("well-formed");
        let root = children_of_root(&doc);
        let g = doc.first_child(root).expect("g");
        let mut diagnostics = Vec::new();
        check_content_model(&doc, g, model(ElementId::G), &mut diagnostics);
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn real_text_in_g_fires_character_data_not_allowed() {
        let doc = parse_str(r##"<svg xmlns="http://www.w3.org/2000/svg"><g>hello</g></svg>"##)
            .expect("well-formed");
        let root = children_of_root(&doc);
        let g = doc.first_child(root).expect("g");
        let mut diagnostics = Vec::new();
        check_content_model(&doc, g, model(ElementId::G), &mut diagnostics);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code(), codes::CHARACTER_DATA_NOT_ALLOWED);
        assert_eq!(
            diagnostics[0].node(),
            doc.first_child(g).expect("text node")
        );
    }

    #[test]
    fn text_in_text_element_does_not_fire() {
        let doc =
            parse_str(r##"<svg xmlns="http://www.w3.org/2000/svg"><text>hello</text></svg>"##)
                .expect("well-formed");
        let root = children_of_root(&doc);
        let text_el = doc.first_child(root).expect("text element");
        let mut diagnostics = Vec::new();
        check_content_model(&doc, text_el, model(ElementId::Text), &mut diagnostics);
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn foreign_namespace_children_are_not_checked() {
        let doc = parse_str(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="urn:example"><g><x:weird/></g></svg>"##,
        )
        .expect("well-formed");
        let root = children_of_root(&doc);
        let g = doc.first_child(root).expect("g");
        let mut diagnostics = Vec::new();
        check_content_model(&doc, g, model(ElementId::G), &mut diagnostics);
        assert!(diagnostics.is_empty());
    }

    #[test]
    fn an_a_takes_over_the_content_model_around_it() {
        let in_text = ContentModel::new(ElementId::A, Some(ElementId::Text));
        assert!(in_text.allows_character_data());
        assert!(in_text.allows_child(ElementId::Tspan));
        let in_group = ContentModel::new(ElementId::A, Some(ElementId::G));
        assert!(!in_group.allows_character_data());
        assert!(!in_group.allows_child(ElementId::Tspan));
        assert!(in_group.allows_child(ElementId::Rect));
        assert_eq!(in_group.to_string(), "`<a>` in `<g>`");
    }

    #[test]
    fn an_element_that_is_no_a_does_not_look_around() {
        let group_in_text = ContentModel::new(ElementId::G, Some(ElementId::Text));
        assert!(!group_in_text.allows_character_data());
        assert!(!group_in_text.allows_child(ElementId::Tspan));
        assert_eq!(group_in_text.to_string(), "`<g>`");
    }
}
