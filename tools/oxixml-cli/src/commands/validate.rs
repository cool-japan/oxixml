//! `oxixml validate` — validate an instance document against a DTD, an XML Schema, a RELAX NG
//! schema (XML or compact syntax) or a Schematron schema.

use std::io::{Read, Write};
use std::sync::Arc;

use oxixml_dom::{BuilderOptions, Document};
use oxixml_infoset::{ParseOptions, Tree};
use oxixml_relaxng::{RelaxNg, RelaxNgBuilder};
use oxixml_schema::SchemaSet;
use oxixml_schematron::{CheckOutcome, Schematron};

use crate::args::{self, FlagSpec};
use crate::catalog_support::{self, Catalogs};
use crate::diagnostics::Diagnostic;
use crate::global;
use crate::io_util;
use crate::report;

use super::doc;
use super::validate_dtd::{self, DtdRun};

const HELP: &str = "\
oxixml validate — validate an XML document against a schema

USAGE:
    oxixml validate --xsd <SCHEMA>... [OPTIONS] <INPUT>
    oxixml validate --dtd <DTD> [--dtd-root <DIR>] [OPTIONS] <INPUT>
    oxixml validate --rng <SCHEMA> [OPTIONS] <INPUT>
    oxixml validate --rnc <SCHEMA> [OPTIONS] <INPUT>
    oxixml validate --schematron <SCHEMA> [--phase <NAME>] [OPTIONS] <INPUT>

ARGUMENTS:
    <INPUT>    The instance document to validate, or `-` to read it from stdin.

OPTIONS:
    --xsd <SCHEMA>         Validate against a W3C XML Schema document. May be repeated to
                            assemble a schema from several documents.
    --dtd <DTD>            Validate against a DTD, which takes the place of the external
                            subset the instance's DOCTYPE names; the internal subset the
                            instance declares is kept, and so is the name in the DOCTYPE,
                            which must be that of the document element. Files are read from below the
                            directory of the DTD for the DTD, and from below that of the
                            instance for its internal subset; an instance read from stdin
                            has no directory, and the files its internal subset names are
                            not read. --base gives the instance another directory, and
                            --catalog names files anywhere.
    --dtd-root <DIR>       Read the files of --dtd from below this directory, which holds the
                            DTD, instead: for references such as `../common.ent`. An instance
                            that is not below it keeps its own directory.
    --rng <SCHEMA>         Validate against a RELAX NG schema in the XML syntax.
    --rnc <SCHEMA>         Validate against a RELAX NG schema in the compact syntax.
    --schematron <SCHEMA>  Validate against a Schematron schema. The documents that a pattern's
                            `documents` attribute names are read too, relative to the instance;
                            those of doc() are relative to the schema, and so are the former
                            where the instance is read from stdin without --base. A rule context
                            that can match nothing is told on stderr.
    --phase <NAME>         The Schematron phase to activate (only with --schematron).
    --catalog <FILE>       Resolve external references through this OASIS XML Catalog.
    --xinclude              Resolve <xi:include> elements in <INPUT> before validating.
    --base <IRI>            The base IRI used to resolve relative references.
    --quiet, --verbose      Control informational output on stderr; --quiet also suppresses
                             warnings.
    -h, --help              Print this help and exit.

Exactly one of --xsd, --dtd, --rng, --rnc or --schematron must be given. Every failed
constraint is printed to stdout as a structured diagnostic. An input that is not well-formed
is reported on stderr instead: at `<path>:<line>:<col>` when the problem is in its own text;
a problem found inside an entity it refers to, and one in a DTD or schema, are reported with
the line and column where they were found, when known, and without the path.

With --xinclude, --dtd and --schematron validate the document XInclude processing makes, which has
no lines of its own: a problem is reported without a position. The attributes xml:base and
xml:lang that XInclude adds must be declared in the DTD.

EXIT STATUS:
    0    the document is valid.
    1    the command line was invalid.
    2    the input or the schema could not be read or parsed, or the schema itself is invalid.
    3    the document is not valid; see stdout for the diagnostics.
";

const SUBCOMMAND: &str = "validate";
const KIND_FLAGS: [&str; 5] = ["xsd", "dtd", "rng", "rnc", "schematron"];

fn flags() -> Vec<FlagSpec> {
    let mut specs = vec![
        FlagSpec::value("xsd"),
        FlagSpec::value("dtd"),
        FlagSpec::value("dtd-root"),
        FlagSpec::value("rng"),
        FlagSpec::value("rnc"),
        FlagSpec::value("schematron"),
        FlagSpec::value("phase"),
    ];
    specs.extend_from_slice(global::FLAGS);
    specs
}

/// Runs `oxixml validate`.
pub fn run(
    args: &[String],
    stdin: &mut dyn Read,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> u8 {
    let specs = flags();
    let parsed = match args::parse(args, &specs) {
        Ok(parsed) => parsed,
        Err(error) => return report::usage_error(stderr, SUBCOMMAND, error),
    };
    if parsed.has("help") {
        let _ = write!(stdout, "{HELP}");
        return crate::exit::OK;
    }
    let globals = match global::extract(&parsed, global::Capabilities::DOCUMENT) {
        Ok(globals) => globals,
        Err(error) => return report::usage_error(stderr, SUBCOMMAND, error),
    };
    match parsed.count_present(&KIND_FLAGS) {
        0 => {
            return report::usage_error(
                stderr,
                SUBCOMMAND,
                "expected one of --xsd, --dtd, --rng, --rnc, --schematron",
            );
        }
        1 => {}
        _ => {
            return report::usage_error(
                stderr,
                SUBCOMMAND,
                "only one of --xsd, --dtd, --rng, --rnc, --schematron may be given",
            );
        }
    }
    if parsed.has("dtd-root") && !parsed.has("dtd") {
        return report::usage_error(stderr, SUBCOMMAND, "--dtd-root may only be used with --dtd");
    }
    if parsed.has("phase") && !parsed.has("schematron") {
        return report::usage_error(
            stderr,
            SUBCOMMAND,
            "--phase may only be used with --schematron",
        );
    }
    let input = match parsed.positionals() {
        [single] => single.as_str(),
        [] => return report::usage_error(stderr, SUBCOMMAND, "expected an input path"),
        _ => return report::usage_error(stderr, SUBCOMMAND, "expected exactly one input path"),
    };
    let kind = KIND_FLAGS
        .iter()
        .find(|name| parsed.has(name))
        .copied()
        .unwrap_or("?");
    report::info(
        stderr,
        globals.verbosity.is_verbose(),
        format!(
            "validating `{}` against --{kind}",
            io_util::display_path(input)
        ),
    );

    let outcome = execute(&parsed, input, &globals, stdin);
    globals
        .warnings
        .report(stderr, SUBCOMMAND, globals.verbosity.is_quiet());
    match outcome {
        Ok(diagnostics) => {
            for diagnostic in &diagnostics {
                let _ = writeln!(stdout, "{diagnostic}");
            }
            if diagnostics.is_empty() {
                if !globals.verbosity.is_quiet() {
                    let _ = writeln!(stdout, "{}: valid", io_util::display_path(input));
                }
                crate::exit::OK
            } else {
                if !globals.verbosity.is_quiet() {
                    let _ = writeln!(
                        stdout,
                        "{}: {} error(s)",
                        io_util::display_path(input),
                        diagnostics.len()
                    );
                }
                crate::exit::VALIDATION_FAILURE
            }
        }
        Err(message) => report::processing_error(stderr, SUBCOMMAND, message),
    }
}

fn execute(
    parsed: &args::Parsed,
    input: &str,
    globals: &global::Options,
    stdin: &mut dyn Read,
) -> Result<Vec<Diagnostic>, String> {
    let label = io_util::display_path(input).to_owned();
    let catalog = doc::load_catalog(globals, stdin)?;

    if let Some(dtd_path) = parsed.value("dtd") {
        let text = io_util::read_xml_text(input, stdin)
            .map_err(|error| format!("cannot read `{}`: {error}", io_util::display_path(input)))?;
        // What the DTD validates is a rewritten copy of the instance, whose prolog keeps only the
        // XML declaration and the internal subset, so the instance as given is checked first, by
        // the well-formedness constraints the other schema languages check, Namespaces in XML
        // included, and located in the file as given.
        doc::check_well_formed(input, &text)?;
        let text = with_inclusions(text, input, globals, catalog.as_ref())?;
        return validate_dtd::validate(DtdRun {
            dtd: dtd_path,
            input,
            text: &text,
            included: globals.xinclude,
            root: parsed.value("dtd-root"),
            base: globals.base.as_deref(),
            catalog,
        });
    }

    if parsed.has("xsd") {
        let document = doc::load_located_document(input, globals, catalog.as_ref(), stdin)?;
        return validate_xsd(
            &parsed.all_values("xsd"),
            &document,
            &label,
            catalog.as_ref(),
            stdin,
        );
    }

    if let Some(schema_path) = parsed.value("rng") {
        let document = doc::load_located_document(input, globals, catalog.as_ref(), stdin)?;
        return validate_relaxng(
            schema_path,
            false,
            &document,
            &label,
            catalog.as_ref(),
            stdin,
        );
    }

    if let Some(schema_path) = parsed.value("rnc") {
        let document = doc::load_located_document(input, globals, catalog.as_ref(), stdin)?;
        return validate_relaxng(
            schema_path,
            true,
            &document,
            &label,
            catalog.as_ref(),
            stdin,
        );
    }

    if let Some(schema_path) = parsed.value("schematron") {
        let text = io_util::read_xml_text(input, stdin)
            .map_err(|error| format!("cannot read `{}`: {error}", io_util::display_path(input)))?;
        // Schematron parses the instance itself, without every constraint of Namespaces in XML
        // and without saying where a problem is, so it is checked here first, as for --dtd.
        doc::check_well_formed(input, &text)?;
        let text = with_inclusions(text, input, globals, catalog.as_ref())?;
        let schema = compile_schematron(
            schema_path,
            parsed.value("phase"),
            catalog,
            &globals.warnings,
            stdin,
        )?;
        let base = globals
            .base
            .clone()
            .or_else(|| io_util::file_base_uri(input));
        return validate_schematron(&schema, &text, base, &label);
    }

    unreachable!("run() already checked that exactly one schema kind flag was given")
}

/// The text of the instance to validate: `text`, or what XInclude processing makes of it when that is
/// asked for.
fn with_inclusions(
    text: String,
    input: &str,
    globals: &global::Options,
    catalog: Option<&Catalogs>,
) -> Result<String, String> {
    if !globals.xinclude {
        return Ok(text);
    }
    let options = BuilderOptions::new().with_well_formedness_checks(true);
    doc::parse(&text, input, globals, catalog, &options).map(|document| document.to_xml())
}

// --- XML Schema ----------------------------------------------------------------------------

fn validate_xsd(
    schema_paths: &[&str],
    instance: &Document,
    label: &str,
    catalog: Option<&Catalogs>,
    stdin: &mut dyn Read,
) -> Result<Vec<Diagnostic>, String> {
    let mut set = SchemaSet::new().with_resolver(Box::new(
        catalog_support::SchemaCatalogResolver::new(catalog.cloned()),
    ));
    for schema_path in schema_paths {
        if *schema_path == io_util::STDIN {
            let text = io_util::read_xml_text(schema_path, stdin)
                .map_err(|error| format!("cannot read schema: {error}"))?;
            set.add_document(None, &text)
                .map_err(|error| format!("schema error: {error}"))?;
        } else {
            set.add_file(schema_path)
                .map_err(|error| format!("cannot read schema `{schema_path}`: {error}"))?;
        }
    }
    let schema = set
        .compile()
        .map_err(|error| format!("schema error: {error}"))?;
    let outcome = schema.validate_document(instance);
    Ok(outcome
        .errors
        .iter()
        .map(|error| {
            let diagnostic =
                Diagnostic::error(label, format!("{}: {}", error.path(), error.message()))
                    .with_code(error.code());
            match error.position() {
                // The position is 0-based; a diagnostic's line and column are 1-based.
                Some(position) => diagnostic.at(
                    position.line.saturating_add(1),
                    position.column.saturating_add(1),
                ),
                // Text that XInclude processing brought in.
                None => diagnostic,
            }
        })
        .collect())
}

// --- RELAX NG --------------------------------------------------------------------------------

fn validate_relaxng(
    schema_path: &str,
    compact: bool,
    instance: &Document,
    label: &str,
    catalog: Option<&Catalogs>,
    stdin: &mut dyn Read,
) -> Result<Vec<Diagnostic>, String> {
    let text = if compact {
        io_util::read_bytes(schema_path, stdin).and_then(|bytes| io_util::plain_text(&bytes, None))
    } else {
        io_util::read_xml_text(schema_path, stdin)
    }
    .map_err(|error| {
        format!(
            "cannot read schema `{}`: {error}",
            io_util::display_path(schema_path)
        )
    })?;
    let mut builder = RelaxNgBuilder::new().resolver(Box::new(
        catalog_support::RelaxNgCatalogResolver::new(catalog.cloned()),
    ));
    if let Some(base) = io_util::file_base_uri(schema_path) {
        builder = builder.base_uri(base);
    }
    let schema: RelaxNg = if compact {
        builder.compile_compact(&text)
    } else {
        builder.compile_xml(&text)
    }
    .map_err(|error| format!("schema error: {error}"))?;
    match schema.validate_document(instance) {
        Ok(()) => Ok(Vec::new()),
        Err(errors) => Ok(errors
            .iter()
            .map(|error| {
                // The position goes into the diagnostic's own `line:column` slot, so the
                // message is used without the position prefix `Display` would add.
                let diagnostic = Diagnostic::error(label, error.message());
                let position = error.position();
                if position.is_unknown() {
                    diagnostic
                } else {
                    diagnostic.at(u64::from(position.line), u64::from(position.column))
                }
            })
            .collect()),
    }
}

// --- Schematron --------------------------------------------------------------------------------

/// Compiles the schema at `schema_path` with the resolver of the documents it names. What compiles
/// but cannot be meant is a warning: it does not make the instance invalid.
fn compile_schematron(
    schema_path: &str,
    phase: Option<&str>,
    catalog: Option<Catalogs>,
    warnings: &report::Warnings,
    stdin: &mut dyn Read,
) -> Result<oxixml_schematron::Compiled, String> {
    let path = io_util::display_path(schema_path);
    let schema_text = io_util::read_xml_text(schema_path, stdin)
        .map_err(|error| format!("cannot read schema `{path}`: {error}"))?;
    let compiled = Schematron::compile(&schema_text, phase)
        .map_err(|error| format!("schema error: {error}"))?;
    for warning in compiled.warnings() {
        warnings.add(format!("schema `{path}`: {warning}"));
    }
    let directory = io_util::parent_dir(schema_path);
    Ok(
        compiled.with_document_resolver(Arc::new(catalog_support::SchematronDocuments::new(
            catalog, directory,
        ))),
    )
}

/// Validates `instance_text`, whose URI is `base`: the documents that a pattern's `documents`
/// attribute names are relative to it, or to the schema where there is none.
fn validate_schematron(
    schema: &oxixml_schematron::Compiled,
    instance_text: &str,
    base: Option<String>,
    label: &str,
) -> Result<Vec<Diagnostic>, String> {
    let mut options = ParseOptions::default();
    if let Some(base) = &base {
        options = options.document_uri(base);
    }
    let instance = Tree::parse_str_with(instance_text, options)
        .map_err(|error| format!("validation error: {error}"))?;
    let report = schema
        .validate_tree(&instance)
        .map_err(|error| format!("validation error: {error}"))?;
    let mut diagnostics = Vec::new();
    for pattern in &report.active_patterns {
        // A pattern with a `documents` attribute checks another document than the instance.
        let checked = pattern.document.as_deref().unwrap_or(label);
        let failed = pattern
            .fired_rules
            .iter()
            .flat_map(|rule| &rule.checks)
            .filter(|check| check.outcome == CheckOutcome::FailedAssert);
        for check in failed {
            let mut diagnostic =
                Diagnostic::error(checked, format!("{}: {}", check.location, check.message));
            if let Some(id) = &check.id {
                diagnostic = diagnostic.with_code(id.clone());
            }
            diagnostics.push(diagnostic);
        }
    }
    Ok(diagnostics)
}
