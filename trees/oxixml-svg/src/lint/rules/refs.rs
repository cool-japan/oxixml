//! Document-level reference resolution: dangling `url(#x)`/`href="#x"`
//! targets ([`resolve_dangling`]), `<use>` instantiation cycles
//! ([`detect_use_cycles`]), and gradient/pattern/filter `href`-template
//! chain cycles ([`detect_chain_cycles`]).
//!
//! These three passes all run after `super::Walker::walk` has finished,
//! because they need the *complete* `id` → node table: a reference may
//! legally point forward, to an element documented later than the
//! reference itself, so no reference can be conclusively judged dangling
//! (or acyclic) from a single left-to-right walk alone.
//!
//! # Two different cycle shapes
//!
//! `<use>` and the gradient/pattern/filter `href` chain are cycle-checked
//! by two genuinely different algorithms, because they are two genuinely
//! different graph shapes:
//!
//! - A gradient/pattern/filter `href` is *template inheritance*: each node
//!   has at most one outgoing edge, so the "would-follow" graph is a
//!   simple function graph (a linked list per starting node). Walking one
//!   node at a time with a visited set local to that walk finds a cycle
//!   exactly when a node repeats.
//! - `<use>` is *content instantiation*: expanding a `<use>` walks its
//!   target's entire subtree looking for further nested `<use>` elements,
//!   each of which recursively expands its own target. This is a real,
//!   branching graph traversal (a `<symbol>` can contain several `<use>`
//!   children, none of which are a cycle with each other), so it needs a
//!   `currently_open` set that is pushed onto when a branch is entered and
//!   popped from when that branch's expansion is fully explored — a
//!   global "ever visited" set would wrongly flag the ordinary, legal case
//!   of the same target being instantiated twice from two independent
//!   `<use>` elements. [`use_reaches_cycle`] implements this as an
//!   iterative (explicit-stack, no recursion) depth-first search.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use oxixml_dom::{Document, NodeId};

use crate::lint::diagnostic::{Diagnostic, codes};
use crate::ns::{SVG_NAMESPACE, XLINK_NAMESPACE};
use crate::values::aspect::{PreserveAspectRatio, ViewBox};
use crate::values::iri::{effective_href, local_reference};
use crate::values::transform::TransformList;

use super::attrs::RefSite;

/// What the fragment of a reference into the same document leads to.
#[derive(Debug, PartialEq, Eq)]
enum Target {
    /// This element.
    Element(NodeId),
    /// No element: the fragment names a view of the document, or a moment.
    View,
    /// The element with this `id`, which the document does not have.
    Missing(Box<str>),
}

/// Finds what `fragment`, the part of a reference after the `#`, leads to.
/// Nearly always it is the `id` of an element. The other forms are:
///
/// - `xpointer(id(x))`, the long form of `x` (SVG 1.1 §17.1.3);
/// - `svgView(...)` (SVG 1.1 §17.3.2) and, since SVG 2 (§16.3.2), `xywh=...`
///   and `t=...`: a part of the picture, and of the time. A time may also
///   follow an `id`, as in `x&t=5`;
/// - any of them with characters written as `%` and two digits.
fn follow(fragment: &str, id_table: &HashMap<Box<str>, NodeId>) -> Target {
    if let Some(&node) = id_table.get(fragment) {
        return Target::Element(node);
    }
    let fragment = percent_decoded(fragment);
    let mut name = &*fragment;
    while let Some((before, segment)) = name.rsplit_once('&') {
        if !is_segment(segment) {
            break;
        }
        name = before;
    }
    if is_segment(name) || is_view(name) {
        return Target::View;
    }
    let id = id_of_xpointer(name).unwrap_or(name);
    match id_table.get(id) {
        Some(&node) => Target::Element(node),
        None => Target::Missing(id.into()),
    }
}

/// True for `svgView(viewBox(0,0,9,9);transform(scale(5)))` and the like: a
/// list in which each part has the value of the attribute of its name.
fn is_view(text: &str) -> bool {
    let Some(parts) = text
        .strip_prefix("svgView(")
        .and_then(|parts| parts.strip_suffix(')'))
    else {
        return false;
    };
    parts.split(';').all(|part| {
        let Some((name, value)) = part
            .strip_suffix(')')
            .and_then(|part| part.trim_start().split_once('('))
        else {
            return false;
        };
        match name {
            "viewBox" => ViewBox::parse(value).is_ok(),
            "preserveAspectRatio" => PreserveAspectRatio::parse(value).is_ok(),
            "transform" => TransformList::parse(value).is_ok(),
            // These two are gone since SVG 2.
            "zoomAndPan" => matches!(value, "disable" | "magnify"),
            "viewTarget" => !value.is_empty(),
            _ => false,
        }
    })
}

/// True for the two dimensions of a media fragment that SVG has.
fn is_segment(text: &str) -> bool {
    ["t=", "xywh="]
        .iter()
        .any(|name| text.len() > name.len() && text.starts_with(name))
}

/// The `x` of `xpointer(id(x))`, which may stand in quotes.
fn id_of_xpointer(fragment: &str) -> Option<&str> {
    let id = fragment.strip_prefix("xpointer(id(")?.strip_suffix("))")?;
    let quoted = ['\'', '"']
        .into_iter()
        .find_map(|quote| id.strip_prefix(quote)?.strip_suffix(quote));
    Some(quoted.unwrap_or(id))
}

/// `text` with the character for every `%` and its two digits; `text` as it
/// is if that gives no UTF-8.
fn percent_decoded(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return Cow::Borrowed(text);
    }
    let digit = |byte: u8| {
        char::from(byte)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        if let (b'%', [high, low, after @ ..]) = (first, tail)
            && let (Some(high), Some(low)) = (digit(*high), digit(*low))
        {
            bytes.push(high * 16 + low);
            rest = after;
        } else {
            bytes.push(*first);
        }
    }
    String::from_utf8(bytes).map_or(Cow::Borrowed(text), Cow::Owned)
}

/// Reports [`codes::DANGLING_REFERENCE`] for every collected [`RefSite`]
/// that asks for an `id` which is absent from `id_table` and from
/// `foreign_ids`, or for a view of the document where only an element can
/// stand.
///
/// The other passes do not ask for `foreign_ids`: what stands in foreign
/// content is not checked, so a cycle through it is not looked for.
pub(super) fn resolve_dangling(
    id_table: &HashMap<Box<str>, NodeId>,
    foreign_ids: &HashSet<Box<str>>,
    ref_sites: &[RefSite],
    diagnostics: &mut Vec<Diagnostic>,
) {
    for site in ref_sites {
        let id = match follow(&site.reference, id_table) {
            Target::Element(_) => continue,
            Target::View if site.is_link => continue,
            Target::View => site.reference.clone(),
            Target::Missing(id) => id,
        };
        if foreign_ids.contains(&id) || foreign_ids.contains(&site.reference) {
            continue;
        }
        diagnostics.push(Diagnostic::warning(
            codes::DANGLING_REFERENCE,
            format!("reference to nonexistent id `#{id}`"),
            site.node,
        ));
    }
}

/// Resolves `node`'s effective `href` (SVG 2 `href` over legacy
/// `xlink:href`, per [`effective_href`]) to the [`NodeId`] it names, via
/// `id_table`.
///
/// Returns [`None`] when `node` has no `href`/`xlink:href`, the reference
/// is not a same-document fragment (`#id`) or names a view, or the id does
/// not exist — every one of those is simply "nothing further to expand" for
/// cycle-detection purposes (a dangling reference is separately reported
/// by [`resolve_dangling`], not treated as a cycle).
fn resolve_href_target(
    doc: &Document,
    node: NodeId,
    id_table: &HashMap<Box<str>, NodeId>,
) -> Option<NodeId> {
    let href = doc.get_attribute(node, "href");
    let xlink_href = doc.get_attribute_ns(node, Some(XLINK_NAMESPACE), "href");
    let effective = effective_href(href, xlink_href)?;
    match follow(local_reference(effective)?, id_table) {
        Target::Element(target) => Some(target),
        Target::View | Target::Missing(_) => None,
    }
}

/// Reports [`codes::CIRCULAR_REFERENCE`] for every `<use>` in `use_nodes`
/// whose instantiation (directly or transitively, through nested `<use>`
/// expansion) reaches itself or one of its own ancestors. One diagnostic
/// per cyclic `<use>`, attached to that `<use>` itself; independent
/// sibling `<use>` elements that are not themselves part of a cycle are
/// unaffected even if they target the same, otherwise-cyclic subtree.
pub(super) fn detect_use_cycles(
    doc: &Document,
    use_nodes: &[NodeId],
    id_table: &HashMap<Box<str>, NodeId>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for &start in use_nodes {
        if use_reaches_cycle(doc, start, id_table) {
            diagnostics.push(Diagnostic::error(
                codes::CIRCULAR_REFERENCE,
                "`<use>` instantiation forms a reference cycle",
                start,
            ));
        }
    }
}

/// One entry of the explicit DFS stack [`use_reaches_cycle`] drives:
/// `opened` is the target node this frame is currently expanding (already
/// inserted into the walk's `currently_open` set), and `remaining` is the
/// nested `<use>` descendants of `opened` still to visit.
struct Frame {
    opened: NodeId,
    remaining: Vec<NodeId>,
}

/// See the [module documentation](self) for why this needs a
/// `currently_open` set with proper push/pop (open-on-enter,
/// close-on-backtrack) discipline rather than a single global visited set.
fn use_reaches_cycle(doc: &Document, start: NodeId, id_table: &HashMap<Box<str>, NodeId>) -> bool {
    // Instantiating `start` happens lexically inside every one of its own
    // ancestors (and inside itself, from the caller's point of view), so a
    // `<use>` that resolves back to any of those is an immediate cycle —
    // referencing one's own container, not just one's own literal self.
    let mut currently_open: HashSet<NodeId> = doc.ancestors(start).collect();
    currently_open.insert(start);

    let mut frames: Vec<Frame> = Vec::new();
    let mut current = start;

    loop {
        if let Some(target) = resolve_href_target(doc, current, id_table) {
            if currently_open.contains(&target) {
                return true;
            }
            currently_open.insert(target);
            let nested: Vec<NodeId> = doc
                .descendants(target)
                .filter(|&node| is_use_element(doc, node))
                .collect();
            frames.push(Frame {
                opened: target,
                remaining: nested,
            });
        }
        // Advance to the next `<use>` to expand, backtracking (closing
        // exhausted frames) as needed.
        loop {
            match frames.last_mut() {
                None => return false,
                Some(frame) => {
                    if let Some(next) = frame.remaining.pop() {
                        current = next;
                        break;
                    }
                    currently_open.remove(&frame.opened);
                    frames.pop();
                }
            }
        }
    }
}

fn is_use_element(doc: &Document, node: NodeId) -> bool {
    doc.element(node).is_some_and(|element| {
        element.namespace_uri() == Some(SVG_NAMESPACE) && element.local_name() == "use"
    })
}

/// Reports [`codes::CIRCULAR_REFERENCE`] for every gradient/pattern/filter
/// in `chain_nodes` whose `href` template chain loops back on a node
/// already visited earlier in the same chain. One diagnostic per cyclic
/// chain, attached to the starting node of that walk.
pub(super) fn detect_chain_cycles(
    doc: &Document,
    chain_nodes: &[NodeId],
    id_table: &HashMap<Box<str>, NodeId>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for &start in chain_nodes {
        let mut seen: HashSet<NodeId> = HashSet::new();
        seen.insert(start);
        let mut current = start;
        while let Some(next) = resolve_href_target(doc, current, id_table) {
            if seen.contains(&next) {
                diagnostics.push(Diagnostic::error(
                    codes::CIRCULAR_REFERENCE,
                    "`href` template chain forms a reference cycle",
                    start,
                ));
                break;
            }
            seen.insert(next);
            current = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use oxixml_dom::build::parse_str;

    use super::*;

    /// Builds a document and its full `id` → node table (first-wins, no
    /// duplicate handling needed for these fixtures).
    fn doc_with_ids(svg: &str) -> (Document, HashMap<Box<str>, NodeId>) {
        let doc = parse_str(svg).expect("fixture is well-formed XML");
        let mut table = HashMap::new();
        for node in doc.descendants(doc.root()) {
            if doc.kind(node) == Some(oxixml_dom::NodeKind::Element)
                && let Some(id) = doc.get_attribute(node, "id")
            {
                table.entry(Box::from(id)).or_insert(node);
            }
        }
        (doc, table)
    }

    // ---- resolve_href_target ----

    #[test]
    fn resolve_href_target_finds_the_id_table_entry() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u" href="#t"/><rect id="t"/></svg>"##,
        );
        let use_node = *table.get("u").expect("id table has u");
        let target = resolve_href_target(&doc, use_node, &table);
        assert_eq!(target, table.get("t").copied());
    }

    #[test]
    fn resolve_href_target_is_none_without_an_href() {
        let (doc, table) =
            doc_with_ids(r##"<svg xmlns="http://www.w3.org/2000/svg"><rect id="r"/></svg>"##);
        let rect = *table.get("r").expect("id table has r");
        assert_eq!(resolve_href_target(&doc, rect, &table), None);
    }

    #[test]
    fn resolve_href_target_is_none_for_an_external_reference() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u" href="other.svg#t"/></svg>"##,
        );
        let use_node = *table.get("u").expect("id table has u");
        assert_eq!(resolve_href_target(&doc, use_node, &table), None);
    }

    #[test]
    fn resolve_href_target_is_none_for_a_dangling_reference() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u" href="#nope"/></svg>"##,
        );
        let use_node = *table.get("u").expect("id table has u");
        assert_eq!(resolve_href_target(&doc, use_node, &table), None);
    }

    #[test]
    fn resolve_href_target_prefers_href_over_xlink_href() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <use id="u" href="#a" xlink:href="#b"/><rect id="a"/><rect id="b"/>
               </svg>"##,
        );
        let use_node = *table.get("u").expect("id table has u");
        assert_eq!(
            resolve_href_target(&doc, use_node, &table),
            table.get("a").copied()
        );
    }

    // ---- use_reaches_cycle ----

    #[test]
    fn use_reaches_cycle_is_true_for_direct_self_reference() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u" href="#u"/></svg>"##,
        );
        let use_node = *table.get("u").expect("id table has u");
        assert!(use_reaches_cycle(&doc, use_node, &table));
    }

    #[test]
    fn use_reaches_cycle_is_false_for_a_use_with_no_target() {
        let (doc, table) =
            doc_with_ids(r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u"/></svg>"##);
        let use_node = *table.get("u").expect("id table has u");
        assert!(!use_reaches_cycle(&doc, use_node, &table));
    }

    #[test]
    fn use_reaches_cycle_is_false_for_a_simple_non_cyclic_target() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><symbol id="s"><rect/></symbol><use id="u" href="#s"/></svg>"##,
        );
        let use_node = *table.get("u").expect("id table has u");
        assert!(!use_reaches_cycle(&doc, use_node, &table));
    }

    // ---- detect_chain_cycles ----

    #[test]
    fn detect_chain_cycles_reports_a_two_node_cycle() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <linearGradient id="a" href="#b"/>
                 <linearGradient id="b" href="#a"/>
               </svg>"##,
        );
        let a = *table.get("a").expect("id table has a");
        let b = *table.get("b").expect("id table has b");
        let mut diagnostics = Vec::new();
        detect_chain_cycles(&doc, &[a, b], &table, &mut diagnostics);
        assert_eq!(diagnostics.len(), 2);
        assert!(
            diagnostics
                .iter()
                .all(|d| d.code() == codes::CIRCULAR_REFERENCE)
        );
    }

    #[test]
    fn detect_chain_cycles_is_silent_for_a_plain_chain() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <linearGradient id="base"/>
                 <linearGradient id="derived" href="#base"/>
               </svg>"##,
        );
        let derived = *table.get("derived").expect("id table has derived");
        let mut diagnostics = Vec::new();
        detect_chain_cycles(&doc, &[derived], &table, &mut diagnostics);
        assert!(diagnostics.is_empty());
    }

    // ---- resolve_dangling ----

    #[test]
    fn resolve_dangling_reports_missing_targets_only() {
        let mut table: HashMap<Box<str>, NodeId> = HashMap::new();
        table.insert("exists".into(), NodeId::from_index(1));
        let sites = vec![
            RefSite {
                node: NodeId::from_index(2),
                reference: "exists".into(),
                is_link: false,
            },
            RefSite {
                node: NodeId::from_index(3),
                reference: "missing".into(),
                is_link: false,
            },
            RefSite {
                node: NodeId::from_index(4),
                reference: "foreign".into(),
                is_link: false,
            },
        ];
        let foreign = HashSet::from(["foreign".into()]);
        let mut diagnostics = Vec::new();
        resolve_dangling(&table, &foreign, &sites, &mut diagnostics);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code(), codes::DANGLING_REFERENCE);
        assert_eq!(diagnostics[0].node(), NodeId::from_index(3));
    }

    // ---- follow ----

    #[test]
    fn a_fragment_is_an_id_in_one_of_its_forms() {
        let (_, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"/><g id="é"/><g id="b&amp;c"/></svg>"##,
        );
        let a = Target::Element(*table.get("a").expect("id table has a"));
        for fragment in [
            "a",
            "xpointer(id(a))",
            "xpointer(id('a'))",
            "xpointer(id(\"a\"))",
            "%61",
            "xpointer%28id(a))",
            "a&t=5",
        ] {
            assert_eq!(follow(fragment, &table), a, "{fragment}");
        }
        for (fragment, id) in [("é", "é"), ("%C3%a9", "é"), ("b&c", "b&c")] {
            let node = *table.get(id).expect("id table has it");
            assert_eq!(follow(fragment, &table), Target::Element(node));
        }
    }

    #[test]
    fn a_fragment_may_name_a_view_or_a_moment() {
        let table = HashMap::new();
        for fragment in [
            "svgView(viewBox(0,0,200,200))",
            "svgView(viewBox(0,0,200,200);preserveAspectRatio(none))",
            "svgView(viewBox(0,0,200,200)%3BpreserveAspectRatio(none))&t=2",
            "svgView(viewBox(0 0 200 200); transform(translate(1,2)rotate(3)))",
            "svgView(zoomAndPan(magnify);viewTarget(a))",
            "xywh=0,200,1000,1000",
            "xywh=0,200,1000,1000&t=10",
            "t=10",
        ] {
            assert_eq!(follow(fragment, &table), Target::View, "{fragment}");
        }
    }

    #[test]
    fn a_fragment_of_no_known_form_is_an_id_that_is_missing() {
        let table = HashMap::new();
        for (fragment, id) in [
            ("a", "a"),
            ("xpointer(id(a))", "a"),
            ("a&t=5", "a"),
            ("a&b", "a&b"),
            ("a&b&t=5", "a&b"),
            ("t=", "t="),
            ("svgView", "svgView"),
            ("svgView(viewBox(0,0,1,1)", "svgView(viewBox(0,0,1,1)"),
            ("svgview(viewBox(0,0,1,1))", "svgview(viewBox(0,0,1,1))"),
            ("svgView(viewBox(0,0,1))", "svgView(viewBox(0,0,1))"),
            ("svgView(box(0,0,1,1))", "svgView(box(0,0,1,1))"),
            ("svgView()", "svgView()"),
            ("xpointer(/1/2)", "xpointer(/1/2)"),
            ("view=1", "view=1"),
            ("100%", "100%"),
            ("%ff", "%ff"),
            ("%4", "%4"),
            ("%+1", "%+1"),
        ] {
            assert_eq!(follow(fragment, &table), Target::Missing(id.into()));
        }
    }

    // ---- is_use_element ----

    #[test]
    fn is_use_element_is_true_only_for_svg_namespace_use() {
        let (doc, table) = doc_with_ids(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><use id="u"/><rect id="r"/></svg>"##,
        );
        assert!(is_use_element(&doc, *table.get("u").expect("u")));
        assert!(!is_use_element(&doc, *table.get("r").expect("r")));
    }
}
