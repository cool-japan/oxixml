//! `StaticContext::with_unknown_function_fallback`: a host binding a call to a function that is
//! not in scope to an error raised only when the call is evaluated — which is what XSLT 3.0
//! §3.9.1 requires of an expression processed with XSLT 1.0 behavior (cool-japan/oxixml#5).

use oxixml_infoset::{AtomicValue, ExpandedName, Sequence};
use oxixml_xpath::{
    StaticContext, UnknownFunctionFallback, XPath, XPathError, XPathErrorCode, XPathVersion,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const EXT: &str = "urn:ext";

/// A fallback for every name in `urn:ext`, raising `FOER0000` with the name in the message.
fn ext_fallback() -> UnknownFunctionFallback {
    Arc::new(|name: &ExpandedName, arity: usize| {
        (name.namespace() == Some(EXT))
            .then(|| XPathError::new(XPathErrorCode::Foer0000, format!("{name}#{arity}")))
    })
}

fn context() -> StaticContext {
    StaticContext::new()
        .with_namespace("ext", EXT)
        .with_unknown_function_fallback(ext_fallback())
}

fn evaluate(
    text: &str,
    version: XPathVersion,
    context: StaticContext,
) -> Result<Sequence, XPathError> {
    XPath::compile(text, version, context)?.evaluate_without_context()
}

// Regression test for cool-japan/oxixml#5: the call compiles, at XPath 1.0 as at 3.1, and only
// evaluating it raises the fallback's error.
#[test]
fn issue_5_a_bound_call_fails_only_when_evaluated() -> Result<(), XPathError> {
    // XPath 1.0 has no conditional expression; `false() and …` is its guard.
    for (version, guarded) in [
        (XPathVersion::XPath10, "false() and ext:f(1, 2)"),
        (
            XPathVersion::XPath31,
            "if (false()) then ext:f(1, 2) else 'skipped'",
        ),
    ] {
        assert_eq!(evaluate(guarded, version, context())?.len(), 1, "{guarded}");
        let failure = evaluate("ext:f(1, 2)", version, context())
            .expect_err("evaluating the call raises the fallback's error");
        assert_eq!(failure.code(), Some(XPathErrorCode::Foer0000));
        assert_eq!(failure.message(), "{urn:ext}f#2");
        assert!(!failure.is_static());
    }
    Ok(())
}

// Regression test for cool-japan/oxixml#5: a name the fallback declines, a named function
// reference and a partial application all stay XPST0017, and `fn:function-lookup` does not find
// the bound name.
#[test]
fn issue_5_only_complete_calls_the_fallback_accepts_are_bound() -> Result<(), XPathError> {
    for text in ["nonesuch()", "Q{urn:other}f()", "ext:f#0", "ext:f(?, 1)"] {
        let failure =
            XPath::compile(text, XPathVersion::XPath31, context()).expect_err("a static error");
        assert_eq!(failure.code(), Some(XPathErrorCode::Xpst0017), "{text}");
    }
    let lookup = evaluate(
        "empty(function-lookup(QName('urn:ext', 'f'), 0))",
        XPathVersion::XPath31,
        context(),
    )?;
    assert_eq!(
        lookup.first().and_then(|item| item.as_atomic()).cloned(),
        Some(AtomicValue::boolean(true))
    );
    Ok(())
}

// Regression test for cool-japan/oxixml#5: a function that is in scope is called, never bound
// to the fallback, which is not even consulted for it.
#[test]
fn issue_5_a_function_in_scope_is_never_bound() -> Result<(), XPathError> {
    let consulted = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&consulted);
    let mut functions = oxixml_fn::builtins();
    functions.add(EXT, "f", 0, |_context, _arguments| {
        Ok(Sequence::from(AtomicValue::string("registered")))
    });
    let context = StaticContext::new()
        .with_namespace("ext", EXT)
        .with_functions(functions)
        .with_unknown_function_fallback(Arc::new(move |name: &ExpandedName, _arity: usize| {
            counter.fetch_add(1, Ordering::SeqCst);
            Some(XPathError::new(XPathErrorCode::Foer0000, name.to_string()))
        }));
    let result = evaluate(
        "concat(ext:f(), '/', string-length('abc'))",
        XPathVersion::XPath31,
        context,
    )?;
    assert_eq!(
        result
            .first()
            .map(|item| item.string_value().unwrap_or_default()),
        Some("registered/3".to_owned())
    );
    assert_eq!(consulted.load(Ordering::SeqCst), 0);
    Ok(())
}
