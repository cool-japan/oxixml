//! Every recursion of the reader whose depth the input controls is bounded, or follows the
//! nesting on a list instead of the stack: input nested far beyond each bound is refused cleanly,
//! or read, on a thread with a stack of 2 MiB.

use oxixml_xml::XmlVersion;
use oxixml_xml::errors::{Error, PositionInEvent, WellFormedError};
use oxixml_xml::events::{BytesStart, Event};
use oxixml_xml::reader::{MAX_CONTENT_MODEL_DEPTH, NsReader, Reader};

/// Far beyond every bound below.
const DEEP: usize = 100_000;

/// Runs `work` on a thread with a 2 MiB stack.
fn on_a_small_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(work)
        .map(std::thread::JoinHandle::join)
    {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(_)) => panic!("the work panicked"),
        Err(error) => panic!("no thread: {error}"),
    }
}

/// Reads `text` with the well-formedness checks of `reader` on, and returns the first error.
fn first_error<R: std::io::BufRead>(reader: &mut Reader<R>) -> Option<Error>
where
    Reader<R>: ReadEvent,
{
    reader.config_mut().check_well_formedness = true;
    loop {
        match reader.next_event() {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => return Some(error),
        }
    }
}

/// Reads one event, telling whether more may follow.
trait ReadEvent {
    fn next_event(&mut self) -> Result<bool, Error>;
}

impl ReadEvent for Reader<&[u8]> {
    fn next_event(&mut self) -> Result<bool, Error> {
        Ok(!matches!(self.read_event()?, Event::Eof))
    }
}

/// The first error reading `text` with the checks on, the limits on entity expansion set by
/// `configure`.
fn check(text: String, configure: fn(&mut oxixml_xml::reader::Config)) -> Option<Error> {
    on_a_small_stack(move || {
        let mut reader = Reader::from_str(&text);
        configure(reader.config_mut());
        first_error(&mut reader)
    })
}

/// Entities `e1` to `e{count}`, each referring to the next, the last holding `x`.
fn chain(count: usize) -> String {
    let mut out = String::new();
    for i in (1..=count).rev() {
        if i == count {
            out.push_str(&format!("<!ENTITY e{i} 'x'>"));
        } else {
            out.push_str(&format!("<!ENTITY e{i} '&e{};'>", i + 1));
        }
    }
    out
}

/// Documents in which entities nest `count` deep: in content, in an attribute value and in an
/// attribute default.
fn nested_entities(count: usize) -> [String; 3] {
    let chain = chain(count);
    [
        format!("<!DOCTYPE r [{chain}]><r>&e1;</r>"),
        format!("<!DOCTYPE r [{chain}]><r a='&e1;'/>"),
        format!("<!DOCTYPE r [{chain}<!ATTLIST r a CDATA '&e1;'>]><r/>"),
    ]
}

#[test]
fn a_content_model_nested_far_beyond_the_limit_is_refused() {
    let model = |depth: usize| format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
    // The error places the declaration in the document type declaration: here at the start of
    // the second line, past a line break the event's text leaves out.
    let refused = check(
        format!(
            "<!DOCTYPE\n r [<!ELEMENT a EMPTY>\n<!ELEMENT r {}>]><r/>",
            model(DEEP)
        ),
        |_| {},
    );
    let at = PositionInEvent {
        lines: 2,
        column: 0,
        bytes: 33,
    };
    assert!(
        matches!(
            refused,
            Some(ref error @ Error::NotWellFormed(WellFormedError::ContentModelTooDeep {
                ref element,
                limit,
                declaration,
            }))
                if element == "r" && limit == MAX_CONTENT_MODEL_DEPTH && declaration == at
                    && error.position_in_event() == Some(at)
        ),
        "{refused:?}"
    );
    assert_eq!(at.from_event_start(4, 7), (6, 0));
    // The innermost of `n` nested groups is nested in `n - 1` others.
    let deepest = check(
        format!(
            "<!DOCTYPE r [<!ELEMENT r {}>]><r/>",
            model(MAX_CONTENT_MODEL_DEPTH + 1)
        ),
        |_| {},
    );
    assert!(deepest.is_none(), "{deepest:?}");
}

#[test]
fn entities_nested_far_beyond_the_depth_limit_are_refused_at_it_as_that_limit() {
    for document in nested_entities(DEEP) {
        let refused = check(document, |config| config.max_entity_expansions = 10 * DEEP);
        assert!(
            matches!(
                refused,
                Some(Error::NotWellFormed(WellFormedError::EntityExpansionLimit { ref entity, limit }))
                    if entity == "e41" && limit.contains("nesting depth")
            ),
            "{refused:?}"
        );
    }
}

#[test]
fn entities_nested_far_beyond_the_stack_are_followed_on_a_list() {
    // With the limits lifted, the check follows every level of the chain, in content, in an
    // attribute value and in an attribute default. Each level looks for its entity among those
    // open around it, so a few thousand levels are enough to show that none of them takes a
    // call of its own: followed by calls, this many would not fit on this stack.
    for document in nested_entities(2_000) {
        let outcome = check(document, |config| {
            config.max_entity_depth = usize::MAX;
            config.max_entity_expansions = usize::MAX;
            config.max_expanded_entity_bytes = usize::MAX;
        });
        assert!(outcome.is_none(), "{outcome:?}");
    }
}

#[test]
fn an_error_deep_in_nested_entities_names_every_entity_around_it() {
    for (document, innermost) in [
        (
            "<!DOCTYPE r [<!ENTITY a '&b;'><!ENTITY b '&c;'><!ENTITY c '<x>'>]><r>&a;</r>",
            "an element is opened but not closed",
        ),
        (
            "<!DOCTYPE r [<!ENTITY a '&b;'><!ENTITY b '&a;'>]><r>&a;</r>",
            "entity `a` refers to itself",
        ),
        (
            "<!DOCTYPE r [<!ENTITY a '&b;'><!ENTITY b '&c;'><!ENTITY c '&nope;'>]><r a='&a;'/>",
            "the undeclared entity `nope`",
        ),
    ] {
        let error = check(document.to_owned(), |_| {}).map(|error| error.to_string());
        let error = error.unwrap_or_default();
        let first = error.find("`a`");
        let second = error.find("`b`");
        let innermost_at = error.find(innermost);
        assert!(
            first.is_some() && second > first && innermost_at > second,
            "{document}: {error}"
        );
    }
}

#[test]
fn elements_nested_far_beyond_any_bound_are_checked_with_a_counter() {
    let checked = check(
        format!("{}{}", "<a>".repeat(DEEP), "</a>".repeat(DEEP)),
        |_| {},
    );
    assert!(checked.is_none(), "{checked:?}");
    // The namespace-aware reader bounds the scopes it keeps.
    let refused = on_a_small_stack(|| {
        let text = format!("{}{}", "<a>".repeat(DEEP), "</a>".repeat(DEEP));
        let mut reader = NsReader::from_str(&text);
        loop {
            match reader.read_event() {
                Ok(Event::Eof) => return None,
                Ok(_) => {}
                Err(error) => return Some(error.to_string()),
            }
        }
    });
    assert!(
        refused.is_some_and(|message| message.contains("1024")),
        "nesting beyond the element depth limit"
    );
}

#[test]
fn attribute_normalization_follows_references_only_as_deep_as_asked() {
    let refused = on_a_small_stack(|| {
        let start = BytesStart::from_content("r a='&loop;'", 1);
        let mut attributes = start.attributes();
        match attributes.next() {
            Some(Ok(attribute)) => attribute
                .normalized_value_with(XmlVersion::Implicit1_0, 128, |_| Some("&loop;"))
                .map(|value| value.into_owned())
                .map_err(|error| error.to_string()),
            other => Err(format!("no attribute: {other:?}")),
        }
    });
    assert!(
        matches!(refused, Err(ref message) if message.contains("nested")),
        "{refused:?}"
    );
}

/// The heaviest recursive type measured on a 2 MiB stack: fifteen fields, attributes among them,
/// and a list of children of its own type.
#[cfg(feature = "serialize")]
#[derive(Debug, serde::Deserialize)]
struct Heavy {
    #[serde(rename = "@id", default)]
    id: Option<String>,
    #[serde(rename = "@a1", default)]
    a1: Option<String>,
    #[serde(rename = "@a2", default)]
    a2: Option<String>,
    #[serde(rename = "@a3", default)]
    a3: Option<u64>,
    #[serde(default)]
    f1: Option<String>,
    #[serde(default)]
    f2: Option<String>,
    #[serde(default)]
    f3: Option<String>,
    #[serde(default)]
    f4: Option<f64>,
    #[serde(default)]
    f5: Option<i64>,
    #[serde(default)]
    f6: Vec<String>,
    #[serde(default)]
    f7: Vec<u32>,
    #[serde(default)]
    f8: Option<bool>,
    #[serde(default)]
    f9: Option<String>,
    #[serde(default)]
    f10: Option<String>,
    #[serde(default)]
    node: Vec<Heavy>,
}

#[cfg(feature = "serialize")]
impl Heavy {
    /// How many nodes deep the first branch goes, counting those read whole.
    fn depth(&self) -> usize {
        let mut depth = 0;
        let mut current = Some(self);
        while let Some(node) = current {
            let whole = node.id.as_deref() == Some("a")
                && node.a1.as_deref() == Some("b")
                && node.a2.as_deref() == Some("c")
                && node.a3 == Some(4)
                && node.f1.as_deref() == Some("x")
                && node.f2.is_none()
                && node.f3.is_none()
                && node.f4.is_none()
                && node.f5.is_none()
                && node.f6 == ["t"]
                && node.f7 == [3]
                && node.f8.is_none()
                && node.f9.is_none()
                && node.f10.is_none();
            depth += usize::from(whole);
            current = node.node.first();
        }
        depth
    }
}

/// `depth` nodes, each holding the next after three elements of its own, which are one level
/// deeper than it.
#[cfg(feature = "serialize")]
fn heavy_nodes(depth: usize) -> String {
    let open = "<node id='a' a1='b' a2='c' a3='4'><f1>x</f1><f6>t</f6><f7>3</f7>";
    format!("{}{}", open.repeat(depth), "</node>".repeat(depth))
}

/// The outcome of deserializing `text` through each entry point of the deserializer, each made
/// as it is made by default and then, when `max_depth` is given, limited to it: the depth read,
/// or the error.
#[cfg(feature = "serialize")]
fn through_every_entry_point(
    text: &str,
    max_depth: Option<usize>,
) -> Vec<(&'static str, Result<usize, oxixml_xml::de::DeError>)> {
    use oxixml_xml::de::{Deserializer, PredefinedEntityResolver};
    use serde::Deserialize;

    let depth = |result: Result<Heavy, _>| result.map(|node| node.depth());
    let mut outcomes = Vec::new();
    let mut slices = [
        ("Deserializer::from_str", Deserializer::from_str(text)),
        (
            "Deserializer::from_str_with_resolver",
            Deserializer::from_str_with_resolver(text, PredefinedEntityResolver),
        ),
        (
            "Deserializer::borrowing",
            Deserializer::borrowing(NsReader::from_str(text)),
        ),
        (
            "Deserializer::borrowing_with_resolver",
            Deserializer::borrowing_with_resolver(
                NsReader::from_str(text),
                PredefinedEntityResolver,
            ),
        ),
    ];
    for (name, deserializer) in &mut slices {
        if let Some(limit) = max_depth {
            deserializer.max_depth(limit);
        }
        outcomes.push((*name, depth(Heavy::deserialize(deserializer))));
    }
    let mut buffers = [
        (
            "Deserializer::from_reader",
            Deserializer::from_reader(text.as_bytes()),
        ),
        (
            "Deserializer::with_resolver",
            Deserializer::with_resolver(text.as_bytes(), PredefinedEntityResolver),
        ),
        (
            "Deserializer::buffering",
            Deserializer::buffering(NsReader::from_reader(text.as_bytes())),
        ),
        (
            "Deserializer::buffering_with_resolver",
            Deserializer::buffering_with_resolver(
                NsReader::from_reader(text.as_bytes()),
                PredefinedEntityResolver,
            ),
        ),
    ];
    for (name, deserializer) in &mut buffers {
        if let Some(limit) = max_depth {
            deserializer.max_depth(limit);
        }
        outcomes.push((*name, depth(Heavy::deserialize(deserializer))));
    }
    outcomes
}

/// Whether `error` refuses a document nested far beyond every limit. The deserializer refuses
/// it when it reaches the 129th element it reads into its types; with `overlapped-lists`, the
/// list `f6` of the outermost node keeps the rest of that node aside while it looks for more
/// items, reading ahead without entering what it keeps, and the reader's own limit, 1024 elements,
/// is reached first.
#[cfg(feature = "serialize")]
fn refused_as_too_deep(error: &oxixml_xml::de::DeError) -> bool {
    use oxixml_xml::de::DEFAULT_MAX_DEPTH;
    use oxixml_xml::name::NamespaceError;
    use oxixml_xml::reader::DEFAULT_MAX_ELEMENT_DEPTH;

    names_the_limit(error, DEFAULT_MAX_DEPTH)
        || (cfg!(feature = "overlapped-lists")
            && matches!(error, oxixml_xml::de::DeError::InvalidXml(
                oxixml_xml::Error::Namespace(NamespaceError::TooDeeplyNested(limit))
            ) if *limit == DEFAULT_MAX_ELEMENT_DEPTH))
}

/// Whether `error` is the deserializer's refusal of an element nested beyond `limit`, which it
/// names.
#[cfg(feature = "serialize")]
fn names_the_limit(error: &oxixml_xml::de::DeError, limit: usize) -> bool {
    matches!(error, oxixml_xml::de::DeError::Custom(message)
    if message == &format!(
        "element nesting exceeds the deserializer's maximum depth of {limit} elements; \
         raise the limit with Deserializer::max_depth"
    ))
}

#[cfg(feature = "serialize")]
#[test]
fn every_deserializer_refuses_nesting_beyond_its_default_limit() {
    use oxixml_xml::de::DEFAULT_MAX_DEPTH;

    // Each level is a call of the type's `Deserialize` implementation; the deserializer's own
    // limit keeps a document nested far beyond it from taking them all, whichever entry point
    // made the deserializer and whatever reader it was given.
    let outcomes = on_a_small_stack(|| {
        let text = heavy_nodes(DEEP);
        let mut outcomes = through_every_entry_point(&text, None);
        outcomes.push((
            "de::from_str",
            oxixml_xml::de::from_str::<Heavy>(&text).map(|node| node.depth()),
        ));
        outcomes.push((
            "de::from_reader",
            oxixml_xml::de::from_reader::<_, Heavy>(text.as_bytes()).map(|node| node.depth()),
        ));
        outcomes
    });
    assert_eq!(outcomes.len(), 10);
    for (entry, outcome) in outcomes {
        assert!(
            matches!(outcome, Err(ref error) if refused_as_too_deep(error)),
            "{entry}: {outcome:?}"
        );
    }

    // As deep as the default allows is read, on the same stack, by each: the elements of the
    // innermost node are the last level; one node more is refused.
    let outcomes =
        on_a_small_stack(|| through_every_entry_point(&heavy_nodes(DEFAULT_MAX_DEPTH - 1), None));
    for (entry, outcome) in outcomes {
        assert!(
            matches!(outcome, Ok(depth) if depth == DEFAULT_MAX_DEPTH - 1),
            "{entry}: {outcome:?}"
        );
    }
    let outcomes =
        on_a_small_stack(|| through_every_entry_point(&heavy_nodes(DEFAULT_MAX_DEPTH), None));
    for (entry, outcome) in outcomes {
        assert!(
            matches!(outcome, Err(ref error) if names_the_limit(error, DEFAULT_MAX_DEPTH)),
            "{entry}: {outcome:?}"
        );
    }
}

#[cfg(feature = "serialize")]
#[test]
fn a_limit_set_on_the_deserializer_is_honoured_and_the_readers_own_still_applies() {
    use oxixml_xml::de::DeError;

    /// Runs `work` on a thread with stack enough for a thousand levels of `Heavy`.
    fn on_a_large_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        match std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(work)
            .map(std::thread::JoinHandle::join)
        {
            Ok(Ok(value)) => value,
            Ok(Err(panic)) => std::panic::resume_unwind(panic),
            Err(error) => panic!("cannot spawn a thread: {error}"),
        }
    }

    // Raised to the reader's own limit, a thousand levels are read, through every entry point.
    let outcomes = on_a_large_stack(|| through_every_entry_point(&heavy_nodes(1_000), Some(1_024)));
    for (entry, outcome) in outcomes {
        assert!(matches!(outcome, Ok(1_000)), "{entry}: {outcome:?}");
    }
    // Raised past it, the reader's own `max_element_depth` (1024 by default) still applies.
    let outcomes = on_a_large_stack(|| through_every_entry_point(&heavy_nodes(1_100), Some(2_000)));
    for (entry, outcome) in outcomes {
        assert!(
            matches!(outcome, Err(DeError::InvalidXml(ref error)) if error.to_string().contains("1024")),
            "{entry}: {outcome:?}"
        );
    }
    // Lowered, it refuses what it no longer allows.
    let outcomes = on_a_small_stack(|| through_every_entry_point(&heavy_nodes(10), Some(10)));
    for (entry, outcome) in outcomes {
        assert!(
            matches!(outcome, Err(ref error) if names_the_limit(error, 10)),
            "{entry}: {outcome:?}"
        );
    }
}

/// Elements the deserializer skips, far more of them than it lets nest: what it counts is
/// nesting, which skipping them leaves as it was.
/// Far more elements than the deserializer lets nest, each skipped whole: as many as the limit
/// three times over.
#[cfg(feature = "serialize")]
const SKIPPED: usize = 3 * oxixml_xml::de::DEFAULT_MAX_DEPTH;

/// A structure of one field, `keep`, read from a document that holds other elements too.
#[cfg(feature = "serialize")]
#[derive(Debug, serde::Deserialize, PartialEq)]
struct Keep {
    keep: u32,
}

/// `<r>`, `skipped` [`SKIPPED`] times, `<keep>7</keep></r>`, read as a [`Keep`].
#[cfg(feature = "serialize")]
fn keep_after(skipped: &str) -> Result<Keep, String> {
    let xml = format!("<r>{}<keep>7</keep></r>", skipped.repeat(SKIPPED));
    oxixml_xml::de::from_str::<Keep>(&xml).map_err(|error| error.to_string())
}

#[cfg(feature = "serialize")]
#[test]
fn unknown_fields_skipped_do_not_count_as_nesting() {
    assert_eq!(keep_after("<u>t</u>"), Ok(Keep { keep: 7 }));
}

/// The first element inside each field is read ahead before the field is skipped.
#[cfg(feature = "serialize")]
#[test]
fn unknown_fields_whose_first_element_is_read_ahead_do_not_count_as_nesting() {
    assert_eq!(keep_after("<u><x>1</x></u>"), Ok(Keep { keep: 7 }));
}

/// The element read ahead has the name of the one skipped.
#[cfg(feature = "serialize")]
#[test]
fn unknown_fields_holding_elements_of_their_own_name_do_not_count_as_nesting() {
    assert_eq!(keep_after("<u><u>t</u></u>"), Ok(Keep { keep: 7 }));
    assert_eq!(keep_after("<u><u><u>t</u></u></u>"), Ok(Keep { keep: 7 }));
}

#[cfg(feature = "serialize")]
#[test]
fn unit_fields_whose_content_is_skipped_do_not_count_as_nesting() {
    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct Units {
        u: Vec<()>,
        keep: u32,
    }
    let xml = format!("<r>{}<keep>7</keep></r>", "<u>t</u>".repeat(SKIPPED));
    assert_eq!(
        oxixml_xml::de::from_str::<Units>(&xml).map_err(|error| error.to_string()),
        Ok(Units {
            u: vec![(); SKIPPED],
            keep: 7
        })
    );
}

#[cfg(feature = "serialize")]
#[test]
fn unit_variants_whose_content_is_skipped_do_not_count_as_nesting() {
    #[derive(Debug, serde::Deserialize, PartialEq)]
    #[serde(rename_all = "lowercase")]
    enum Choice {
        A,
        B,
    }
    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct Choices {
        #[serde(rename = "$value")]
        items: Vec<Choice>,
    }
    let xml = format!("<r>{}</r>", "<a>t</a><b><c/></b>".repeat(SKIPPED));
    assert_eq!(
        oxixml_xml::de::from_str::<Choices>(&xml)
            .map(|choices| choices.items.len())
            .map_err(|error| error.to_string()),
        Ok(2 * SKIPPED)
    );
}

/// An optional field given `xsi:nil`, read as `None` with its content skipped.
#[cfg(feature = "serialize")]
#[test]
fn nil_elements_whose_content_is_skipped_do_not_count_as_nesting() {
    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct Inner {
        x: u32,
    }
    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct Holder {
        o: Option<Inner>,
    }
    #[derive(Debug, serde::Deserialize, PartialEq)]
    struct Holders {
        item: Vec<Holder>,
        keep: u32,
    }
    let xml = format!(
        "<r xmlns:xsi='http://www.w3.org/2001/XMLSchema-instance'>{}<keep>7</keep></r>",
        "<item><o xsi:nil='true'><x>1</x></o></item>".repeat(SKIPPED)
    );
    assert_eq!(
        oxixml_xml::de::from_str::<Holders>(&xml)
            .map(|holders| (
                holders
                    .item
                    .iter()
                    .filter(|holder| holder.o.is_none())
                    .count(),
                holders.keep
            ))
            .map_err(|error| error.to_string()),
        Ok((SKIPPED, 7))
    );
}

/// One deserializer reading many values in turn, each with a field skipped.
#[cfg(feature = "serialize")]
#[test]
fn a_deserializer_reused_for_many_values_does_not_count_them_as_nesting() {
    use oxixml_xml::de::Deserializer;
    use serde::Deserialize;

    let xml = "<x><u>t</u><keep>7</keep></x>".repeat(SKIPPED);
    let mut deserializer = Deserializer::from_str(&xml);
    for read in 0..SKIPPED {
        assert_eq!(
            Keep::deserialize(&mut deserializer).map_err(|error| error.to_string()),
            Ok(Keep { keep: 7 }),
            "value {read}"
        );
    }
}

/// With the reader's end-name checks off, the end tag that ends a skipped element may leave
/// elements inside it open in the reader; the deserializer never entered them, and they do not
/// count as nesting either.
#[cfg(feature = "serialize")]
#[test]
fn elements_a_skipped_element_leaves_open_do_not_count_as_nesting() {
    use oxixml_xml::de::{DEFAULT_MAX_DEPTH, Deserializer};
    use oxixml_xml::reader::NsReader;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Node {
        #[serde(default)]
        node: Option<Box<Node>>,
    }
    fn levels(node: Option<&Node>) -> usize {
        let mut levels = 0;
        let mut next = node;
        while let Some(node) = next {
            levels += 1;
            next = node.node.as_deref();
        }
        levels
    }
    let read = |nodes: usize| {
        on_a_small_stack(move || {
            let xml = format!(
                "<r><u><v><w0><w1><w2><w3><w4></v></u>{}{}</r>",
                "<node>".repeat(nodes),
                "</node>".repeat(nodes)
            );
            let mut reader = NsReader::from_str(&xml);
            reader.config_mut().check_end_names = false;
            reader.config_mut().allow_unmatched_ends = true;
            let mut deserializer = Deserializer::borrowing(reader);
            Node::deserialize(&mut deserializer)
                .map(|root| levels(root.node.as_deref()))
                .map_err(|error| error.to_string())
        })
    };
    // The root and its nodes fill the limit exactly; one node more is refused.
    assert_eq!(read(DEFAULT_MAX_DEPTH - 1), Ok(DEFAULT_MAX_DEPTH - 1));
    assert!(
        matches!(read(DEFAULT_MAX_DEPTH), Err(ref error) if error.contains("maximum depth of 128")),
        "{:?}",
        read(DEFAULT_MAX_DEPTH)
    );
}

/// A list of its own type and an optional number, which an element between the items of the
/// list leaves alone.
#[cfg(all(feature = "serialize", feature = "overlapped-lists"))]
#[derive(Debug, serde::Deserialize)]
struct Tree {
    #[serde(default)]
    t: Vec<Tree>,
    #[serde(default)]
    keep: Option<u32>,
}

/// Elements read ahead while the deserializer looks for the next item of a list, and kept to
/// be read after it, are not elements it is inside: an unknown one nested far deeper than the
/// limit, between or after the items, is skipped as an unknown field is.
#[cfg(all(feature = "serialize", feature = "overlapped-lists"))]
#[test]
fn elements_read_ahead_past_the_items_of_a_list_do_not_count_as_nesting() {
    use oxixml_xml::de::DEFAULT_MAX_DEPTH;

    let deep = |levels: usize| format!("{}{}", "<y>".repeat(levels), "</y>".repeat(levels));
    let between = format!("<t><t/><x>{}</x><t/></t>", deep(DEFAULT_MAX_DEPTH + 2));
    assert_eq!(
        oxixml_xml::de::from_str::<Tree>(&between)
            .map(|tree| tree.t.len())
            .map_err(|error| error.to_string()),
        Ok(2)
    );
    let after = format!("<t><t/><x>{}</x></t>", deep(200));
    assert_eq!(
        oxixml_xml::de::from_str::<Tree>(&after)
            .map(|tree| tree.t.len())
            .map_err(|error| error.to_string()),
        Ok(1)
    );
}

/// Elements kept aside count once the deserializer reads them as content: a chain of lists
/// read after the items of another list is held to the limit as one read in place.
#[cfg(all(feature = "serialize", feature = "overlapped-lists"))]
#[test]
fn elements_kept_aside_count_when_they_are_read() {
    use oxixml_xml::de::DEFAULT_MAX_DEPTH;

    #[derive(Debug, serde::Deserialize)]
    struct Pair {
        #[serde(default)]
        a: Vec<()>,
        #[serde(default)]
        t: Vec<Tree>,
    }
    fn depth(tree: &Tree) -> usize {
        1 + tree.t.first().map_or(0, depth)
    }
    // `<r>`, an `a`, a chain of `chain` nested `t`, another `a`: the chain is kept aside while
    // the items of `a` are looked for, and read after them.
    let read = |chain: usize| {
        let xml = format!(
            "<r><a/>{}{}<a/></r>",
            "<t>".repeat(chain),
            "</t>".repeat(chain)
        );
        on_a_large_stack(move || {
            oxixml_xml::de::from_str::<Pair>(&xml)
                .map(|pair| (pair.a.len(), pair.t.first().map_or(0, depth)))
                .map_err(|error| error.to_string())
        })
    };
    // With `<r>`, the chain fills the limit exactly; one more is refused.
    assert_eq!(read(DEFAULT_MAX_DEPTH - 1), Ok((2, DEFAULT_MAX_DEPTH - 1)));
    assert!(
        matches!(read(DEFAULT_MAX_DEPTH), Err(ref error) if error.contains("maximum depth of 128")),
        "{:?}",
        read(DEFAULT_MAX_DEPTH)
    );
    // A chain read in place, as the items of the list itself, is held to the same limit.
    let in_place = |chain: usize| {
        let xml = format!(
            "<t>{}{}</t>",
            "<t>".repeat(chain - 1),
            "</t>".repeat(chain - 1)
        );
        on_a_large_stack(move || {
            oxixml_xml::de::from_str::<Tree>(&xml)
                .map(|tree| depth(&tree))
                .map_err(|error| error.to_string())
        })
    };
    assert_eq!(in_place(DEFAULT_MAX_DEPTH), Ok(DEFAULT_MAX_DEPTH));
    assert!(
        matches!(in_place(DEFAULT_MAX_DEPTH + 1), Err(ref error) if error.contains("maximum depth of 128")),
        "{:?}",
        in_place(DEFAULT_MAX_DEPTH + 1)
    );
}

/// One deserializer reading many values in turn, each with an element kept aside while the
/// items of a list are looked for.
#[cfg(all(feature = "serialize", feature = "overlapped-lists"))]
#[test]
fn a_deserializer_reused_with_elements_kept_aside_in_each_value_does_not_count_them() {
    use oxixml_xml::de::Deserializer;
    use serde::Deserialize;

    let xml = "<x><t/><u><w>q</w></u><t/><keep>7</keep></x>".repeat(SKIPPED);
    let mut deserializer = Deserializer::from_str(&xml);
    for read in 0..SKIPPED {
        assert_eq!(
            Tree::deserialize(&mut deserializer)
                .map(|tree| (tree.t.len(), tree.keep))
                .map_err(|error| error.to_string()),
            Ok((2, Some(7))),
            "value {read}"
        );
    }
}

/// Runs `work` on a thread with stack enough for a few hundred levels of the types read here.
#[cfg(feature = "serialize")]
fn on_a_large_stack<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(work)
        .map(std::thread::JoinHandle::join)
    {
        Ok(Ok(value)) => value,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(error) => panic!("cannot spawn a thread: {error}"),
    }
}

/// A limit set with `max_depth` is exact: as many nested elements as it allows are read, one
/// more is refused, for limits of 1, 10 and 1024.
#[cfg(feature = "serialize")]
#[test]
fn a_limit_set_on_the_deserializer_is_exact() {
    use oxixml_xml::de::Deserializer;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Chain {
        #[serde(default)]
        c: Option<Box<Chain>>,
    }
    fn levels(chain: &Chain) -> usize {
        1 + chain.c.as_deref().map_or(0, levels)
    }
    let read = |limit: usize, nested: usize| {
        on_a_large_stack(move || {
            let xml = format!("{}{}", "<c>".repeat(nested), "</c>".repeat(nested));
            let mut deserializer = Deserializer::from_str(&xml);
            deserializer.max_depth(limit);
            Chain::deserialize(&mut deserializer)
                .map(|chain| levels(&chain))
                .map_err(|error| error.to_string())
        })
    };
    for limit in [1, 10, 1024] {
        assert_eq!(read(limit, limit), Ok(limit), "limit {limit}");
        let refused = read(limit, limit + 1);
        assert!(
            matches!(refused, Err(ref error) if error.contains(&format!("maximum depth of {limit} "))
                || error.contains("1024")),
            "limit {limit}: {refused:?}"
        );
    }
}

/// Unknown fields that are empty elements, which the deserializer keeps to read later in case
/// they belong to a sequence, and as many between the items of a sequence.
#[cfg(all(feature = "serialize", feature = "overlapped-lists"))]
#[test]
fn empty_elements_kept_aside_do_not_count_as_nesting() {
    use serde::Deserialize;

    assert_eq!(keep_after("<u/>"), Ok(Keep { keep: 7 }));

    #[derive(Debug, Deserialize, PartialEq)]
    struct Items {
        item: Vec<u32>,
        keep: u32,
    }
    let xml = format!(
        "<r><item>1</item>{}<item>2</item><keep>7</keep></r>",
        "<u/><w>t</w>".repeat(SKIPPED)
    );
    assert_eq!(
        oxixml_xml::de::from_str::<Items>(&xml).map_err(|error| error.to_string()),
        Ok(Items {
            item: vec![1, 2],
            keep: 7
        })
    );
}
