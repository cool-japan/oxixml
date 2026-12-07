//! What the matchers of [`super`] read off a pattern: its syntax tree, walked without recursing,
//! and its text, split where the tree says the pieces are.
//!
//! Every split here only proposes pieces. The caller reads the subtree of each piece off the
//! whole pattern's tree, compiles each piece as the rewriting changes it, and keeps the split only
//! if each compiles to its subtree so changed, so a split that misreads the text can cost a faster
//! matcher, never change what a pattern matches. The one exception is a pair of trees nested
//! deeper than [`MAX_DEPTH`], which are not compared: such a piece is taken to be the subtree the
//! scanner found it to be.
//!
//! "Comments are permitted between tokens"
//! ([XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax)), so every reading of the
//! text here takes a comment, `(: … :)`, for white space, whatever it contains.

use std::collections::{BTreeSet, HashMap, HashSet};

use oxixml_fn::FN_NAMESPACE;
use oxixml_infoset::{Axis, ExpandedName};
use oxixml_xpath::ast::{AxisStep, BinaryOp, Expr, KeySpecifier, NodeTest};
use oxixml_xpath::{ItemType, KindTest, NameTest, SequenceType, XPathVersion, XSD_NAMESPACE};

/// The deepest syntax tree the matchers compare with another, or take apart.
///
/// Comparing two trees follows their nesting, as the comparison the syntax tree derives does,
/// and so does taking a path apart into steps. The parser builds a long path or operator chain
/// without recursing, so a pattern can nest far deeper than either should follow on the native
/// stack: two trees are compared only when neither is deeper than this ([`same_tree`]), and a
/// part deeper than this is not taken apart. Every other question asked of a tree here is
/// answered by walking an explicit stack, whatever its depth, and no tree of a pattern is ever
/// copied — what is kept of one is shared — so nothing this crate itself does with a `context`
/// follows a tree's nesting further than this. The XPath parser and evaluator it calls are another
/// matter (see the crate documentation).
pub(super) const MAX_DEPTH: usize = 256;

/// Whether the tree is no deeper than [`MAX_DEPTH`], and so may be compared with another.
pub(super) fn within_depth(tree: &Expr) -> bool {
    let mut pending: Vec<(&Expr, usize)> = vec![(tree, 1)];
    while let Some((next, depth)) = pending.pop() {
        if depth > MAX_DEPTH {
            return false;
        }
        for_each_child(next, |child| pending.push((child, depth + 1)));
    }
    true
}

/// Whether two trees are the same, as far as a split of a pattern's text needs to know: equal
/// when neither is deeper than [`MAX_DEPTH`], and taken to be the same when both are — the
/// texts they were compiled from were found by splitting the same pattern, and they are too deep
/// to compare without following their nesting on the native stack. A tree too deep on one side
/// only is not the same as the other.
pub(super) fn same_tree(left: &Expr, right: &Expr) -> bool {
    match (within_depth(left), within_depth(right)) {
        (true, true) => left == right,
        (false, false) => true,
        _ => false,
    }
}

/// Whether `test` holds for `expression` or for any expression nested in it, however deep.
fn anywhere<'e>(expression: &'e Expr, mut test: impl FnMut(&'e Expr) -> bool) -> bool {
    let mut pending = vec![expression];
    while let Some(next) = pending.pop() {
        if test(next) {
            return true;
        }
        for_each_child(next, |child| pending.push(child));
    }
    false
}

/// The variables the tree refers to without binding them itself — the references that need a
/// variable from outside it — each once, in the order the tree first names them. A name the tree
/// binds, as `some $x in @k satisfies $x = 'a'` binds `$x`, is free only where it is referred to
/// outside that binding: in the expression that gives its value, or before it.
pub(super) fn free_variables(tree: &Expr) -> Vec<&ExpandedName> {
    enum Task<'e> {
        Visit(&'e Expr),
        Bind(&'e ExpandedName),
        Unbind(&'e ExpandedName),
    }
    let mut bound: HashMap<&ExpandedName, usize> = HashMap::new();
    let mut seen: HashSet<&ExpandedName> = HashSet::new();
    let mut free = Vec::new();
    let mut pending = vec![Task::Visit(tree)];
    while let Some(task) = pending.pop() {
        let expression = match task {
            Task::Bind(name) => {
                *bound.entry(name).or_insert(0) += 1;
                continue;
            }
            Task::Unbind(name) => {
                if let Some(count) = bound.get_mut(name) {
                    *count = count.saturating_sub(1);
                }
                continue;
            }
            Task::Visit(expression) => expression,
        };
        match expression {
            Expr::VarRef(name) => {
                if bound.get(name).copied().unwrap_or(0) == 0 && seen.insert(name) {
                    free.push(name);
                }
            }
            Expr::For { bindings, body } | Expr::Let { bindings, body } => {
                push_scope(&mut pending, bindings, body);
            }
            Expr::Quantified {
                bindings,
                satisfies,
                ..
            } => push_scope(&mut pending, bindings, satisfies),
            Expr::InlineFunction(function) => {
                for (name, _) in &function.parameters {
                    pending.push(Task::Unbind(name));
                }
                pending.push(Task::Visit(&function.body));
                for (name, _) in &function.parameters {
                    pending.push(Task::Bind(name));
                }
            }
            other => for_each_child(other, |child| pending.push(Task::Visit(child))),
        }
    }
    return free;

    /// Pushes the tasks that visit `bindings` and `body` in scope order: each binding's value —
    /// which sees the bindings before it — then its name bound, and the body, which sees them
    /// all, after which the names are unbound again.
    fn push_scope<'e>(
        pending: &mut Vec<Task<'e>>,
        bindings: &'e [oxixml_xpath::ast::VarBinding],
        body: &'e Expr,
    ) {
        for binding in bindings {
            pending.push(Task::Unbind(&binding.name));
        }
        pending.push(Task::Visit(body));
        for binding in bindings.iter().rev() {
            pending.push(Task::Bind(&binding.name));
            pending.push(Task::Visit(&binding.value));
        }
    }
}

/// Adds to `into` the namespace of every name the tree holds that a prefix may have written: the
/// names its node tests, kind tests and types test for, the names of the functions it calls or
/// refers to and of the variables it refers to or binds — and the XML Schema namespace for every
/// atomic type it names, which the tree holds as the type rather than by its name.
///
/// A name in the tree carries the namespace its prefix was bound to, not the prefix, so these are
/// the namespaces whose prefixes the text of the same expression needs bound, as they were bound
/// when it was compiled, to compile to the same tree.
pub(super) fn namespaces_in(tree: &Expr, into: &mut BTreeSet<String>) {
    let mut pending = vec![tree];
    while let Some(expression) = pending.pop() {
        match expression {
            Expr::Step(step) => node_test_namespaces(&step.node_test, into),
            Expr::VarRef(name)
            | Expr::FunctionCall { name, .. }
            | Expr::PartialCall { name, .. }
            | Expr::NamedFunctionRef { name, .. } => add_namespace(name, into),
            Expr::For { bindings, .. }
            | Expr::Let { bindings, .. }
            | Expr::Quantified { bindings, .. } => {
                for binding in bindings {
                    add_namespace(&binding.name, into);
                }
            }
            Expr::InlineFunction(function) => {
                for (name, declared) in &function.parameters {
                    add_namespace(name, into);
                    if let Some(declared) = declared {
                        sequence_type_namespaces(declared, into);
                    }
                }
                if let Some(result) = &function.result {
                    sequence_type_namespaces(result, into);
                }
            }
            Expr::InstanceOf(_, declared) | Expr::TreatAs(_, declared) => {
                sequence_type_namespaces(declared, into);
            }
            Expr::Cast(..) | Expr::Castable(..) | Expr::CastList(..) | Expr::CastableList(..) => {
                add_uri(XSD_NAMESPACE, into);
            }
            _ => {}
        }
        for_each_child(expression, |child| pending.push(child));
    }
}

/// [`namespaces_in`] for an axis step held on its own: its node test and its predicates.
pub(super) fn namespaces_in_step(step: &AxisStep, into: &mut BTreeSet<String>) {
    node_test_namespaces(&step.node_test, into);
    for predicate in &step.predicates {
        namespaces_in(predicate, into);
    }
}

fn add_uri(uri: &str, into: &mut BTreeSet<String>) {
    if !into.contains(uri) {
        into.insert(uri.to_owned());
    }
}

fn add_namespace(name: &ExpandedName, into: &mut BTreeSet<String>) {
    if let Some(uri) = name.namespace() {
        add_uri(uri, into);
    }
}

fn node_test_namespaces(test: &NodeTest, into: &mut BTreeSet<String>) {
    match test {
        NodeTest::Name(NameTest::Name(name)) => add_namespace(name, into),
        // The empty namespace of `e:*` with `e` bound to no namespace — or of `Q{}*`.
        NodeTest::Name(NameTest::InNamespace(uri)) => add_uri(uri, into),
        NodeTest::Name(_) => {}
        NodeTest::Kind(test) => kind_test_namespaces(test, into),
    }
}

fn kind_test_namespaces(test: &KindTest, into: &mut BTreeSet<String>) {
    let mut test = test;
    loop {
        match test {
            KindTest::Element {
                name, type_name, ..
            }
            | KindTest::Attribute {
                name, type_name, ..
            } => {
                for name in name.iter().chain(type_name.iter()) {
                    add_namespace(name, into);
                }
                return;
            }
            KindTest::SchemaElement(name) | KindTest::SchemaAttribute(name) => {
                add_namespace(name, into);
                return;
            }
            KindTest::Document(Some(inner)) => test = inner,
            _ => return,
        }
    }
}

fn sequence_type_namespaces(declared: &SequenceType, into: &mut BTreeSet<String>) {
    let mut pending: Vec<&SequenceType> = vec![declared];
    while let Some(next) = pending.pop() {
        let SequenceType::Items { item_type, .. } = next else {
            continue;
        };
        match item_type {
            ItemType::Atomic(_) | ItemType::Numeric => add_uri(XSD_NAMESPACE, into),
            ItemType::Kind(test) => kind_test_namespaces(test, into),
            ItemType::TypedFunction { parameters, result } => {
                pending.extend(parameters);
                pending.push(result);
            }
            ItemType::TypedMap { value, .. } => {
                add_uri(XSD_NAMESPACE, into);
                pending.push(value);
            }
            ItemType::TypedArray(member) => pending.push(member),
            ItemType::Item | ItemType::AnyFunction | ItemType::AnyMap | ItemType::AnyArray => {}
        }
    }
}

/// Whether the tree calls `current()` by name, anywhere — the one way it can name the node being
/// matched, since a call through a function item raises `XTDE1360` whichever node that is (see
/// [`crate::current`]).
pub(super) fn calls_current(tree: &Expr) -> bool {
    anywhere(tree, |expression| {
        matches!(
            expression,
            Expr::FunctionCall { name, arguments }
                if arguments.is_empty()
                    && name.namespace() == Some(FN_NAMESPACE)
                    && name.local_name() == "current"
        )
    })
}

/// Whether `text`, whose syntax tree is `tree`, is `.` followed by zero or more predicates: an
/// XSLT 3.0 predicate pattern, `PredicatePattern ::= "." PredicateList`. The `.` must be the
/// first token of the text, comments aside: `(.)[@k]`, whose tree is the same, is not one.
pub(super) fn is_predicate_pattern(text: &str, tree: &Expr) -> bool {
    let mut base = tree;
    while let Expr::Filter(filtered, _) = base {
        base = filtered;
    }
    matches!(base, Expr::ContextItem) && leads_with_context_item(text)
}

/// Whether the first token of `text`, white space and comments aside, is the context item `.` —
/// not `..`, a number such as `.5`, nor a `.` inside parentheses.
pub(super) fn leads_with_context_item(text: &str) -> bool {
    let Some(offset) = first_token(text) else {
        return false;
    };
    let mut characters = text[offset..].chars();
    characters.next() == Some('.')
        && !characters
            .next()
            .is_some_and(|next| next == '.' || next.is_ascii_digit())
}

/// The first character of `text` that is not white space or part of a comment: what 0.1.2 read
/// the start of an alternative from (see [`super::rewrite`]).
pub(super) fn first_character(text: &str) -> Option<char> {
    first_token(text).and_then(|offset| text[offset..].chars().next())
}

/// Whether the value of the tree may hold a node, judged by its outermost operator. It cannot for
/// a comparison, `and`, `or`, arithmetic, a sign, `||`, `to`, `instance of`, `castable as`,
/// `cast as`, a quantified expression or a literal, whose value is a boolean, a number, a string
/// or another atomic value whatever their operands, nor for a function item, a map or an array
/// made by a constructor, none of which is a node.
pub(super) fn can_select_nodes(tree: &Expr) -> bool {
    !matches!(
        tree,
        Expr::And(..)
            | Expr::Or(..)
            | Expr::General { .. }
            | Expr::Value { .. }
            | Expr::Node { .. }
            | Expr::Binary {
                op: BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::Divide
                    | BinaryOp::IntegerDivide
                    | BinaryOp::Modulus
                    | BinaryOp::Range
                    | BinaryOp::Concat,
                ..
            }
            | Expr::Unary { .. }
            | Expr::InstanceOf(..)
            | Expr::Castable(..)
            | Expr::CastableList(..)
            | Expr::Cast(..)
            | Expr::CastList(..)
            | Expr::Quantified { .. }
            | Expr::Literal(_)
            | Expr::InlineFunction(_)
            | Expr::NamedFunctionRef { .. }
            | Expr::PartialCall { .. }
            | Expr::MapConstructor(_)
            | Expr::ArrayConstructor { .. }
    )
}

/// A step every node the tree selects passes: the last step of a path, or the step that is the
/// whole expression — looking through `intersect` and `except`, which select only nodes their
/// left operand does, so that the last step of `//(item except item[@k])` is `item`.
pub(super) fn last_step(tree: &Expr) -> Option<&AxisStep> {
    let mut selecting = tree;
    loop {
        if let Expr::Path(_, last) = selecting {
            selecting = last;
        }
        match selecting {
            Expr::Step(step) => return Some(step),
            Expr::Binary {
                op: BinaryOp::Intersect | BinaryOp::Except,
                left,
                ..
            } => selecting = left,
            _ => return None,
        }
    }
}

/// Whether `//` written in front of `text`, whose syntax tree is `tree`, applies to the whole of
/// it, as in `//(text)`: whether the text is a path, a step or a filter expression — the forms
/// that bind as tightly as `/` — or is parenthesized. In front of any other expression `//`
/// would apply to its first operand alone: `//a ! b` is `(//a) ! b`, and `//a => head()`, whose
/// tree is the call `head(a)`, is `head(//a)`.
pub(super) fn is_relative_path_text(text: &str, tree: &Expr) -> bool {
    matches!(tree, Expr::Path(..) | Expr::Step(..) | Expr::Filter(..)) || is_parenthesized(text)
}

/// Whether the tree's outermost operator is `union`, `intersect` or `except`.
pub(super) fn is_set_operation(tree: &Expr) -> bool {
    matches!(
        tree,
        Expr::Binary {
            op: BinaryOp::Union | BinaryOp::Intersect | BinaryOp::Except,
            ..
        }
    )
}

/// What a path starts with: the tree itself or, for a path or a filter expression, what its first
/// step is applied to or what it filters, followed as far as it goes. Parentheses leave no trace
/// in the tree, so `(//a)[1]/b` starts with the root.
pub(super) fn path_start(tree: &Expr) -> &Expr {
    let mut start = tree;
    while let Expr::Path(first, _) | Expr::Filter(first, _) = start {
        start = first;
    }
    start
}

/// What the value of the tree depends on the focus through: for a path, a filter expression or a
/// simple map (`!`), what the rest is applied to, and for `treat as`, `instance of`, `castable as`,
/// `cast as` and a sign, their operand — followed as far as it goes. For a pattern, which has
/// none of the last five, it is its [`path_start`]; `//a ! .` has the root as its head.
fn head(tree: &Expr) -> &Expr {
    head_of(tree).0
}

/// The [`head`] of the tree, and whether it was reached through a path or a filter expression:
/// whether it starts one.
fn head_of(tree: &Expr) -> (&Expr, bool) {
    let mut head = tree;
    let mut starts_a_path = false;
    loop {
        head = match head {
            Expr::Path(first, _) | Expr::Filter(first, _) => {
                starts_a_path = true;
                first
            }
            Expr::SimpleMap(first, _) => first,
            Expr::TreatAs(operand, _)
            | Expr::InstanceOf(operand, _)
            | Expr::Castable(operand, _)
            | Expr::Cast(operand, _)
            | Expr::CastableList(operand, _)
            | Expr::CastList(operand, _)
            | Expr::Unary { operand, .. } => operand,
            _ => return (head, starts_a_path),
        };
    }
}

/// Whether `text`, an alternative or an operand of a pattern whose syntax tree is `tree`, is
/// *rooted*: whether it is evaluated as written, once, from the root of the tree being matched,
/// rather than from every node of it as `root(.)//(EE)` evaluates a relative path.
///
/// It is when its [`head`] is the root, a variable reference, `.`, or a call to a function that
/// may start a rooted path ([`is_admitted_head`]); or a set operation — parenthesized, since it
/// starts a path — or a sequence whose operands all are rooted. So is a call to any other function
/// that does not start a path, statically or through a rooted function item, with at least one
/// argument that is rooted and the others rooted or literals, such as `head(//a)`, which is how
/// `//a => head()` reads; a path such a call starts, as in `exactly-one(//a)/b`, is matched as
/// any path that no pattern grammar starts with a call is, from every node. Every one of those
/// but `.` selects the same nodes from whichever node of a tree it is evaluated, a function that
/// reads the focus beside its arguments aside.
///
/// `.` is the root itself only where a `context` has always read it so: as the first token of
/// the text, comments aside ([`leads_with_context_item`]), so that `.`, `./b` and `. | item` start
/// from the root — and so does `./b => head()`, whose tree, `head(./b)`, has that `.` inside the
/// call ([`leading_context_item`]). Any other `.` is the node the expression is evaluated for, as
/// in `(.)/b` or `(. | /a)`, or as the argument of a call written as one; the tree, in which
/// parentheses leave no trace, cannot tell `./b` from `(.)/b`, which is why the text is read.
pub(super) fn is_rooted(text: &str, tree: &Expr, version: XPathVersion) -> bool {
    rooted(tree, version, leading_dot(text, tree))
}

/// The `.` that `text`, whose syntax tree is `tree`, starts with, as its first token: the root,
/// wherever the tree puts it (see [`leading_context_item`]). `None` when the text does not start
/// with one.
pub(super) fn leading_dot<'e>(text: &str, tree: &'e Expr) -> Option<&'e Expr> {
    if leads_with_context_item(text) {
        leading_context_item(tree)
    } else {
        None
    }
}

/// The context item expression the text of the tree starts with, when it starts with `.`: found
/// by following, from the top of the tree, the expression each one's text starts with — the left
/// operand of an operator, what a path, a filter, a simple map or a lookup is applied to, the
/// operand of `treat as`, `instance of` and the casts, the first item of a sequence, and the
/// first argument of a call, which only an arrow (`. => f()`) writes before the call — or what a
/// dynamic call is applied to, then its first argument, for `.(1)` and `. => $f()`.
pub(super) fn leading_context_item(tree: &Expr) -> Option<&Expr> {
    let mut pending = vec![tree];
    while let Some(expression) = pending.pop() {
        match expression {
            Expr::ContextItem => return Some(expression),
            Expr::Path(first, _)
            | Expr::Filter(first, _)
            | Expr::SimpleMap(first, _)
            | Expr::And(first, _)
            | Expr::Or(first, _)
            | Expr::Binary { left: first, .. }
            | Expr::General { left: first, .. }
            | Expr::Value { left: first, .. }
            | Expr::Node { left: first, .. }
            | Expr::TreatAs(first, _)
            | Expr::InstanceOf(first, _)
            | Expr::Castable(first, _)
            | Expr::Cast(first, _)
            | Expr::CastableList(first, _)
            | Expr::CastList(first, _)
            | Expr::Lookup {
                base: Some(first), ..
            } => pending.push(first),
            Expr::Sequence(items)
            | Expr::FunctionCall {
                arguments: items, ..
            } => pending.extend(items.first()),
            Expr::PartialCall { arguments, .. } => {
                pending.extend(arguments.first().and_then(Option::as_ref));
            }
            Expr::DynamicCall { target, arguments } => {
                pending.extend(arguments.first().and_then(Option::as_ref));
                pending.push(target);
            }
            _ => {}
        }
    }
    None
}

/// Whether `tree` is rooted, `leading` being the `.` that counts as the root, if any.
fn rooted(tree: &Expr, version: XPathVersion, leading: Option<&Expr>) -> bool {
    let mut pending = vec![tree];
    while let Some(expression) = pending.pop() {
        let (head, starts_a_path) = head_of(expression);
        match head {
            Expr::Root | Expr::VarRef(_) => {}
            Expr::ContextItem if leading.is_some_and(|dot| std::ptr::eq(dot, head)) => {}
            Expr::FunctionCall { name, arguments }
                if is_admitted_head(name, arguments, version) => {}
            Expr::FunctionCall { .. } | Expr::DynamicCall { .. } if starts_a_path => return false,
            Expr::Binary {
                op: BinaryOp::Union | BinaryOp::Intersect | BinaryOp::Except,
                left,
                right,
            } => {
                pending.push(left);
                pending.push(right);
            }
            Expr::Sequence(items) if !items.is_empty() => pending.extend(items),
            // Without an argument that is computed, a call may read the focus instead, as
            // `position()` and `lang('en')` do.
            Expr::FunctionCall { arguments, .. }
                if arguments.iter().any(|argument| !is_constant(argument)) =>
            {
                pending.extend(arguments.iter().filter(|argument| !is_constant(argument)));
            }
            // A placeholder makes the call a partial application, whose value is a function.
            Expr::DynamicCall { target, arguments } if arguments.iter().all(Option::is_some) => {
                pending.push(target);
                pending.extend(
                    arguments
                        .iter()
                        .flatten()
                        .filter(|argument| !is_constant(argument)),
                );
            }
            _ => return false,
        }
    }
    true
}

/// Whether `argument` has the same value wherever it is evaluated whatever it depends on: a
/// literal, or an inline function, which has no focus of its own.
fn is_constant(argument: &Expr) -> bool {
    matches!(argument, Expr::Literal(_) | Expr::InlineFunction(_))
}

/// Whether a call to `name` with `arguments` may start a rooted path in a pattern under the XSLT
/// version that goes with the XPath version `version`, as an expression whose value is the same
/// from every node of a tree.
///
/// XSLT 1.0 and 2.0 admit `id()` and `key()` there (their `IdKeyPattern`); [XSLT 3.0
/// §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) admits a `FunctionCallP` to `doc`,
/// `id`, `element-with-id`, `key` or `root` in the standard function namespace — `root` only with
/// no argument — whose every argument is a variable reference or a literal
/// (`ArgumentP ::= VarRefXP30 | LiteralXP30`). The arguments are held to that in every version,
/// since an argument that depends on the focus would make the call's value depend on where it is
/// evaluated.
fn is_admitted_head(name: &ExpandedName, arguments: &[Expr], version: XPathVersion) -> bool {
    if name.namespace() != Some(FN_NAMESPACE) {
        return false;
    }
    let admitted = match name.local_name() {
        "id" | "key" => true,
        "doc" | "element-with-id" => version >= XPathVersion::XPath30,
        "root" => version >= XPathVersion::XPath30 && arguments.is_empty(),
        _ => false,
    };
    admitted
        && arguments
            .iter()
            .all(|argument| matches!(argument, Expr::Literal(_) | Expr::VarRef(_)))
}

/// Whether evaluating the tree evaluates a leading `/` at its top level: whether its [`head`] —
/// or, for an operator, that of one of the operands it always evaluates, for a sequence that of
/// one of its items, and for a call that of one of its arguments — is the root. On a tree whose
/// root is not a document node such a `/` raises `XPDY0050`. Neither a step after the first nor a
/// predicate counts, nor a branch of `if`, the right operand of `and` and `or`, or the return
/// clause of `for`, `let`, `some` and `every`: whether they are evaluated depends on the data.
pub(super) fn starts_from_root(tree: &Expr) -> bool {
    let mut pending = vec![tree];
    while let Some(expression) = pending.pop() {
        match head(expression) {
            Expr::Root => return true,
            Expr::Binary { left, right, .. }
            | Expr::General { left, right, .. }
            | Expr::Value { left, right, .. }
            | Expr::Node { left, right, .. } => {
                pending.push(left);
                pending.push(right);
            }
            Expr::And(left, _) | Expr::Or(left, _) => pending.push(left),
            Expr::If { condition, .. } => pending.push(condition),
            Expr::For { bindings, .. } | Expr::Let { bindings, .. } => {
                pending.extend(bindings.iter().map(|binding| &binding.value));
            }
            Expr::Quantified { bindings, .. } => {
                pending.extend(bindings.iter().map(|binding| &binding.value));
            }
            Expr::Sequence(items) => pending.extend(items),
            Expr::FunctionCall { arguments, .. } => pending.extend(arguments),
            Expr::DynamicCall { target, arguments } => {
                pending.push(target);
                pending.extend(arguments.iter().flatten());
            }
            _ => {}
        }
    }
    false
}

/// The byte offset of the first `||` in `text` outside every bracket, parenthesis, brace,
/// string literal and comment: the string concatenation operator of XPath 3.0, or, to the
/// grammar of XPath 1.0 and 2.0, two `|` with nothing between them. `None` when there is none, or
/// when `text` does not [`scan`].
pub(super) fn top_level_concatenation(text: &str) -> Option<usize> {
    let mut previous_bar: Option<usize> = None;
    let mut found = None;
    scan(text, |offset, piece, depth| {
        if found.is_some() {
            return;
        }
        if depth == 0 && piece == Piece::Char('|') {
            if previous_bar.is_some_and(|previous| previous + 1 == offset) {
                found = previous_bar;
            }
            previous_bar = Some(offset);
        } else {
            previous_bar = None;
        }
    })?;
    found
}

/// Whether the tree starts with a step that goes strictly down from the node it is applied to —
/// along the `child`, `descendant`, `attribute` or `namespace` axis — so that the tree selects
/// nothing from a node that has no node on that axis, whatever follows the step.
pub(super) fn starts_downward(tree: &Expr) -> bool {
    matches!(
        path_start(tree),
        Expr::Step(step)
            if matches!(
                step.axis,
                Axis::Child | Axis::Descendant | Axis::Attribute | Axis::Namespace
            )
    )
}

/// The byte offset in `text`, whose syntax tree is `tree`, of the keyword `document-node` when
/// the first step — that of the tree's [`head`] — is a `document-node()` test with no axis
/// written before it, the step XSLT 2.0 and 3.0 §5.5.3 take "as self rather than child". `None`
/// otherwise, and when the test is in parentheses.
pub(super) fn leading_document_node_test(text: &str, tree: &Expr) -> Option<usize> {
    let Expr::Step(step) = head(tree) else {
        return None;
    };
    if step.axis != Axis::Child || !matches!(step.node_test, NodeTest::Kind(KindTest::Document(_)))
    {
        return None;
    }
    let offset = first_token(text)?;
    let rest = text[offset..].strip_prefix("document-node")?;
    (!rest.starts_with(is_name_character)).then_some(offset)
}

/// Whether `step` is `descendant-or-self::node()` without predicates: what `//` stands for.
pub(super) fn is_descendant_or_self_node(step: &AxisStep) -> bool {
    step.axis == Axis::DescendantOrSelf
        && step.node_test == NodeTest::Kind(KindTest::AnyKind)
        && step.predicates.is_empty()
}

/// A path's steps in order, with what the first of them is applied to: [`Expr::Root`] for an
/// absolute path, or the expression a rooted path starts with, such as a variable reference.
///
/// `None` when something other than an axis step follows a `/`, or when the path starts with a
/// step — which a pattern rewritten by [`crate::compile::context_selecting_expression`] never
/// does.
pub(super) fn flatten_path(tree: &Expr) -> Option<(&Expr, Vec<&AxisStep>)> {
    let mut steps = Vec::new();
    let mut remaining = tree;
    loop {
        match remaining {
            Expr::Path(prefix, last) => {
                let Expr::Step(step) = last.as_ref() else {
                    return None;
                };
                steps.push(step.as_ref());
                remaining = prefix;
            }
            Expr::Step(_) => return None,
            origin => {
                steps.reverse();
                return Some((origin, steps));
            }
        }
    }
}

/// Whether a predicate's truth for a node is independent of the node's context position and size.
///
/// It must not evaluate to a number — XPath reads a numeric predicate as a position — so its
/// outermost operator must be one that cannot: a comparison, `and`, `or`, a quantified
/// expression, `instance of`, `castable as`, a path ending in a step, a node-set operator or a
/// call to a function returning `xs:boolean`. And it must not call `position()` or `last()`,
/// anywhere, nor `function-lookup()`, which could return either.
pub(super) fn is_position_independent(predicate: &Expr) -> bool {
    never_numeric(predicate) && !anywhere(predicate, reads_position)
}

fn never_numeric(predicate: &Expr) -> bool {
    match predicate {
        Expr::General { .. }
        | Expr::Value { .. }
        | Expr::Node { .. }
        | Expr::And(_, _)
        | Expr::Or(_, _)
        | Expr::Quantified { .. }
        | Expr::InstanceOf(_, _)
        | Expr::Castable(_, _)
        | Expr::CastableList(_, _)
        | Expr::Root
        | Expr::Step(_) => true,
        Expr::Path(_, last) => matches!(last.as_ref(), Expr::Step(_)),
        Expr::Binary { op, .. } => {
            matches!(op, BinaryOp::Union | BinaryOp::Intersect | BinaryOp::Except)
        }
        Expr::FunctionCall { name, arguments } => {
            name.namespace() == Some(FN_NAMESPACE)
                && matches!(
                    (name.local_name(), arguments.len()),
                    ("not" | "boolean" | "exists" | "empty", 1)
                        | ("true" | "false", 0)
                        | ("contains" | "starts-with" | "ends-with" | "matches", 2 | 3)
                        | ("lang", 1 | 2)
                        | ("deep-equal", 2 | 3)
                        | ("has-children", 0 | 1)
                )
        }
        _ => false,
    }
}

/// Whether `expression` names `fn:position`, `fn:last` or `fn:function-lookup` — in a call, a
/// partial application or a named function reference.
fn reads_position(expression: &Expr) -> bool {
    let name = match expression {
        Expr::FunctionCall { name, .. }
        | Expr::PartialCall { name, .. }
        | Expr::NamedFunctionRef { name, .. } => name,
        _ => return false,
    };
    name.namespace() == Some(FN_NAMESPACE)
        && matches!(name.local_name(), "position" | "last" | "function-lookup")
}

/// Calls `visit` with every expression directly nested in `expression`.
fn for_each_child<'e>(expression: &'e Expr, mut visit: impl FnMut(&'e Expr)) {
    match expression {
        Expr::Path(left, right)
        | Expr::SimpleMap(left, right)
        | Expr::Filter(left, right)
        | Expr::And(left, right)
        | Expr::Or(left, right)
        | Expr::Binary { left, right, .. }
        | Expr::General { left, right, .. }
        | Expr::Value { left, right, .. }
        | Expr::Node { left, right, .. } => {
            visit(left);
            visit(right);
        }
        Expr::Unary { operand, .. } => visit(operand),
        Expr::InstanceOf(inner, _)
        | Expr::TreatAs(inner, _)
        | Expr::Castable(inner, _)
        | Expr::Cast(inner, _)
        | Expr::CastableList(inner, _)
        | Expr::CastList(inner, _) => visit(inner),
        Expr::Step(step) => {
            for predicate in &step.predicates {
                visit(predicate);
            }
        }
        Expr::Sequence(items) | Expr::ArrayConstructor { members: items, .. } => {
            for item in items {
                visit(item);
            }
        }
        Expr::If {
            condition,
            then_branch,
            else_branch,
        } => {
            visit(condition);
            visit(then_branch);
            visit(else_branch);
        }
        Expr::For { bindings, body } | Expr::Let { bindings, body } => {
            for binding in bindings {
                visit(&binding.value);
            }
            visit(body);
        }
        Expr::Quantified {
            bindings,
            satisfies,
            ..
        } => {
            for binding in bindings {
                visit(&binding.value);
            }
            visit(satisfies);
        }
        Expr::FunctionCall { arguments, .. } => {
            for argument in arguments {
                visit(argument);
            }
        }
        Expr::PartialCall { arguments, .. } => {
            for argument in arguments.iter().flatten() {
                visit(argument);
            }
        }
        Expr::DynamicCall { target, arguments } => {
            visit(target);
            for argument in arguments.iter().flatten() {
                visit(argument);
            }
        }
        Expr::MapConstructor(entries) => {
            for (key, value) in entries {
                visit(key);
                visit(value);
            }
        }
        Expr::Lookup { base, key } => {
            if let Some(base) = base {
                visit(base);
            }
            if let KeySpecifier::Computed(key) = key {
                visit(key);
            }
        }
        Expr::InlineFunction(function) => visit(&function.body),
        Expr::Literal(_)
        | Expr::Deferred { .. }
        | Expr::VarRef(_)
        | Expr::ContextItem
        | Expr::Root
        | Expr::NamedFunctionRef { .. } => {}
    }
}

/// What [`scan`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    /// A character outside every string literal, comment and braced URI.
    Char(char),
    /// A whole string literal, comment or braced URI.
    Atom,
}

/// Walks `text`, calling `visit` with the byte offset of each [`Piece`] and the bracket depth
/// around it: for an opening bracket, parenthesis or brace the depth outside it, and for a
/// closing one the depth once it is closed, so that both of a top-level pair report `0`.
///
/// `None` when a string literal, comment or braced URI is not terminated, or the brackets do
/// not balance.
fn scan(text: &str, mut visit: impl FnMut(usize, Piece, usize)) -> Option<()> {
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let character = |index: usize| characters.get(index).map(|&(_, found)| found);
    let mut closers: Vec<char> = Vec::new();
    let mut index = 0usize;
    while let Some(&(offset, found)) = characters.get(index) {
        index += 1;
        match found {
            '\'' | '"' => {
                // A string literal; the delimiter doubled stands for itself.
                loop {
                    let next = character(index)?;
                    index += 1;
                    if next == found {
                        if character(index) == Some(found) {
                            index += 1;
                        } else {
                            break;
                        }
                    }
                }
                visit(offset, Piece::Atom, closers.len());
            }
            '(' if character(index) == Some(':') => {
                // A comment, which may nest.
                index += 1;
                let mut depth = 1usize;
                while depth > 0 {
                    match (character(index)?, character(index + 1)) {
                        ('(', Some(':')) => {
                            depth += 1;
                            index += 2;
                        }
                        (':', Some(')')) => {
                            depth -= 1;
                            index += 2;
                        }
                        _ => index += 1,
                    }
                }
                visit(offset, Piece::Atom, closers.len());
            }
            '{' if index >= 2 && character(index - 2) == Some('Q') => {
                // The URI of a braced EQName, `Q{…}local`, which is taken as written.
                while character(index)? != '}' {
                    index += 1;
                }
                index += 1;
                visit(offset, Piece::Atom, closers.len());
            }
            '[' | '(' | '{' => {
                visit(offset, Piece::Char(found), closers.len());
                closers.push(match found {
                    '[' => ']',
                    '(' => ')',
                    _ => '}',
                });
            }
            ']' | ')' | '}' => {
                if closers.pop()? != found {
                    return None;
                }
                visit(offset, Piece::Char(found), closers.len());
            }
            _ => visit(offset, Piece::Char(found), closers.len()),
        }
    }
    closers.is_empty().then_some(())
}

/// Whether a piece [`scan`] reports at `offset` in `text` is white space: a white-space character,
/// or a comment.
fn is_blank(text: &str, offset: usize, piece: Piece) -> bool {
    match piece {
        Piece::Char(found) => found.is_whitespace(),
        Piece::Atom => text[offset..].starts_with("(:"),
    }
}

/// Whether `character` may start a name: XML's `NameStartChar` less `:`, the characters the XPath
/// lexer starts an `NCName` with.
fn is_name_start(character: char) -> bool {
    let mut buffer = [0u8; 4];
    oxixml_qname::is_ncname(character.encode_utf8(&mut buffer))
}

/// Whether `character` may continue a name: XML's `NameChar` less `:` — the characters that may
/// start one, digits, `-`, `.`, `·` and the combining marks.
fn is_name_character(character: char) -> bool {
    let mut buffer = [0u8; 4];
    character != ':' && oxixml_qname::is_nmtoken(character.encode_utf8(&mut buffer))
}

/// The byte offset of the first piece of `text` that is not white space or a comment; `None`
/// when there is none, or when `text` does not [`scan`].
pub(super) fn first_token(text: &str) -> Option<usize> {
    let mut first = None;
    scan(text, |offset, piece, _| {
        if first.is_none() && !is_blank(text, offset, piece) {
            first = Some(offset);
        }
    })?;
    first
}

/// What looks like a namespace prefix written before a name in `text` — `x` in `x:item`,
/// `child::x:item`, `x:*` or `x:f()` — outside string literals, comments and braced URIs, in order
/// and possibly repeated. This is a reading of the text, not of the grammar: it proposes the
/// prefixes a pattern compiled with no schema is to have bound, and the XPath parser then reports
/// any it missed ([`prefix_at`]). Text that does not [`scan`] may list fewer.
pub(super) fn prefixes(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    // The name characters just read: where they start, and where they end.
    let mut name: Option<(usize, usize)> = None;
    let _ = scan(text, |offset, piece, _| match piece {
        Piece::Char(':') => {
            if let Some((start, end)) = name.take() {
                // Not the local part of a name, after a single `:`, nor an axis, before `::`.
                let after_prefix = text[..start].ends_with(':') && !text[..start].ends_with("::");
                let is_prefix =
                    end == offset && !after_prefix && !text[offset + 1..].starts_with(':');
                if is_prefix {
                    found.push(&text[start..end]);
                }
            }
        }
        Piece::Char(character) if is_name_character(character) => {
            let end = offset + character.len_utf8();
            name = match name {
                Some((start, previous_end)) if previous_end == offset => Some((start, end)),
                // A name starts only with a character that may start one, so `-x:a` writes the
                // prefix `x`, while `1` and `.5` write none.
                _ if is_name_start(character) => Some((offset, end)),
                _ => None,
            };
        }
        Piece::Char(_) | Piece::Atom => name = None,
    });
    found
}

/// The namespace prefix of the lexical `QName` that starts at byte offset `offset` of `text`: `p`
/// for `p:a` or `p:*` there. The XPath parser reports an unbound prefix at the offset of the name
/// it was written in, so this reads the prefix it failed on — for the public rewriting, which has
/// no schema to take bindings from (a schema's rule contexts never read a prefix off their text).
/// `None` when no prefixed name starts there.
pub(super) fn prefix_at(text: &str, offset: usize) -> Option<&str> {
    let rest = text.get(offset..)?;
    let mut characters = rest.char_indices();
    let (_, first) = characters.next()?;
    if !is_name_start(first) {
        return None;
    }
    let end = characters
        .find(|&(_, character)| !is_name_character(character))
        .map_or(rest.len(), |(end, _)| end);
    let after = &rest[end..];
    (after.starts_with(':') && !after.starts_with("::")).then(|| &rest[..end])
}

/// Splits a pattern at each top-level `|`: one outside every bracket, parenthesis, brace, string
/// literal, comment and braced URI, that is not half of the string concatenation operator `||`.
///
/// `None` when the brackets do not balance, or when a string literal, comment or braced URI is
/// not terminated.
pub(super) fn split_alternatives(text: &str) -> Option<Vec<&str>> {
    let mut bars: Vec<usize> = Vec::new();
    scan(text, |offset, piece, depth| {
        if depth == 0 && piece == Piece::Char('|') {
            bars.push(offset);
        }
    })?;
    let mut alternatives = Vec::new();
    let mut start = 0usize;
    let mut bars = bars.into_iter().peekable();
    while let Some(bar) = bars.next() {
        if bars.peek() == Some(&(bar + 1)) {
            // `||`.
            bars.next();
            continue;
        }
        alternatives.push(&text[start..bar]);
        start = bar + 1;
    }
    alternatives.push(&text[start..]);
    Some(alternatives)
}

/// Splits a step before its trailing predicates: `a/b[x][y]` gives `a/b` and the texts `x` and
/// `y`.
///
/// The predicates are the `[…]` groups that end the text, outside any bracket, parenthesis,
/// brace, string literal or comment, with only white space and comments between them. `None`
/// when the text does not end in such a group, or when its brackets do not balance.
pub(super) fn split_trailing_predicates(text: &str) -> Option<(&str, Vec<&str>)> {
    // Byte ranges of the contents of the top-level `[…]` groups seen since the last top-level
    // text that is neither white space nor such a group.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut group_start = 0usize;
    scan(text, |offset, piece, depth| {
        if depth > 0 {
            return;
        }
        match piece {
            Piece::Char('[') => group_start = offset + 1,
            Piece::Char(']') => groups.push((group_start, offset)),
            _ if is_blank(text, offset, piece) => {}
            Piece::Char(_) | Piece::Atom => groups.clear(),
        }
    })?;
    let &(first, _) = groups.first()?;
    let predicates = groups
        .iter()
        .map(|&(start, end)| &text[start..end])
        .collect();
    Some((&text[..first - 1], predicates))
}

/// A path's text, split at its top-level `/` and `//`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PathText<'a> {
    /// The text before the first top-level `/`: the start of a rooted path, such as `$v`,
    /// `id('a')` or `.`. `None` when the path starts with `/` or `//`, white space and comments
    /// aside.
    pub(super) head: Option<&'a str>,
    /// The text after each top-level `/` or `//`, trimmed and in order, with whether it was
    /// `//`.
    pub(super) steps: Vec<(bool, &'a str)>,
}

/// Splits `text` at its top-level `/` and `//` — those outside any bracket, parenthesis, brace,
/// string literal or comment.
///
/// `None` when the brackets do not balance, when a separator is followed by nothing, or when
/// three or more slashes run together.
pub(super) fn split_path(text: &str) -> Option<PathText<'_>> {
    let mut slashes: Vec<usize> = Vec::new();
    scan(text, |offset, piece, depth| {
        if depth == 0 && piece == Piece::Char('/') {
            slashes.push(offset);
        }
    })?;
    // Pair up adjacent slashes into `//` separators: (start, end, is_double).
    let mut separators: Vec<(usize, usize, bool)> = Vec::new();
    for offset in slashes {
        match separators.last_mut() {
            Some((_, end, double)) if *end == offset => {
                if *double {
                    return None;
                }
                *end = offset + 1;
                *double = true;
            }
            _ => separators.push((offset, offset + 1, false)),
        }
    }
    let Some(&(first_start, _, _)) = separators.first() else {
        return Some(PathText {
            head: Some(text.trim()),
            steps: Vec::new(),
        });
    };
    let head = first_token(&text[..first_start]).map(|_| text[..first_start].trim());
    let mut steps = Vec::with_capacity(separators.len());
    for (index, &(_, end, double)) in separators.iter().enumerate() {
        let stop = separators
            .get(index + 1)
            .map_or(text.len(), |&(start, _, _)| start);
        let step = text[end..stop].trim();
        if first_token(step).is_none() {
            // Only `/` on its own — the root — may end without a step.
            if head.is_none() && separators.len() == 1 && !double {
                return Some(PathText {
                    head: None,
                    steps: Vec::new(),
                });
            }
            return None;
        }
        steps.push((double, step));
    }
    Some(PathText { head, steps })
}

/// A pattern's text, split at its top-level `|`, `union`, `intersect` and `except`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetOperands<'a> {
    /// The operands, trimmed, in order.
    pub(super) operands: Vec<&'a str>,
    /// The operator between each operand and the next: `|` is [`BinaryOp::Union`].
    pub(super) operators: Vec<BinaryOp>,
    /// Whether each operator is written `|`.
    pub(super) bars: Vec<bool>,
}

/// What [`split_set_operators`] reads a pattern alternative's top-level text as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetToken {
    /// A name: its byte range.
    Word(usize, usize),
    /// What ends an operand: a number, `.`, `..`, a bracketed group, a string literal or `*`.
    Operand,
    /// Anything else, after which an operand starts: `/`, `@`, `$`, `:`, `-` and the like.
    Symbol,
    /// A `|` that is not half of `||`, at this byte offset.
    Bar(usize),
}

/// Splits `text` at each `|`, and at each `union`, `intersect` and `except` that is an operator:
/// one outside every bracket, parenthesis, brace, string literal and comment that follows an
/// operand, which is where the XPath parser reads such a word as an operator. Where an operand
/// starts instead — at the start of the text, or after `/`, `@`, `$`, `::`, `-` or an operator —
/// the same word is a name: in `r/union union b` only the second `union` is an operator, and `/
/// union /*` is a path through an element named `union`, as XPath 3.1 §A.1.2 has a lone `/`
/// followed by a name read ([XSLT 3.0 §5.5.2](https://www.w3.org/TR/xslt-30/#pattern-syntax) makes
/// the same choice).
///
/// The words are those of [`top_level_tokens`], which reads names and numbers as the XPath lexer
/// does, so `.union b` is `.` and `union b`. A `?` or `+` that ends a type, as in
/// `a treat as element()+ union b`, is taken for one an operand follows, so no operator is found
/// after it; such an alternative, outside every pattern grammar, is then not split at all.
///
/// `None` when the brackets do not balance, or when an operand is empty.
pub(super) fn split_set_operators(text: &str) -> Option<SetOperands<'_>> {
    let tokens = top_level_tokens(text)?;
    let mut operands = Vec::new();
    let mut operators = Vec::new();
    let mut bars = Vec::new();
    let mut operand_start = 0usize;
    let mut after_operand = false;
    for token in tokens {
        match token {
            SetToken::Bar(offset) => {
                operands.push(text[operand_start..offset].trim());
                operators.push(BinaryOp::Union);
                bars.push(true);
                operand_start = offset + 1;
                after_operand = false;
            }
            SetToken::Word(start, end) => {
                let operator = match &text[start..end] {
                    "union" => Some(BinaryOp::Union),
                    "intersect" => Some(BinaryOp::Intersect),
                    "except" => Some(BinaryOp::Except),
                    _ => None,
                };
                match operator {
                    Some(operator) if after_operand => {
                        operands.push(text[operand_start..start].trim());
                        operators.push(operator);
                        bars.push(false);
                        operand_start = end;
                        after_operand = false;
                    }
                    _ => after_operand = true,
                }
            }
            SetToken::Operand => after_operand = true,
            SetToken::Symbol => after_operand = false,
        }
    }
    operands.push(text[operand_start..].trim());
    if operands.iter().any(|operand| operand.is_empty()) {
        return None;
    }
    Some(SetOperands {
        operands,
        operators,
        bars,
    })
}

/// A piece [`scan`] reports: its byte offset, the piece, and the bracket depth around it.
type ScannedPiece = (usize, Piece, usize);

/// The tokens of `text` outside every bracket, parenthesis, brace, string literal and comment,
/// read as the XPath lexer reads them: a name starts with a character that may start one and
/// takes in every character that may continue one, with the braced URI of `Q{urn:x}union`; a
/// number starts with a digit, or with `.` before one, and takes in its fraction and exponent;
/// `.`, `..` and `-` are tokens of their own; a comment is white space. So `.union` is `.` and
/// `union`, `-union` is `-` and `union`, while `x.union` and `x-union` are names.
///
/// `None` when the brackets do not balance, or when a string literal, comment or braced URI is
/// not terminated.
fn top_level_tokens(text: &str) -> Option<Vec<SetToken>> {
    let mut pieces: Vec<ScannedPiece> = Vec::new();
    scan(text, |offset, piece, depth| {
        pieces.push((offset, piece, depth))
    })?;
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while let Some(&(offset, piece, depth)) = pieces.get(index) {
        index += 1;
        let token = match piece {
            Piece::Atom if text[offset..].starts_with("(:") => None,
            // A string literal: a braced URI is read with the `Q` it follows.
            Piece::Atom => Some(SetToken::Operand),
            Piece::Char(character) if is_name_start(character) => {
                let mut end = run_on(
                    &pieces,
                    &mut index,
                    offset + character.len_utf8(),
                    is_name_character,
                );
                if &text[offset..end] == "Q" {
                    if let Some(&(at, Piece::Atom, _)) = pieces.get(index) {
                        if at == end && text[at..].starts_with('{') {
                            index += 1;
                            let close = text[at..]
                                .find('}')
                                .map_or(text.len(), |close| at + close + 1);
                            end = run_on(&pieces, &mut index, close, is_name_character);
                        }
                    }
                }
                Some(SetToken::Word(offset, end))
            }
            Piece::Char(character)
                if character.is_ascii_digit()
                    || (character == '.'
                        && character_at(&pieces, index, offset + 1)
                            .is_some_and(|next| next.is_ascii_digit())) =>
            {
                skip_number(&pieces, &mut index, offset, character);
                Some(SetToken::Operand)
            }
            Piece::Char('.') => {
                if character_at(&pieces, index, offset + 1) == Some('.') {
                    index += 1;
                }
                Some(SetToken::Operand)
            }
            Piece::Char(character) if character.is_whitespace() => None,
            // An opening bracket's group ends an operand where it closes.
            Piece::Char('(' | '[' | '{') => None,
            Piece::Char(')' | ']' | '}' | '*') => Some(SetToken::Operand),
            Piece::Char('|')
                if character_at(&pieces, index, offset + 1) != Some('|')
                    && !(offset > 0 && text[..offset].ends_with('|')) =>
            {
                Some(SetToken::Bar(offset))
            }
            Piece::Char(_) => Some(SetToken::Symbol),
        };
        if depth == 0 {
            tokens.extend(token);
        }
    }
    Some(tokens)
}

/// The character of the piece at `index` in `pieces`, if that piece is a character at byte
/// offset `offset` — one that runs on from the text before it.
fn character_at(pieces: &[ScannedPiece], index: usize, offset: usize) -> Option<char> {
    match pieces.get(index) {
        Some(&(at, Piece::Char(character), _)) if at == offset => Some(character),
        _ => None,
    }
}

/// Moves `index` past the characters of `pieces` that run on from byte offset `end` and that
/// `accept` lets through, and returns the offset where they end.
fn run_on(
    pieces: &[ScannedPiece],
    index: &mut usize,
    mut end: usize,
    accept: impl Fn(char) -> bool,
) -> usize {
    while let Some(character) = character_at(pieces, *index, end).filter(|&found| accept(found)) {
        *index += 1;
        end += character.len_utf8();
    }
    end
}

/// Moves `index` past the rest of the number whose first character, `first`, a digit or `.`, is
/// at byte offset `offset`: its digits, its fraction and its exponent, as the XPath lexer reads
/// them — an `e` that no digit follows, after an optional sign, is not part of it.
fn skip_number(pieces: &[ScannedPiece], index: &mut usize, offset: usize, first: char) {
    let digit = |found: char| found.is_ascii_digit();
    let mut end = offset + 1;
    if first != '.' {
        end = run_on(pieces, index, end, digit);
        if character_at(pieces, *index, end) == Some('.') {
            *index += 1;
            end += 1;
        }
    }
    end = run_on(pieces, index, end, digit);
    if matches!(character_at(pieces, *index, end), Some('e' | 'E')) {
        let sign = usize::from(matches!(
            character_at(pieces, *index + 1, end + 1),
            Some('+' | '-')
        ));
        if character_at(pieces, *index + 1 + sign, end + 1 + sign).is_some_and(digit) {
            *index += 1 + sign;
            run_on(pieces, index, end + 1 + sign, digit);
        }
    }
}

/// Whether `text` is one parenthesized expression: an opening parenthesis and the one that closes
/// it, with nothing but white space and comments before or after them.
pub(super) fn is_parenthesized(text: &str) -> bool {
    let mut first: Option<Piece> = None;
    let mut last: Option<usize> = None;
    let mut first_close: Option<usize> = None;
    let balanced = scan(text, |offset, piece, depth| {
        if is_blank(text, offset, piece) {
            return;
        }
        first.get_or_insert(piece);
        last = Some(offset);
        if depth == 0 && piece == Piece::Char(')') && first_close.is_none() {
            first_close = Some(offset);
        }
    });
    balanced.is_some()
        && first == Some(Piece::Char('('))
        && first_close.is_some()
        && first_close == last
}

#[cfg(test)]
mod tests;
