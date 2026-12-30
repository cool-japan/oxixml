//! What the expressions of a pattern read: whether a step predicate depends on the position of
//! the node it is applied to, and whether an expression a pattern is matched by reads anything
//! besides the tree.
//!
//! A predicate of a pattern step is applied to every node the step's axis selects, in order, so
//! that `position()` and `last()` see the whole sequence and a numeric value can be compared with
//! the position ([XPath 3.1 §3.2.1](https://www.w3.org/TR/xpath-31/#id-filter-expression)). A
//! predicate that calls neither function in its own focus and whose value cannot be a number
//! keeps or drops a node whatever the other nodes are — `item[@k = 3]`, `item[@k]`,
//! `item[not(x)]` — so it can be applied to the node being matched alone. That is decided here,
//! from the predicate's syntax and conservatively: anything not shown to be independent of the
//! position is treated as depending on it. Two positional forms are told apart besides, because
//! the matcher can decide them by counting: a number written as a literal, `[1]`, and `[last()]`,
//! each of them also when it is compared with `position()`.
//!
//! An alternative matched as its equivalent expression selects the same nodes from a tree each
//! time it is matched against a node of the tree, unless the expression reads something else
//! that can change ([`Reads`]) — and then what it selects can be kept for the next match.

use oxixml_infoset::{AtomicData, ExpandedName};
use oxixml_xpath::ast::{BinaryOp, Expr, GeneralOp, KeySpecifier, ValueOp};
use oxixml_xpath::{CompiledXPath, FN_NAMESPACE};

/// How a predicate's outcome for a node depends on where the node stands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Reading {
    /// Not at all: the predicate keeps or drops the node whatever the other nodes are.
    Alone,
    /// The predicate is this number, written as a literal, or compares it with `position()`: it
    /// keeps the node at that position.
    Number(f64),
    /// The predicate is `last()`, or compares it with `position()`: it keeps the last node.
    Last,
    /// In some other way, or in a way this module cannot rule out.
    Positional,
}

/// How `predicate` depends on the position of the node it is applied to — `stylesheet_function`
/// telling which calls go to an `xsl:function`, whose body is evaluated with no focus at all.
pub(super) fn reading(
    predicate: &CompiledXPath,
    stylesheet_function: &dyn Fn(&ExpandedName, usize) -> bool,
) -> Reading {
    let expression = predicate.syntax_tree();
    if let Some(reading) = place(compared_with_position(expression).unwrap_or(expression)) {
        reading
    } else if !reads_position(expression, stylesheet_function) && !may_be_numeric(expression) {
        Reading::Alone
    } else {
        Reading::Positional
    }
}

/// The one position the number `expression` stands for: a literal, or `last()`.
fn place(expression: &Expr) -> Option<Reading> {
    match expression {
        Expr::Literal(value) if value.is_numeric() => {
            Some(value.as_f64().map_or(Reading::Positional, Reading::Number))
        }
        _ if is_call(expression, "last") => Some(Reading::Last),
        _ => None,
    }
}

/// `E` where `expression` is `position() = E` or `position() eq E`, in either order. The predicate
/// `[E]` means the same when `E` is a number: the value of a predicate that is one is compared
/// with the position ([XPath 3.1 §3.3.3](https://www.w3.org/TR/xpath-31/#id-predicate)).
fn compared_with_position(expression: &Expr) -> Option<&Expr> {
    let (Expr::General {
        op: GeneralOp::Equal,
        left,
        right,
    }
    | Expr::Value {
        op: ValueOp::Equal,
        left,
        right,
    }) = expression
    else {
        return None;
    };
    let other = if is_call(left, "position") {
        right
    } else if is_call(right, "position") {
        left
    } else {
        return None;
    };
    (place(other).is_some() && !is_rounded(other)).then_some(other.as_ref())
}

/// Whether `expression` is an `xs:decimal` between two integers whose nearest `xs:double` is one of
/// them. `position()` is compared with the decimal, which it never equals.
fn is_rounded(expression: &Expr) -> bool {
    let Expr::Literal(value) = expression else {
        return false;
    };
    let is_decimal = matches!(
        value.data(),
        AtomicData::Decimal(_) | AtomicData::BigDecimal { .. }
    );
    is_decimal
        && value.as_f64().is_some_and(|number| number.fract() == 0.0)
        && value.to_string().contains('.')
}

/// Whether `expression` calls the standard function `name` without arguments.
fn is_call(expression: &Expr, name: &str) -> bool {
    matches!(expression, Expr::FunctionCall { name: called, arguments }
        if arguments.is_empty()
            && called.namespace() == Some(FN_NAMESPACE)
            && called.local_name() == name)
}

/// The namespaces whose functions this processor provides, none of which reads the focus but
/// `fn:position`, `fn:last` and `fn:function-lookup` (which can return either).
const STANDARD_NAMESPACES: &[&str] = &[
    FN_NAMESPACE,
    "http://www.w3.org/2005/xpath-functions/math",
    "http://www.w3.org/2005/xpath-functions/map",
    "http://www.w3.org/2005/xpath-functions/array",
    "http://www.w3.org/2001/XMLSchema",
];

/// Whether a call to `name` with `arity` arguments, written in a predicate, may read the
/// position or the size of the predicate's focus: `position()`, `last()`, `function-lookup()`,
/// and a function the host supplies, which is handed the dynamic context it is called in.
fn call_reads_focus(
    name: &ExpandedName,
    arity: usize,
    stylesheet_function: &dyn Fn(&ExpandedName, usize) -> bool,
) -> bool {
    match name.namespace() {
        Some(FN_NAMESPACE) => matches!(name.local_name(), "position" | "last" | "function-lookup"),
        Some(namespace) if STANDARD_NAMESPACES.contains(&namespace) => false,
        _ => !stylesheet_function(name, arity),
    }
}

/// The functions of the standard function namespace whose value is never a number: booleans,
/// strings and nodes.
const NOT_NUMERIC: &[&str] = &[
    "boolean",
    "concat",
    "contains",
    "contains-token",
    "current",
    "deep-equal",
    "doc",
    "doc-available",
    "document",
    "element-available",
    "element-with-id",
    "empty",
    "ends-with",
    "exists",
    "false",
    "format-integer",
    "format-number",
    "function-available",
    "generate-id",
    "has-children",
    "id",
    "idref",
    "innermost",
    "key",
    "lang",
    "local-name",
    "lower-case",
    "matches",
    "name",
    "namespace-uri",
    "normalize-space",
    "not",
    "outermost",
    "replace",
    "root",
    "starts-with",
    "string",
    "string-join",
    "substring",
    "substring-after",
    "substring-before",
    "translate",
    "true",
    "type-available",
    "upper-case",
];

/// Whether `expression` calls `position()` or `last()` in the focus it is evaluated in — or
/// may, through a function it calls that is handed that focus, or a function item whose origin
/// cannot be seen.
///
/// The walk keeps its own stack: a path of many steps is a deep tree, and the native stack must
/// not grow with it.
fn reads_position(
    expression: &Expr,
    stylesheet_function: &dyn Fn(&ExpandedName, usize) -> bool,
) -> bool {
    // `(expression, whether it is evaluated in the predicate's own focus)`.
    let mut pending: Vec<(&Expr, bool)> = vec![(expression, true)];
    while let Some((expression, own)) = pending.pop() {
        let reads = match expression {
            Expr::FunctionCall { name, arguments } => {
                own && call_reads_focus(name, arguments.len(), stylesheet_function)
            }
            // A reference made here, or a partial application, carries this focus with it.
            Expr::NamedFunctionRef { name, arity } => {
                call_reads_focus(name, *arity, stylesheet_function)
            }
            Expr::PartialCall { name, arguments } => {
                call_reads_focus(name, arguments.len(), stylesheet_function)
            }
            // A function item called dynamically may have been made from this focus.
            Expr::DynamicCall { .. } => true,
            _ => false,
        };
        if reads {
            return true;
        }
        pending.extend(
            operands(expression)
                .into_iter()
                .map(|(operand, same_focus)| (operand, own && same_focus)),
        );
    }
    false
}

/// The functions of the standard function namespace that, called with this many arguments, read
/// the context item, position or size — other than those that only need a node of the tree and
/// so give the same from every node of it: `root()`, `id()`, `idref()`, `element-with-id()` and
/// `key()`.
const READING_CONTEXT: &[(&str, usize)] = &[
    ("accumulator-after", 1),
    ("accumulator-before", 1),
    ("base-uri", 0),
    ("copy-of", 0),
    ("data", 0),
    ("document-uri", 0),
    ("generate-id", 0),
    ("has-children", 0),
    ("lang", 1),
    ("last", 0),
    ("local-name", 0),
    ("name", 0),
    ("namespace-uri", 0),
    ("nilled", 0),
    ("node-name", 0),
    ("normalize-space", 0),
    ("number", 0),
    ("path", 0),
    ("position", 0),
    ("snapshot", 0),
    ("string", 0),
    ("string-length", 0),
];

/// Whether `expression` may give one value evaluated from one node of a tree and another from
/// another node of it: whether it reads the context item, position or size of the focus it is
/// evaluated in for anything but the tree they are in — `stylesheet_function` telling which calls
/// go to an `xsl:function`, whose body is evaluated with no focus at all.
///
/// `current()` does not count: within a pattern it is the node being matched, wherever the
/// pattern is evaluated from.
pub(super) fn reads_context(
    expression: &Expr,
    stylesheet_function: &dyn Fn(&ExpandedName, usize) -> bool,
) -> bool {
    let call = |name: &ExpandedName, arity: usize| match name.namespace() {
        Some(FN_NAMESPACE) => {
            name.local_name() == "function-lookup"
                || READING_CONTEXT.contains(&(name.local_name(), arity))
        }
        Some(namespace) if STANDARD_NAMESPACES.contains(&namespace) => false,
        _ => !stylesheet_function(name, arity),
    };
    // Only what is evaluated in the expression's own focus is looked at.
    let mut pending: Vec<&Expr> = vec![expression];
    while let Some(expression) = pending.pop() {
        let reads = match expression {
            Expr::ContextItem | Expr::Step(_) => true,
            // A lookup without a base, `?key`, looks into the context item.
            Expr::Lookup { base, .. } => base.is_none(),
            Expr::FunctionCall { name, arguments } => {
                // The root of the tree is the same from every node of it.
                if name.namespace() == Some(FN_NAMESPACE)
                    && name.local_name() == "root"
                    && matches!(arguments.first(), Some(Expr::ContextItem))
                {
                    continue;
                }
                call(name, arguments.len())
            }
            Expr::PartialCall { name, arguments } => call(name, arguments.len()),
            Expr::NamedFunctionRef { name, arity } => call(name, *arity),
            _ => false,
        };
        if reads {
            return true;
        }
        pending.extend(
            operands(expression)
                .into_iter()
                .filter_map(|(operand, own)| own.then_some(operand)),
        );
    }
    false
}

/// What an expression of a pattern reads besides the tree it is evaluated over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    /// Nothing that can change between two matches over the same tree within a transformation,
    /// so long as the global variables keep their values.
    TheTree,
    /// Variables as well, which are the global ones at the top level of the stylesheet but may
    /// be local ones where the pattern belongs to an instruction.
    Variables,
    /// Something that can change from one match to the next: `current()`, the node being
    /// matched; a function the host supplies, or one that `function-lookup()` or a dynamic call
    /// may reach, whose value this processor cannot vouch for.
    More,
}

/// What `expression` reads besides the tree — `stylesheet_function` telling which calls go to an
/// `xsl:function`, whose value depends on its arguments and the global variables alone.
pub(super) fn reads(
    expression: &Expr,
    stylesheet_function: &dyn Fn(&ExpandedName, usize) -> bool,
) -> Reads {
    let unsettled = |name: &ExpandedName, arity: usize| match name.namespace() {
        Some(FN_NAMESPACE) => matches!(name.local_name(), "current" | "function-lookup"),
        Some(namespace) if STANDARD_NAMESPACES.contains(&namespace) => false,
        _ => !stylesheet_function(name, arity),
    };
    let mut found = Reads::TheTree;
    let mut pending: Vec<&Expr> = vec![expression];
    while let Some(expression) = pending.pop() {
        let more = match expression {
            Expr::FunctionCall { name, arguments } => unsettled(name, arguments.len()),
            Expr::PartialCall { name, arguments } => unsettled(name, arguments.len()),
            Expr::NamedFunctionRef { name, arity } => unsettled(name, *arity),
            Expr::DynamicCall { .. } => true,
            Expr::VarRef(_) => {
                found = Reads::Variables;
                false
            }
            _ => false,
        };
        if more {
            return Reads::More;
        }
        pending.extend(operands(expression).into_iter().map(|(operand, _)| operand));
    }
    found
}

/// The functions `expression` calls or refers to by name, with the number of their arguments.
pub(crate) fn functions_named(expression: &Expr) -> Vec<(&ExpandedName, usize)> {
    let mut found = Vec::new();
    let mut pending: Vec<&Expr> = vec![expression];
    while let Some(expression) = pending.pop() {
        match expression {
            Expr::FunctionCall { name, arguments } => found.push((name, arguments.len())),
            Expr::PartialCall { name, arguments } => found.push((name, arguments.len())),
            Expr::NamedFunctionRef { name, arity } => found.push((name, *arity)),
            _ => {}
        }
        pending.extend(operands(expression).into_iter().map(|(operand, _)| operand));
    }
    found
}

/// The expressions `expression` holds directly, each with whether it is evaluated in the focus
/// `expression` is: the right-hand side of a path or a simple map, a filter's predicate and a
/// step's predicates have a focus of their own, and an inline function's body has none.
fn operands(expression: &Expr) -> Vec<(&Expr, bool)> {
    let mut out: Vec<(&Expr, bool)> = Vec::new();
    match expression {
        Expr::Path(left, right) | Expr::SimpleMap(left, right) | Expr::Filter(left, right) => {
            out.push((left, true));
            out.push((right, false));
        }
        Expr::Step(step) => out.extend(step.predicates.iter().map(|predicate| (predicate, false))),
        Expr::And(left, right)
        | Expr::Or(left, right)
        | Expr::Binary { left, right, .. }
        | Expr::General { left, right, .. }
        | Expr::Value { left, right, .. }
        | Expr::Node { left, right, .. } => {
            out.push((left, true));
            out.push((right, true));
        }
        Expr::Unary { operand, .. } => out.push((operand, true)),
        Expr::InstanceOf(inner, _)
        | Expr::TreatAs(inner, _)
        | Expr::Castable(inner, _)
        | Expr::Cast(inner, _)
        | Expr::CastableList(inner, _)
        | Expr::CastList(inner, _) => out.push((inner, true)),
        Expr::Sequence(items) | Expr::ArrayConstructor { members: items, .. } => {
            out.extend(items.iter().map(|item| (item, true)));
        }
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            out.push((condition, true));
            out.push((then_branch, true));
            out.push((else_branch, true));
        }
        // A `for`, `let` or quantified body is evaluated in the same focus.
        Expr::For { bindings, body } | Expr::Let { bindings, body } => {
            out.extend(bindings.iter().map(|binding| (&binding.value, true)));
            out.push((body, true));
        }
        Expr::Quantified {
            bindings,
            satisfies,
            ..
        } => {
            out.extend(bindings.iter().map(|binding| (&binding.value, true)));
            out.push((satisfies, true));
        }
        Expr::FunctionCall { arguments, .. } => {
            out.extend(arguments.iter().map(|argument| (argument, true)));
        }
        Expr::PartialCall { arguments, .. } => {
            out.extend(arguments.iter().flatten().map(|argument| (argument, true)));
        }
        Expr::DynamicCall { target, arguments } => {
            out.push((target, true));
            out.extend(arguments.iter().flatten().map(|argument| (argument, true)));
        }
        Expr::MapConstructor(entries) => {
            for (key, value) in entries {
                out.push((key, true));
                out.push((value, true));
            }
        }
        // A computed key, `?(…)`, is evaluated in the focus the lookup is.
        Expr::Lookup { base, key } => {
            if let Some(base) = base {
                out.push((base, true));
            }
            if let KeySpecifier::Computed(key) = key {
                out.push((key, true));
            }
        }
        Expr::InlineFunction(function) => out.push((&function.body, false)),
        Expr::Literal(_)
        | Expr::Deferred { .. }
        | Expr::VarRef(_)
        | Expr::ContextItem
        | Expr::Root
        | Expr::NamedFunctionRef { .. } => {}
    }
    out
}

/// Whether the value of `expression` may be a single number, which a predicate compares with the
/// position rather than taking its effective boolean value.
///
/// The context item is the node the predicate is applied to only in the predicate's own focus.
/// Anywhere else it is an item of another sequence: on the right of `!` that can be a number —
/// `2 ! .` is the number 2 — and on the right of `/` it is a node, which the walk does not tell
/// apart. The walk therefore keeps, with each expression, whether it is evaluated in the
/// predicate's own focus, as [`reads_position`] does, and outside it takes the context item for
/// a possible number.
fn may_be_numeric(expression: &Expr) -> bool {
    // `(expression, whether it is evaluated in the predicate's own focus)`.
    let mut pending: Vec<(&Expr, bool)> = vec![(expression, true)];
    while let Some((expression, own)) = pending.pop() {
        let numeric = match expression {
            // A truth value.
            Expr::And(..)
            | Expr::Or(..)
            | Expr::General { .. }
            | Expr::Value { .. }
            | Expr::Node { .. }
            | Expr::InstanceOf(..)
            | Expr::Castable(..)
            | Expr::CastableList(..)
            | Expr::Quantified { .. } => false,
            // Nodes: a step and the root.
            Expr::Step(_) | Expr::Root => false,
            // The node the predicate is applied to, in its own focus; anywhere else an item of
            // whatever sequence that focus is over.
            Expr::ContextItem => !own,
            // What a path or a simple map yields is what its right-hand side yields, in a focus
            // of its own.
            Expr::Path(_, last) | Expr::SimpleMap(_, last) => {
                pending.push((last, false));
                false
            }
            Expr::Filter(base, _) | Expr::TreatAs(base, _) => {
                pending.push((base, own));
                false
            }
            Expr::Literal(value) => value.is_numeric(),
            Expr::FunctionCall { name, .. } => {
                name.namespace() != Some(FN_NAMESPACE) || !NOT_NUMERIC.contains(&name.local_name())
            }
            Expr::Binary { op, .. } => !matches!(
                op,
                BinaryOp::Union | BinaryOp::Intersect | BinaryOp::Except | BinaryOp::Concat
            ),
            Expr::If {
                then_branch,
                else_branch,
                ..
            } => {
                pending.push((then_branch, own));
                pending.push((else_branch, own));
                false
            }
            // A `for` or `let` body is evaluated in the focus the expression is.
            Expr::For { body, .. } | Expr::Let { body, .. } => {
                pending.push((body, own));
                false
            }
            Expr::Sequence(items) => {
                pending.extend(items.iter().map(|item| (item, own)));
                false
            }
            // A function item or an array is no number; its effective boolean value is an error
            // whatever the position.
            Expr::InlineFunction(_)
            | Expr::NamedFunctionRef { .. }
            | Expr::PartialCall { .. }
            | Expr::ArrayConstructor { .. }
            | Expr::MapConstructor(_)
            | Expr::Deferred { .. } => false,
            // A variable, a dynamic call, a lookup, arithmetic and a cast can all be numbers.
            Expr::VarRef(_)
            | Expr::DynamicCall { .. }
            | Expr::Lookup { .. }
            | Expr::Unary { .. }
            | Expr::Cast(..)
            | Expr::CastList(..) => true,
        };
        if numeric {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxixml_xpath::{StaticContext, XPath, XPathError, XPathErrorCode, XPathVersion};
    use std::sync::Arc;

    /// `text` compiled with any variable, and a call to any function in `urn:host` or `urn:s`,
    /// accepted.
    fn compiled(text: &str) -> CompiledXPath {
        let context = StaticContext::new()
            .with_undeclared_variables()
            .with_unknown_function_fallback(Arc::new(|name: &ExpandedName, _arity: usize| {
                matches!(name.namespace(), Some("urn:host" | "urn:s"))
                    .then(|| XPathError::new(XPathErrorCode::Foer0000, "not supplied"))
            }));
        XPath::compile(text, XPathVersion::XPath31, context).expect("the expression compiles")
    }

    fn independent(text: &str) -> bool {
        reading(&compiled(text), &|_, _| false) == Reading::Alone
    }

    #[test]
    fn a_comparison_a_path_or_a_test_of_existence_is_independent_of_the_position() {
        for text in [
            "@k = 3",
            "@k",
            "not(x)",
            "x/y",
            ". instance of element()",
            "(@a, @b)",
            "x[position() = 1]",
            "x[last()]",
            "string(@k) = 'a'",
            "exists(x) and @k",
            "@k = (1, 2)",
        ] {
            assert!(independent(text), "{text}");
        }
    }

    #[test]
    fn a_number_or_a_call_of_position_or_last_may_depend_on_it() {
        for text in [
            "1",
            "last()",
            "position() > 1",
            "$n",
            "count(x)",
            "string-length(.)",
            "if (@k) then @k else 2",
            "@k + 0",
            "for $i in 1 to 2 return position()",
            "@k * 1",
            "function-lookup(xs:QName('fn:position'), 0)()",
            "@k cast as xs:integer",
            "(1, @k)",
            "map { 'a': 1 }?(position())",
            "Q{urn:host}f(.) = 1",
            "exists(last#0)",
        ] {
            assert!(!independent(text), "{text}");
        }
    }

    /// On the right of `!` the context item is an item of the left-hand operand, which can be a
    /// number, and the classification takes it for one on the right of `/` too, where it is a
    /// node; in the predicate's own focus it is the node the predicate is applied to.
    #[test]
    fn the_context_item_outside_the_predicates_own_focus_may_be_a_number() {
        for text in [
            "2 ! .",
            "1 ! .",
            "$two ! .",
            "xs:integer(@n) ! .",
            "(count(preceding-sibling::item) + 1) ! .",
            "2 ! (if (true()) then . else ())",
            "2 ! .[. = 2]",
            "(2 ! .)",
            "$two ! (for $i in 1 return .)",
            "2 ! (let $i := 1 return .)",
            "2 ! . ! .",
            "(@k, 2)[2] ! .",
            "data(@n) ! .",
            "(2, 3) ! (., .)",
            "x/.",
        ] {
            assert!(!independent(text), "{text}");
        }
        for text in [
            ".",
            ".[. = 2]",
            "(.)",
            "if (@k) then . else ()",
            "for $i in 1 return .",
            ". ! @k",
            "@k ! string(.)",
            "(@k ! .) = 3",
            "2 ! (some $x in . satisfies $x = 2)",
        ] {
            assert!(independent(text), "{text}");
        }
    }

    /// Which expressions may differ from one node of a tree to another.
    #[test]
    fn an_expression_that_needs_only_the_tree_does_not_read_the_context() {
        let reads = |text: &str| reads_context(compiled(text).syntax_tree(), &|_, _| false);
        for text in [
            "id('a')",
            "root(.)",
            "root()/a[. = 'x']/@b",
            "id($ids)[position() = 1]",
            "doc(concat('a', '.xml'))",
            "/a/b",
        ] {
            assert!(!reads(text), "{text}");
        }
        for text in [
            "id(string(@ref))",
            "id(string(.))",
            "id(string())",
            "id(concat('p', position()))",
            "id(Q{urn:host}f())",
            "id(('a', name()))",
            "id('a', .)",
            "id(string#0())",
            "root(a)",
        ] {
            assert!(reads(text), "{text}");
        }
    }

    #[test]
    fn a_number_and_last_are_told_apart() {
        let read = |text: &str| reading(&compiled(text), &|_, _| false);
        assert_eq!(read("2"), Reading::Number(2.0));
        assert_eq!(read("1.5"), Reading::Number(1.5));
        assert_eq!(read("last()"), Reading::Last);
        assert_eq!(read("last() - 1"), Reading::Positional);
        assert_eq!(read("-2"), Reading::Positional);
        assert_eq!(read("position() = 1"), Reading::Number(1.0));
        assert_eq!(read("(2) = position()"), Reading::Number(2.0));
        assert_eq!(read("position() eq 1.5"), Reading::Number(1.5));
        assert_eq!(read("position() = last()"), Reading::Last);
        assert_eq!(read("last() eq position()"), Reading::Last);
        assert_eq!(read("position() = 1.000"), Reading::Number(1.0));
        assert_eq!(
            read("position() = 1.00000000000000001e0"),
            Reading::Number(1.0)
        );
        for other in [
            "position() = '1'",
            "position() = 1.00000000000000001",
            "0.99999999999999999999999999999999999999999 eq position()",
            "position() != 1",
            "position() is 1",
            "position() = (1, 2)",
            "position() = @n",
            "position() = position()",
            "last() = 1",
        ] {
            assert_eq!(read(other), Reading::Positional, "{other}");
        }
    }

    #[test]
    fn a_stylesheet_function_has_no_focus_to_read() {
        let compiled = compiled("Q{urn:s}f(.) = 1");
        let declared = |name: &ExpandedName, arity: usize| {
            name.namespace() == Some("urn:s") && name.local_name() == "f" && arity == 1
        };
        assert_eq!(reading(&compiled, &declared), Reading::Alone);
        assert_eq!(reading(&compiled, &|_, _| false), Reading::Positional);
    }
}
