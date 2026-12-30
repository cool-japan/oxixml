//! What the variables in scope cost an expression, counted rather than timed.
//!
//! Every expression is evaluated with the global variables in scope, and a global's value is an
//! ordinary sequence: a stylesheet that reads a file into one holds tens of thousands of items in
//! it. Binding the globals afresh for each evaluation copied every one of those items once per
//! expression, so a stylesheet function called a hundred thousand times paid for the file a
//! hundred thousand times over — `normalize-unicode-008` tokenizes a 2.1 MB file into a global
//! and calls a function per line. [`Runtime::globals_bound_context`](super::Runtime) leaves
//! them where they are, and only a reference to a global takes its value.
//!
//! The guard counts the items bound, which does not depend on how busy the machine is: the
//! count is the same however many expressions the transformation evaluates, and it would grow
//! with every one of them if the bindings were rebuilt per evaluation.

use std::cell::Cell;

use oxixml_infoset::Tree;

use crate::{Parameters, Stylesheet};

thread_local! {
    /// How many items have been bound into a context holding the globals on this thread.
    static ITEMS_BOUND: Cell<usize> = const { Cell::new(0) };

    /// How many local variables have been bound into the context of an expression on this thread.
    static LOCALS_BOUND: Cell<usize> = const { Cell::new(0) };
}

/// Records that a local variable was bound into the context of an expression.
pub(super) fn note_local_bound() {
    LOCALS_BOUND.with(|bound| bound.set(bound.get().saturating_add(1)));
}

/// Records that `count` items were bound into a context holding the globals.
pub(super) fn note_items_bound(count: usize) {
    ITEMS_BOUND.with(|bound| bound.set(bound.get().saturating_add(count)));
}

/// A stylesheet whose function is called `calls` times with a global variable of `items`
/// entries in scope. The function does not read the global, and each call evaluates three
/// expressions.
fn function_call_stylesheet(items: usize, calls: usize) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
             xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:f="urn:f">
          <xsl:output method="text"/>
          <xsl:variable name="big" select="for $i in 1 to {items} return string($i)"/>
          <xsl:function name="f:step" as="xs:integer">
            <xsl:param name="n" as="xs:integer"/>
            <xsl:variable name="a" select="$n + 1"/>
            <xsl:variable name="b" select="$a * 2"/>
            <xsl:sequence select="$b - $a"/>
          </xsl:function>
          <xsl:template name="xsl:initial-template">
            <xsl:value-of select="sum(for $i in 1 to {calls} return f:step($i)), count($big)"/>
          </xsl:template>
        </xsl:stylesheet>"#
    )
}

/// Runs the stylesheet of [`function_call_stylesheet`], returning its output and the number of
/// items the transformation bound into a context holding the globals.
fn items_bound_by(items: usize, calls: usize) -> (String, usize) {
    let compiled = Stylesheet::compile_str(&function_call_stylesheet(items, calls))
        .expect("the stylesheet compiles");
    let tree = Tree::parse_str("<doc/>").expect("the source parses");
    ITEMS_BOUND.with(|bound| bound.set(0));
    let output = compiled
        .transform_with(&tree.root(), &Parameters::new())
        .expect("the transformation runs")
        .into_string();
    (output, ITEMS_BOUND.with(Cell::get))
}

/// The size of a global variable is not a cost paid per expression: a transformation that
/// evaluates nine hundred expressions binds the items of a 20,000-item global exactly as often
/// as one that evaluates three.
#[test]
fn a_large_global_is_bound_once_and_not_per_expression() {
    const ITEMS: usize = 20_000;
    let (output, once) = items_bound_by(ITEMS, 1);
    assert_eq!(output, "2 20000");
    let (output, often) = items_bound_by(ITEMS, 300);
    assert_eq!(output, "45450 20000");
    // The global is bound at all, so the count is taken where the binding happens.
    assert!(
        once >= ITEMS,
        "only {once} items were bound, so the global was never bound where it is counted"
    );
    assert_eq!(
        often, once,
        "300 function calls bound {often} items against {once} for one call, so the globals \
         are being bound again per expression"
    );
}

/// Local variables are bound for the expressions that refer to them and for no others: a sequence
/// constructor with n variables, each computed from the one before it, binds n of them and not
/// n(n + 1)/2. The value is that of the innermost binding in scope, whatever is not in the way.
#[test]
fn an_expression_binds_the_local_variables_it_refers_to() {
    const VARIABLES: usize = 300;
    let mut body = String::from(r#"<xsl:variable name="v0" select="1"/>"#);
    for number in 1..VARIABLES {
        let previous = number - 1;
        body.push_str(&format!(
            r#"<xsl:variable name="v{number}" select="$v{previous} + 1"/>"#
        ));
    }
    let last = VARIABLES - 1;
    let stylesheet = format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
          <xsl:output method="text"/>
          <xsl:variable name="v0" select="'global'"/>
          <xsl:variable name="g" select="'global'"/>
          <xsl:template match="/">{body}<xsl:value-of
            select="$v{last}, $v0, $g, for $v1 in 7 return $v1, (function($x) {{ $x + $v2 }})(1)"
          /><xsl:variable name="v0" select="'inner'"/><xsl:value-of select="' ', $v0"/></xsl:template>
        </xsl:stylesheet>"#
    );
    let compiled = Stylesheet::compile_str(&stylesheet).expect("the stylesheet compiles");
    let tree = Tree::parse_str("<doc/>").expect("the source parses");
    LOCALS_BOUND.with(|bound| bound.set(0));
    let output = compiled
        .transform_with(&tree.root(), &Parameters::new())
        .expect("the transformation runs")
        .into_string();
    assert_eq!(output, format!("{VARIABLES} 1 global 7 4  inner"));
    // One for each `$v{previous}`, three in the first `xsl:value-of` and one in the second.
    assert_eq!(LOCALS_BOUND.with(Cell::get), VARIABLES - 1 + 3 + 1);
}
