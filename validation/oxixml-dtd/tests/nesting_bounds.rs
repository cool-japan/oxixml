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
fn entities_nested_as_deep_as_a_small_stack_held_before_are_expanded() {
    // A level of entities expanded one inside another takes about 1.1 KiB of stack in a release
    // build, so that a 2 MiB thread holds the 1,600 it held before; a debug build takes about four
    // times as much a level, and holds 400.
    #[cfg(debug_assertions)]
    const LEVELS: usize = 400;
    #[cfg(not(debug_assertions))]
    const LEVELS: usize = 1_600;
    let expanded = on_a_small_stack(|| {
        let mut validator = DocumentValidator::new().with_limits(ExpansionLimits {
            max_depth: 2_000,
            ..ExpansionLimits::RELAXED
        });
        outcome(
            &mut validator,
            &format!(
                "<!DOCTYPE r [<!ELEMENT r (#PCDATA)>{}]><r>&e1;</r>",
                general_chain(LEVELS)
            ),
        )
    });
    assert_eq!(expanded, Ok(()));
}
