//! [`FunctionItem`] — the callable value that XPath 3.1's higher-order functions pass around.
//!
//! [XDM 3.1](https://www.w3.org/TR/xpath-datamodel-31/#dt-function-item) makes a *function
//! item* a kind of item, and [`Item`] already models the two the data
//! model itself defines, [`XdmMap`] and [`XdmArray`]. A *general* function item, though, is a
//! closure over an evaluator's expression tree, which the data-model crate deliberately does
//! not know about. This crate supplies the missing piece: a `FunctionItem` is any Rust closure
//! from argument sequences to a result sequence, which is exactly the interface `fn:for-each`,
//! `fn:filter`, `fn:fold-left`, `map:for-each` and friends need.
//!
//! Maps and arrays convert into function items with [`FunctionItem::from_map`] and
//! [`FunctionItem::from_array`], which is what makes `map:get($m, $k)` and `$m($k)` the same
//! operation.

use crate::context::FnContext;
use crate::error::{FnError, FnErrorCode, FnResult};
use oxixml_infoset::{AtomicData, AtomicValue, ExpandedName, Item, Sequence, XdmArray, XdmMap};
use std::fmt;
use std::sync::Arc;

type Implementation = Arc<dyn Fn(&FnContext, &[Sequence]) -> FnResult<Sequence> + Send + Sync>;

/// A callable function item of a fixed arity.
///
/// # Examples
///
/// ```
/// use oxixml_fn::{FnContext, FunctionItem};
/// use oxixml_infoset::{AtomicValue, ExpandedName, Sequence};
///
/// let double = FunctionItem::anonymous(1, |_context, arguments| {
///     let value = arguments[0]
///         .first()
///         .and_then(|item| item.as_atomic())
///         .and_then(|value| value.as_f64())
///         .unwrap_or_default();
///     Ok(Sequence::from(AtomicValue::double(value * 2.0)))
/// });
///
/// let context = FnContext::new();
/// let result = double.call(&context, &[Sequence::from(AtomicValue::integer(21_i64))])?;
/// assert_eq!(result.first().map(ToString::to_string).as_deref(), Some("42"));
/// assert_eq!(double.arity(), 1);
/// # Ok::<(), oxixml_fn::FnError>(())
/// ```
#[derive(Clone)]
pub struct FunctionItem {
    name: Option<ExpandedName>,
    arity: usize,
    implementation: Implementation,
}

impl FunctionItem {
    /// Builds a named function item.
    pub fn new(
        name: ExpandedName,
        arity: usize,
        implementation: impl Fn(&FnContext, &[Sequence]) -> FnResult<Sequence> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: Some(name),
            arity,
            implementation: Arc::new(implementation),
        }
    }

    /// Builds an anonymous function item, the shape an inline function expression produces.
    pub fn anonymous(
        arity: usize,
        implementation: impl Fn(&FnContext, &[Sequence]) -> FnResult<Sequence> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: None,
            arity,
            implementation: Arc::new(implementation),
        }
    }

    /// `fn:function-name`: the function's name, or `None` when it is anonymous.
    #[must_use]
    pub const fn name(&self) -> Option<&ExpandedName> {
        self.name.as_ref()
    }

    /// `fn:function-arity`: the number of arguments the function accepts.
    #[must_use]
    pub const fn arity(&self) -> usize {
        self.arity
    }

    /// Invokes the function.
    ///
    /// # Errors
    ///
    /// [`FnErrorCode::Xpty0004`] when `arguments.len()` is not [`FunctionItem::arity`], plus
    /// whatever the implementation itself raises.
    pub fn call(&self, context: &FnContext, arguments: &[Sequence]) -> FnResult<Sequence> {
        if arguments.len() != self.arity {
            return Err(FnError::new(
                FnErrorCode::Xpty0004,
                format!(
                    "{} expects {} argument(s) but was given {}",
                    self.describe(),
                    self.arity,
                    arguments.len()
                ),
            ));
        }
        (self.implementation)(context, arguments)
    }

    /// Wraps a map as the arity-one function item `$key -> $value` that XDM says it is.
    ///
    /// A key that is not present yields the empty sequence, exactly as `map:get` does.
    #[must_use]
    pub fn from_map(map: XdmMap) -> Self {
        Self::anonymous(1, move |_context, arguments| {
            let key = single_atomic(&arguments[0], "a map key")?;
            Ok(map.get(&key).cloned().unwrap_or_default())
        })
    }

    /// Wraps an array as the arity-one function item `$position -> $member` that XDM says it is.
    ///
    /// The position is one-based; an out-of-range position raises `FOAY0001`.
    #[must_use]
    pub fn from_array(array: XdmArray) -> Self {
        Self::anonymous(1, move |_context, arguments| {
            let index = single_atomic(&arguments[0], "an array position")?;
            let position = match index.data() {
                AtomicData::Integer(value) => usize::try_from(i64::from(*value)).ok(),
                _ => None,
            }
            .ok_or_else(|| {
                FnError::new(
                    FnErrorCode::Xpty0004,
                    "an array subscript must be a positive xs:integer",
                )
            })?;
            Ok(array.get(position)?.clone())
        })
    }

    /// A short human-readable rendering — `fn:abs#1` for a named function, a description of the
    /// arity for an anonymous one — used in diagnostics.
    #[must_use]
    pub fn describe(&self) -> String {
        match &self.name {
            Some(name) => format!("{name}#{}", self.arity),
            None => format!("an anonymous function of arity {}", self.arity),
        }
    }
}

fn single_atomic(sequence: &Sequence, what: &str) -> FnResult<AtomicValue> {
    match sequence.as_slice() {
        [Item::Atomic(value)] => Ok(value.clone()),
        _ => Err(FnError::new(
            FnErrorCode::Xpty0004,
            format!("{what} must be exactly one atomic value"),
        )),
    }
}

impl fmt::Debug for FunctionItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FunctionItem")
            .field("name", &self.name)
            .field("arity", &self.arity)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for FunctionItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

impl From<XdmMap> for FunctionItem {
    fn from(map: XdmMap) -> Self {
        Self::from_map(map)
    }
}

impl From<XdmArray> for FunctionItem {
    fn from(array: XdmArray) -> Self {
        Self::from_array(array)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_infoset::AtomicValue;

    #[test]
    fn arity_mismatch_is_a_type_error() {
        let identity = FunctionItem::anonymous(1, |_, args| Ok(args[0].clone()));
        let context = FnContext::new();
        let error = identity.call(&context, &[]).expect_err("wrong arity");
        assert!(error.is(FnErrorCode::Xpty0004));
    }

    #[test]
    fn a_map_is_a_function_from_key_to_value() -> FnResult<()> {
        let map = XdmMap::new().put(
            AtomicValue::string("k"),
            Sequence::from(AtomicValue::integer(7_i64)),
        );
        let function = FunctionItem::from_map(map);
        let context = FnContext::new();
        let hit = function.call(&context, &[Sequence::from(AtomicValue::string("k"))])?;
        assert_eq!(hit.first().map(ToString::to_string).as_deref(), Some("7"));
        let miss = function.call(&context, &[Sequence::from(AtomicValue::string("z"))])?;
        assert!(miss.is_empty());
        Ok(())
    }

    #[test]
    fn an_array_is_a_function_from_position_to_member() -> FnResult<()> {
        let array = XdmArray::from_iter([AtomicValue::string("a"), AtomicValue::string("b")]);
        let function = FunctionItem::from_array(array);
        let context = FnContext::new();
        let second = function.call(&context, &[Sequence::from(AtomicValue::integer(2_i64))])?;
        assert_eq!(
            second.first().map(ToString::to_string).as_deref(),
            Some("b")
        );
        let error = function
            .call(&context, &[Sequence::from(AtomicValue::integer(3_i64))])
            .expect_err("out of bounds");
        assert!(error.is(FnErrorCode::Foay0001));
        Ok(())
    }

    #[test]
    fn names_and_arities_are_reported() {
        let named = FunctionItem::new(
            ExpandedName::new(Some("http://www.w3.org/2005/xpath-functions"), "abs"),
            1,
            |_, args| Ok(args[0].clone()),
        );
        assert_eq!(named.arity(), 1);
        assert_eq!(named.name().map(ExpandedName::local_name), Some("abs"));
        assert!(
            FunctionItem::anonymous(0, |_, _| Ok(Sequence::empty()))
                .name()
                .is_none()
        );
    }
}
