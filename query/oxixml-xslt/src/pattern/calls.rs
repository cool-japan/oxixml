//! The function calls a pattern may start a path with: XSLT 3.0's `FunctionCallP`.
//!
//! [XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) lets a path in a pattern start
//! at a call to one of five functions, which a pattern can evaluate without a focus of its own
//! because every argument is fixed:
//!
//! ```text
//! [7]  FunctionCallP     ::= OuterFunctionName ArgumentListP
//! [8]  OuterFunctionName ::= "doc" | "id" | "element-with-id" | "key" | "root"
//!                          | URIQualifiedNameXP30
//! [9]  ArgumentListP     ::= "(" (ArgumentP ("," ArgumentP)*)? ")"
//! [10] ArgumentP         ::= VarRefXP30 | LiteralXP30
//! ```
//!
//! "In a FunctionCallP, the EQName used for the function name must have local part doc, id,
//! element-with-id, key, or root, and must use the standard function namespace either explicitly
//! or implicitly. In the case of a call to the root function, the argument list must be empty."
//! [`crate::pattern30`] finds the calls; this module resolves the names, checks the arguments,
//! and writes each name without a prefix, so that the rest of the compiler — and the XPath
//! compiler, which for an XSLT 1.0 or 2.0 stylesheet knows no `URIQualifiedName` — sees one
//! spelling.

use super::split_top_level;
use super::strip_xpath_comments;
use crate::compile::{StaticEnv, is_xml_whitespace_char, trim_xml_whitespace};
use crate::error::{XsltError, XsltResult};
use crate::pattern30::Call;

/// How the name of a call is spelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spelling {
    /// Without a prefix: `key(…)`.
    Bare,
    /// With the prefix `fn`, bound to the standard function namespace or — as an expression sees
    /// it — predeclared: `fn:key(…)`.
    Fn,
    /// With another prefix bound to the standard function namespace: `f:key(…)`.
    Prefixed,
    /// As a `URIQualifiedName`: `Q{http://www.w3.org/2005/xpath-functions}key(…)`.
    UriQualified,
}

/// Checks the `FunctionCallP`s of `source` and returns its text with the name of each written
/// without a prefix.
///
/// Every call outside the predicates is checked, wherever the grammar puts it: at the head of an
/// alternative, of an operand of `intersect` or `except`, or of a path inside parentheses. A text
/// that does not lex is returned as it is, for the compiler to diagnose.
///
/// # Errors
///
/// `XTSE0280` for a prefix with no namespace declaration in scope, `XTSE0340` for a prefix bound
/// to another namespace and for arguments outside the grammar ([`check_arguments`]), and
/// `XTDE1260` for a key name known to name no key ([`check_key_name`]).
pub(super) fn check_calls(source: &str, env: &StaticEnv) -> XsltResult<String> {
    let Some(layout) = crate::pattern30::layout(source) else {
        return Ok(source.to_owned());
    };
    let mut written = String::with_capacity(source.len());
    let mut copied = 0;
    for call in &layout.calls {
        let spelling = spelling(call, env)?;
        check_arguments(call, spelling)?;
        if call.local == "key" {
            check_key_name(call, env)?;
        }
        written.push_str(
            source
                .get(copied..call.name_range.start)
                .unwrap_or_default(),
        );
        written.push_str(call.local);
        copied = call.name_range.end;
    }
    written.push_str(source.get(copied..).unwrap_or_default());
    Ok(written)
}

/// How the name of `call` is spelled, once its prefix, if any, is known to stand for the standard
/// function namespace.
///
/// [`crate::pattern30`] has already checked the namespace of a `URIQualifiedName`. A prefix is
/// resolved against the namespaces in scope for the pattern; `fn` is predeclared in every
/// expression, so it needs no declaration, but a stylesheet that binds it to another namespace
/// means that namespace by it. Production [8] lists no prefixed name, while the constraint after
/// it speaks of "the EQName used for the function name" and of the standard function namespace
/// used "explicitly or implicitly"; a prefix bound to that namespace is read as using it
/// explicitly.
///
/// # Errors
///
/// `XTSE0280` for a prefix other than `fn` with no namespace declaration in scope, and `XTSE0340`
/// for a prefix bound to another namespace.
fn spelling(call: &Call, env: &StaticEnv) -> XsltResult<Spelling> {
    if call.name.starts_with("Q{") {
        return Ok(Spelling::UriQualified);
    }
    let Some((prefix, _)) = call.name.split_once(':') else {
        return Ok(Spelling::Bare);
    };
    let namespace = match env.resolve_prefix(prefix) {
        Ok(namespace) => namespace,
        Err(_) if prefix == "fn" => return Ok(Spelling::Fn),
        Err(error) => return Err(error),
    };
    if namespace != oxixml_fn::FN_NAMESPACE {
        return Err(XsltError::stat1c(
            "XTSE0340",
            format!(
                "`{}()` cannot start a pattern: a function a pattern starts with is in the \
                 standard function namespace, and `{prefix}` is bound to `{namespace}`",
                call.name
            ),
        ));
    }
    Ok(if prefix == "fn" {
        Spelling::Fn
    } else {
        Spelling::Prefixed
    })
}

/// Checks the arguments of a `FunctionCallP` against `ArgumentP`, and their number against the
/// function's.
///
/// A pattern is matched against a node without a focus of its own, so an argument that would have
/// to be *evaluated* against one cannot be allowed: `key('k', 40+2)` is `XTSE0340` even though the
/// identical call is an ordinary expression anywhere else (match-079), while `key($name, 'v')` and
/// `id($ids)` are patterns. The number of arguments is one for `doc`, one or two for `id` and
/// `element-with-id`, two or three for `key`, and none for `root`, as the section requires of it;
/// another number is `XTSE0340` too.
///
/// That holds of a call written as a `URIQualifiedName` or with a prefix other than `fn`, and of
/// an `id()` or `key()` call written without a prefix — which may in addition give the document to
/// search as `()`. Two spellings are read more loosely, as they have been: an argument of a
/// `doc()`, `element-with-id()` or `root()` call written without a prefix, and of any call written
/// with the prefix `fn`, is compiled as an ordinary call's, so `root(.)`,
/// `doc(concat('a', '.xml'))` and `fn:key(concat('k', $n), 'v')` are accepted.
///
/// # Errors
///
/// `XTSE0340` when an argument, or their number, is outside the grammar.
fn check_arguments(call: &Call, spelling: Spelling) -> XsltResult<()> {
    let strict = matches!(spelling, Spelling::Prefixed | Spelling::UriQualified);
    let bare_id_or_key = spelling == Spelling::Bare && matches!(call.local, "id" | "key");
    if !strict && !bare_id_or_key {
        return Ok(());
    }
    let stripped = strip_xpath_comments(&call.arguments);
    let arguments: Vec<String> = if trim_xml_whitespace(&stripped).is_empty() {
        Vec::new()
    } else {
        split_top_level(&stripped, ',')
            .into_iter()
            .map(|argument| trim_xml_whitespace(&argument).to_owned())
            .collect()
    };
    let reject = |what: &str| {
        Err(XsltError::stat1c(
            "XTSE0340",
            format!("`{}()` in a pattern {what}", call.name),
        ))
    };
    let (fewest, most) = match call.local {
        "doc" => (1, 1),
        "id" | "element-with-id" => (1, 2),
        "key" => (2, 3),
        _ => (0, 0),
    };
    if arguments.len() < fewest || arguments.len() > most {
        return reject("does not have the number of arguments the grammar allows");
    }
    for (position, argument) in arguments.iter().enumerate() {
        let document = bare_id_or_key && arguments.len() == most && position + 1 == most;
        let admitted = is_literal(argument)
            || is_variable_reference(argument)
            || (document && argument.replace(is_xml_whitespace_char, "") == "()");
        if !admitted {
            return reject("may only be given a literal or a variable reference");
        }
    }
    Ok(())
}

/// Checks the key name a `key()` call of a pattern gives as a string literal.
///
/// [XSLT 3.0 §20.2.2](https://www.w3.org/TR/xslt-30/#func-key) makes a name that is not an
/// `EQName`, a prefix with no namespace declaration in scope, and a name no `xsl:key` declares
/// the dynamic error `XTDE1260`, and lets a processor report it statically when it can detect it
/// then, "for example, when the argument is supplied as a string literal". In a `FunctionCallP`
/// the check is worth making: every attempt to match the pattern would raise the error, which
/// [§5.5.4](https://www.w3.org/TR/xslt-30/#pattern-errors) turns into a non-match, so a rule
/// whose path starts at a misspelled key would never fire and nothing would say why. The name is
/// expanded as the call expands it when it runs: XML white space is trimmed, a prefix is looked up
/// among the namespaces in scope for the pattern, and an unprefixed name is in no namespace.
///
/// Every spelling of the function's name is checked alike. A call inside a predicate is no
/// `FunctionCallP` and is left to run, as is one given its key name by a variable.
///
/// # Errors
///
/// `XTDE1260`, as a static error. The declarations are compared only when the environment knows
/// them ([`StaticEnv::declared_keys`]), which it does once the compilation has collected them.
fn check_key_name(call: &Call, env: &StaticEnv) -> XsltResult<()> {
    let stripped = strip_xpath_comments(&call.arguments);
    let Some(lexical) = split_top_level(&stripped, ',')
        .first()
        .and_then(|first| string_literal_value(trim_xml_whitespace(first)))
    else {
        return Ok(());
    };
    let name = env.resolve_attribute_name(&lexical).map_err(|error| {
        XsltError::stat1c(
            "XTDE1260",
            format!("`{lexical}` does not name a key: {}", error.message()),
        )
    })?;
    if env
        .declared_keys()
        .is_some_and(|declared| !declared.contains(&name))
    {
        return Err(XsltError::stat1c(
            "XTDE1260",
            format!("no xsl:key named `{lexical}` is declared"),
        ));
    }
    Ok(())
}

/// The value of `text` when it is a single string literal, its doubled delimiters each standing
/// for one.
fn string_literal_value(text: &str) -> Option<String> {
    if !is_string_literal(text) {
        return None;
    }
    let open = text.chars().next()?;
    let inner = text.get(open.len_utf8()..text.len() - open.len_utf8())?;
    Some(inner.replace(&format!("{open}{open}"), &open.to_string()))
}

/// Whether `text` is a single string literal.
fn is_string_literal(text: &str) -> bool {
    let mut characters = text.chars();
    let Some(open @ ('\'' | '"')) = characters.next() else {
        return false;
    };
    let mut closed = false;
    for character in characters {
        if closed {
            // A doubled quotation mark escapes itself and the literal carries on.
            if character != open {
                return false;
            }
            closed = false;
            continue;
        }
        if character == open {
            closed = true;
        }
    }
    closed
}

/// Whether `text` is a string or numeric literal — XPath's `Literal` production.
fn is_literal(text: &str) -> bool {
    if is_string_literal(text) {
        return true;
    }
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty()
        && digits.chars().any(|character| character.is_ascii_digit())
        && digits.parse::<f64>().is_ok()
}

/// Whether `text` is a variable reference — `$` followed by a name and nothing else.
fn is_variable_reference(text: &str) -> bool {
    let Some(name) = text.strip_prefix('$') else {
        return false;
    };
    let name = name.trim_start_matches(is_xml_whitespace_char);
    !name.is_empty() && name.chars().all(oxixml_unicode::xml::is_name_char)
}
