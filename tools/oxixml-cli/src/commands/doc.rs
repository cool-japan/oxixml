//! Shared plumbing for the subcommands that load an XML document into a DOM tree before doing
//! something with it (`fmt`, `lint`'s well-formedness-only cousins, `validate`, `canon`).

use std::io::Read;

use oxixml_dom::{BuildError, BuilderOptions, Document, build};
use oxixml_xinclude::ResourceLoader;

use crate::catalog_support::{self, Catalogs};
use crate::global;
use crate::io_util;
use crate::well_formed::first_problem;

/// Loads the OASIS XML Catalog `globals.catalog` names, if one was given.
///
/// # Errors
///
/// A human-readable message when the catalog cannot be read or parsed.
pub fn load_catalog(
    globals: &global::Options,
    stdin: &mut dyn Read,
) -> Result<Option<Catalogs>, String> {
    match &globals.catalog {
        Some(path) => catalog_support::load(path, globals, stdin).map(Some),
        None => Ok(None),
    }
}

/// Reads `input_path` and parses it into a [`Document`], applying XInclude processing when
/// `globals.xinclude` is set.
///
/// # Errors
///
/// A human-readable message when the input cannot be read, is not well-formed, or XInclude
/// processing fails.
pub fn load_document(
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalogs>,
    check_well_formedness: bool,
    stdin: &mut dyn Read,
) -> Result<Document, String> {
    let options = BuilderOptions::new().with_well_formedness_checks(check_well_formedness);
    let text = read_document_text(input_path, stdin)?;
    parse(&text, input_path, globals, catalog, &options)
}

/// [`load_document`] with well-formedness checks, also recording where each parsed node begins
/// in the input so that diagnostics about the tree can name a line and column. Nodes that
/// XInclude processing brings in from other resources have no such position.
///
/// # Errors
///
/// As for [`load_document`]. Input that is not well-formed is reported as
/// `<path>:<line>:<col>: <message>`, at the start of the construct the parser was reading when
/// it found the problem — the place `oxixml lint` reports it at, too.
pub fn load_located_document(
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalogs>,
    stdin: &mut dyn Read,
) -> Result<Document, String> {
    let options = BuilderOptions::new()
        .with_well_formedness_checks(true)
        .with_source_positions(true);
    let text = read_document_text(input_path, stdin)?;
    parse(&text, input_path, globals, catalog, &options)
}

/// Checks that `text`, read from `input_path`, is well-formed, by the constraints of XML 1.0 and
/// of Namespaces in XML the parser checks when [`load_located_document`] builds a tree, and
/// reports a problem as that does: `<path>:<line>:<col>: XML parse error: <message>`, where the
/// construct the parser was reading begins.
///
/// Only those: a tree must hold the value of every attribute, so building one also fails on an
/// entity reference in a value that the parser cannot expand, such as one to an entity declared
/// in an external DTD, which is no well-formedness error (XML 1.0 §4.1) and which a validator
/// that reads the DTD expands itself.
///
/// # Errors
///
/// The diagnostic above, when `text` is not well-formed, which includes a content model whose
/// groups nest deeper than the parser reads
/// ([`MAX_CONTENT_MODEL_DEPTH`](oxixml_xml::reader::MAX_CONTENT_MODEL_DEPTH)).
pub fn check_well_formed(input_path: &str, text: &str) -> Result<(), String> {
    match first_problem(text) {
        None => Ok(()),
        Some(problem) => Err(format!(
            "{}:{}:{}: XML parse error: {}",
            io_util::display_path(input_path),
            problem.line,
            problem.column,
            problem.message
        )),
    }
}

/// Parses `text`, read from `input_path`, applying XInclude processing when `globals.xinclude` is
/// set.
///
/// # Errors
///
/// As for [`load_document`].
pub fn parse(
    text: &str,
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalogs>,
    options: &BuilderOptions,
) -> Result<Document, String> {
    let document = build::parse_str_with(text, options)
        .map_err(|error| describe_parse_error(input_path, &error))?;
    let loader =
        catalog_support::XIncludeLoader::new(catalog.cloned()).with_files(globals.files.clone());
    process_xinclude(document, input_path, globals, &loader)
}

/// Reads the whole of `input_path`, or of `stdin` for `-`, as a document to check or validate:
/// in the encoding it declares, as `oxixml lint` reads it. A tree built from it keeps that
/// declaration, which a command that writes the tree out in UTF-8 must replace.
pub fn read_document_text(input_path: &str, stdin: &mut dyn Read) -> Result<String, String> {
    io_util::read_xml_text(input_path, stdin).map_err(|error| {
        format!(
            "cannot read `{}`: {error}",
            io_util::display_path(input_path)
        )
    })
}

/// The diagnostic for `input_path` failing to parse with `error`: `<path>:<line>:<col>:
/// <message>` when the error is located, `<path>: <message>` otherwise.
pub fn describe_parse_error(input_path: &str, error: &BuildError) -> String {
    let path = io_util::display_path(input_path);
    match error.position() {
        // The position is 0-based; a diagnostic's line and column are 1-based.
        Some(position) => format!(
            "{path}:{}:{}: {}",
            position.line.saturating_add(1),
            position.column.saturating_add(1),
            error.without_position()
        ),
        None => format!("{path}: {error}"),
    }
}

/// The base IRI of the document read from `input_path`: that of `--base`, or else its own.
pub fn base_iri(input_path: &str, globals: &global::Options) -> Option<String> {
    globals
        .base
        .clone()
        .or_else(|| io_util::file_base_uri(input_path))
}

/// Applies XInclude processing to `document`, read from `input_path`, when `globals.xinclude` is
/// set.
///
/// # Errors
///
/// A human-readable message when XInclude processing fails.
pub fn process_xinclude(
    mut document: Document,
    input_path: &str,
    globals: &global::Options,
    loader: &dyn ResourceLoader,
) -> Result<Document, String> {
    if globals.xinclude {
        let base = base_iri(input_path, globals).unwrap_or_else(|| "file:///".to_owned());
        oxixml_xinclude::process_document(&mut document, &base, loader).map_err(|error| {
            format!(
                "XInclude processing of `{}` failed: {error}",
                io_util::display_path(input_path)
            )
        })?;
    }
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_content_model_nested_beyond_the_parser_limit_is_reported_at_its_declaration() {
        use oxixml_xml::reader::MAX_CONTENT_MODEL_DEPTH;
        let nested = |depth: usize| {
            format!(
                "<?xml version='1.0'?>\n<!DOCTYPE r [<!ELEMENT r {}a{}>]><r/>",
                "(".repeat(depth),
                ")".repeat(depth)
            )
        };
        // The innermost of `n` nested groups is nested in `n - 1` others.
        assert_eq!(
            check_well_formed("in.xml", &nested(MAX_CONTENT_MODEL_DEPTH + 1)),
            Ok(())
        );
        let message = check_well_formed("in.xml", &nested(MAX_CONTENT_MODEL_DEPTH + 2))
            .expect_err("one group too many");
        assert!(
            message.starts_with("in.xml:2:14: XML parse error: "),
            "{message}"
        );
        assert!(
            message.contains(&format!("more than {MAX_CONTENT_MODEL_DEPTH} deep")),
            "{message}"
        );
    }
}
