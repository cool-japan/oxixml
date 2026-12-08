//! `oxixml validate` — validate an instance document against a DTD, an XML Schema, a RELAX NG
//! schema (XML or compact syntax) or a Schematron schema.

use std::io::{Read, Write};
use std::path::Path;

use oxixml_catalog::Catalog;
use oxixml_dom::Document;
use oxixml_dtd::{
    DocumentValidator, EntityResolver, ExternalKind, FilesystemResolver, ResolveRequest,
    ResolvedEntity, ResolverError,
};
use oxixml_relaxng::{RelaxNg, RelaxNgBuilder};
use oxixml_schema::SchemaSet;
use oxixml_schematron::Schematron;

use crate::args::{self, FlagSpec};
use crate::catalog_support;
use crate::diagnostics::Diagnostic;
use crate::global;
use crate::io_util;
use crate::report;

use super::doc;

const HELP: &str = "\
oxixml validate — validate an XML document against a schema

USAGE:
    oxixml validate --xsd <SCHEMA>... [OPTIONS] <INPUT>
    oxixml validate --dtd <DTD> [OPTIONS] <INPUT>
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
                            instance declares is kept. Files are read from below the
                            directory of the DTD for the DTD, and from below that of the
                            instance for its internal subset; an instance read from stdin
                            has no directory, and the files its internal subset names are
                            not read.
    --rng <SCHEMA>         Validate against a RELAX NG schema in the XML syntax.
    --rnc <SCHEMA>         Validate against a RELAX NG schema in the compact syntax.
    --schematron <SCHEMA>  Validate against a Schematron schema.
    --phase <NAME>         The Schematron phase to activate (only with --schematron).
    --catalog <FILE>       Resolve external references through this OASIS XML Catalog.
    --xinclude              Resolve <xi:include> elements in <INPUT> before validating.
    --base <IRI>            The base IRI used to resolve relative references.
    --quiet, --verbose      Control informational output on stderr.
    -h, --help              Print this help and exit.

Exactly one of --xsd, --dtd, --rng, --rnc or --schematron must be given. Every failed
constraint is printed to stdout as a structured diagnostic. An input that is not well-formed
is reported on stderr instead: at `<path>:<line>:<col>` when the problem is in its own text;
a problem found inside an entity it refers to, and one in a DTD or schema, are reported with
the line and column where they were found, when known, and without the path.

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

    match execute(&parsed, input, &globals, stdin) {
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
        return validate_dtd(dtd_path, input, &text, &label);
    }

    if parsed.has("xsd") {
        // The diagnostics of XML Schema validation name a path rather than a line and column,
        // so positions are recorded only to locate input that is not well-formed.
        let document = doc::load_document_locating_errors(input, globals, catalog.as_ref(), stdin)?;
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
        return validate_schematron(schema_path, parsed.value("phase"), &text, &label, stdin);
    }

    unreachable!("run() already checked that exactly one schema kind flag was given")
}

// --- XML Schema ----------------------------------------------------------------------------

fn validate_xsd(
    schema_paths: &[&str],
    instance: &Document,
    label: &str,
    catalog: Option<&Catalog>,
    stdin: &mut dyn Read,
) -> Result<Vec<Diagnostic>, String> {
    let mut set = SchemaSet::new().with_resolver(Box::new(
        catalog_support::SchemaCatalogResolver::new(catalog.cloned()),
    ));
    for schema_path in schema_paths {
        if *schema_path == io_util::STDIN {
            let text = io_util::read_string(schema_path, stdin)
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
            Diagnostic::error(label, format!("{}: {}", error.path(), error.message()))
                .with_code(error.code())
        })
        .collect())
}

// --- DTD -------------------------------------------------------------------------------------

fn validate_dtd(
    dtd_path: &str,
    input: &str,
    instance_text: &str,
    label: &str,
) -> Result<Vec<Diagnostic>, String> {
    if dtd_path == io_util::STDIN {
        return Err("--dtd cannot be `-`: the external DTD must be a real file".to_owned());
    }
    let dtd_path = Path::new(dtd_path);
    if !dtd_path.is_file() {
        return Err(format!("cannot read `{}`: not a file", dtd_path.display()));
    }
    let directory = dtd_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = dtd_path
        .file_name()
        .ok_or_else(|| format!("`{}` has no file name", dtd_path.display()))?
        .to_string_lossy()
        .into_owned();
    if file_name.contains('"') {
        return Err(format!(
            "`{}` cannot be used as a SYSTEM identifier (its name contains a `\"`)",
            dtd_path.display()
        ));
    }

    // The entities the instance's internal subset declares are read from the instance's
    // directory, against which their relative system identifiers resolve. An instance read from
    // stdin has no directory: what its internal subset names is not read.
    let instance = Path::new(input);
    let (instance_directory, instance_name) = if input == io_util::STDIN {
        (None, "-".to_owned())
    } else {
        (
            Some(
                instance
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new(".")),
            ),
            instance.file_name().map_or_else(
                || "-".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            ),
        )
    };

    let root_name = document_element_name(instance_text)?;
    let injected = inject_doctype(instance_text, &root_name, &file_name)?;
    let resolver = DtdAndInstanceFiles {
        dtd: FilesystemResolver::new(directory),
        instance: instance_directory.map(FilesystemResolver::new),
    };
    let mut validator = DocumentValidator::new().with_resolver(Box::new(resolver));
    let report = validator
        .validate_str_with_base(&injected, Some(&format!("{INSTANCE_BASE}{instance_name}")))
        .map_err(|error| format!("{error}"))?;
    Ok(report
        .errors()
        .iter()
        .map(|error| Diagnostic::error(label, error.to_string()))
        .collect())
}

/// The beginning of the base of an entity read from the directory of the DTD given.
const DTD_BASE: &str = "dtd:";

/// The beginning of the base of the instance, and of an entity read from its directory.
const INSTANCE_BASE: &str = "instance:";

/// Reads what the DTD given refers to from below its directory, and what the instance's internal
/// subset refers to from below the instance's, as each would be read were the DTD the instance's
/// own external subset: a relative system identifier is resolved against the file that holds it,
/// and nothing outside the two directories is read. The base of each entity read records which
/// directory it came from. An instance read from stdin has no directory, and nothing its
/// internal subset names is read.
struct DtdAndInstanceFiles {
    /// Reads below the directory of the DTD.
    dtd: FilesystemResolver,
    /// Reads below the directory of the instance, when it has one.
    instance: Option<FilesystemResolver>,
}

impl EntityResolver for DtdAndInstanceFiles {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        let (resolver, tag, base) = match request.base {
            // The external subset the injected declaration names is the DTD given.
            _ if request.kind == ExternalKind::Subset => (Some(&mut self.dtd), DTD_BASE, None),
            Some(base) => match base.strip_prefix(DTD_BASE) {
                Some(base) => (Some(&mut self.dtd), DTD_BASE, Some(base)),
                None => (
                    self.instance.as_mut(),
                    INSTANCE_BASE,
                    base.strip_prefix(INSTANCE_BASE),
                ),
            },
            None => (self.instance.as_mut(), INSTANCE_BASE, None),
        };
        // The error names the entity already: the reason says why its file is not looked for.
        let Some(resolver) = resolver else {
            return Err(ResolverError::Unavailable(
                "the document came from standard input, which has no directory for the files \
                 its internal subset names"
                    .to_owned(),
            ));
        };
        let mut resolved = resolver.resolve(&ResolveRequest { base, ..*request })?;
        resolved.base = resolved.base.map(|base| format!("{tag}{base}"));
        Ok(resolved)
    }
}

/// Reads just far enough into `text` to find the qualified name of the document element.
fn document_element_name(text: &str) -> Result<String, String> {
    use oxixml_xml::events::Event;
    use oxixml_xml::reader::Reader;

    let mut reader = Reader::from_str(text);
    loop {
        match reader
            .read_event()
            .map_err(|error| format!("cannot read the document element: {error}"))?
        {
            Event::Start(start) | Event::Empty(start) => {
                return std::str::from_utf8(start.name().as_ref())
                    .map(str::to_owned)
                    .map_err(|error| error.to_string());
            }
            Event::Eof => return Err("the document has no element".to_owned()),
            _ => {}
        }
    }
}

/// Rewrites `text` so that the DTD named by `system_id` takes the place of its external subset:
/// its document type declaration becomes `<!DOCTYPE root_name SYSTEM "system_id">`, holding the
/// internal subset the document has, if any, unchanged. What the internal subset declares stays
/// internal, so that the document's references to the entities declared there, and its
/// `standalone` declaration, mean what they meant; only the external subset the document names,
/// if any, is replaced. This is what lets [`DocumentValidator`] — which reads the DTD from the
/// document's own declaration — validate against a DTD supplied on the command line.
///
/// The declaration takes the place of what lies between the XML declaration and the document
/// element, comments and processing instructions included, keeping the lines of the document, so
/// that a line the validator reports is a line of the document as given; the internal subset and
/// the document element keep their columns too where a line break precedes them in the text
/// replaced.
fn inject_doctype(text: &str, root_name: &str, system_id: &str) -> Result<String, String> {
    use oxixml_xml::events::Event;
    use oxixml_xml::reader::Reader;

    // The reader would skip a byte order mark without counting it in its offsets, so it is
    // given the text after the mark, which its offsets then index; the mark is put back in
    // front of the rewritten document.
    let (mark, body) = match text.strip_prefix('\u{feff}') {
        Some(body) => ("\u{feff}", body),
        None => ("", text),
    };
    let offset = |position: u64| usize::try_from(position).unwrap_or(usize::MAX);
    let mut reader = Reader::from_str(body);
    let mut prolog_end = 0_usize;
    // Where the `[` and the `]` around the internal subset are.
    let mut subset: Option<(usize, usize)> = None;
    loop {
        let position_before = offset(reader.buffer_position());
        match reader
            .read_event()
            .map_err(|error| format!("cannot read the document prolog: {error}"))?
        {
            Event::Decl(_) => prolog_end = offset(reader.buffer_position()),
            Event::DocType(_) => {
                let declaration = body
                    .get(position_before..offset(reader.buffer_position()))
                    .ok_or("cannot find the document type declaration")?;
                subset = internal_subset(declaration)
                    .map(|(open, close)| (position_before + open, position_before + close));
            }
            Event::Start(_) | Event::Empty(_) => {
                let (Some(prefix), Some(suffix)) =
                    (body.get(..prolog_end), body.get(position_before..))
                else {
                    return Err("cannot find where the document prolog ends".to_owned());
                };
                let mut rewritten =
                    format!("{mark}{prefix}<!DOCTYPE {root_name} SYSTEM \"{system_id}\"");
                let mut dropped_from = prolog_end;
                if let Some((open, close)) = subset {
                    let (Some(before), Some(kept)) =
                        (body.get(prolog_end..open), body.get(open..=close))
                    else {
                        return Err("cannot find the internal subset".to_owned());
                    };
                    rewritten.push_str(&layout(before, " "));
                    rewritten.push_str(kept);
                    dropped_from = close + 1;
                }
                let after = body
                    .get(dropped_from..position_before)
                    .ok_or("cannot find where the document prolog ends")?;
                rewritten.push('>');
                rewritten.push_str(&layout(after, ""));
                rewritten.push_str(suffix);
                return Ok(rewritten);
            }
            Event::Eof => return Err("the document has no element".to_owned()),
            _ => {}
        }
    }
}

/// The white space that stands for `dropped`, text taken out of the document, so that what
/// follows it stays on its line and in its column: a line break for each of its own (`CRLF`
/// counting as one), then as many spaces as there were characters after the last; or
/// `same_line`, when it holds no line break.
fn layout(dropped: &str, same_line: &str) -> String {
    let breaks = dropped.replace("\r\n", "\n").matches(['\n', '\r']).count();
    match dropped.rfind(['\n', '\r']) {
        Some(last) => {
            let column = dropped
                .get(last + 1..)
                .map_or(0, |line| line.chars().count());
            format!("{}{}", "\n".repeat(breaks), " ".repeat(column))
        }
        None => same_line.to_owned(),
    }
}

/// Where, in `declaration`, a whole well-formed document type declaration, the `[` and the `]`
/// around its internal subset are, if it has one:
///
/// ```text
/// doctypedecl ::= '<!DOCTYPE' S Name (S ExternalID)? S? ('[' intSubset ']' S?)? '>'
/// ExternalID  ::= 'SYSTEM' S SystemLiteral | 'PUBLIC' S PubidLiteral S SystemLiteral
/// ```
fn internal_subset(declaration: &str) -> Option<(usize, usize)> {
    let is_space = |character: char| matches!(character, ' ' | '\t' | '\r' | '\n');
    let skip_space = |at: usize| {
        declaration.get(at..).map_or(at, |rest| {
            at + rest.len() - rest.trim_start_matches(is_space).len()
        })
    };
    // A literal, whose quotes may enclose a `[`.
    let skip_literal = |at: usize| {
        let rest = declaration.get(at..)?;
        let quote = rest
            .chars()
            .next()
            .filter(|quote| matches!(quote, '"' | '\''))?;
        let end = rest.get(1..)?.find(quote)?;
        Some(at + end + 2)
    };
    declaration.strip_prefix("<!DOCTYPE")?;
    let mut at = skip_space("<!DOCTYPE".len());
    let name_length = declaration
        .get(at..)?
        .find(|character: char| is_space(character) || matches!(character, '[' | '>'))?;
    at = skip_space(at + name_length);
    let rest = declaration.get(at..)?;
    if rest.starts_with("SYSTEM") {
        at = skip_literal(skip_space(at + "SYSTEM".len()))?;
    } else if rest.starts_with("PUBLIC") {
        at = skip_literal(skip_space(at + "PUBLIC".len()))?;
        at = skip_literal(skip_space(at))?;
    }
    at = skip_space(at);
    if !declaration.get(at..)?.starts_with('[') {
        return None;
    }
    let close = declaration.rfind(']').filter(|close| *close > at)?;
    Some((at, close))
}

// --- RELAX NG --------------------------------------------------------------------------------

fn validate_relaxng(
    schema_path: &str,
    compact: bool,
    instance: &Document,
    label: &str,
    catalog: Option<&Catalog>,
    stdin: &mut dyn Read,
) -> Result<Vec<Diagnostic>, String> {
    let text = io_util::read_string(schema_path, stdin).map_err(|error| {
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

fn validate_schematron(
    schema_path: &str,
    phase: Option<&str>,
    instance_text: &str,
    label: &str,
    stdin: &mut dyn Read,
) -> Result<Vec<Diagnostic>, String> {
    let schema_text = io_util::read_string(schema_path, stdin).map_err(|error| {
        format!(
            "cannot read schema `{}`: {error}",
            io_util::display_path(schema_path)
        )
    })?;
    let compiled = Schematron::compile(&schema_text, phase)
        .map_err(|error| format!("schema error: {error}"))?;
    let report = compiled
        .validate(instance_text)
        .map_err(|error| format!("validation error: {error}"))?;
    Ok(report
        .failed_asserts()
        .map(|check| {
            let mut diagnostic =
                Diagnostic::error(label, format!("{}: {}", check.location, check.message));
            if let Some(id) = &check.id {
                diagnostic = diagnostic.with_code(id.clone());
            }
            diagnostic
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_element_name_finds_a_prefixed_root() {
        let name = document_element_name(r#"<?xml version="1.0"?><a:root xmlns:a="urn:x"/>"#)
            .expect("finds the root");
        assert_eq!(name, "a:root");
    }

    #[test]
    fn inject_doctype_replaces_the_external_subset_and_keeps_the_internal_one() {
        let injected = inject_doctype(
            "<?xml version=\"1.0\" standalone=\"yes\"?><!DOCTYPE old SYSTEM \"old[1].dtd\" \
             [<!ENTITY x \"]y\">]><root/>",
            "root",
            "external.dtd",
        )
        .expect("injects");
        assert_eq!(
            injected,
            "<?xml version=\"1.0\" standalone=\"yes\"?><!DOCTYPE root SYSTEM \"external.dtd\" \
             [<!ENTITY x \"]y\">]><root/>"
        );
        let public = inject_doctype(
            "<!DOCTYPE r PUBLIC '-//A//B' 'r.dtd'[<!ELEMENT r ANY>] ><r/>",
            "r",
            "s.dtd",
        )
        .expect("injects");
        assert_eq!(
            public,
            "<!DOCTYPE r SYSTEM \"s.dtd\" [<!ELEMENT r ANY>]><r/>"
        );
    }

    #[test]
    fn inject_doctype_drops_a_declaration_without_an_internal_subset() {
        let injected = inject_doctype(
            "<?xml version=\"1.0\"?><!DOCTYPE old SYSTEM \"old.dtd\"><root/>",
            "root",
            "external.dtd",
        )
        .expect("injects");
        assert_eq!(
            injected,
            "<?xml version=\"1.0\"?><!DOCTYPE root SYSTEM \"external.dtd\"><root/>"
        );
    }

    #[test]
    fn inject_doctype_works_without_a_prolog() {
        let injected = inject_doctype("<root/>", "root", "external.dtd").expect("injects");
        assert_eq!(injected, "<!DOCTYPE root SYSTEM \"external.dtd\"><root/>");
    }

    #[test]
    fn inject_doctype_keeps_the_lines_of_the_document() {
        let injected = inject_doctype(
            "<?xml version=\"1.0\"?>\r\n<!-- c -->\n<!DOCTYPE old\n  [\n<!ENTITY x \"y\">\n]\n>\n  <root>\n</root>",
            "root",
            "external.dtd",
        )
        .expect("injects");
        assert_eq!(
            injected,
            "<?xml version=\"1.0\"?><!DOCTYPE root SYSTEM \"external.dtd\"\n\n\n  [\n<!ENTITY x \"y\">\n]>\n\n  <root>\n</root>"
        );
        let without_subset = inject_doctype(
            "<?xml version=\"1.0\"?>\r\n<!DOCTYPE old SYSTEM 'o.dtd'>\n  <root>\n</root>",
            "root",
            "external.dtd",
        )
        .expect("injects");
        assert_eq!(
            without_subset,
            "<?xml version=\"1.0\"?><!DOCTYPE root SYSTEM \"external.dtd\">\n\n  <root>\n</root>"
        );
    }
}
