//! Shared plumbing for the subcommands that load an XML document into a DOM tree before doing
//! something with it (`fmt`, `lint`'s well-formedness-only cousins, `validate`, `canon`).

use std::io::Read;

use oxixml_catalog::Catalog;
use oxixml_dom::{BuildError, BuilderOptions, Document, build};
use oxixml_xml::events::Event;
use oxixml_xml::reader::NsReader;

use crate::catalog_support;
use crate::global;
use crate::io_util;

/// Loads the OASIS XML Catalog `globals.catalog` names, if one was given.
///
/// # Errors
///
/// A human-readable message when the catalog cannot be read or parsed.
pub fn load_catalog(
    globals: &global::Options,
    stdin: &mut dyn Read,
) -> Result<Option<Catalog>, String> {
    match &globals.catalog {
        Some(path) => catalog_support::load(path, stdin).map(Some),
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
    catalog: Option<&Catalog>,
    check_well_formedness: bool,
    stdin: &mut dyn Read,
) -> Result<Document, String> {
    let options = BuilderOptions::new().with_well_formedness_checks(check_well_formedness);
    let text = read_input(input_path, stdin)?;
    load(&text, input_path, globals, catalog, &options)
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
    catalog: Option<&Catalog>,
    stdin: &mut dyn Read,
) -> Result<Document, String> {
    let options = BuilderOptions::new()
        .with_well_formedness_checks(true)
        .with_source_positions(true);
    let text = read_document_text(input_path, stdin)?;
    load(&text, input_path, globals, catalog, &options)
}

/// [`load_document`] with well-formedness checks, for a caller that has no use for where the
/// nodes of the tree begin: input that is not well-formed is reported exactly as
/// [`load_located_document`] reports it, but positions are recorded only to locate that error,
/// by parsing the input a second time, so that a document that parses costs no more than
/// without them.
///
/// # Errors
///
/// As for [`load_located_document`].
pub fn load_document_locating_errors(
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalog>,
    stdin: &mut dyn Read,
) -> Result<Document, String> {
    let text = read_document_text(input_path, stdin)?;
    let options = BuilderOptions::new().with_well_formedness_checks(true);
    let document = build::parse_str_with(&text, &options).map_err(|error| {
        // The second parse fails the same way, now with the position of the problem.
        let located = options.clone().with_source_positions(true);
        let error = build::parse_str_with(&text, &located)
            .err()
            .unwrap_or(error);
        describe_parse_error(input_path, &error)
    })?;
    process_xinclude(document, input_path, globals, catalog)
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
    let path = io_util::display_path(input_path);
    let mut reader = NsReader::from_str(text);
    reader.config_mut().check_well_formedness = true;
    loop {
        let offset = reader.buffer_position();
        match reader.read_event() {
            Ok(Event::Eof) => return Ok(()),
            Ok(_) => {}
            Err(error) => {
                let (line, column) = line_and_column(text, offset);
                // Where in the event the problem lies, when the parser says; it counts lines and
                // columns from 0, and a diagnostic from 1.
                let (line, column) = error.position_in_event().map_or((line, column), |within| {
                    let (line, column) =
                        within.from_event_start(line.saturating_sub(1), column.saturating_sub(1));
                    (line.saturating_add(1), column.saturating_add(1))
                });
                return Err(format!("{path}:{line}:{column}: XML parse error: {error}"));
            }
        }
    }
}

/// The 1-based line and column of `offset`, a byte offset the parser reports into `text`: one
/// that does not count a byte order mark at the start, which no line or column counts either.
/// `CRLF`, `CR` and `LF` each end a line, as everywhere else positions are reported.
fn line_and_column(text: &str, offset: u64) -> (u64, u64) {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let end = usize::try_from(offset).map_or(body.len(), |offset| offset.min(body.len()));
    let mut line = 1_u64;
    let mut column = 1_u64;
    let mut characters = body.get(..end).unwrap_or(body).chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\r' && characters.peek() == Some(&'\n') {
            continue;
        }
        if matches!(character, '\r' | '\n') {
            line = line.saturating_add(1);
            column = 1;
        } else {
            column = column.saturating_add(1);
        }
    }
    (line, column)
}

fn load(
    text: &str,
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalog>,
    options: &BuilderOptions,
) -> Result<Document, String> {
    let document = build::parse_str_with(text, options)
        .map_err(|error| describe_parse_error(input_path, &error))?;
    process_xinclude(document, input_path, globals, catalog)
}

/// Reads the whole of `input_path`, or of `stdin` for `-`, as UTF-8.
fn read_input(input_path: &str, stdin: &mut dyn Read) -> Result<String, String> {
    io_util::read_string(input_path, stdin).map_err(|error| {
        format!(
            "cannot read `{}`: {error}",
            io_util::display_path(input_path)
        )
    })
}

/// Reads the whole of `input_path`, or of `stdin` for `-`, as a document to check or validate:
/// in the encoding it declares, as `oxixml lint` reads it. A tree built from it is not written
/// out again, so the declaration it keeps cannot mislabel any output.
fn read_document_text(input_path: &str, stdin: &mut dyn Read) -> Result<String, String> {
    io_util::read_xml_text(input_path, stdin).map_err(|error| {
        format!(
            "cannot read `{}`: {error}",
            io_util::display_path(input_path)
        )
    })
}

/// The diagnostic for `input_path` failing to parse with `error`: `<path>:<line>:<col>:
/// <message>` when the error is located, `<path>: <message>` otherwise.
fn describe_parse_error(input_path: &str, error: &BuildError) -> String {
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

/// Applies XInclude processing to `document` when `globals.xinclude` is set.
fn process_xinclude(
    mut document: Document,
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalog>,
) -> Result<Document, String> {
    if globals.xinclude {
        let loader = catalog_support::XIncludeLoader::new(catalog.cloned());
        let base = globals
            .base
            .clone()
            .or_else(|| io_util::file_base_uri(input_path))
            .unwrap_or_else(|| "file:///".to_owned());
        oxixml_xinclude::process_document(&mut document, &base, &loader).map_err(|error| {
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
    fn lines_and_columns_are_counted_past_a_byte_order_mark_and_any_line_break() {
        assert_eq!(line_and_column("<a>\n  <b/>", 6), (2, 3));
        assert_eq!(line_and_column("<a>\r\n<b/>\r<c/>", 10), (3, 1));
        // A byte order mark is not counted in the offset, and `é` is two bytes but one column.
        assert_eq!(line_and_column("\u{feff}<a>\u{e9}<b/>", 5), (1, 5));
        assert_eq!(line_and_column("<a/>", 99), (1, 5));
    }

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
