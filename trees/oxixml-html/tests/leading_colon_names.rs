//! Attribute names that begin with a colon. `:a` is a name of its own, which HTML §13.2.5.33
//! compares with the other names of the tag as written, and not a spelling of `a`. Whether a
//! later attribute of the same tag, or of a repeated `<html>` or `<body>` tag, is added depends
//! on the names the element's attributes have in the DOM, and must not depend on how many
//! attributes the element has: past the first 32, the tree builder keeps track of the names it
//! has given in a set rather than looking through the element's attributes.

use oxixml_dom::NodeId;
use oxixml_html::{
    HTML_NAMESPACE, MATHML_NAMESPACE, ParseOutput, SVG_NAMESPACE, parse_document, serialize,
};

/// One attribute as the DOM holds it: qualified name, namespace, prefix, local name and value.
type Held = (String, Option<String>, Option<String>, String, String);

/// Attribute names in the forms the DOM reads differently from the tag: with a leading colon
/// or more, a trailing colon, a colon alone, rewritten into an XML name (`a<` becomes `a_`), and
/// names that SVG and MathML elements adjust or move into a namespace.
const FORMS: [&str; 14] = [
    "a",
    ":a",
    "::a",
    ":::a",
    ":",
    "::",
    "a:",
    ":a:",
    "a<",
    ":a_",
    "xlink:href",
    ":xlink:href",
    "definitionurl",
    ":viewbox",
];

/// A number of filler attributes, none of them named like a form, that takes an element past
/// the 32 attributes whose names are compared one by one.
const WIDE: usize = 40;

fn filler(count: usize) -> String {
    (0..count).map(|i| format!(" fill{i}=f")).collect()
}

/// The elements of the document named `name` in `namespace`, in document order.
fn elements(parsed: &ParseOutput, namespace: &str, name: &str) -> Vec<NodeId> {
    let document = parsed.document();
    document
        .get_elements_by_tag_name_ns(document.root(), Some(namespace), name)
        .collect()
}

/// The attributes of `element` other than the filler, in the order the element holds them.
fn held(parsed: &ParseOutput, element: NodeId) -> Vec<Held> {
    let document = parsed.document();
    document
        .attributes(element)
        .filter_map(|attribute| {
            let data = document.attr(attribute)?;
            let name = document.node_name(attribute)?;
            if name.starts_with("fill") {
                return None;
            }
            Some((
                name,
                data.namespace_uri().map(str::to_owned),
                data.prefix().map(str::to_owned),
                data.local_name().to_owned(),
                data.value().to_owned(),
            ))
        })
        .collect()
}

/// The qualified names and values of [`held`].
fn named(parsed: &ParseOutput, element: NodeId) -> Vec<(String, String)> {
    held(parsed, element)
        .into_iter()
        .map(|(name, _, _, _, value)| (name, value))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn a_name_and_the_same_name_after_a_colon_are_two_names() {
    for x in [String::new(), filler(WIDE)] {
        for (source, namespace, name, expected) in [
            (
                format!("<p :a=1 a=2{x}>"),
                HTML_NAMESPACE,
                "p",
                vec![(":a", "1"), ("a", "2")],
            ),
            (
                format!("<p{x} :a=1 a=2>"),
                HTML_NAMESPACE,
                "p",
                vec![(":a", "1"), ("a", "2")],
            ),
            (
                format!("<svg :a=1 a=2{x}></svg>"),
                SVG_NAMESPACE,
                "svg",
                vec![(":a", "1"), ("a", "2")],
            ),
            (
                format!("<p ::a=1 :a=2{x}>"),
                HTML_NAMESPACE,
                "p",
                vec![("::a", "1"), (":a", "2")],
            ),
            (
                format!("<html{x}><html :a=1><html a=2>"),
                HTML_NAMESPACE,
                "html",
                vec![(":a", "1"), ("a", "2")],
            ),
            (
                format!("<body{x}><body :a=1><body a=2>"),
                HTML_NAMESPACE,
                "body",
                vec![(":a", "1"), ("a", "2")],
            ),
            (
                format!("<html :a=1{x}><html a=2><html :a=3>"),
                HTML_NAMESPACE,
                "html",
                vec![(":a", "1"), ("a", "2")],
            ),
        ] {
            let parsed = parse_document(&source);
            let found = elements(&parsed, namespace, name);
            assert_eq!(found.len(), 1, "{source}");
            assert_eq!(named(&parsed, found[0]), pairs(&expected), "{source}");
            let text = serialize(&parsed);
            for (name, value) in expected {
                let written = format!(" {name}=\"{value}\"");
                assert_eq!(text.matches(&written).count(), 1, "{source}: {text}");
            }
        }
    }
}

/// Where the names go: each `{}` stands for one tag's attributes, and the elements named are
/// the ones whose attributes are compared.
const CONTEXTS: [(&str, &str, &str); 9] = [
    ("<p{}>", HTML_NAMESPACE, "p"),
    ("<svg{}></svg>", SVG_NAMESPACE, "svg"),
    ("<math{}></math>", MATHML_NAMESPACE, "math"),
    // The adoption agency algorithm gives the clone of `b` the attributes of the token again.
    ("<b{}><p>x</b>y", HTML_NAMESPACE, "b"),
    ("<html{}><html{}><html{}>", HTML_NAMESPACE, "html"),
    ("<body{}><body{}><body{}>", HTML_NAMESPACE, "body"),
    ("<html><body><html{}><body{}>", HTML_NAMESPACE, "html"),
    ("<html><body><html{}><body{}>", HTML_NAMESPACE, "body"),
    (
        "<html{}><body{}><p>x<html{}><body{}>",
        HTML_NAMESPACE,
        "body",
    ),
];

/// Fills the `{}` of `context` in turn from `lists`, the filler going on the tag `wide`, before
/// or after its names.
fn source(context: &str, lists: &[String], wide: usize, width: usize, after: bool) -> String {
    let mut out = String::new();
    let mut rest = context;
    let mut slot = 0;
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        let names = lists.get(slot).map_or("", String::as_str);
        let fill = if slot == wide {
            filler(width)
        } else {
            String::new()
        };
        if after {
            out.push_str(names);
            out.push_str(&fill);
        } else {
            out.push_str(&fill);
            out.push_str(names);
        }
        rest = &rest[at + 2..];
        slot += 1;
    }
    out.push_str(rest);
    out
}

#[test]
fn whether_a_name_is_taken_does_not_depend_on_how_many_attributes_the_element_has() {
    let mut compared = 0;
    for first in FORMS {
        for second in FORMS {
            for (context, namespace, name) in CONTEXTS {
                let slots = context.matches("{}").count();
                // The two names on one tag; each on a tag of its own; and, with three tags, none
                // on the first, the first name on the second, and the second name with the first
                // again on the third. The filler goes on each of the tags in turn.
                let mut arrangements = vec![vec![format!(" {first}=1 {second}=2")]];
                if slots > 1 {
                    arrangements.push(vec![format!(" {first}=1"), format!(" {second}=2")]);
                }
                if slots > 2 {
                    arrangements.push(vec![
                        String::new(),
                        format!(" {first}=1"),
                        format!(" {second}=2 {first}=3"),
                    ]);
                }
                for lists in &arrangements {
                    for wide in 0..slots {
                        for after in [false, true] {
                            let narrow = parse_document(&source(context, lists, wide, 0, after));
                            let expected: Vec<Vec<Held>> = elements(&narrow, namespace, name)
                                .into_iter()
                                .map(|element| held(&narrow, element))
                                .collect();
                            let text = source(context, lists, wide, WIDE, after);
                            let parsed = parse_document(&text);
                            let found: Vec<Vec<Held>> = elements(&parsed, namespace, name)
                                .into_iter()
                                .map(|element| held(&parsed, element))
                                .collect();
                            assert_eq!(found, expected, "{text}");
                            compared += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(compared, 16_464);
}
