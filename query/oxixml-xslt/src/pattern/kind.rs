//! The kind tests a pattern step may use, read from the text between their parentheses.
//!
//! Each test admits exactly the arguments its production in
//! [XPath 3.1 §2.5.4](https://www.w3.org/TR/xpath-31/#id-sequencetype-syntax) allows:
//!
//! ```text
//! DocumentTest        ::= "document-node" "(" (ElementTest | SchemaElementTest)? ")"
//! ElementTest         ::= "element" "(" (ElementNameOrWildcard ("," TypeName "?"?)?)? ")"
//! SchemaElementTest   ::= "schema-element" "(" ElementDeclaration ")"
//! AttributeTest       ::= "attribute" "(" (AttribNameOrWildcard ("," TypeName)?)? ")"
//! SchemaAttributeTest ::= "schema-attribute" "(" AttributeDeclaration ")"
//! PITest              ::= "processing-instruction" "(" (NCName | StringLiteral)? ")"
//! CommentTest         ::= "comment" "(" ")"
//! TextTest            ::= "text" "(" ")"
//! NamespaceNodeTest   ::= "namespace-node" "(" ")"
//! AnyKindTest         ::= "node" "(" ")"
//! ```
//!
//! An argument outside its production is the pattern syntax error `XTSE0340`. Every trim removes
//! XML white space only — the `S` production, which with the `(: … :)` comments of
//! [XPath 3.1 §2.6](https://www.w3.org/TR/xpath-31/#comments) is all
//! [XPath 3.1 §A.2.4.1](https://www.w3.org/TR/xpath-31/#DefaultWhitespaceHandling) lets stand
//! between two tokens — so a character such as a no-break space beside an argument is still there
//! for the argument's own check to reject, as the XPath parser rejects it in an expression.
//!
//! An element, attribute or document test is held as the [`KindTest`] an expression would hold,
//! so that a pattern matches a name, a type annotation and the nilled property exactly as a
//! `select` does.

use super::PatternTest;
use crate::compile::{StaticEnv, is_eqname, is_xml_whitespace_char, trim_xml_whitespace};
use crate::error::{XsltError, XsltResult};
use oxixml_infoset::{AtomicType, ExpandedName, XSD_NAMESPACE};
use oxixml_xpath::KindTest;

/// The kind test `name(inner)`, where `inner` is the text between the parentheses.
///
/// # Errors
///
/// `XTSE0340` for a name that is not a kind test, and for an argument the test's production
/// does not admit; `XPST0008` for `schema-element(…)`, `schema-attribute(…)` and a type name
/// outside the in-scope schema types; `XPTY0004` for a target literal that does not normalize to
/// an `NCName` outside XSLT 1.0 behavior; and anything resolving a name raises.
pub(super) fn kind_test(name: &str, inner: &str, env: &StaticEnv) -> XsltResult<PatternTest> {
    let argument = without_comments(inner);
    let argument = trim_xml_whitespace(&argument);
    match name {
        "node" => without_argument(name, argument, PatternTest::AnyNode),
        "text" => without_argument(name, argument, PatternTest::Text),
        "comment" => without_argument(name, argument, PatternTest::Comment),
        "namespace-node" => without_argument(name, argument, PatternTest::Namespace),
        "processing-instruction" => processing_instruction_test(argument, env),
        "element" => Ok(PatternTest::Element(Box::new(element_or_attribute_test(
            argument,
            env,
            Principal::Element,
        )?))),
        "attribute" => Ok(PatternTest::Attribute(Box::new(element_or_attribute_test(
            argument,
            env,
            Principal::Attribute,
        )?))),
        "document-node" => document_test(argument, env),
        "schema-element" | "schema-attribute" => Err(schema_test_error(name, argument, env)),
        other => Err(XsltError::stat1c(
            "XTSE0340",
            format!("`{other}()` is not a node test that a pattern may use"),
        )),
    }
}

/// The default priority [XSLT 3.0 §6.5](https://www.w3.org/TR/xslt-30/#default-priority) gives a
/// pattern that is the element or attribute test `test`, perhaps preceded by an axis: −0.5 for
/// `element()`, `element(*)`, `attribute()` and `attribute(*)`; 0 for a test that names either the
/// node or its type; 0.25 for one that names both. "The presence or absence of the symbol `?`
/// following a type name does not affect the priority."
pub(super) fn default_priority(test: &KindTest) -> f64 {
    match test {
        KindTest::Element {
            name, type_name, ..
        }
        | KindTest::Attribute { name, type_name } => match (name, type_name) {
            (None, None) => -0.5,
            (Some(_), None) | (None, Some(_)) => 0.0,
            (Some(_), Some(_)) => 0.25,
        },
        KindTest::SchemaElement(_) | KindTest::SchemaAttribute(_) => 0.25,
        _ => -0.5,
    }
}

/// `text` with each `(: … :)` comment, nested or not, replaced by the single space it stands
/// for; a string literal, and the URI of a `Q{uri}local` name, are copied as they are, since
/// neither can hold a comment.
fn without_comments(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(&character) = characters.get(index) {
        let next = characters.get(index + 1).copied();
        let closing = match (character, next) {
            ('\'' | '"', _) => Some(character),
            ('Q', Some('{')) => Some('}'),
            _ => None,
        };
        if let Some(closing) = closing {
            // A literal's doubled delimiter reads as the literal closing and another opening,
            // which copies the same characters.
            let start = index;
            index += if character == 'Q' { 2 } else { 1 };
            while characters
                .get(index)
                .is_some_and(|&inside| inside != closing)
            {
                index += 1;
            }
            index = (index + 1).min(characters.len());
            out.extend(&characters[start..index]);
            continue;
        }
        if (character, next) != ('(', Some(':')) {
            out.push(character);
            index += 1;
            continue;
        }
        let mut depth = 0_usize;
        while index < characters.len() {
            match (characters[index], characters.get(index + 1).copied()) {
                ('(', Some(':')) => {
                    depth += 1;
                    index += 2;
                }
                (':', Some(')')) => {
                    depth -= 1;
                    index += 2;
                    if depth == 0 {
                        break;
                    }
                }
                _ => index += 1,
            }
        }
        out.push(' ');
    }
    out
}

/// `test`, for one of the four kind tests whose parentheses must stay empty.
///
/// `node(x)` used to be read as `node()`, and so matched every node; `CommentTest`, `TextTest`,
/// `NamespaceNodeTest` and `AnyKindTest` take no argument at all.
fn without_argument(name: &str, argument: &str, test: PatternTest) -> XsltResult<PatternTest> {
    if argument.is_empty() {
        return Ok(test);
    }
    Err(XsltError::stat1c(
        "XTSE0340",
        format!("`{name}()` takes no argument, so `{name}({argument})` is not a node test"),
    ))
}

/// Which of the two named node kinds an `element(…)` or `attribute(…)` test is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Principal {
    Element,
    Attribute,
}

impl Principal {
    const fn keyword(self) -> &'static str {
        match self {
            Self::Element => "element",
            Self::Attribute => "attribute",
        }
    }

    fn test(
        self,
        name: Option<ExpandedName>,
        type_name: Option<ExpandedName>,
        nillable: bool,
    ) -> KindTest {
        match self {
            Self::Element => KindTest::Element {
                name,
                type_name,
                nillable,
            },
            Self::Attribute => KindTest::Attribute { name, type_name },
        }
    }
}

/// `element(…)` or `attribute(…)`: nothing, or a name or `*`, optionally followed by a comma and
/// a type name — and, in an element test only, by the `?` that lets a nilled element match too.
///
/// The type name is read as [XPath 3.1 §2.5.5.3](https://www.w3.org/TR/xpath-31/#id-element-test)
/// and [§2.5.5.5](https://www.w3.org/TR/xpath-31/#id-attribute-test) read it: an `EQName`,
/// unprefixed names taking the default element/type namespace, which must name one of the
/// in-scope schema types. It used to be skipped unread, so `element(foo, xs:string&#xA0;)`
/// compiled, and `element(foo, xs:string)` matched every `foo` element where a `select` holding
/// the same test matches only an element annotated `xs:string`.
fn element_or_attribute_test(
    argument: &str,
    env: &StaticEnv,
    principal: Principal,
) -> XsltResult<KindTest> {
    if argument.is_empty() {
        return Ok(principal.test(None, None, false));
    }
    let keyword = principal.keyword();
    let (name_text, type_text) = match split_at_comma(argument) {
        Some((name, type_text)) => (
            trim_xml_whitespace(name),
            Some(trim_xml_whitespace(type_text)),
        ),
        None => (argument, None),
    };
    let name = match name_text {
        "" => {
            return Err(XsltError::stat1c(
                "XTSE0340",
                format!("`{keyword}({argument})` has neither a name nor `*` before its comma"),
            ));
        }
        "*" => None,
        text if is_eqname(text) => Some(match principal {
            Principal::Element => env.resolve_element_name(text)?,
            Principal::Attribute => env.resolve_attribute_name(text)?,
        }),
        text => {
            return Err(XsltError::stat1c(
                "XTSE0340",
                format!("`{text}` in `{keyword}({argument})` is neither a name nor `*`"),
            ));
        }
    };
    let Some(type_text) = type_text else {
        return Ok(principal.test(name, None, false));
    };
    // The `?` is a token of its own, so XML white space may stand before it.
    let (type_text, nillable) = match type_text.strip_suffix('?') {
        Some(rest) if principal == Principal::Element => (trim_xml_whitespace(rest), true),
        _ => (type_text, false),
    };
    if type_text.is_empty() {
        return Err(XsltError::stat1c(
            "XTSE0340",
            format!("`{keyword}({argument})` names no type after its comma"),
        ));
    }
    if !is_eqname(type_text) {
        return Err(XsltError::stat1c(
            "XTSE0340",
            format!("`{type_text}` in `{keyword}({argument})` is not a type name"),
        ));
    }
    let type_name = env.resolve_element_name(type_text)?;
    require_known_type(&type_name)?;
    Ok(principal.test(name, Some(type_name), nillable))
}

/// `argument` split at its first comma outside the braces of a `Q{uri}local` name, whose URI may
/// hold one.
fn split_at_comma(argument: &str) -> Option<(&str, &str)> {
    let mut in_uri = false;
    let mut previous = None;
    for (index, character) in argument.char_indices() {
        match character {
            '{' if previous == Some('Q') => in_uri = true,
            '}' => in_uri = false,
            ',' if !in_uri => return Some((&argument[..index], &argument[index + 1..])),
            _ => {}
        }
        previous = Some(character);
    }
    None
}

/// Rejects a type name that is not one of the in-scope schema types.
///
/// [XPath 3.1 §2.5.5.3](https://www.w3.org/TR/xpath-31/#id-element-test): "the `TypeName` must
/// be present in the in-scope schema types \[err:XPST0008\]". Without a schema import those are
/// the built-in types of XML Schema, and the names admitted here are the ones the XPath parser
/// admits in an expression, so that a `select` and a `match` holding the same test agree.
///
/// # Errors
///
/// `XPST0008`, in the words the expression side uses.
fn require_known_type(name: &ExpandedName) -> XsltResult<()> {
    let known = name.namespace() == Some(XSD_NAMESPACE)
        && (AtomicType::from_local_name(name.local_name()).is_some()
            || matches!(
                name.local_name(),
                "untyped" | "anyType" | "anySimpleType" | "anyAtomicType"
            ));
    if known {
        return Ok(());
    }
    Err(XsltError::stat1c(
        "XPST0008",
        format!("the type `{name}` is not in scope; this processor imports no schema"),
    ))
}

/// The error a `schema-element(…)` or `schema-attribute(…)` test is.
///
/// [XPath 3.1 §2.5.5.4](https://www.w3.org/TR/xpath-31/#id-schema-element-test) and
/// [§2.5.5.6](https://www.w3.org/TR/xpath-31/#id-schema-attribute-test) make a name that is not
/// among the in-scope element or attribute declarations the static error `XPST0008`. This
/// processor is not schema-aware and imports no schema, so there are no such declarations, and
/// every such test is that error — in a pattern as in an expression, which reports it in the same
/// words. These tests used to be read as `element(N)` and `attribute(N)`.
///
/// The argument is checked first: it must be a single `EQName` (not `*`, and not empty) whose
/// prefix is bound.
fn schema_test_error(keyword: &str, argument: &str, env: &StaticEnv) -> XsltError {
    if !is_eqname(argument) {
        return XsltError::stat1c(
            "XTSE0340",
            format!("`{keyword}({argument})` does not name a declaration"),
        );
    }
    let (resolved, what) = if keyword == "schema-attribute" {
        (env.resolve_attribute_name(argument), "attribute")
    } else {
        (env.resolve_element_name(argument), "element")
    };
    match resolved {
        Ok(name) => XsltError::stat1c(
            "XPST0008",
            format!(
                "the {what} declaration `{name}` is not in scope; this processor imports no schema"
            ),
        ),
        Err(error) => error,
    }
}

/// `document-node(…)`: nothing, or a single `element(…)` or `schema-element(…)` test.
///
/// `DocumentTest` admits nothing else, so a bare name — `document-node(a)`, which used to be
/// read as `document-node(element(a))` — is a syntax error, as it is in an expression.
fn document_test(argument: &str, env: &StaticEnv) -> XsltResult<PatternTest> {
    if argument.is_empty() {
        return Ok(PatternTest::DocumentNode(Box::new(KindTest::Document(
            None,
        ))));
    }
    if let Some(inner) = enclosed_argument(argument, "schema-element") {
        return Err(schema_test_error(
            "schema-element",
            trim_xml_whitespace(inner),
            env,
        ));
    }
    if let Some(inner) = enclosed_argument(argument, "element") {
        let element =
            element_or_attribute_test(trim_xml_whitespace(inner), env, Principal::Element)?;
        return Ok(PatternTest::DocumentNode(Box::new(KindTest::Document(
            Some(Box::new(element)),
        ))));
    }
    Err(XsltError::stat1c(
        "XTSE0340",
        format!(
            "`document-node({argument})` may hold only an `element(…)` or `schema-element(…)` \
             test"
        ),
    ))
}

/// The text between the parentheses of `keyword(…)` when `text` is that one test; XML white
/// space may stand between the keyword and its `(`. Whatever the text between the parentheses
/// holds, the reader of the test's own argument judges it.
fn enclosed_argument<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    text.strip_prefix(keyword)?
        .trim_start_matches(is_xml_whitespace_char)
        .strip_prefix('(')?
        .strip_suffix(')')
}

/// The `processing-instruction(…)` kind test: no target, a bare `NCName`, or one string literal.
///
/// A string literal is read the way the XPath version in force reads it. XPath 1.0 — XSLT 1.0
/// behavior — takes the literal's value as it stands, so `processing-instruction(' foo ')`
/// matches no processing instruction at all. This is the XSLT 1.0 and
/// [XPath 1.0 §2.3](https://www.w3.org/TR/xpath-10/#node-tests) reading, applied to a 1.0
/// stylesheet on purpose: XSLT 3.0 would evaluate the pattern as XPath 3.1 in XPath 1.0
/// compatibility mode ([§3.9.1](https://www.w3.org/TR/xslt-30/#backwards-1.0),
/// [§5.5.3](https://www.w3.org/TR/xslt-30/#pattern-semantics)), where a literal that is not an
/// `NCName` is still `XPTY0004`
/// ([XPath 3.1 appendix H.3.1](https://www.w3.org/TR/xpath-31/#id-incompat-in-true-mode)).
/// XPath 2.0 and later match a target "equal to `fn:normalize-space(N)`" and, "if
/// `fn:normalize-space(N)` is not in the lexical space of NCName", raise the type error
/// `XPTY0004` ([XPath 3.1 §2.5.5.2](https://www.w3.org/TR/xpath-31/#id-matching-item)).
///
/// # Errors
///
/// `XTSE0340` for an argument that is neither an `NCName` nor a single string literal once XML
/// white space is trimmed — a no-break space before the opening quote, or two literals side by
/// side — in every version, and `XPTY0004` for a literal that does not normalize to an `NCName`
/// outside XSLT 1.0 behavior.
fn processing_instruction_test(target: &str, env: &StaticEnv) -> XsltResult<PatternTest> {
    if target.is_empty() {
        return Ok(PatternTest::ProcessingInstruction(None));
    }
    let Some(literal) = string_literal_value(target) else {
        if !oxixml_qname::is_ncname(target) {
            return Err(XsltError::stat1c(
                "XTSE0340",
                format!(
                    "`processing-instruction({target})` names neither an NCName nor a single \
                     string literal"
                ),
            ));
        }
        return Ok(PatternTest::ProcessingInstruction(Some(target.to_owned())));
    };
    if env.xslt10_behavior() {
        return Ok(PatternTest::ProcessingInstruction(Some(literal)));
    }
    // `fn:normalize-space` collapses XML whitespace only — space, tab, carriage return and line
    // feed — and not every character Unicode calls whitespace.
    let normalized = literal
        .split(is_xml_whitespace_char)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !oxixml_qname::is_ncname(&normalized) {
        return Err(XsltError::stat1c(
            "XPTY0004",
            format!(
                "`processing-instruction({target})` names the target `{normalized}`, which is not \
                 an NCName"
            ),
        ));
    }
    Ok(PatternTest::ProcessingInstruction(Some(normalized)))
}

/// The value of `text` when it is exactly one `StringLiteral`
/// ([XPath 3.1 §A.2.1](https://www.w3.org/TR/xpath-31/#terminal-symbols)), in which a doubled
/// delimiter stands for one — which is how the expression parser reads a literal in every
/// version; `None` when it is not one literal, such as two side by side or one left open.
fn string_literal_value(text: &str) -> Option<String> {
    let mut characters = text.chars().peekable();
    let quote = characters
        .next()
        .filter(|first| matches!(first, '\'' | '"'))?;
    let mut value = String::new();
    while let Some(character) = characters.next() {
        if character != quote {
            value.push(character);
            continue;
        }
        if characters.peek() == Some(&quote) {
            characters.next();
            value.push(quote);
            continue;
        }
        return characters.next().is_none().then_some(value);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_literal_is_one_literal_with_doubled_delimiters() {
        assert_eq!(string_literal_value("'a'").as_deref(), Some("a"));
        assert_eq!(string_literal_value("\"a\"").as_deref(), Some("a"));
        assert_eq!(string_literal_value("'it''s'").as_deref(), Some("it's"));
        assert_eq!(
            string_literal_value("\"say \"\"x\"\"\"").as_deref(),
            Some("say \"x\"")
        );
        assert_eq!(string_literal_value("''").as_deref(), Some(""));
        for not_one in [
            "'a' 'b'",
            "'a''",
            "'a",
            "a",
            "'a'b",
            "'a'\"b\"",
            "\u{a0}'a'",
        ] {
            assert_eq!(string_literal_value(not_one), None, "{not_one:?}");
        }
    }

    #[test]
    fn the_comma_of_a_kind_test_is_not_one_inside_a_braced_uri() {
        assert_eq!(split_at_comma("a, b"), Some(("a", " b")));
        assert_eq!(
            split_at_comma("Q{urn:a,b}c, d"),
            Some(("Q{urn:a,b}c", " d"))
        );
        assert_eq!(split_at_comma("Q{urn:a,b}c"), None);
        assert_eq!(split_at_comma("a"), None);
    }

    #[test]
    fn a_comment_in_an_argument_stands_for_a_space() {
        assert_eq!(without_comments("(: c :)a"), " a");
        assert_eq!(without_comments("a(: (: nested :) :)b"), "a b");
        assert_eq!(without_comments("a, (:c:) xs:untyped"), "a,   xs:untyped");
        // Neither a string literal nor a braced URI holds a comment.
        assert_eq!(without_comments("'a(:b:)c'"), "'a(:b:)c'");
        assert_eq!(without_comments("'it''s(:x:)'"), "'it''s(:x:)'");
        assert_eq!(without_comments("Q{urn:(:x:)}a"), "Q{urn:(:x:)}a");
        // An unterminated comment runs to the end, as the expression parser reads it.
        assert_eq!(without_comments("a(: open"), "a ");
    }

    #[test]
    fn the_default_priority_follows_the_table_of_section_6_5() {
        let name = || Some(ExpandedName::new(None::<&str>, "e"));
        let type_name = || Some(ExpandedName::new(Some(XSD_NAMESPACE), "untyped"));
        let element = |name, type_name, nillable| KindTest::Element {
            name,
            type_name,
            nillable,
        };
        assert!((default_priority(&element(None, None, false)) + 0.5).abs() < f64::EPSILON);
        assert!(default_priority(&element(name(), None, false)).abs() < f64::EPSILON);
        assert!(default_priority(&element(None, type_name(), false)).abs() < f64::EPSILON);
        assert!(
            (default_priority(&element(name(), type_name(), true)) - 0.25).abs() < f64::EPSILON
        );
        let attribute = KindTest::Attribute {
            name: name(),
            type_name: type_name(),
        };
        assert!((default_priority(&attribute) - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn only_a_single_enclosed_test_is_an_enclosed_argument() {
        assert_eq!(enclosed_argument("element(a)", "element"), Some("a"));
        assert_eq!(enclosed_argument("element \t(a)", "element"), Some("a"));
        assert_eq!(enclosed_argument("element(a)x", "element"), None);
        assert_eq!(enclosed_argument("element\u{a0}(a)", "element"), None);
        assert_eq!(enclosed_argument("elements(a)", "element"), None);
        assert_eq!(enclosed_argument("a", "element"), None);
    }
}
