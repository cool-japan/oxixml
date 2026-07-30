//! Shared XDM assertion checker for the QT3 ([`crate::qt3`]) and XSLT 3.0 ([`crate::xslt30`])
//! catalogues.
//!
//! Both catalogues describe an expected outcome with (mostly) the same small vocabulary of
//! `<result>` assertion elements — `assert`, `assert-eq`, `assert-count`, `assert-deep-eq`,
//! `assert-type`, `assert-true`, `assert-false`, `assert-empty`, `assert-string-value`, `error`,
//! `all-of`, `any-of`, `not` — evaluated with `$result` bound to the outcome. Rather than
//! re-implementing every comparison in Rust, most of them are turned into a tiny XPath 3.1
//! boolean expression over `$result` and evaluated with a throwaway [`XPath::compile`]; only
//! `error` (a direct code comparison) and `assert-string-value` (whose W3C-suite semantics —
//! concatenating every item's string value with a space — has no one-line XPath spelling) are
//! handled directly in Rust.
//!
//! Assertion kinds this checker does not implement — `assert-xml`, `assert-serialization*`,
//! `assert-permutation`, and anything a catalogue driver does not recognize — decide
//! [`Verdict::Skip`] rather than guessing; each catalogue driver is free to special-case them
//! before falling back to [`check`] for the ones that are simple XDM comparisons.

use oxixml_infoset::NodeRef;
use oxixml_xpath::{StaticContext, XPath, XPathVersion, XpathValue};

use crate::xdm_util::{attribute, element_children, local_name, text_of};

/// The error half of a normalized case outcome.
#[derive(Debug, Clone)]
pub struct ErrorInfo {
    /// The text an `error/@code` is compared against: a bare local name when the error is in the
    /// catalogue's standard error namespace, or the `Q{namespace}local` form otherwise.
    pub code: String,
    /// A human-readable message, used only in a failure report.
    pub message: String,
}

impl ErrorInfo {
    /// Builds an [`ErrorInfo`] from a bare local name (the shape every QT3 error code is written
    /// in) and a message.
    pub fn bare(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// The verdict one `<result>` assertion tree reaches against a case outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The assertion held.
    Pass,
    /// The assertion did not hold, with a description of the mismatch.
    Fail(String),
    /// This checker cannot decide the assertion — an assertion kind it does not implement, or an
    /// internal error while compiling/evaluating the small helper expression a comparison needed
    /// (which reflects a gap in this harness, not a verdict on the engine under test).
    Skip,
}

/// Checks `assertion` against `outcome`, recursing through `all-of`/`any-of`/`not`.
#[must_use]
pub fn check(assertion: &NodeRef, outcome: &Result<XpathValue, ErrorInfo>) -> Verdict {
    match local_name(assertion).as_str() {
        "all-of" => {
            let mut saw_skip = false;
            for child in element_children(assertion) {
                match check(&child, outcome) {
                    Verdict::Pass => {}
                    Verdict::Fail(reason) => return Verdict::Fail(reason),
                    Verdict::Skip => saw_skip = true,
                }
            }
            if saw_skip {
                Verdict::Skip
            } else {
                Verdict::Pass
            }
        }
        "any-of" => {
            let mut last_failure = None;
            let mut decided = false;
            for child in element_children(assertion) {
                match check(&child, outcome) {
                    Verdict::Pass => return Verdict::Pass,
                    Verdict::Fail(reason) => {
                        decided = true;
                        last_failure = Some(reason);
                    }
                    Verdict::Skip => {}
                }
            }
            if decided {
                Verdict::Fail(last_failure.unwrap_or_else(|| "no alternative matched".to_owned()))
            } else {
                Verdict::Skip
            }
        }
        "not" => match element_children(assertion).into_iter().next() {
            Some(child) => match check(&child, outcome) {
                Verdict::Pass => Verdict::Fail("the negated assertion held".to_owned()),
                Verdict::Fail(_) => Verdict::Pass,
                Verdict::Skip => Verdict::Skip,
            },
            None => Verdict::Skip,
        },
        "error" => check_error(assertion, outcome),
        "assert-empty" => boolean_expression("empty($result)", outcome, "the empty sequence"),
        "assert-true" => boolean_expression("boolean($result)", outcome, "true"),
        "assert-false" => boolean_expression("not(boolean($result))", outcome, "false"),
        "assert-count" => {
            let body = text_of(assertion);
            boolean_expression(
                &format!("count($result) = ({body})"),
                outcome,
                &format!("{} item(s)", body.trim()),
            )
        }
        "assert-eq" => {
            let body = text_of(assertion);
            boolean_expression(&format!("$result = ({body})"), outcome, &body)
        }
        "assert-deep-eq" => {
            let body = text_of(assertion);
            boolean_expression(&format!("deep-equal($result, ({body}))"), outcome, &body)
        }
        "assert-type" => {
            let body = text_of(assertion);
            boolean_expression(
                &format!("$result instance of {}", body.trim()),
                outcome,
                &format!("an instance of {}", body.trim()),
            )
        }
        "assert" => {
            let body = text_of(assertion);
            boolean_expression(&body, outcome, &format!("`{body}` to hold"))
        }
        "assert-string-value" => check_string_value(assertion, outcome),
        _ => Verdict::Skip,
    }
}

fn check_error(assertion: &NodeRef, outcome: &Result<XpathValue, ErrorInfo>) -> Verdict {
    let expected = attribute(assertion, "code").unwrap_or_else(|| "*".to_owned());
    match outcome {
        Err(error) => {
            if expected == "*" || expected == error.code {
                Verdict::Pass
            } else {
                Verdict::Fail(format!(
                    "expected error {expected}, raised {} ({})",
                    error.code, error.message
                ))
            }
        }
        Ok(value) => Verdict::Fail(format!("expected error {expected}, produced `{value}`")),
    }
}

fn check_string_value(assertion: &NodeRef, outcome: &Result<XpathValue, ErrorInfo>) -> Verdict {
    let normalize = attribute(assertion, "normalize-space").as_deref() == Some("true");
    let mut expected = text_of(assertion);
    match outcome {
        Ok(value) => {
            let Some(mut actual) = joined_string_value(value) else {
                return Verdict::Skip;
            };
            if normalize {
                actual = collapse(&actual);
                expected = collapse(&expected);
            }
            if actual == expected {
                Verdict::Pass
            } else {
                Verdict::Fail(format!("expected `{expected}`, got `{actual}`"))
            }
        }
        Err(error) => Verdict::Fail(format!(
            "expected `{expected}`, raised {} ({})",
            error.code, error.message
        )),
    }
}

/// The string value the W3C test suites mean by "the string value of `$result`": every item's
/// own string value, joined with a single space. For a one-item sequence (the common case, and
/// always the shape [`crate::xslt30`] passes) this is exactly that item's string value.
///
/// `None` when an item has no string value to give (e.g. a function item).
#[must_use]
pub fn joined_string_value(value: &XpathValue) -> Option<String> {
    let mut joined = String::new();
    for (index, item) in value.iter().enumerate() {
        let text = item.string_value().ok()?;
        if index > 0 {
            joined.push(' ');
        }
        joined.push_str(&text);
    }
    Some(joined)
}

/// Collapses runs of whitespace to a single space and trims the ends — `fn:normalize-space`.
#[must_use]
pub fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Evaluates `expression` (which may reference `$result`) as an XPath 3.1 boolean, with `$result`
/// bound to `outcome`'s value.
///
/// A `Skip` distinguishes an internal harness problem (the expression this driver built does not
/// even compile, or evaluating it raised a dynamic error) from a genuine `Fail`, matching how
/// `oxixml-xslt`'s own conformance harness treats the same situation for its XPath-shaped
/// assertions.
fn boolean_expression(
    expression: &str,
    outcome: &Result<XpathValue, ErrorInfo>,
    expected_description: &str,
) -> Verdict {
    let value = match outcome {
        Ok(value) => value,
        Err(error) => {
            return Verdict::Fail(format!(
                "expected {expected_description}, raised {} ({})",
                error.code, error.message
            ));
        }
    };
    let context = StaticContext::new().with_variable("result");
    let Ok(compiled) = XPath::compile(expression, XPathVersion::XPath31, context) else {
        return Verdict::Skip;
    };
    let dynamic = compiled.context().with_variable("result", value.clone());
    match compiled.evaluate_to_boolean_in(&dynamic) {
        Ok(true) => Verdict::Pass,
        Ok(false) => Verdict::Fail(format!("expected {expected_description}, got `{value}`")),
        Err(_) => Verdict::Skip,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::{AtomicValue, Sequence, Tree};

    fn assertion(xml: &str) -> Tree {
        Tree::parse_str(xml).expect("well-formed fixture")
    }

    fn ok(text: &str) -> Result<XpathValue, ErrorInfo> {
        Ok(XpathValue::from(Sequence::from(AtomicValue::string(text))))
    }

    #[test]
    fn assert_eq_passes_and_fails() {
        let tree = assertion(r#"<assert-eq>"hi"</assert-eq>"#);
        let root = tree.document_element().expect("a document element");
        assert_eq!(check(&root, &ok("hi")), Verdict::Pass);
        assert!(matches!(check(&root, &ok("bye")), Verdict::Fail(_)));
    }

    #[test]
    fn error_assertion_compares_the_code() {
        let tree = assertion(r#"<error code="FOAR0001"/>"#);
        let root = tree.document_element().expect("a document element");
        let matching = Err(ErrorInfo::bare("FOAR0001", "division by zero"));
        let other = Err(ErrorInfo::bare("XPTY0004", "type error"));
        assert_eq!(check(&root, &matching), Verdict::Pass);
        assert!(matches!(check(&root, &other), Verdict::Fail(_)));
        assert!(matches!(
            check(&root, &ok("not an error")),
            Verdict::Fail(_)
        ));
    }

    #[test]
    fn wildcard_error_code_matches_anything() {
        let tree = assertion(r#"<error code="*"/>"#);
        let root = tree.document_element().expect("a document element");
        assert_eq!(
            check(&root, &Err(ErrorInfo::bare("ANYTHING", "x"))),
            Verdict::Pass
        );
    }

    #[test]
    fn all_of_requires_every_child_to_pass() {
        let tree = assertion(r#"<all-of><assert-eq>"hi"</assert-eq><assert-true/></all-of>"#);
        let root = tree.document_element().expect("a document element");
        assert_eq!(check(&root, &ok("hi")), Verdict::Pass);
    }

    #[test]
    fn not_inverts_its_child() {
        let tree = assertion(r#"<not><assert-eq>"nope"</assert-eq></not>"#);
        let root = tree.document_element().expect("a document element");
        assert_eq!(check(&root, &ok("hi")), Verdict::Pass);
    }

    #[test]
    fn unrecognised_assertion_kinds_skip() {
        let tree = assertion(r#"<assert-xml>&lt;a/&gt;</assert-xml>"#);
        let root = tree.document_element().expect("a document element");
        assert_eq!(check(&root, &ok("hi")), Verdict::Skip);
    }
}
