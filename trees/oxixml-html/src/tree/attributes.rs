//! The names of attributes that an XML DOM cannot give the names HTML gives them.
//!
//! HTML tells the attributes of an element apart by the names it gives them. Replacing the
//! characters that XML does not allow in a name can make two of those names the same, and no
//! attribute may be lost for that.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use oxixml_dom::{Document, NodeId};

use super::dom;

/// The names that attributes of one element have in the DOM, for those whose HTML name is another
/// one.
#[derive(Debug, Default)]
pub(crate) struct RenamedAttributes {
    /// Their HTML names.
    html: HashSet<String>,
    /// Their names in the DOM.
    given: HashSet<String>,
    /// For each name that was taken when an attribute was to have it, the number after the last one
    /// that was tried in its place. The names an attribute could have are tried once each.
    next: HashMap<String, u64>,
}

/// The attribute names the element has already, in the DOM.
pub(crate) enum TakenNames<'a> {
    /// All of them, when they are many.
    Set(&'a HashSet<String>),
    /// The element that has them, when they are few.
    Of(&'a Document, NodeId),
}

impl TakenNames<'_> {
    pub(crate) fn contains(&self, name: &str) -> bool {
        match self {
            Self::Set(names) => names.contains(name),
            Self::Of(document, element) => document.has_attribute(*element, name),
        }
    }
}

impl RenamedAttributes {
    pub(crate) fn is_empty(&self) -> bool {
        self.html.is_empty()
    }

    /// The name in the DOM for the attribute with the HTML name `html`, or `None` when the element
    /// has the attribute already.
    ///
    /// That is `html`, or what [`dom::attribute_name`] makes of it, unless another attribute has that
    /// name, or is named so by the start tag being read, whose HTML names `written` gives: then `_2`,
    /// `_3` and so on is added to it until it is free.
    pub(crate) fn name_for<'n, 't>(
        &mut self,
        html: &'n str,
        taken: &TakenNames<'_>,
        written: impl FnOnce() -> &'t HashSet<&'t str>,
    ) -> Option<Cow<'n, str>> {
        if self.html.contains(html) {
            return None;
        }
        let name = dom::attribute_name(html);
        if matches!(name, Cow::Borrowed(_)) {
            if !taken.contains(html) {
                return Some(name);
            }
            if !self.given.contains(html) {
                return None;
            }
        }
        let written = written();
        let mut given = name.into_owned();
        // An attribute named as XML allows is among those written itself.
        if given == html || written.contains(given.as_str()) || taken.contains(&given) {
            let next = self.next.entry(given.clone()).or_insert(2);
            loop {
                let candidate = format!("{given}_{next}");
                *next += 1;
                if !written.contains(candidate.as_str()) && !taken.contains(&candidate) {
                    given = candidate;
                    break;
                }
            }
        }
        self.html.insert(html.to_owned());
        self.given.insert(given.clone());
        Some(Cow::Owned(given))
    }
}
