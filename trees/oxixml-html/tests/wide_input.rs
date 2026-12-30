//! Documents with many attributes on one element, long runs of text and many repeated
//! constructs: the answers must be those of the straightforward algorithms, whichever side of
//! the parser's small-count threshold (32) an input falls on.

use std::collections::HashSet;

use oxixml_dom::NodeId;
use oxixml_html::{HTML_NAMESPACE, ParseOutput, dump_tree, parse_document};

/// Counts on both sides of the threshold below which names are compared one by one.
const COUNTS: [usize; 5] = [31, 32, 33, 34, 100];

fn element(parsed: &ParseOutput, name: &str) -> NodeId {
    let document = parsed.document();
    document
        .get_elements_by_tag_name_ns(document.root(), Some(HTML_NAMESPACE), name)
        .next()
        .unwrap_or_else(|| panic!("a {name} element"))
}

/// The attributes of `element` as (qualified name, value) pairs, in order.
fn attributes(parsed: &ParseOutput, element: NodeId) -> Vec<(String, String)> {
    let document = parsed.document();
    document
        .attributes(element)
        .map(|attribute| {
            (
                document.node_name(attribute).unwrap_or_default(),
                document
                    .node_value(attribute)
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect()
}

fn codes(parsed: &ParseOutput) -> Vec<(String, u64, u64, u64)> {
    parsed
        .errors()
        .iter()
        .map(|error| {
            let position = error.position();
            (
                error.code().to_owned(),
                position.line,
                position.column,
                position.offset,
            )
        })
        .collect()
}

/// Keeps the first of each name, in the order the names first appear.
fn first_of_each(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = Vec::new();
    for (name, value) in pairs {
        if !kept.iter().any(|(kept_name, _)| kept_name == name) {
            kept.push((name.clone(), value.clone()));
        }
    }
    kept
}

/// The attributes of an element by the names HTML gives them.
fn html_attributes(parsed: &ParseOutput, element: NodeId) -> Vec<(String, String)> {
    attributes(parsed, element)
        .into_iter()
        .zip(parsed.document().attributes(element))
        .map(|((name, value), node)| {
            let name = parsed.original_html(node).map_or(name, str::to_owned);
            (name, value)
        })
        .collect()
}

/// HTML § 13.2.5.33 drops an attribute only when "there is already an attribute on the token with the
/// exact same name", so what XML does not allow in a name loses none, on either side of the
/// threshold.
#[test]
fn attributes_whose_names_meet_once_rewritten_are_all_kept() {
    for count in COUNTS {
        // `a<i` and `a"i` are not XML names and become `a_i`, which is the name of another one.
        let mut source = String::from("<p");
        let mut given = Vec::new();
        let mut names = Vec::new();
        for i in 0..count {
            source.push_str(&format!(" a<{i}=x{i} a_{i}=y{i} a\"{i}=z{i}"));
            for (sign, value) in [('<', 'x'), ('_', 'y'), ('"', 'z')] {
                given.push((format!("a{sign}{i}"), format!("{value}{i}")));
            }
            // The one that is an XML name keeps it.
            names.extend([format!("a_{i}_2"), format!("a_{i}"), format!("a_{i}_3")]);
        }
        source.push('>');
        let parsed = parse_document(&source);
        let p = element(&parsed, "p");
        assert_eq!(html_attributes(&parsed, p), given, "{count} times three");
        let found = attributes(&parsed, p).into_iter().map(|(name, _)| name);
        assert_eq!(found.collect::<Vec<_>>(), names, "{count} times three");
        let rewritten = parsed
            .errors()
            .iter()
            .filter(|error| error.code() == oxixml_html::error::codes::UNREPRESENTABLE_NAME)
            .count();
        assert_eq!(rewritten, 2 * count, "{count} times three");
    }
}

/// The names an attribute gets in place of a taken one are tried once each, however many attributes
/// want the same one.
#[test]
fn many_attributes_with_one_name_in_xml_are_named_in_linear_time() {
    let signs = ['<', '"', '!', '#', '$', '%', '&', '(', ')', '*'];
    let count = 20_000;
    let given: Vec<String> = (0..count)
        .map(|mut i: usize| {
            let mut name = String::from("a");
            for _ in 0..5 {
                name.push(signs[i % signs.len()]);
                i /= signs.len();
            }
            name
        })
        .collect();
    // In one tag, and in one tag each.
    let tag = format!("<body {}>", given.join(" "));
    let tags: String = given.iter().map(|name| format!("<body {name}>")).collect();
    for source in [tag, tags] {
        let parsed = parse_document(&source);
        let body = element(&parsed, "body");
        let found = html_attributes(&parsed, body);
        assert_eq!(found.len(), count);
        assert!(found.iter().map(|(name, _)| name).eq(&given));
    }
}

#[test]
fn foreign_attributes_on_wide_elements_are_adjusted_on_both_sides_of_the_threshold() {
    for count in COUNTS {
        let plain: String = (0..count).map(|i| format!(" n{i}=v{i}")).collect();
        let parsed = parse_document(&format!(
            "<svg{plain} viewbox=a xlink:href=b definitionurl=c></svg><math{plain} definitionurl=d>"
        ));
        let dump = dump_tree(&parsed);
        assert!(dump.contains("viewBox=\"a\""), "{count}: {dump}");
        assert!(dump.contains("xlink href=\"b\""), "{count}: {dump}");
        assert!(dump.contains("definitionurl=\"c\""), "{count}: {dump}");
        assert!(dump.contains("definitionURL=\"d\""), "{count}: {dump}");
        assert_eq!(dump.matches(" n0=\"v0\"").count(), 2, "{count}: {dump}");
    }
}

#[test]
fn repeated_html_and_body_tags_add_only_missing_attributes_on_both_sides_of_the_threshold() {
    for count in COUNTS {
        let first: String = (0..count).map(|i| format!(" n{i}=first")).collect();
        let second: String = (0..2 * count)
            .map(|i| format!(" n{i}=second a<{i}=r"))
            .collect();
        let third: String = (0..2 * count)
            .map(|i| format!(" a_{i}=third a<{i}=third"))
            .collect();
        let source = format!(
            "<html{first}><body{first}><html{second}><body{second}><html{third}><body{third}>"
        );
        let parsed = parse_document(&source);
        let mut expected = Vec::new();
        for i in 0..count {
            expected.push((format!("n{i}"), "first".to_owned()));
        }
        for i in 0..2 * count {
            expected.push((format!("n{i}"), "second".to_owned()));
            expected.push((format!("a<{i}"), "r".to_owned()));
        }
        for i in 0..2 * count {
            expected.push((format!("a_{i}"), "third".to_owned()));
        }
        let expected = first_of_each(&expected);
        for name in ["html", "body"] {
            let element = element(&parsed, name);
            assert_eq!(html_attributes(&parsed, element), expected, "{name}");
            let names: HashSet<String> = attributes(&parsed, element)
                .into_iter()
                .map(|(name, _)| name)
                .collect();
            assert_eq!(names.len(), expected.len(), "{name}");
        }
    }
}

#[test]
fn characters_inserted_together_raise_the_errors_one_at_a_time_would() {
    let parsed = parse_document("<body>a\0b\u{1}c\0\0\u{b}d\u{fffe}e");
    assert!(dump_tree(&parsed).contains("\"abcde\""));
    let expected: Vec<(String, u64, u64, u64)> = [
        ("expected-doctype", 0, 6, 6),
        ("unexpected-null-character", 0, 8, 8),
        ("unexpected-null-character", 0, 8, 8),
        ("oxixml-unrepresentable-character-data", 0, 11, 11),
        ("unexpected-null-character", 0, 12, 12),
        ("unexpected-null-character", 0, 12, 12),
        ("unexpected-null-character", 0, 13, 13),
        ("unexpected-null-character", 0, 13, 13),
        ("oxixml-unrepresentable-character-data", 0, 17, 19),
        ("oxixml-unrepresentable-character-data", 0, 17, 19),
    ]
    .iter()
    .map(|(code, line, column, offset)| ((*code).to_owned(), *line, *column, *offset))
    .collect();
    assert_eq!(codes(&parsed), expected);

    let parsed = parse_document("<svg>a\0b\u{1}c\0\0\u{b}d</svg>");
    assert!(dump_tree(&parsed).contains("\"a\u{fffd}bc\u{fffd}\u{fffd}d\""));
    let expected: Vec<(String, u64, u64, u64)> = [
        ("expected-doctype", 0, 5, 5),
        ("unexpected-null-character", 0, 7, 7),
        ("unexpected-null-character", 0, 7, 7),
        ("oxixml-unrepresentable-character-data", 0, 10, 10),
        ("unexpected-null-character", 0, 11, 11),
        ("unexpected-null-character", 0, 11, 11),
        ("unexpected-null-character", 0, 12, 12),
        ("unexpected-null-character", 0, 12, 12),
        ("oxixml-unrepresentable-character-data", 0, 14, 14),
    ]
    .iter()
    .map(|(code, line, column, offset)| ((*code).to_owned(), *line, *column, *offset))
    .collect();
    assert_eq!(codes(&parsed), expected);
}

#[test]
fn long_runs_of_text_become_one_text_node_in_every_mode_that_inserts_characters_singly() {
    let run: String = "ab \u{1}".repeat(10_000);
    let clean: String = "ab ".repeat(10_000);
    for (source, expected) in [
        (format!("<body>{run}"), format!("\"{clean}\"")),
        (format!("<svg>{run}"), format!("\"{clean}\"")),
        (format!("<b>x</b><p>{run}"), format!("\"{clean}\"")),
        (format!("<table>{run}"), format!("\"{clean}\"")),
    ] {
        let parsed = parse_document(&source);
        let dump = dump_tree(&parsed);
        assert!(dump.contains(&expected), "{}", &source[..20]);
        let dropped = parsed
            .errors()
            .iter()
            .filter(|error| {
                error.code() == oxixml_html::error::codes::UNREPRESENTABLE_CHARACTER_DATA
            })
            .count();
        assert_eq!(dropped, 10_000, "{}", &source[..20]);
    }
    let spaces = " \t".repeat(10_000);
    let parsed = parse_document(&format!("<frameset>{spaces}x</frameset>{spaces}y"));
    assert!(dump_tree(&parsed).contains(&format!("\"{spaces}\"")));
}

#[test]
fn equal_formatting_elements_with_many_attributes_are_kept_three_times() {
    for count in COUNTS {
        let names: Vec<String> = (0..count).map(|i| format!("n{i}=v{i}")).collect();
        let forward = names.join(" ");
        let backward: Vec<String> = names.iter().rev().cloned().collect();
        let backward = backward.join(" ");
        // Four equal entries in two attribute orders: the earliest is dropped, so three `b`
        // elements are reopened around the text.
        let equal = format!("<p><b {forward}><b {backward}><b {forward}><b {backward}></p>x");
        let dump = dump_tree(&parse_document(&equal));
        assert_eq!(dump.matches("<b>").count(), 4 + 3, "{count}");
        // One differing value makes the last entry different: all four are reopened.
        let differing =
            format!("<p><b {forward}><b {backward}><b {forward}><b {backward} n0=x></p>x");
        let differing = differing.replacen(
            &format!("<b {backward} n0=x>"),
            &format!("<b {}>", backward.replace("n0=v0", "n0=w0")),
            1,
        );
        let dump = dump_tree(&parse_document(&differing));
        assert_eq!(dump.matches("<b>").count(), 4 + 4, "{count}");
    }
}

/// The body of a parsed document's tree, from its `select` element on.
fn select_tree(source: &str) -> String {
    let dump = dump_tree(&parse_document(source));
    dump.find("|     <select>")
        .map_or(dump.clone(), |start| dump[start..].to_owned())
}

#[test]
fn the_first_selectedcontent_of_a_select_is_followed_as_elements_arrive_and_move() {
    // Each new selectedcontent clears every earlier one but the first; the last keeps its own
    // text, and the first gets a copy of the option selected at the end.
    let mut source = String::from("<select>");
    for i in 0..100 {
        source.push_str(&format!("<option>o{i}</option>"));
    }
    for i in 0..100 {
        source.push_str(&format!(
            "<button><selectedcontent>s{i}</selectedcontent></button>"
        ));
    }
    source.push_str("<option selected>chosen</option></select>");
    let tree = select_tree(&source);
    assert_eq!(tree.matches("\"chosen\"").count(), 2, "{tree}");
    assert_eq!(tree.matches("\"s").count(), 1, "{tree}");
    assert!(tree.contains("\"s99\""), "{tree}");

    // One placed in front of a table, by foster parenting, comes before the one in the table.
    assert_eq!(
        select_tree(
            "<select><table><tr><td><button><selectedcontent>F</selectedcontent></button></td>\
             </tr><selectedcontent>N</selectedcontent><option selected>o</option></table>"
        ),
        "|     <select>\n\
         |       <selectedcontent>\n\
         |         \"o\"\n\
         |       <option>\n\
         |         selected=\"\"\n\
         |         \"o\"\n\
         |       <table>\n\
         |         <tbody>\n\
         |           <tr>\n\
         |             <td>\n\
         |               <button>\n\
         |                 <selectedcontent>\n"
    );

    // The adoption agency algorithm moves the first one to the end of the select, behind a later
    // one, which becomes the first.
    assert_eq!(
        select_tree(
            "<select><option>a</option><b><div><selectedcontent>F</selectedcontent></b><button>\
             <selectedcontent>s</selectedcontent></button><option selected>o</option></select>"
        ),
        "|     <select>\n\
         |       <option>\n\
         |         \"a\"\n\
         |       <b>\n\
         |       <div>\n\
         |         <b>\n\
         |           <selectedcontent>\n\
         |             \"o\"\n\
         |         <button>\n\
         |           <selectedcontent>\n\
         |             \"s\"\n\
         |         <option>\n\
         |           selected=\"\"\n\
         |           \"o\"\n"
    );

    // Nodes the adoption agency algorithm places in front of the table, which holds the first
    // one, hold none: it stays first, and gets a copy of each option selected.
    assert_eq!(
        select_tree(
            "<select><table><tr><td><button><selectedcontent></selectedcontent></button></td>\
             </tr><b><div></b><option selected>y</option></div><b><div></b>\
             <option selected>z</option></div></table></select>"
        ),
        "|     <select>\n\
         |       <b>\n\
         |       <div>\n\
         |         <b>\n\
         |         <option>\n\
         |           selected=\"\"\n\
         |           \"y\"\n\
         |       <b>\n\
         |       <div>\n\
         |         <b>\n\
         |         <option>\n\
         |           selected=\"\"\n\
         |           \"z\"\n\
         |       <table>\n\
         |         <tbody>\n\
         |           <tr>\n\
         |             <td>\n\
         |               <button>\n\
         |                 <selectedcontent>\n\
         |                   \"z\"\n"
    );
}

#[test]
fn an_annotation_xml_element_with_many_attributes_is_an_integration_point() {
    let attributes: String = (0..100).map(|i| format!(" n{i}=v")).collect();
    let dump = dump_tree(&parse_document(&format!(
        "<math><annotation-xml{attributes} encoding=TEXT/HTML><section>x</section>\
         </annotation-xml><annotation-xml{attributes} encoding=svg><section>y"
    )));
    assert!(dump.contains("<section>"), "{dump}");
    assert!(dump.contains("<math section>"), "{dump}");
}

#[test]
fn many_templates_keep_their_own_contents() {
    let mut source = String::new();
    for i in 0..200 {
        source.push_str(&format!("<template><i>{i}</i></template>"));
    }
    let parsed = parse_document(&source);
    let document = parsed.document();
    for (index, (template, content)) in parsed.all_template_contents().iter().enumerate() {
        assert_eq!(parsed.template_contents(*template), Some(*content));
        assert_eq!(
            document.text_content(*content).as_deref(),
            Some(index.to_string().as_str())
        );
    }
    assert_eq!(parsed.all_template_contents().len(), 200);
}

#[test]
fn a_tokenizer_and_a_parse_output_print_the_same_every_time() {
    let attributes: String = (0..100).map(|i| format!(" n{i}=v a<{i}=w")).collect();
    let source = format!(
        "<p{attributes}>x</p><template>a</template><template>b</template><svg{attributes}>"
    );
    let tokenizer = || {
        let mut tokenizer = oxixml_html::Tokenizer::new(&source);
        let _ = tokenizer.next_token();
        format!("{tokenizer:?}")
    };
    assert_eq!(tokenizer(), tokenizer());
    let output = || format!("{:?}", parse_document(&source));
    assert_eq!(output(), output());
}
