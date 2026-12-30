//! What the import-precedence checks cost a stylesheet with many declarations, counted rather
//! than timed.
//!
//! The checks that ask whether the declarations winning on import precedence agree — the
//! attributes of `xsl:output` and `xsl:decimal-format`, the names declared twice, the
//! `xsl:mode` declarations, the namespace aliases — used to rescan the whole list once per
//! declaration, which made compiling a machine-generated stylesheet quadratic in the number of
//! declarations: four thousand agreeing `xsl:output` attributes took half a minute. They now
//! examine each entry a fixed number of times.
//!
//! The guards count the entries the checks examine, which does not depend on how busy the
//! machine is. The lists the checks scan hand out their entries only through an iterator that
//! counts each one ([`super::Examined`]), so every visit is counted wherever it is written — the
//! passes of the checks, and any scan of the whole list one of them came to make per entry.
//! Doubling the declarations doubles the count, where such a rescan would quadruple it.

use std::cell::Cell;

use oxixml_infoset::{Tree, XdmNode};

use crate::Stylesheet;

thread_local! {
    /// How many entries of the lists the import-precedence checks scan have been visited on this
    /// thread.
    static EXAMINED: Cell<usize> = const { Cell::new(0) };
}

/// Records that one entry of a list the import-precedence checks scan was visited.
pub(super) fn note_examined() {
    EXAMINED.with(|examined| examined.set(examined.get().saturating_add(1)));
}

/// The number of declarations of each shape the guards compile, and then twice as many.
const COUNT: usize = 400;

/// A stylesheet holding `body`.
fn stylesheet(body: &str) -> String {
    format!(
        r#"<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
             <xsl:output omit-xml-declaration="yes"/>
             {body}
           </xsl:stylesheet>"#
    )
}

/// Compiles the stylesheet holding `body`, returning it and the entries the checks examined.
fn examined_compiling(body: &str) -> (crate::CompiledStylesheet, usize) {
    EXAMINED.with(|examined| examined.set(0));
    let compiled = Stylesheet::compile_str(&stylesheet(body)).expect("the stylesheet compiles");
    (compiled, EXAMINED.with(Cell::get))
}

/// Checks that the checks examine the declarations `shape` writes a fixed number of times each:
/// at least once, and as many more entries for the second [`COUNT`] declarations as for the
/// first.
fn assert_examined_linearly(label: &str, shape: impl Fn(usize) -> String) {
    let (_, none) = examined_compiling(&shape(0));
    let (_, some) = examined_compiling(&shape(COUNT));
    let (_, twice) = examined_compiling(&shape(2 * COUNT));
    let first = some.saturating_sub(none);
    let second = twice.saturating_sub(some);
    assert!(
        first >= COUNT,
        "{label}: {COUNT} declarations added only {first} examined entries, so the checks are \
         not counted where they examine them"
    );
    assert_eq!(
        second, first,
        "{label}: the first {COUNT} declarations cost {first} examined entries and the next \
         {COUNT} cost {second}, so each declaration is rescanning the others"
    );
}

/// Many agreeing `xsl:output` and `xsl:decimal-format` declarations, which the checks for an
/// attribute given two values at the winning precedence examine.
#[test]
fn agreeing_declarations_are_examined_a_fixed_number_of_times_each() {
    let shape = |count: usize| {
        let mut body = String::new();
        for _ in 0..count {
            body.push_str(r#"<xsl:output method="xml" indent="yes"/>"#);
            body.push_str(r#"<xsl:decimal-format name="d" decimal-separator="."/>"#);
        }
        body.push_str(r#"<xsl:template match="/"><out/></xsl:template>"#);
        body
    };
    let (compiled, _) = examined_compiling(&shape(COUNT));
    let tree = Tree::parse_str("<r/>").expect("the source parses");
    assert_eq!(
        compiled
            .transform_to_string(&tree.root())
            .expect("the transformation runs")
            .trim_end(),
        "<out/>"
    );
    assert_examined_linearly("xsl:output and xsl:decimal-format", shape);
}

/// Many distinct named templates, which the check for a name declared twice at the winning
/// precedence examines.
#[test]
fn distinct_declarations_are_examined_a_fixed_number_of_times_each() {
    assert_examined_linearly("named templates", |count| {
        let mut body = String::new();
        for index in 0..count {
            body.push_str(&format!(
                r#"<xsl:template name="t{index}"><out/></xsl:template>"#
            ));
        }
        body.push_str(r#"<xsl:template match="/"><out/></xsl:template>"#);
        body
    });
}

/// Many `xsl:mode` declarations, which the check for a mode declared twice at the winning
/// precedence examines.
#[test]
fn modes_are_examined_a_fixed_number_of_times_each() {
    assert_examined_linearly("xsl:mode", |count| {
        let mut body = String::new();
        for index in 0..count {
            body.push_str(&format!(r#"<xsl:mode name="m{index}"/>"#));
        }
        body.push_str(r##"<xsl:template match="/" mode="#all"><out/></xsl:template>"##);
        body
    });
}

/// Many `xsl:namespace-alias` declarations, which the check for a namespace aliased to two
/// namespaces at one precedence examines.
#[test]
fn namespace_aliases_are_examined_a_fixed_number_of_times_each() {
    assert_examined_linearly("xsl:namespace-alias", |count| {
        let mut body = String::new();
        for index in 0..count {
            body.push_str(&format!(
                r#"<xsl:namespace-alias xmlns:s{index}="urn:s{index}" xmlns:r="urn:r"
                     stylesheet-prefix="s{index}" result-prefix="r"/>"#
            ));
        }
        body.push_str(r#"<xsl:template match="/"><out/></xsl:template>"#);
        body
    });
}

/// How many elements the guard for static contexts compiles.
const ELEMENTS: usize = 200;

/// Elements with the same settings are given the same static context, however many there are and
/// even when they repeat the declarations they inherit; only settings that differ cost another.
#[test]
fn elements_with_equal_settings_share_one_static_context() {
    let contexts = |body: &str| {
        let tree = Tree::parse_str(&stylesheet(body)).expect("the stylesheet parses");
        let module = tree.root().children().remove(0);
        let env = super::element_env(&module, &super::StaticEnv::new(super::XsltVersion::V30))
            .expect("the module has an environment");
        let held: Vec<_> = module
            .children()
            .iter()
            .filter(|child| super::xslt_local_name(child) == Some("variable"))
            .map(|child| {
                let env = super::element_env(child, &env).expect("the element has one");
                let compiled = env.compile_expression("p:f + 1").expect("it compiles");
                std::sync::Arc::clone(compiled.static_context())
            })
            .collect();
        assert_eq!(held.len(), ELEMENTS);
        let mut distinct: Vec<_> = held.iter().map(std::sync::Arc::as_ptr).collect();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), env.shared_contexts());
        distinct.len()
    };
    let same = r#"<xsl:variable name="v" xmlns:p="urn:p" select="1"/>"#.repeat(ELEMENTS);
    assert_eq!(contexts(&same), 1);
    let half = r#"<xsl:variable name="v" xmlns:p="urn:p" select="1"/>
                  <xsl:variable name="v" xmlns:p="urn:other" select="1"/>"#
        .repeat(ELEMENTS / 2);
    assert_eq!(contexts(&half), 2);
}
