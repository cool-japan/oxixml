//! Every recursion whose depth a DTD or a document controls is bounded, or follows the nesting on
//! a list instead of the stack: input nested far beyond each bound is refused cleanly, or read,
//! on a thread with a stack of 2 MiB.

use oxixml_dtd::{
    DocumentValidator, DtdErrorKind, DtdParser, Error, ExpansionLimit, ExpansionLimits,
    MAX_CONTENT_MODEL_DEPTH, MemoryResolver,
};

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

/// What refused a document, or `Ok` when it is valid.
fn outcome(validator: &mut DocumentValidator, document: &str) -> Result<(), String> {
    match validator.validate_str(document) {
        Ok(report) if report.is_valid() => Ok(()),
        Ok(report) => Err(format!("invalid: {:?}", report.errors())),
        Err(Error::Dtd(error)) => Err(format!("{:?}", error.kind())),
        Err(other) => Err(other.to_string()),
    }
}

fn depth_limit(limit: usize) -> Result<(), String> {
    Err(format!(
        "{:?}",
        DtdErrorKind::EntityExpansionLimit(ExpansionLimit::Depth(limit))
    ))
}

#[test]
fn a_content_model_nested_far_beyond_the_limit_is_refused() {
    let refused = on_a_small_stack(|| {
        let model = format!("{}a{}", "(".repeat(DEEP), ")".repeat(DEEP));
        DtdParser::new().parse_internal_subset(&format!("<!ELEMENT r {model}>"))
    });
    assert!(matches!(
        refused.map_err(|error| error.kind().clone()),
        Err(DtdErrorKind::ContentModelDepth(MAX_CONTENT_MODEL_DEPTH))
    ));
}

#[test]
fn the_deepest_content_model_accepted_is_compiled_shown_and_dropped() {
    // The tree walks over a content model — compiling it, showing it, dropping it — descend as
    // deep as the parser lets a model nest.
    let shown = on_a_small_stack(|| {
        let depth = MAX_CONTENT_MODEL_DEPTH + 1;
        let model = format!("{}a{}", "(".repeat(depth), ")".repeat(depth));
        let document = format!("<!DOCTYPE r [<!ELEMENT r {model}><!ELEMENT a EMPTY>]><r><a/></r>");
        let mut validator = DocumentValidator::new();
        let valid = outcome(&mut validator, &document);
        let dtd = DtdParser::new()
            .parse_internal_subset(&format!("<!ELEMENT r {model}>"))
            .map_err(|error| error.to_string());
        let shown = dtd.map(|dtd| format!("{:?}", dtd.element("r")).len());
        (valid, shown)
    });
    assert_eq!(shown.0, Ok(()));
    assert!(matches!(shown.1, Ok(length) if length > 0));
}

#[test]
fn conditional_sections_nested_far_beyond_any_bound_are_read() {
    let nested = format!(
        "{}<!ELEMENT r EMPTY>{}",
        "<![INCLUDE[".repeat(DEEP),
        "]]>".repeat(DEEP)
    );
    // In the external subset, and in a parameter entity of the internal subset.
    let external = nested.clone();
    let through_the_external_subset = on_a_small_stack(move || {
        let mut validator = DocumentValidator::new()
            .with_resolver(Box::new(MemoryResolver::new().with("ext.dtd", external)));
        outcome(&mut validator, "<!DOCTYPE r SYSTEM 'ext.dtd'><r/>")
    });
    assert_eq!(through_the_external_subset, Ok(()));
    let through_a_parameter_entity = on_a_small_stack(move || {
        let mut validator = DocumentValidator::new().with_limits(ExpansionLimits {
            max_expanded_size: 64 * 1024 * 1024,
            ..ExpansionLimits::DEFAULT
        });
        outcome(
            &mut validator,
            &format!("<!DOCTYPE r [<!ENTITY % c \"{nested}\">%c;]><r/>"),
        )
    });
    assert_eq!(through_a_parameter_entity, Ok(()));
    // An `IGNORE` section nested as deeply, and a section left open.
    let ignored = on_a_small_stack(|| {
        DtdParser::new()
            .parse_external_subset(&format!(
                "<![IGNORE[{}]]><!ELEMENT r EMPTY>",
                "<![IGNORE[".repeat(DEEP) + &"]]>".repeat(DEEP)
            ))
            .map(|dtd| dtd.element("r").is_some())
            .map_err(|error| error.to_string())
    });
    assert_eq!(ignored, Ok(true));
    let unclosed = on_a_small_stack(|| {
        DtdParser::new()
            .parse_external_subset(&"<![INCLUDE[".repeat(DEEP))
            .map_err(|error| error.kind().clone())
    });
    assert!(matches!(unclosed, Err(DtdErrorKind::UnexpectedEof { .. })));
}

/// Parameter entities `p1` to `p{count}`, each referring to the next, the last declaring `r`.
fn parameter_chain(count: usize) -> String {
    let mut out = String::new();
    for i in (1..=count).rev() {
        if i == count {
            out.push_str(&format!("<!ENTITY % p{i} '<!ELEMENT r EMPTY>'>"));
        } else {
            out.push_str(&format!("<!ENTITY % p{i} '&#37;p{};'>", i + 1));
        }
    }
    out.push_str("%p1;");
    out
}

/// General entities `e1` to `e{count}`, each referring to the next, the last holding `x`.
fn general_chain(count: usize) -> String {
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

#[test]
fn entities_nested_far_beyond_the_depth_limit_are_refused_at_it() {
    for limits in [ExpansionLimits::DEFAULT, ExpansionLimits::RELAXED] {
        let max_depth = limits.max_depth;
        let refusals = on_a_small_stack(move || {
            let chain = general_chain(DEEP);
            let wide = ExpansionLimits {
                max_expansions: 10 * DEEP,
                ..limits
            };
            let mut validator = DocumentValidator::new().with_limits(wide);
            let content = outcome(
                &mut validator,
                &format!("<!DOCTYPE r [<!ELEMENT r (#PCDATA)>{chain}]><r>&e1;</r>"),
            );
            let attribute = outcome(
                &mut validator,
                &format!(
                    "<!DOCTYPE r [<!ELEMENT r EMPTY><!ATTLIST r a CDATA #IMPLIED>{chain}]>\
                     <r a='&e1;'/>"
                ),
            );
            let default = outcome(
                &mut validator,
                &format!("<!DOCTYPE r [<!ELEMENT r EMPTY>{chain}<!ATTLIST r a CDATA '&e1;'>]><r/>"),
            );
            let mut validator = DocumentValidator::new()
                .with_limits(wide)
                .with_resolver(Box::new(
                    MemoryResolver::new().with("ext.dtd", parameter_chain(DEEP)),
                ));
            let parameter = outcome(&mut validator, "<!DOCTYPE r SYSTEM 'ext.dtd'><r/>");
            [content, attribute, default, parameter]
        });
        for refusal in refusals {
            assert_eq!(refusal, depth_limit(max_depth));
        }
    }
}

#[test]
fn entities_nested_deeper_than_any_stack_holds_are_expanded() {
    // The entities being expanded are kept on the heap: with `max_depth` raised far beyond what
    // 2 MiB of stack would hold at a frame a level, the texts are read to the end.
    let limits = ExpansionLimits {
        max_depth: DEEP,
        max_expansions: 10 * DEEP,
        ..ExpansionLimits::DEFAULT
    };
    // Internal entities of the internal subset, which the well-formedness check follows as well.
    let internal = on_a_small_stack(move || {
        let chain = general_chain(4_000);
        let mut validator = DocumentValidator::new().with_limits(limits);
        outcome(
            &mut validator,
            &format!(
                "<!DOCTYPE r [<!ELEMENT r (#PCDATA)><!ATTLIST r a CDATA #IMPLIED>{chain}]>\
                 <r a='&e1;'>&e1;</r>"
            ),
        )
    });
    assert_eq!(internal, Ok(()));
    // Internal entities of the external subset, in content, in an attribute and in a default.
    let external_subset = on_a_small_stack(move || {
        let subset = format!(
            "<!ELEMENT r (#PCDATA)>{}<!ATTLIST r a CDATA #IMPLIED b CDATA '&e1;'>",
            general_chain(DEEP)
        );
        let mut validator = DocumentValidator::new()
            .with_limits(limits)
            .with_resolver(Box::new(MemoryResolver::new().with("ext.dtd", subset)));
        outcome(
            &mut validator,
            "<!DOCTYPE r SYSTEM 'ext.dtd'><r a='&e1;'>&e1;</r>",
        )
    });
    assert_eq!(external_subset, Ok(()));
    // External entities, each of whose texts refers to the next.
    let external_entities = on_a_small_stack(move || {
        let count = 20_000;
        let mut resolver = MemoryResolver::new();
        let mut subset = String::from("<!ELEMENT r (#PCDATA)>");
        for i in 1..=count {
            subset.push_str(&format!("<!ENTITY e{i} SYSTEM 'e{i}.ent'>"));
            let text = if i == count {
                "x".to_owned()
            } else {
                format!("&e{};", i + 1)
            };
            resolver = resolver.with(format!("e{i}.ent"), text);
        }
        let mut validator = DocumentValidator::new()
            .with_limits(limits)
            .with_resolver(Box::new(resolver));
        outcome(
            &mut validator,
            &format!("<!DOCTYPE r [{subset}]><r>&e1;</r>"),
        )
    });
    assert_eq!(external_entities, Ok(()));
    // Parameter entities.
    let parameter = on_a_small_stack(move || {
        let mut validator = DocumentValidator::new()
            .with_limits(limits)
            .with_resolver(Box::new(
                MemoryResolver::new().with("ext.dtd", parameter_chain(4_000)),
            ));
        outcome(&mut validator, "<!DOCTYPE r SYSTEM 'ext.dtd'><r/>")
    });
    assert_eq!(parameter, Ok(()));
}

#[test]
fn a_bomb_is_refused_however_deep_entities_may_nest() {
    // The other two limits do not depend on the depth: 10^12 expansions, 14 entities deep.
    let limits = ExpansionLimits {
        max_depth: usize::MAX,
        ..ExpansionLimits::DEFAULT
    };
    let mut bomb = String::from("<!ENTITY b0 'x'>");
    for i in 1..13 {
        bomb.push_str(&format!(
            "<!ENTITY b{i} '{}'>",
            format!("&b{};", i - 1).repeat(10)
        ));
    }
    let subset = format!("<!ELEMENT r (#PCDATA)><!ATTLIST r a CDATA #IMPLIED>{bomb}");
    let refusals = on_a_small_stack(move || {
        ["<r>&b12;</r>", "<r a='&b12;'/>"].map(|root| {
            let mut validator =
                DocumentValidator::new()
                    .with_limits(limits)
                    .with_resolver(Box::new(
                        MemoryResolver::new().with("ext.dtd", subset.as_str()),
                    ));
            [
                outcome(&mut validator, &format!("<!DOCTYPE r [{subset}]>{root}")),
                outcome(
                    &mut validator,
                    &format!("<!DOCTYPE r SYSTEM 'ext.dtd'>{root}"),
                ),
            ]
        })
    });
    let refused = Err(format!(
        "{:?}",
        DtdErrorKind::EntityExpansionLimit(ExpansionLimit::Count(limits.max_expansions))
    ));
    for refusal in refusals.into_iter().flatten() {
        assert_eq!(refusal, refused);
    }
}
