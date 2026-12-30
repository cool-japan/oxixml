//! What refinement needs to know about a formatting object's surroundings.
//!
//! Refinement of one object reads its parent's computed values, a few values
//! further up the tree and, for `column-number`, its preceding siblings. A
//! [`StyleScope`] supplies exactly that, so an object can be refined while its
//! document is still being read, without an [`FoTree`](crate::tree::FoTree).

use crate::property::PropertyId;
use crate::property::value::Value;
use crate::tree::ResolvedProperties;

/// The surroundings of the formatting object being refined.
///
/// Only [`parent`](Self::parent) is mandatory. The other methods serve single
/// functions of the expression language, and their defaults make the function
/// fall back to what XSL 1.1 prescribes when there is nothing to refer to.
pub trait StyleScope {
    /// The computed values of the parent, or `None` for the root.
    fn parent(&self) -> Option<&ResolvedProperties>;

    /// The computed values of the nearest ancestor whose start tag specifies
    /// `property`, itself or through a component or a shorthand.
    ///
    /// `from-nearest-specified-value()` takes the value of `property` from it,
    /// and for a component such as `line-height.optimum` the font size as well,
    /// because the computed value of a `line-height` may be a number.
    fn specifying_ancestor(&self, _property: PropertyId) -> Option<&ResolvedProperties> {
        None
    }

    /// `from-nearest-specified-value()`: the value of `property` on that
    /// ancestor.
    ///
    /// A scope that implements only this and not
    /// [`specifying_ancestor`](Self::specifying_ancestor) leaves the font size of
    /// the ancestor unknown; that of the parent is used instead.
    fn nearest_specified(&self, property: PropertyId) -> Option<&Value> {
        self.specifying_ancestor(property)?.get(property)
    }

    /// `label-end()` and `body-start()`: the closest ancestor `fo:list-block`.
    fn list_block(&self) -> Option<&ResolvedProperties> {
        None
    }

    /// `from-page-master-region()`: the region the current flow is assigned to.
    fn region(&self) -> Option<&ResolvedProperties> {
        None
    }

    /// `from-table-column()`: the column governing the current cell.
    fn table_column(&self) -> Option<&ResolvedProperties> {
        None
    }

    /// `merge-property-values()`: the last sibling `fo:multi-property-set`
    /// that specifies `property`.
    fn merged(&self, _property: PropertyId) -> Option<&Value> {
        None
    }

    /// Evaluates a function that is not in the core function library, such as
    /// `linear-gradient(…)`, for the value of `property`.
    ///
    /// `arguments` is the text between the parentheses, which need not be an
    /// expression of XSL. `None` means that the function is unknown here too,
    /// and an error is a message for the author of the stylesheet.
    ///
    /// `system-font()` is passed on as well, with the name of the font and that
    /// of a property as its arguments, because refinement knows no fonts. A
    /// scope that does not know it leaves the property with its initial value,
    /// and [`FoError::SystemFontUnavailable`](crate::FoError::SystemFontUnavailable)
    /// tells the caller.
    fn function(
        &self,
        _name: &str,
        _arguments: &str,
        _property: PropertyId,
    ) -> Option<Result<Value, String>> {
        None
    }

    /// The `column-number` an `fo:table-cell` or `fo:table-column` has when
    /// none is specified (XSL 1.1 §5.4.2).
    fn implied_column_number(&self) -> i64 {
        1
    }
}
