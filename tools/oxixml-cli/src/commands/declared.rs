//! Reading a document with what its DTD declares: Canonical XML is defined on a document whose
//! attributes are normalized by their types, whose default attributes are there and whose entities
//! are replaced by their text (Canonical XML 1.0 §1.1, §2.1).
//!
//! `fmt` and `validate` leave a document as it is written, and so do not read it through this
//! module.

use std::cell::RefCell;
use std::io::Read;

use oxixml_dom::{BuildError, BuilderOptions, Document, build};
use oxixml_dtd::{
    DocumentExpander, EntityResolver, ExpansionLimits, ExternalKind, ResolveRequest,
    ResolvedEntity, ResolverError, ValidityErrorKind,
};
use oxixml_xinclude::{LoadError, ResourceLoader};
use oxixml_xml::events::Event;
use oxixml_xml::reader::Reader;

use crate::catalog_support::{Catalogs, XIncludeLoader};
use crate::entity_files::Files;
use crate::global;
use crate::io_util;
use crate::report::Warnings;

use super::doc;

/// Reads the document `input_path` names, and those it includes with `globals.xinclude`, each with
/// what its DTD declares.
///
/// An external subset or entity is read only when `catalog` names a file for it. A part of the DTD
/// that is not read is a warning, as the document may lack what it declares; a reference in the
/// document to an entity that is not known is an error.
///
/// # Errors
///
/// A human-readable message when a document cannot be read or is not well-formed, when an entity
/// in its content is not known, or when XInclude processing fails.
pub fn load_document(
    input_path: &str,
    globals: &global::Options,
    catalog: Option<&Catalogs>,
    stdin: &mut dyn Read,
) -> Result<Document, String> {
    let text = doc::read_document_text(input_path, stdin)?;
    let declarations = Declarations {
        catalog: catalog.cloned(),
        warnings: globals.warnings.clone(),
        xinclude: globals.xinclude,
    };
    let label = io_util::display_path(input_path);
    let document = declarations.parse(label, &text, doc::base_iri(input_path, globals))?;
    let loader = Loader {
        files: XIncludeLoader::new(catalog.cloned()),
        declarations,
        failure: RefCell::new(None),
    };
    doc::process_xinclude(document, input_path, globals, &loader)
        .map_err(|error| loader.failure.take().unwrap_or(error))
}

/// What follows from a part of the DTD that is missing, if the document is right about itself
/// (XML 1.0 §2.9).
const STANDALONE: &str = "but a document with standalone=\"yes\" should not need it";

/// How the DTD of a document is read.
struct Declarations {
    catalog: Option<Catalogs>,
    warnings: Warnings,
    /// Whether XInclude processing follows.
    xinclude: bool,
}

impl Declarations {
    /// Parses `text`, the document that messages call `label` and whose IRI is `base`.
    fn parse(&self, label: &str, text: &str, base: Option<String>) -> Result<Document, String> {
        let options = BuilderOptions::new().with_well_formedness_checks(true);
        let Some(standalone) = declared_standalone(text) else {
            return build::parse_str_with(text, &options)
                .map_err(|error| doc::describe_parse_error(label, &error));
        };

        let refused = Warnings::default();
        let limits = ExpansionLimits::DEFAULT;
        let mut expander = DocumentExpander::new()
            .with_resolver(Box::new(Entities {
                files: Files::of_catalog(base, self.catalog.clone()),
                refused: refused.clone(),
                standalone,
                xinclude: self.xinclude,
            }))
            // An entity that is a single character, or an attribute with a default value, may be
            // all over a long document. An attack is a document that becomes very much longer
            // than it is: by more than a hundred times, as expat has it.
            .with_limits(ExpansionLimits {
                max_expansions: limits.max_expansions + text.matches('&').count(),
                max_expanded_size: limits.max_expanded_size + 100 * text.len(),
                ..limits
            });
        let expanded = expander.expand_str(text);
        for what in refused.take() {
            self.warnings.add(format!("{label}: {what}"));
        }
        let expanded = expanded.map_err(|error| match error {
            oxixml_dtd::Error::Xml(message) => {
                let without_position = message.rsplit_once(" (at ").map(|(before, _)| before);
                located(label, text, without_position.unwrap_or(&message))
                    .unwrap_or_else(|| format!("{label}: XML parse error: {message}"))
            }
            error => format!("{label}: {error}"),
        })?;
        for error in expanded.dtd().declaration_errors() {
            if let ValidityErrorKind::ParameterEntityNotDeclared { name } = error.kind() {
                let effect = if standalone {
                    STANDALONE
                } else {
                    "so the attributes and entities declared after it are not used"
                };
                self.warnings.add(format!(
                    "{label}: the parameter entity `%{name};` is not declared, {effect}"
                ));
            }
        }

        let mut document = build::parse_str_with(expanded.text(), &options).map_err(|error| {
            // The position is one in the text with the entities replaced.
            let message = error.without_position().to_string();
            located(label, text, &message).unwrap_or_else(|| format!("{label}: {message}"))
        })?;
        for list in expanded.dtd().attribute_lists() {
            if let Some(id) = list.id_attribute() {
                document.declare_id_attribute(Some(list.element()), id.name());
            }
        }
        Ok(document)
    }
}

/// The error `message` with its line and column, as `oxixml lint` reports it, when a check that does
/// not use the declarations finds the same in `text`, the document that messages call `label`.
fn located(label: &str, text: &str, message: &str) -> Option<String> {
    let located = doc::check_well_formed(label, text).err()?;
    located.ends_with(message).then_some(located)
}

/// Whether `text` is `standalone="yes"`, or `None` if it has no document type declaration, or none
/// that can be read.
fn declared_standalone(text: &str) -> Option<bool> {
    let mut reader = Reader::from_str(text);
    let mut standalone = false;
    loop {
        match reader.read_event().ok()? {
            Event::Decl(declaration) => {
                standalone =
                    matches!(declaration.standalone(), Some(Ok(value)) if *value == *b"yes");
            }
            Event::DocType(_) => return Some(standalone),
            Event::Start(_) | Event::Empty(_) | Event::Eof => return None,
            _ => {}
        }
    }
}

/// Reads the entities of one document, and notes which part of its DTD is not read.
struct Entities {
    files: Files,
    refused: Warnings,
    standalone: bool,
    xinclude: bool,
}

impl EntityResolver for Entities {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        let resolved = self.files.resolve(request);
        match (&resolved, request.kind) {
            (Err(reason), kind @ (ExternalKind::Subset | ExternalKind::ParameterEntity)) => {
                let effect = match kind {
                    _ if self.standalone => STANDALONE,
                    ExternalKind::Subset => {
                        "so attributes that it gives a default value are missing"
                    }
                    _ => {
                        "so attributes that it, or a declaration after it, gives a default value \
                         are missing"
                    }
                };
                self.refused.add(format!(
                    "the {kind} `{}` is not read ({reason}), {effect}",
                    request.system_id
                ));
            }
            // The base of an element in an external entity is that of the entity. It is lost with
            // the entity, and the file would be looked for beside the document.
            (Ok(entity), ExternalKind::GeneralEntity)
                if self.xinclude && has_include(&entity.text) =>
            {
                return Err(ResolverError::Unavailable(
                    "an `include` element in an external entity is not supported".to_owned(),
                ));
            }
            _ => {}
        }
        resolved
    }
}

/// Whether an element of `text`, that of an external entity, may be one of XInclude.
fn has_include(text: &str) -> bool {
    let mut reader = Reader::from_str(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(start) | Event::Empty(start))
                if start.local_name().as_ref() == b"include" =>
            {
                return true;
            }
            // What is not well-formed is reported when the entity is used.
            Ok(Event::Eof) | Err(_) => return false,
            Ok(_) => {}
        }
    }
}

/// Loads what a document includes, and reads it with what its own DTD declares.
struct Loader {
    files: XIncludeLoader,
    declarations: Declarations,
    /// Why a document that is included could not be read, for the user: the error returned to the
    /// XInclude processor cannot tell it.
    failure: RefCell<Option<String>>,
}

impl ResourceLoader for Loader {
    fn load(
        &self,
        iri: &str,
        accept: Option<&str>,
        accept_language: Option<&str>,
    ) -> Result<Vec<u8>, LoadError> {
        self.files.load(iri, accept, accept_language)
    }

    fn parse_xml(&self, iri: &str, bytes: &[u8]) -> Result<Document, BuildError> {
        let parsed = io_util::xml_text(bytes.to_vec())
            .map_err(|error| format!("cannot read `{iri}`: {error}"))
            .and_then(|text| self.declarations.parse(iri, &text, Some(iri.to_owned())));
        parsed.map_err(|message| {
            let error = BuildError::from(oxixml_xml::Error::from(std::io::Error::other(
                message.clone(),
            )));
            self.failure.replace(Some(message));
            error
        })
    }
}
