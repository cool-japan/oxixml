//! The list of active formatting elements
//! ([HTML § 13.2.4.3](https://html.spec.whatwg.org/multipage/parsing.html#the-list-of-active-formatting-elements))
//! and the adoption agency algorithm
//! ([HTML § 13.2.6.4.7](https://html.spec.whatwg.org/multipage/parsing.html#adoptionAgency)).
//!
//! Together these are what makes a browser turn `<b>1<p>2</b>3<p>4` into a tree
//! in which the bold formatting is reopened inside each paragraph. The list
//! remembers which formatting elements were opened but not yet closed; the
//! adoption agency algorithm repairs the tree when a formatting element and a
//! block element are misnested.

use oxixml_dom::NodeId;

use super::{OpenElement, Scope, TreeBuilder};
use crate::error::codes;
use crate::ns::{Namespace, is_special};
use crate::token::Tag;

/// One entry of the list of active formatting elements.
#[derive(Debug, Clone)]
pub(crate) enum FormatEntry {
    /// A marker, inserted when entering an `applet`, `object`, `marquee`,
    /// `template`, `td`, `th` or `caption` element.
    Marker,
    /// A formatting element, remembered together with the token that created
    /// it so that it can be recreated.
    Element {
        /// The element currently standing for this entry.
        id: NodeId,
        /// The start tag token the entry was created from.
        tag: Tag,
    },
}

impl FormatEntry {
    /// The node identifier of an element entry.
    pub(crate) const fn id(&self) -> Option<NodeId> {
        match self {
            Self::Marker => None,
            Self::Element { id, .. } => Some(*id),
        }
    }
}

/// Compares two attribute lists as unordered sets, as the Noah's Ark clause
/// requires.
fn same_attributes(left: &Tag, right: &Tag) -> bool {
    left.attributes.len() == right.attributes.len()
        && left
            .attributes
            .iter()
            .all(|attribute| right.attribute(&attribute.name) == Some(attribute.value.as_str()))
}

impl TreeBuilder<'_> {
    /// The index of the last marker in the list, or `None` when there is none.
    fn last_marker(&self) -> Option<usize> {
        self.formatting
            .iter()
            .rposition(|entry| matches!(entry, FormatEntry::Marker))
    }

    /// "Push onto the list of active formatting elements", including the
    /// Noah's Ark clause that keeps at most three equal entries.
    pub(crate) fn push_formatting_element(&mut self, id: NodeId, tag: Tag) {
        let start = self.last_marker().map_or(0, |index| index + 1);
        let mut equal = Vec::new();
        for index in start..self.formatting.len() {
            if let FormatEntry::Element {
                tag: candidate_tag, ..
            } = &self.formatting[index]
            {
                if candidate_tag.name == tag.name && same_attributes(candidate_tag, &tag) {
                    equal.push(index);
                }
            }
        }
        if equal.len() >= 3 {
            self.formatting.remove(equal[0]);
        }
        self.formatting.push(FormatEntry::Element { id, tag });
    }

    /// "Clear the list of active formatting elements up to the last marker".
    pub(crate) fn clear_formatting_to_marker(&mut self) {
        while let Some(entry) = self.formatting.pop() {
            if matches!(entry, FormatEntry::Marker) {
                return;
            }
        }
    }

    /// The index in the list of the last entry with this tag name that is after
    /// the last marker.
    pub(crate) fn formatting_entry_named(&self, name: &str) -> Option<usize> {
        let start = self.last_marker().map_or(0, |index| index + 1);
        (start..self.formatting.len()).rev().find(|&index| {
            matches!(&self.formatting[index], FormatEntry::Element { tag, .. } if tag.name == name)
        })
    }

    /// The index in the list of the entry for a particular element.
    pub(crate) fn formatting_index_of(&self, id: NodeId) -> Option<usize> {
        self.formatting
            .iter()
            .position(|entry| entry.id() == Some(id))
    }

    /// "Reconstruct the active formatting elements".
    pub(crate) fn reconstruct_formatting_elements(&mut self) {
        let Some(last) = self.formatting.last() else {
            return;
        };
        match last {
            FormatEntry::Marker => return,
            FormatEntry::Element { id, .. } if self.index_of(*id).is_some() => return,
            FormatEntry::Element { .. } => {}
        }

        // Rewind to the first entry that is a marker or still open.
        let mut index = self.formatting.len() - 1;
        while index > 0 {
            let previous = index - 1;
            let stop = match &self.formatting[previous] {
                FormatEntry::Marker => true,
                FormatEntry::Element { id, .. } => self.index_of(*id).is_some(),
            };
            if stop {
                break;
            }
            index = previous;
        }

        // Advance, recreating each entry.
        while index < self.formatting.len() {
            let FormatEntry::Element { tag, .. } = self.formatting[index].clone() else {
                index += 1;
                continue;
            };
            let element = self.insert_html_element(&tag);
            self.formatting[index] = FormatEntry::Element { id: element, tag };
            index += 1;
        }
    }

    /// The adoption agency algorithm, run for an end tag whose name is one of
    /// the formatting elements.
    ///
    /// Returns `true` when the algorithm handled the token, and `false` when
    /// the caller should fall back to the "any other end tag" steps.
    pub(crate) fn adoption_agency(&mut self, subject: &str) -> bool {
        // Step 2.
        if let Some(current) = self.current_node() {
            if current.is_html(subject) && self.formatting_index_of(current.id).is_none() {
                self.open.pop();
                return true;
            }
        }

        for _ in 0..8 {
            // Step 4.3.
            let Some(formatting_index) = self.formatting_entry_named(subject) else {
                return false;
            };
            let FormatEntry::Element {
                id: formatting_id,
                tag: formatting_tag,
            } = self.formatting[formatting_index].clone()
            else {
                return false;
            };

            // Step 4.4.
            let Some(formatting_stack_index) = self.index_of(formatting_id) else {
                self.error(codes::MISNESTED_TAG);
                self.formatting.remove(formatting_index);
                return true;
            };

            // Step 4.5.
            if !self.has_node_in_scope(Scope::Default, formatting_id) {
                self.error(codes::MISNESTED_TAG);
                return true;
            }

            // Step 4.6.
            if self.current_node().map(|node| node.id) != Some(formatting_id) {
                self.error(codes::MISNESTED_TAG);
            }

            // Step 4.7.
            let furthest_block = self.open[formatting_stack_index + 1..]
                .iter()
                .position(|node| is_special(node.namespace, &node.name))
                .map(|offset| formatting_stack_index + 1 + offset);

            // Step 4.8.
            let Some(mut furthest_index) = furthest_block else {
                self.open.truncate(formatting_stack_index);
                self.formatting.remove(formatting_index);
                return true;
            };
            let furthest_id = self.open[furthest_index].id;

            // Step 4.9.
            let common_ancestor = self.open[formatting_stack_index - 1].id;

            // Step 4.10.
            let mut bookmark = formatting_index;

            // Steps 4.11–4.13.
            let mut node_index = furthest_index;
            let mut last_node = furthest_id;
            let mut inner = 0_u32;
            loop {
                inner += 1;
                if node_index == 0 {
                    break;
                }
                node_index -= 1;
                let node = self.open[node_index].clone();
                if node.id == formatting_id {
                    break;
                }
                let mut entry = self.formatting_index_of(node.id);
                if inner > 3 {
                    if let Some(index) = entry {
                        self.formatting.remove(index);
                        if index < bookmark {
                            bookmark -= 1;
                        }
                        entry = None;
                    }
                }
                let Some(entry_index) = entry else {
                    self.open.remove(node_index);
                    if node_index < furthest_index {
                        furthest_index -= 1;
                    }
                    continue;
                };

                // Step 4.13.6: recreate the element.
                let FormatEntry::Element { tag, .. } = self.formatting[entry_index].clone() else {
                    continue;
                };
                let replacement = self.create_detached_html_element(&tag);
                self.formatting[entry_index] = FormatEntry::Element {
                    id: replacement,
                    tag,
                };
                self.open.replace(
                    node_index,
                    OpenElement::new(replacement, Namespace::Html, node.name.clone()),
                );

                // Step 4.13.7.
                if last_node == furthest_id {
                    bookmark = entry_index + 1;
                }

                // Step 4.13.8.
                let _ = self.document.append_child(replacement, last_node);
                last_node = replacement;
            }

            // Step 4.14.
            let point = self.appropriate_place(Some(common_ancestor));
            self.insert_at(point, last_node);

            // Steps 4.15–4.17.
            let replacement = self.create_detached_html_element(&formatting_tag);
            let children: Vec<NodeId> = self.document.children(furthest_id).collect();
            for child in children {
                let _ = self.document.append_child(replacement, child);
            }
            let _ = self.document.append_child(furthest_id, replacement);

            // Step 4.18.
            if let Some(index) = self.formatting_index_of(formatting_id) {
                self.formatting.remove(index);
                if index < bookmark {
                    bookmark -= 1;
                }
            }
            let bookmark = bookmark.min(self.formatting.len());
            self.formatting.insert(
                bookmark,
                FormatEntry::Element {
                    id: replacement,
                    tag: formatting_tag,
                },
            );

            // Step 4.19.
            self.remove_from_stack(formatting_id);
            let insert_at = self
                .index_of(furthest_id)
                .map_or(self.open.len(), |index| index + 1);
            self.open.insert(
                insert_at,
                OpenElement::new(replacement, Namespace::Html, subject.to_owned()),
            );
        }
        true
    }
}
