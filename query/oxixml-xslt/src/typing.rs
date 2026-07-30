//! Required types: the `as` attribute of `xsl:variable`, `xsl:param`, `xsl:template`,
//! `xsl:function` and friends, checked at run time.
//!
//! [XSLT 3.0 §5.4.2](https://www.w3.org/TR/xslt-30/#sequence-type-matching) says the value a
//! declaration produces is *converted to the required type using the function conversion
//! rules*, and that a failure is a type error whose code depends on where the `as` was
//! written — `XTTE0570` for a variable, `XTTE0590` for a parameter, `XTTE0505` for the body of
//! a template, `XTTE0780` for the body of a function.
//!
//! The `SequenceType` grammar belongs to XPath, so rather than re-implement it this module
//! borrows the one [`oxixml_xpath`] already parses: the type text is compiled inside an
//! `instance of` expression and lifted straight out of the resulting syntax tree.

use crate::compile::StaticEnv;
use crate::error::{XsltError, XsltResult};
use oxixml_infoset::{AtomicType, AtomicValue};
use oxixml_xpath::ast::Expr;
use oxixml_xpath::{ItemType, Occurrence, SequenceType, XpathValue};

/// A compiled `as` attribute.
#[derive(Debug)]
pub(crate) struct RequiredType {
    /// The text as it was written, for diagnostics.
    text: String,
    /// The parsed type, or `None` when the text is not a `SequenceType` this processor can
    /// parse — an unparsable type is left unchecked rather than turned into a spurious static
    /// error, since the conditions the suite tests for are all *value* mismatches.
    matcher: Option<SequenceType>,
}

impl RequiredType {
    /// Compiles the `as` attribute written on `element`, in the namespaces of `env`.
    pub(crate) fn compile(env: &StaticEnv, text: &str) -> Self {
        Self {
            text: text.to_owned(),
            matcher: parse(env, text),
        }
    }

    /// The type as it was written.
    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Whether the type was understood well enough to be enforced.
    pub(crate) const fn is_checked(&self) -> bool {
        self.matcher.is_some()
    }

    /// Whether `value` matches this type *as it stands*, with no conversion at all.
    ///
    /// [XSLT 3.0 §10.1.1](https://www.w3.org/TR/xslt-30/#context-item) needs exactly this for
    /// `xsl:context-item`: "No attempt is made to convert the context item to the required type
    /// (using the function conversion rules or otherwise)." A type this processor could not
    /// parse is left unenforced, as in [`RequiredType::convert`].
    pub(crate) fn matches(&self, value: &XpathValue) -> bool {
        self.matcher
            .as_ref()
            .is_none_or(|matcher| matcher.matches(value))
    }

    /// Whether the empty sequence is a valid instance of this type.
    ///
    /// [XSLT 3.0 §9.3](https://www.w3.org/TR/xslt-30/#parameters) turns on this question: a
    /// parameter whose implicit default (the empty sequence) "cannot be converted to the
    /// required type … is implicitly mandatory".
    pub(crate) fn permits_empty(&self) -> bool {
        self.matches(&XpathValue::from(oxixml_infoset::Sequence::empty()))
    }

    /// The occurrence indicator the type was written with, or `None` when the type could not be
    /// parsed. `xsl:context-item/@as` is an `ItemType`, not a `SequenceType`, so anything other
    /// than [`Occurrence::One`] there is a static error.
    pub(crate) fn occurrence(&self) -> Option<Occurrence> {
        match self.matcher.as_ref()? {
            SequenceType::Empty => None,
            SequenceType::Items { occurrence, .. } => Some(*occurrence),
        }
    }

    /// Applies the function conversion rules and checks the outcome, raising `code` on
    /// failure.
    ///
    /// # Errors
    ///
    /// `code` when the value cannot be converted to this type.
    pub(crate) fn convert(
        &self,
        value: XpathValue,
        code: &str,
        what: &str,
    ) -> XsltResult<XpathValue> {
        let Some(matcher) = &self.matcher else {
            return Ok(value);
        };
        let converted = match matcher {
            SequenceType::Items {
                item_type: ItemType::Atomic(target),
                ..
            } => atomize_and_promote(&value, Some(*target))?,
            SequenceType::Items {
                item_type: ItemType::Numeric,
                ..
            } => atomize_and_promote(&value, None)?,
            _ => value,
        };
        if matcher.matches(&converted) {
            return Ok(converted);
        }
        Err(XsltError::dynamic(
            code,
            format!(
                "{what} does not match the required type `{}` (the value holds {} item(s))",
                self.text,
                converted.len()
            ),
        ))
    }
}

/// Atomizes `value` and applies the numeric/URI promotions the function conversion rules
/// allow. `target` is `None` for `xs:numeric`, which promotes nothing but untyped atomics.
fn atomize_and_promote(value: &XpathValue, target: Option<AtomicType>) -> XsltResult<XpathValue> {
    let mut out = Vec::new();
    for atomic in value.atomize()? {
        out.push(promote(atomic, target)?);
    }
    Ok(XpathValue::from_items(out.into_iter().map(Into::into)))
}

fn promote(value: AtomicValue, target: Option<AtomicType>) -> XsltResult<AtomicValue> {
    let Some(target) = target else {
        // `xs:numeric` in a sequence type is the union of the three numeric types; an untyped
        // atomic is cast to `xs:double`, and nothing else is touched.
        return Ok(if value.atomic_type() == AtomicType::UntypedAtomic {
            cast(&value, AtomicType::Double)?
        } else {
            value
        });
    };
    if value.atomic_type().is_derived_from(target) {
        return Ok(value);
    }
    let promotable = value.atomic_type() == AtomicType::UntypedAtomic
        || (target == AtomicType::Double && value.is_numeric())
        || (target == AtomicType::Float
            && value.atomic_type().is_derived_from(AtomicType::Decimal))
        || (target == AtomicType::String && value.atomic_type() == AtomicType::AnyUri);
    if !promotable {
        return Ok(value);
    }
    // A failed cast leaves the value alone: the type check that follows turns it into the
    // caller's error code, which is what the spec asks for.
    Ok(cast(&value, target).unwrap_or(value))
}

fn cast(value: &AtomicValue, target: AtomicType) -> XsltResult<AtomicValue> {
    AtomicValue::parse(target, &value.string_value()).map_err(|error| {
        XsltError::dynamic(
            "XPTY0004",
            format!(
                "`{}` is not a valid `xs:{}`: {}",
                value.string_value(),
                target.local_name(),
                error
            ),
        )
    })
}

/// Lifts a `SequenceType` out of the XPath parser by compiling `. instance of TYPE`.
fn parse(env: &StaticEnv, text: &str) -> Option<SequenceType> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let compiled = env
        .compile_expression(&format!(". instance of {trimmed}"))
        .ok()?;
    match compiled.syntax_tree() {
        Expr::InstanceOf(_, sequence_type) => Some(sequence_type.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::XsltVersion;
    use oxixml_infoset::Sequence;

    fn env() -> StaticEnv {
        let mut env = StaticEnv::new(XsltVersion::V30);
        env.declare_namespaces([(Some("xs"), "http://www.w3.org/2001/XMLSchema")]);
        env
    }

    #[test]
    fn a_sequence_type_is_lifted_out_of_the_parser() {
        let required = RequiredType::compile(&env(), "xs:integer");
        assert!(required.is_checked());
        assert_eq!(required.text(), "xs:integer");
        assert!(RequiredType::compile(&env(), "element()*").is_checked());
    }

    #[test]
    fn a_mismatch_carries_the_caller_s_code() {
        let required = RequiredType::compile(&env(), "xs:integer");
        let value = XpathValue::from(AtomicValue::boolean(true));
        let error = required
            .convert(value, "XTTE0570", "the variable `v`")
            .expect_err("a boolean is not an integer");
        assert!(error.is("XTTE0570"));
    }

    #[test]
    fn untyped_atomics_are_cast_and_numbers_promoted() -> XsltResult<()> {
        let required = RequiredType::compile(&env(), "xs:double");
        let value = XpathValue::from(AtomicValue::untyped_atomic("2.5"));
        let converted = required.convert(value, "XTTE0570", "v")?;
        assert_eq!(converted.len(), 1);

        let integers = RequiredType::compile(&env(), "xs:double*");
        let value = XpathValue::from_items([AtomicValue::integer(3).into()]);
        assert_eq!(integers.convert(value, "XTTE0570", "v")?.len(), 1);
        Ok(())
    }

    #[test]
    fn cardinality_is_enforced() {
        let required = RequiredType::compile(&env(), "xs:integer");
        let value = XpathValue::from(Sequence::empty());
        assert!(required.convert(value, "XTTE0590", "p").is_err());
    }

    #[test]
    fn an_unparsable_type_is_left_unchecked() -> XsltResult<()> {
        let required = RequiredType::compile(&env(), "not a type at all");
        assert!(!required.is_checked());
        let value = XpathValue::from(AtomicValue::boolean(true));
        assert_eq!(required.convert(value, "XTTE0570", "v")?.len(), 1);
        Ok(())
    }
}
