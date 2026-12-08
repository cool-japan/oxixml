//! The "Customizable Select" reactions of
//! [HTML § the `option` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element)
//! and
//! [HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element):
//! a `select`'s first-child `button` may hold a `selectedcontent` element,
//! which mirrors a deep clone of the currently selected `option`'s contents.
//!
//! This is a DOM-mutation feature layered *on top of* tree construction
//! proper — the standard's own words are that these algorithms run when an
//! `option` element is popped off the stack of open elements, or when a
//! `selectedcontent` element connects to the document — rather than being
//! part of the § 13.2.6 insertion-mode state machine. A full implementation
//! tracks live selectedness through script and user interaction; this parser
//! only ever runs forward through source text once, with scripting off, so
//! the observable subset that matters is: for each `select`, which `option`
//! ends up selected once every `option` up to a given point has been seen,
//! and what the enabled `selectedcontent` (if any) should contain once that
//! is known.
//!
//! Two standard algorithms are reproduced almost verbatim
//! ([`TreeBuilder::maybe_clone_option_into_selectedcontent`],
//! [`TreeBuilder::update_select_selectedcontent`]); the "selectedness setting
//! algorithm" itself is not — since options are only ever discovered once,
//! in tree order, on this parser's single forward pass, running its
//! full list-of-options rescan on every `option` insertion would be
//! quadratic in the size of the `select`. [`SelectState`] instead tracks the
//! two facts that algorithm ever changes incrementally, in O(1) per
//! insertion; [`TreeBuilder::selected_option`] documents why that gives
//! identical results.
//!
//! The other lookups these reactions make are kept from growing with the
//! document the same way: the attributes of a `select` or `optgroup` are read
//! once rather than for every `option` inside it, and [`SelectedcontentIndex`]
//! keeps what a walk through a whole `select` would find, for as long as
//! nothing has happened that could change it.

use std::collections::{HashMap, HashSet};

use oxixml_dom::NodeId;

use super::TreeBuilder;
use crate::ns::HTML_NAMESPACE;

/// What the reactions need from the attributes of a `select` element, read
/// once: only the tree builder sets attributes while the document is parsed,
/// and never those of a `select` once it exists.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SelectAttributes {
    /// Whether the `select` has a `multiple` attribute.
    multiple: bool,
    /// The `select`'s display size.
    display_size: u32,
}

/// What the tree builder knows about the `selectedcontent` elements it has
/// created, so that finding a `select`'s first one, or the ones to clear, does
/// not cost a walk through the whole `select` every time an `option` closes or
/// another `selectedcontent` arrives.
///
/// The index follows every change tree construction makes to which
/// `selectedcontent` elements a `select` holds, and in what order. Nodes are
/// added at the places the index is told of, and they move only in the
/// adoption agency algorithm, which [`TreeBuilder::note_adoption_move`]
/// follows: a move that leaves every node in the `select`s it was in keeps
/// what the index knows, or forgets just the first `selectedcontent` of the
/// `select`s around it, while a move that takes a `selectedcontent` element
/// into or out of a `select` puts the `select`s on both sides in
/// [`Self::walked`], whose lookups walk the `select` again, as they would
/// without this index. Only a removal the index does not follow, that of the
/// `body` element for a `frameset`, sets [`Self::walk_all`].
#[derive(Default)]
pub(crate) struct SelectedcontentIndex {
    /// Whether the tree builder has created a `selectedcontent` element; until
    /// it has, there is nothing for any lookup to find.
    any: bool,
    /// The `select` elements a `selectedcontent` element has been created in.
    hosts: HashSet<NodeId>,
    /// For a `select` whose answer is known, its first `selectedcontent`
    /// descendant in tree order. An entry follows the `selectedcontent`
    /// elements that arrive, and is removed when the adoption agency algorithm
    /// moves the first one, or moves nodes in front of it.
    first: HashMap<NodeId, Option<NodeId>>,
    /// For each `select`, the `selectedcontent` elements inside it that may
    /// have children, which are the only ones clearing can change.
    filled: HashMap<NodeId, HashSet<NodeId>>,
    /// Every node that is, or once was, a `selectedcontent` element the tree
    /// builder created or one of its ancestors. A node that is not here holds
    /// none, so moving it cannot change which one comes first.
    holders: HashSet<NodeId>,
    /// The `select` elements whose lookups walk the `select` again; see above.
    walked: HashSet<NodeId>,
    /// Whether the lookups of every `select` walk it again; see above.
    walk_all: bool,
}

impl SelectedcontentIndex {
    /// Whether the lookups for `select` walk it rather than use the index.
    fn walks(&self, select: NodeId) -> bool {
        self.walk_all || self.walked.contains(&select)
    }
}

/// Per-`select` bookkeeping the `selectedcontent`-cloning reactions need
/// while parsing, keyed by the `select` element's node id in
/// [`TreeBuilder::select_state`].
///
/// A `select` with a `multiple` attribute never gets an entry: neither step
/// of the selectedness setting algorithm applies to one (both require
/// `multiple` to be absent), and a `multiple` select never has an "enabled
/// `selectedcontent`" either
/// (see [`TreeBuilder::select_enabled_selectedcontent`]), so tracking it
/// would only cost time for no observable effect.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SelectState {
    /// Whether `select`'s display size is 1 — the extra condition the
    /// selectedness setting algorithm's first step places on the "no option
    /// is selected yet" default-first-option rule. (Its second step, the
    /// "two or more are selected" demotion, only ever requires `multiple` to
    /// be absent, which every entry already satisfies.)
    allow_default_first: bool,
    /// The first non-disabled `option` seen so far, in tree order — the
    /// fallback selection when no `option` carries the `selected` attribute.
    first_enabled_option: Option<NodeId>,
    /// The most recently seen `option` that carried the `selected` attribute
    /// at creation time — "the last one wins".
    last_selected_attribute_option: Option<NodeId>,
}

impl SelectState {
    fn new(allow_default_first: bool) -> Self {
        Self {
            allow_default_first,
            first_enabled_option: None,
            last_selected_attribute_option: None,
        }
    }
}

impl TreeBuilder<'_> {
    // ------------------------------------------------------------ reactions

    /// Runs the reaction HTML's `option` element "insertion steps" trigger
    /// via "update an option's nearest ancestor select": this parser never
    /// moves or removes an `option` once inserted, so of that algorithm's
    /// three steps only "run the selectedness setting algorithm given
    /// `newSelect`" ever applies.
    ///
    /// Call this right after inserting an `option` element.
    pub(crate) fn note_option_inserted(&mut self, option: NodeId) {
        let Some(select) = self.option_nearest_ancestor_select(option) else {
            return;
        };
        let attributes = self.select_attributes(select);
        if attributes.multiple {
            return;
        }
        let has_selected_attribute = self.document.has_attribute(option, "selected");
        let is_disabled = self.is_option_disabled(option);

        let state = self
            .select_state
            .entry(select)
            .or_insert_with(|| SelectState::new(attributes.display_size == 1));
        if has_selected_attribute {
            state.last_selected_attribute_option = Some(option);
        }
        if state.first_enabled_option.is_none() && !is_disabled {
            state.first_enabled_option = Some(option);
        }
    }

    /// "To maybe clone an `option` into `selectedcontent`, given an `option`
    /// `option`"
    /// ([HTML § the `option` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element)).
    ///
    /// The standard has the HTML and XML parsers run this whenever an
    /// `option` element is popped off the stack of open elements — including
    /// via "stop parsing", when parsing ends with the element still open
    /// (see [`TreeBuilder::stop_parsing`]).
    pub(crate) fn maybe_clone_option_into_selectedcontent(&mut self, option: NodeId) {
        let Some(select) = self.option_nearest_ancestor_select(option) else {
            return;
        };
        if self.selected_option(select) != Some(option) {
            return;
        }
        let Some(selectedcontent) = self.select_enabled_selectedcontent(select) else {
            return;
        };
        self.clone_option_into_selectedcontent(option, selectedcontent);
    }

    /// The `selectedcontent` element's "HTML element post-connection steps"
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)).
    ///
    /// The standard's generic "post-connection steps" run once a whole
    /// subtree has finished connecting; this parser's "insert an HTML
    /// element" always inserts exactly one node at a time (its children, if
    /// any, are parsed and inserted afterwards, each through their own call),
    /// so there is no separate queued step to reproduce — the reaction can
    /// run synchronously right after insertion.
    ///
    /// Call this right after inserting a `selectedcontent` element.
    pub(crate) fn note_selectedcontent_inserted(&mut self, selectedcontent: NodeId) {
        self.index_selectedcontent(selectedcontent);
        let (nearest_select, disabled) = self.selectedcontent_ancestry(selectedcontent);
        let Some(select) = nearest_select else {
            return;
        };
        if disabled || self.select_attributes(select).multiple {
            return;
        }
        self.update_select_selectedcontent(select);
        self.clear_select_non_primary_selectedcontent(select);
    }

    // --------------------------------------------------------- algorithms

    /// "To update a `select`'s `selectedcontent` given a `select` element
    /// `select`"
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)).
    fn update_select_selectedcontent(&mut self, select: NodeId) {
        let Some(selectedcontent) = self.select_enabled_selectedcontent(select) else {
            return;
        };
        match self.selected_option(select) {
            Some(option) => self.clone_option_into_selectedcontent(option, selectedcontent),
            None => self.clear_selectedcontent(selectedcontent),
        }
    }

    /// "To clear a `select`'s non-primary `selectedcontent` elements, given a
    /// `select` element `select`"
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)):
    /// every `selectedcontent` descendant but the first, in tree order, is
    /// cleared.
    ///
    /// Clearing an element that has no children changes nothing, so only the
    /// ones [`SelectedcontentIndex::filled`] holds for `select` are looked at;
    /// and since clearing one removes nothing but its own children, the order
    /// they are cleared in does not matter either.
    fn clear_select_non_primary_selectedcontent(&mut self, select: NodeId) {
        if !self.selectedcontent.any {
            return;
        }
        if self.selectedcontent.walks(select) {
            let rest: Vec<NodeId> = self
                .document
                .descendants(select)
                .filter(|&node| self.is_html_named(node, "selectedcontent"))
                .skip(1)
                .collect();
            for selectedcontent in rest {
                self.clear_selectedcontent(selectedcontent);
            }
            return;
        }
        let Some(filled) = self.selectedcontent.filled.remove(&select) else {
            return;
        };
        let first = self.first_selectedcontent(select);
        let mut kept = HashSet::new();
        for selectedcontent in filled {
            if self.document.first_child(selectedcontent).is_none()
                || !self.is_inclusive_ancestor(select, selectedcontent)
            {
                // Nothing to clear, or no longer in `select`, which only
                // clearing an element around it can bring about: it never
                // comes back.
                continue;
            }
            if Some(selectedcontent) == first {
                kept.insert(selectedcontent);
            } else {
                self.clear_selectedcontent(selectedcontent);
            }
        }
        if !kept.is_empty() {
            self.selectedcontent.filled.insert(select, kept);
        }
    }

    /// "To clone an `option` into a `selectedcontent`, given an `option`
    /// element `option` and a `selectedcontent` element `selectedcontent`"
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)):
    /// replace all of `selectedcontent`'s children with a deep clone of every
    /// child of `option`.
    fn clone_option_into_selectedcontent(&mut self, option: NodeId, selectedcontent: NodeId) {
        self.clear_selectedcontent(selectedcontent);
        let mut child = self.document.first_child(option);
        while let Some(id) = child {
            let next = self.document.next_sibling(id);
            if let Ok(clone) = self.document.clone_node(id, true) {
                let result = self.document.append_child(selectedcontent, clone);
                debug_assert!(
                    result.is_ok(),
                    "`clone` is a deep clone just created above, so it is a brand-new node \
                     distinct from every existing one -- it cannot equal `selectedcontent` or be \
                     one of its ancestors, and an element's allowed children never depend on \
                     which specific element it is: {result:?}"
                );
                self.note_selectedcontent_filled(selectedcontent);
                self.note_filled_copies(clone);
            }
            child = next;
        }
    }

    /// "To clear a `selectedcontent` given a `selectedcontent` element
    /// `selectedcontent`"
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)):
    /// "replace all with null", i.e. remove every child.
    fn clear_selectedcontent(&mut self, selectedcontent: NodeId) {
        while let Some(child) = self.document.first_child(selectedcontent) {
            let result = self.document.remove_child(selectedcontent, child);
            debug_assert!(
                result.is_ok(),
                "`child` was just looked up as `selectedcontent`'s first child on the line \
                 above, so it is a child of `selectedcontent` at this exact point: {result:?}"
            );
        }
    }

    /// "To get a `select`'s enabled `selectedcontent` given a `select`
    /// element `select`"
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)).
    fn select_enabled_selectedcontent(&mut self, select: NodeId) -> Option<NodeId> {
        if self.select_attributes(select).multiple {
            return None;
        }
        let candidate = self.first_selectedcontent(select)?;
        let (_, disabled) = self.selectedcontent_ancestry(candidate);
        if disabled { None } else { Some(candidate) }
    }

    /// The first `selectedcontent` descendant of `select` in tree order.
    ///
    /// Only an element the tree builder created can be the first: the copies
    /// of `selectedcontent` elements that cloning an `option` makes are all
    /// inside the `selectedcontent` element they were copied into, which comes
    /// before them. So a `select` no `selectedcontent` element was created in
    /// has none first, and the answer for one that has is kept, and updated as
    /// further `selectedcontent` elements arrive, until the adoption agency
    /// algorithm moves the first one or moves nodes in front of it. Copying an
    /// `option` into the first one, and clearing any of them, only adds or
    /// removes nodes after the first.
    fn first_selectedcontent(&mut self, select: NodeId) -> Option<NodeId> {
        let index = &self.selectedcontent;
        if !index.any {
            return None;
        }
        let walks = index.walks(select);
        if !walks {
            if !index.hosts.contains(&select) {
                return None;
            }
            if let Some(first) = index.first.get(&select) {
                return *first;
            }
        }
        let first = self
            .document
            .descendants(select)
            .find(|&node| self.is_html_named(node, "selectedcontent"));
        if !walks {
            self.selectedcontent.first.insert(select, first);
        }
        first
    }

    // ------------------------------------------------- the selectedcontent index

    /// Records a `selectedcontent` element the tree builder has just inserted
    /// in every `select` around it, and keeps each one's first
    /// `selectedcontent` known: the new element is the first in a `select`
    /// that had none, and in one that had, it is the first if it comes before
    /// the one that was.
    fn index_selectedcontent(&mut self, selectedcontent: NodeId) {
        self.selectedcontent.any = true;
        self.note_holders(selectedcontent);
        for select in self.enclosing_selects(selectedcontent) {
            if self.selectedcontent.hosts.insert(select) {
                // No `selectedcontent` element was created in `select` before,
                // and none is ever moved into one: this is the only one.
                self.selectedcontent
                    .first
                    .insert(select, Some(selectedcontent));
                continue;
            }
            let first = match self.selectedcontent.first.get(&select) {
                None => continue,
                Some(None) => true,
                Some(Some(first)) => self.precedes(selectedcontent, *first),
            };
            if first {
                self.selectedcontent
                    .first
                    .insert(select, Some(selectedcontent));
            }
        }
    }

    /// Records that a node is being inserted into `parent`, which, if `parent`
    /// is a `selectedcontent` element, may have to be cleared later.
    pub(crate) fn note_insertion_into(&mut self, parent: NodeId) {
        if self.selectedcontent.any && self.is_html_named(parent, "selectedcontent") {
            self.note_selectedcontent_filled(parent);
        }
    }

    /// Records that `selectedcontent` has children, in every `select` around
    /// it.
    fn note_selectedcontent_filled(&mut self, selectedcontent: NodeId) {
        let mut node = selectedcontent;
        while let Some(parent) = self.document.parent(node) {
            if self.is_html_named(parent, "select") {
                self.selectedcontent
                    .filled
                    .entry(parent)
                    .or_default()
                    .insert(selectedcontent);
            }
            node = parent;
        }
    }

    /// Records the `selectedcontent` elements with children in `copy`, a copy
    /// of part of an `option` just inserted into a `selectedcontent` element:
    /// they are in the `select`s around it, and in any `select` copied with
    /// them. Looking through the copy costs no more than making it did.
    fn note_filled_copies(&mut self, copy: NodeId) {
        let filled: Vec<NodeId> = std::iter::once(copy)
            .chain(self.document.descendants(copy))
            .filter(|&node| {
                self.is_html_named(node, "selectedcontent")
                    && self.document.first_child(node).is_some()
            })
            .collect();
        for selectedcontent in filled {
            self.note_selectedcontent_filled(selectedcontent);
        }
    }

    /// Records `node` and every node around it as holding a `selectedcontent`
    /// element.
    fn note_holders(&mut self, node: NodeId) {
        let mut current = Some(node);
        while let Some(id) = current {
            self.selectedcontent.holders.insert(id);
            current = self.document.parent(id);
        }
    }

    /// Called after the adoption agency algorithm has moved the furthest block
    /// `furthest` (with all it contains, inside the copies of formatting
    /// elements made around it) from under `old_parent` — `None` when it was
    /// not in the tree, which clearing a `selectedcontent` element around it
    /// brings about — to under `new_parent`.
    ///
    /// Moving nodes that hold no `selectedcontent` element, which is what the
    /// adoption agency algorithm usually moves, changes nothing the index
    /// knows. Otherwise, when the move takes the nodes into or out of a
    /// `select`, the `select`s on both sides are walked from then on; and when
    /// it does not, the first `selectedcontent` of a `select` around them is
    /// forgotten unless the move cannot have changed it: moving nodes keeps
    /// the order of all the others, so the first one stays first when it
    /// stayed where it was and everything moved now comes after it, as it
    /// does when nodes are moved to the end of an element.
    pub(crate) fn note_adoption_move(
        &mut self,
        furthest: NodeId,
        old_parent: Option<NodeId>,
        new_parent: NodeId,
    ) {
        if !self.selectedcontent.any
            || self.selectedcontent.walk_all
            || !self.selectedcontent.holders.contains(&furthest)
        {
            return;
        }
        // The copies around `furthest` and its new ancestors now hold what it
        // holds.
        self.note_holders(furthest);
        let before = old_parent.map_or_else(Vec::new, |parent| self.enclosing_selects(parent));
        let after = self.enclosing_selects(new_parent);
        if before != after {
            self.selectedcontent.walked.extend(before);
            self.selectedcontent.walked.extend(after);
            return;
        }
        for select in after {
            // A `select` known to have none still has none.
            let Some(Some(first)) = self.selectedcontent.first.get(&select).copied() else {
                continue;
            };
            if self.is_inclusive_ancestor(furthest, first) || !self.precedes(first, furthest) {
                self.selectedcontent.first.remove(&select);
            }
        }
    }

    /// Called after the adoption agency algorithm has moved all the children
    /// of the furthest block `furthest` into `wrapper`, a new element it then
    /// appended to `furthest`: the order of every node stays the same, and
    /// `wrapper` holds what `furthest` held.
    pub(crate) fn note_adoption_wrap(&mut self, furthest: NodeId, wrapper: NodeId) {
        if self.selectedcontent.holders.contains(&furthest) {
            self.selectedcontent.holders.insert(wrapper);
        }
    }

    /// Whether `node` comes before `other`, a different node of the same tree,
    /// in tree order.
    ///
    /// Where their chains of ancestors part, either one is an ancestor of the
    /// other, or two siblings are compared. That costs the depth of the tree
    /// plus the walk [`Self::sibling_precedes`] makes, which is short for the
    /// nodes compared here: one of them has just been inserted or moved, at
    /// the end of an element or just before a table.
    fn precedes(&self, node: NodeId, other: NodeId) -> bool {
        let mut node_chain: Vec<NodeId> = std::iter::once(node)
            .chain(self.document.ancestors(node))
            .collect();
        let mut other_chain: Vec<NodeId> = std::iter::once(other)
            .chain(self.document.ancestors(other))
            .collect();
        node_chain.reverse();
        other_chain.reverse();
        let shared = node_chain
            .iter()
            .zip(&other_chain)
            .take_while(|(a, b)| a == b)
            .count();
        match (node_chain.get(shared), other_chain.get(shared)) {
            // `node` is an ancestor of `other`.
            (None, _) => true,
            // `other` is an ancestor of `node`.
            (Some(_), None) => false,
            (Some(&node), Some(&other)) => self.sibling_precedes(node, other),
        }
    }

    /// Whether `node` comes before `other`, a sibling of it.
    ///
    /// The siblings are walked from both nodes in both directions at once,
    /// until one of the walks meets the other node or runs out of siblings,
    /// either of which settles the order: the cost is the shortest of those
    /// four walks, not the number of siblings between the two.
    fn sibling_precedes(&self, node: NodeId, other: NodeId) -> bool {
        let document = &self.document;
        let mut after_node = document.next_sibling(node);
        let mut before_node = document.previous_sibling(node);
        let mut after_other = document.next_sibling(other);
        let mut before_other = document.previous_sibling(other);
        loop {
            match after_node {
                None => return false,
                Some(id) if id == other => return true,
                Some(id) => after_node = document.next_sibling(id),
            }
            match before_node {
                None => return true,
                Some(id) if id == other => return false,
                Some(id) => before_node = document.previous_sibling(id),
            }
            match after_other {
                None => return true,
                Some(id) if id == node => return false,
                Some(id) => after_other = document.next_sibling(id),
            }
            match before_other {
                None => return false,
                Some(id) if id == node => return true,
                Some(id) => before_other = document.previous_sibling(id),
            }
        }
    }

    /// Called when a node is removed from the tree other than by clearing a
    /// `selectedcontent` element or by the adoption agency algorithm; such a
    /// removal is not one the index follows, so the lookups walk the `select`s
    /// from then on.
    pub(crate) fn note_removal(&mut self) {
        if self.selectedcontent.any {
            self.selectedcontent.walk_all = true;
        }
    }

    /// The `select` elements that are `node` or around it, nearest first.
    fn enclosing_selects(&self, node: NodeId) -> Vec<NodeId> {
        std::iter::once(node)
            .chain(self.document.ancestors(node))
            .filter(|&ancestor| self.is_html_named(ancestor, "select"))
            .collect()
    }

    /// Whether `ancestor` is `node` or one of its ancestors.
    fn is_inclusive_ancestor(&self, ancestor: NodeId, node: NodeId) -> bool {
        node == ancestor || self.document.ancestors(node).any(|id| id == ancestor)
    }

    /// The `option` in `select`'s list of options whose selectedness this
    /// parser currently computes as true: the "selectedness setting
    /// algorithm"
    /// ([HTML § the `select` element](https://html.spec.whatwg.org/multipage/form-elements.html))
    /// run after every `option` seen so far has been inserted converges to
    /// the last `option` in tree order that carries the `selected`
    /// attribute or, when none does and `select`'s display size is 1, the
    /// first enabled `option` — by induction on insertion order: inserting
    /// an `option` either leaves a lone previously-selected `option` alone
    /// (fewer than two are selected), promotes a fresh `selected`-attributed
    /// `option` over it (demoting the old one, since two are now selected
    /// and it is not the last), or — when nothing was selected yet — falls
    /// back to the default-first rule. [`SelectState`] tracks exactly the
    /// two facts that recurrence depends on, so this needs no rescan.
    fn selected_option(&self, select: NodeId) -> Option<NodeId> {
        let state = self.select_state.get(&select)?;
        state.last_selected_attribute_option.or({
            if state.allow_default_first {
                state.first_enabled_option
            } else {
                None
            }
        })
    }

    // ------------------------------------------------------------- lookups

    /// "To get the nearest ancestor `select` given an `Element` `element`"
    /// ([HTML § the `option` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element)).
    fn option_nearest_ancestor_select(&self, element: NodeId) -> Option<NodeId> {
        let mut ancestor_optgroup: Option<NodeId> = None;
        for ancestor in self.document.ancestors(element) {
            if self.is_html_named(ancestor, "datalist")
                || self.is_html_named(ancestor, "hr")
                || self.is_html_named(ancestor, "option")
            {
                return None;
            }
            if self.is_html_named(ancestor, "optgroup") {
                if ancestor_optgroup.is_some() {
                    return None;
                }
                ancestor_optgroup = Some(ancestor);
            }
            if self.is_html_named(ancestor, "select") {
                return Some(ancestor);
            }
        }
        None
    }

    /// The ancestor walk shared by the `selectedcontent` element's "HTML
    /// element post-connection steps" and by
    /// [`Self::select_enabled_selectedcontent`]'s "disabled" check
    /// ([HTML § the `selectedcontent` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element)):
    /// the nearest `select` ancestor (if any), and whether `selectedcontent`
    /// is disabled — nested inside another `select`, or inside an `option`
    /// or `selectedcontent` element.
    ///
    /// Computed on demand from the current tree rather than cached: right
    /// after the element is inserted that is the chain the post-connection
    /// steps see, and later it is the one the "disabled" check is defined on.
    fn selectedcontent_ancestry(&self, selectedcontent: NodeId) -> (Option<NodeId>, bool) {
        let mut nearest_select = None;
        for ancestor in self.document.ancestors(selectedcontent) {
            if self.is_html_named(ancestor, "select") {
                if nearest_select.is_none() {
                    nearest_select = Some(ancestor);
                    continue;
                }
                return (nearest_select, true);
            }
            if self.is_html_named(ancestor, "option")
                || self.is_html_named(ancestor, "selectedcontent")
            {
                return (nearest_select, true);
            }
        }
        (nearest_select, false)
    }

    /// An `option` element is "disabled"
    /// ([HTML § the `option` element](https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element))
    /// if it carries the `disabled` attribute itself, or if its nearest
    /// ancestor among `select`, `hr`, `datalist`, `option` and `optgroup`
    /// elements is an `optgroup` that carries the `disabled` attribute.
    ///
    /// An `optgroup`'s attribute is read once, rather than for every `option`
    /// in it, for the same reason as [`Self::select_attributes`].
    fn is_option_disabled(&mut self, option: NodeId) -> bool {
        if self.document.has_attribute(option, "disabled") {
            return true;
        }
        let mut optgroup = None;
        for ancestor in self.document.ancestors(option) {
            if self.is_html_named(ancestor, "select")
                || self.is_html_named(ancestor, "hr")
                || self.is_html_named(ancestor, "datalist")
                || self.is_html_named(ancestor, "option")
            {
                return false;
            }
            if self.is_html_named(ancestor, "optgroup") {
                optgroup = Some(ancestor);
                break;
            }
        }
        let Some(optgroup) = optgroup else {
            return false;
        };
        if let Some(disabled) = self.disabled_optgroups.get(&optgroup) {
            return *disabled;
        }
        let disabled = self.document.has_attribute(optgroup, "disabled");
        self.disabled_optgroups.insert(optgroup, disabled);
        disabled
    }

    /// The `multiple` attribute and the display size of a `select`, read once
    /// for each `select` rather than for every `option` inside it: only the
    /// tree builder sets attributes while the document is parsed, and never
    /// those of a `select` once it exists.
    fn select_attributes(&mut self, select: NodeId) -> SelectAttributes {
        if let Some(attributes) = self.select_attributes.get(&select) {
            return *attributes;
        }
        let attributes = SelectAttributes {
            multiple: self.document.has_attribute(select, "multiple"),
            display_size: self.display_size(select),
        };
        self.select_attributes.insert(select, attributes);
        attributes
    }

    /// The "display size"
    /// ([HTML § the `select` element](https://html.spec.whatwg.org/multipage/form-elements.html))
    /// of a `select` element: its `size` attribute, parsed as a non-negative
    /// integer, if that succeeds; otherwise 4 if `multiple` is present, else
    /// 1.
    fn display_size(&self, select: NodeId) -> u32 {
        if let Some(raw) = self.document.get_attribute(select, "size") {
            if let Some(value) = parse_non_negative_integer(raw) {
                return value;
            }
        }
        if self.document.has_attribute(select, "multiple") {
            4
        } else {
            1
        }
    }

    /// Whether `id` is an HTML-namespace element with local name `name`.
    fn is_html_named(&self, id: NodeId, name: &str) -> bool {
        self.document.element(id).is_some_and(|data| {
            data.namespace_uri() == Some(HTML_NAMESPACE) && data.local_name() == name
        })
    }
}

/// The "rules for parsing non-negative integers", restricted to what the
/// `size` attribute needs: optional leading ASCII whitespace, an optional
/// `+` sign, then one or more ASCII digits (trailing garbage is ignored, as
/// the standard's own algorithm allows). A leading `-` is not itself
/// special-cased — like the standard's version, it simply fails to find any
/// digits immediately after, and parsing fails.
fn parse_non_negative_integer(value: &str) -> Option<u32> {
    let trimmed = value.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
    let rest = trimmed.strip_prefix('+').unwrap_or(trimmed);
    let digits_len = rest
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_len == 0 {
        return None;
    }
    rest[..digits_len].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::parse_non_negative_integer;

    #[test]
    fn parses_plain_digits() {
        assert_eq!(parse_non_negative_integer("3"), Some(3));
        assert_eq!(parse_non_negative_integer("42"), Some(42));
    }

    #[test]
    fn accepts_leading_whitespace_and_plus_ignores_trailing_garbage() {
        assert_eq!(parse_non_negative_integer("  7"), Some(7));
        assert_eq!(parse_non_negative_integer("+7"), Some(7));
        assert_eq!(parse_non_negative_integer(" +7abc"), Some(7));
        assert_eq!(parse_non_negative_integer("7.5"), Some(7));
    }

    #[test]
    fn rejects_negative_or_absent_digits() {
        assert_eq!(parse_non_negative_integer("-1"), None);
        assert_eq!(parse_non_negative_integer(""), None);
        assert_eq!(parse_non_negative_integer("abc"), None);
        assert_eq!(parse_non_negative_integer("   "), None);
    }
}

#[cfg(test)]
mod index_tests {
    use oxixml_dom::NodeId;

    use super::super::TreeBuilder;
    use crate::parse::{ParseOptions, finish_document};

    /// What `source` parses to — its tree and its errors — with the lookups using the index or,
    /// with `walk_all`, walking every `select`; and the `select`s the parse put in walk mode.
    fn parse(source: &str, walk_all: bool) -> (String, Vec<NodeId>, bool) {
        let mut builder = TreeBuilder::new(source, false, ParseOptions::DEFAULT_MAX_DEPTH);
        builder.selectedcontent.walk_all = walk_all;
        builder.run();
        let mut walked: Vec<NodeId> = builder.selectedcontent.walked.iter().copied().collect();
        walked.sort_unstable();
        let walks_all = builder.selectedcontent.walk_all;
        let output = finish_document(builder);
        let mut text = crate::dump_tree(&output);
        for error in output.errors() {
            let position = error.position();
            text.push_str(&format!(
                "! {} {}@{}\n",
                error.code(),
                position.line,
                position.offset
            ));
        }
        (text, walked, walks_all)
    }

    /// The `select` elements of `source`'s tree that are in walk mode after its parse.
    fn walked_selects(source: &str) -> usize {
        let (_, walked, walks_all) = parse(source, false);
        assert!(!walks_all, "{source}");
        walked.len()
    }

    /// A `selectedcontent` element cleared out of the tree, inside a formatting element that the
    /// adoption agency algorithm then moves back into the `select`, makes that `select`'s lookups
    /// walk it; a `select` after it keeps using the index, and moves of nodes that hold no
    /// `selectedcontent` element walk nothing.
    #[test]
    fn a_move_that_brings_a_selectedcontent_into_a_select_walks_that_select_only() {
        let moved = "<select><selectedcontent><b><div><selectedcontent>s</selectedcontent>\
                     <option selected>x</option></b>";
        assert_eq!(walked_selects(moved), 1);
        let followed = format!(
            "{moved}</select><select><button><selectedcontent></selectedcontent></button>\
             <option>a</option><option selected>b</option></select>"
        );
        assert_eq!(walked_selects(&followed), 1);
        for holding_none in [
            "<select><selectedcontent><a><div><option selected></option></a>",
            "<select><a><selectedcontent><button><option></option><a>",
            "<select><option>a</option><b><div><selectedcontent>F</selectedcontent></b>\
             <button><selectedcontent>s</selectedcontent></button><option selected>o</option>",
        ] {
            assert_eq!(walked_selects(holding_none), 0, "{holding_none}");
        }
    }

    /// Whatever the index knows or has forgotten, every parse gives what walking every `select`
    /// for every lookup gives: the inputs that move nodes in and around `select`s above, and many
    /// small documents made of the tags that bring those moves about.
    #[test]
    fn the_index_answers_as_walking_every_select_does() {
        let mut sources: Vec<String> = [
            "<select><selectedcontent><b><div><selectedcontent>s</selectedcontent>\
             <option selected>x</option></b>",
            "<select><selectedcontent><a><div><selectedcontent>s</selectedcontent>\
             <option selected></option></a><option selected>y</option></select>",
            "<select><selectedcontent><a><div><option selected></option></a>",
            "<select><a><selectedcontent><button><option></option><a>",
            "<select><table><tr><td><button><selectedcontent>F</selectedcontent></button></td>\
             </tr><selectedcontent>N</selectedcontent><option selected>o</option></table>",
        ]
        .iter()
        .map(|source| (*source).to_owned())
        .collect();
        let pieces = [
            "<select>",
            "</select>",
            "<selectedcontent>",
            "</selectedcontent>",
            "<option>",
            "<option selected>",
            "</option>",
            "<b>",
            "</b>",
            "<a>",
            "</a>",
            "<div>",
            "</div>",
            "<table>",
            "<tr>",
            "<td>",
            "</table>",
            "<button>",
            "</button>",
            "x",
            "<i>",
            "</i>",
        ];
        let mut state = 0x5eed_u64;
        for round in 0..3_000 {
            let mut source = String::new();
            for _ in 0..6 + round % 12 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let piece = usize::try_from(state >> 33).unwrap_or_default() % pieces.len();
                source.push_str(pieces[piece]);
            }
            sources.push(source);
        }
        let mut walked_any = false;
        for source in &sources {
            let (indexed, walked, _) = parse(source, false);
            let (walking, _, _) = parse(source, true);
            assert_eq!(indexed, walking, "{source}");
            walked_any |= !walked.is_empty();
        }
        assert!(walked_any, "no input put a select in walk mode");
    }
}
