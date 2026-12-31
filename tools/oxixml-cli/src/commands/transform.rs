//! `oxixml transform` — apply an XSLT stylesheet to a source document.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

use oxixml_infoset::{AtomicValue, ParseOptions, Tree};
use oxixml_xslt::{Parameters, StaticOptions, Stylesheet, Transformation};

use crate::args::{self, FlagSpec};
use crate::catalog_support;
use crate::global;
use crate::io_util;
use crate::report;
use crate::result_documents::ResultDirectory;

use super::doc;

const HELP: &str = "\
oxixml transform — apply an XSLT stylesheet to a source document

USAGE:
    oxixml transform --xsl <STYLESHEET> [OPTIONS] <INPUT>

ARGUMENTS:
    <INPUT>    The source document to transform, or `-` to read it from stdin.

OPTIONS:
    --xsl <STYLESHEET>   The XSLT stylesheet to apply, or `-` to read it from stdin.
    --param <NAME=VALUE>  Binds a stylesheet parameter (as a string). May be repeated.
    --output <FILE>       Write the transformation result here instead of stdout.
    --result-documents <DIR>
                          Write the documents of xsl:result-document below this directory,
                           which is created if there is none. Their addresses are relative to
                           it, and one that leads out of it is refused. Files that exist are
                           replaced, except those that have been read. Without this option the
                           documents are not written, and a warning names each.
    --catalog <FILE>      Resolve xsl:include/xsl:import/document() through this OASIS XML
                           Catalog.
    --xinclude             Resolve <xi:include> elements in <INPUT> before transforming.
    --base <IRI>           The base IRI used to resolve relative references in <INPUT>.
    --quiet, --verbose     Control informational output on stderr; --quiet also suppresses
                            warnings and the text of xsl:message.
    -h, --help             Print this help and exit.

Every result is written in the encoding that the stylesheet states for it, and in UTF-8 where it
states none.

EXIT STATUS:
    0    the transformation completed and was written successfully.
    1    the command line was invalid.
    2    the stylesheet did not compile, the source did not parse, the transformation
         raised a dynamic error, or a result could not be written.
";

const SUBCOMMAND: &str = "transform";

fn flags() -> Vec<FlagSpec> {
    let mut specs = vec![
        FlagSpec::value("xsl"),
        FlagSpec::value("param"),
        FlagSpec::value("output"),
        FlagSpec::value("result-documents"),
    ];
    specs.extend_from_slice(global::FLAGS);
    specs
}

/// Runs `oxixml transform`.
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
    let Some(xsl_path) = parsed.value("xsl") else {
        return report::usage_error(stderr, SUBCOMMAND, "expected --xsl <STYLESHEET>");
    };
    let mut params = Vec::new();
    for raw in parsed.all_values("param") {
        match args::split_key_value(raw) {
            Ok((name, value)) => params.push((name.to_owned(), value.to_owned())),
            Err(message) => {
                return report::usage_error(stderr, SUBCOMMAND, format!("--param {message}"));
            }
        }
    }
    let result_documents = parsed.value("result-documents");
    if result_documents == Some(io_util::STDIN) {
        return report::usage_error(
            stderr,
            SUBCOMMAND,
            "--result-documents takes a directory, not `-`",
        );
    }
    let input = match parsed.positionals() {
        [single] => single.clone(),
        [] => return report::usage_error(stderr, SUBCOMMAND, "expected an input path"),
        _ => return report::usage_error(stderr, SUBCOMMAND, "expected exactly one input path"),
    };
    report::info(
        stderr,
        globals.verbosity.is_verbose(),
        format!(
            "applying `{}` to `{}` ({} parameter(s))",
            io_util::display_path(xsl_path),
            io_util::display_path(&input),
            params.len()
        ),
    );

    let run = Run {
        xsl_path,
        input: &input,
        params: &params,
        output: parsed.value("output"),
        result_documents,
        globals: &globals,
    };
    let outcome = run.execute(stdin, stdout, stderr);
    globals
        .warnings
        .report(stderr, SUBCOMMAND, globals.verbosity.is_quiet());
    match outcome {
        Ok(()) => crate::exit::OK,
        Err(message) => report::processing_error(stderr, SUBCOMMAND, message),
    }
}

/// What the command line asks for.
struct Run<'a> {
    xsl_path: &'a str,
    input: &'a str,
    params: &'a [(String, String)],
    output: Option<&'a str>,
    result_documents: Option<&'a str>,
    globals: &'a global::Options,
}

impl Run<'_> {
    fn execute(
        &self,
        stdin: &mut dyn Read,
        stdout: &mut dyn Write,
        stderr: &mut dyn Write,
    ) -> Result<(), String> {
        let globals = self.globals;
        let catalog = doc::load_catalog(globals, stdin)?;

        let xsl_text = doc::read_document_text(self.xsl_path, stdin)?;
        let stylesheet_dir = io_util::parent_dir(self.xsl_path);
        let resolver = Arc::new(
            catalog_support::XsltCatalogResolver::new(catalog.clone(), stylesheet_dir)
                .with_files(globals.files.clone()),
        );
        let mut static_options = StaticOptions::new().with_resolver(resolver);
        if let Some(base) = io_util::file_base_uri(self.xsl_path) {
            static_options = static_options.with_base_uri(base);
        }
        let compiled = Stylesheet::compile_str_with(&xsl_text, static_options)
            .map_err(|error| format!("stylesheet error: {error}"))?;

        let source_base = globals
            .base
            .clone()
            .or_else(|| io_util::file_base_uri(self.input));
        let tree = if globals.xinclude {
            let document = doc::load_document(self.input, globals, catalog.as_ref(), true, stdin)?;
            let mut options = ParseOptions::default();
            if let Some(base) = &source_base {
                options = options.document_uri(base.clone());
            }
            Tree::parse_str_with(&document.to_xml(), options).map_err(|error| {
                format!("cannot re-parse the XInclude-processed source: {error}")
            })?
        } else {
            let source_text = doc::read_document_text(self.input, stdin)?;
            let mut options = ParseOptions::default();
            if let Some(base) = &source_base {
                options = options.document_uri(base.clone());
            }
            Tree::parse_str_with(&source_text, options)
                .map_err(|error| format!("{}: {error}", io_util::display_path(self.input)))?
        };

        let mut parameters = Parameters::new();
        for (name, value) in self.params {
            parameters =
                parameters.with_parameter(name.clone(), AtomicValue::string(value.clone()));
        }
        let directory = self
            .result_documents
            .map(ResultDirectory::open)
            .transpose()?;
        if let Some(directory) = &directory {
            parameters = parameters.with_base_output_uri(directory.uri());
        }

        let outcome = compiled.transform_with(&tree.root(), &parameters);
        if !globals.verbosity.is_quiet() {
            let messages = match &outcome {
                Ok(transformation) => transformation.message_records(),
                Err(error) => match error.messages() {
                    // The message that ended the transformation is what the error says.
                    [others @ .., last]
                        if last.terminates() && error.message().contains(last.text()) =>
                    {
                        others
                    }
                    messages => messages,
                },
            };
            for message in messages {
                let _ = writeln!(stderr, "{}", message.text());
            }
        }
        let transformation = outcome.map_err(|error| format!("transformation error: {error}"))?;

        self.deliver(&transformation, directory.as_ref(), stdout, stderr)
    }

    /// Writes the results of `transformation`, each in the encoding that the stylesheet states.
    fn deliver(
        &self,
        transformation: &Transformation,
        directory: Option<&ResultDirectory>,
        stdout: &mut dyn Write,
        stderr: &mut dyn Write,
    ) -> Result<(), String> {
        let principal = transformation
            .output_properties()
            .encode(transformation.as_str())
            .map_err(|error| format!("cannot write output: {error}"))?;
        let results = transformation.secondary_results();
        if let Some(directory) = directory {
            let mut documents = Vec::with_capacity(results.len());
            for (position, (uri, text)) in results.iter().enumerate() {
                let bytes = match transformation.secondary_output_properties(position) {
                    Some(properties) => properties.encode(text),
                    None => Ok(text.as_bytes().to_vec()),
                };
                let bytes = bytes.map_err(|error| {
                    format!("cannot write the result document `{uri}`: {error}")
                })?;
                documents.push((uri.as_str(), bytes));
            }
            let read = &self.globals.files;
            let catalog = self.globals.catalog.as_deref();
            for input in [Some(self.input), Some(self.xsl_path), catalog] {
                if let Some(path) = input.filter(|path| *path != io_util::STDIN) {
                    read.add(Path::new(path));
                }
            }
            let output = self.output.map(|path| (path, principal.as_slice()));
            directory.write(&documents, output, read)?;
            report::info(
                stderr,
                self.globals.verbosity.is_verbose(),
                format!("wrote {} result document(s)", documents.len()),
            );
            if self.output.is_some() {
                return Ok(());
            }
        } else {
            for (uri, _) in results.iter().take(NAMED_IN_WARNINGS) {
                self.globals.warnings.add(format!(
                    "the result document `{uri}` is not written: name a directory with \
                     --result-documents"
                ));
            }
            if results.len() > NAMED_IN_WARNINGS {
                self.globals.warnings.add(format!(
                    "{} more result documents are not written",
                    results.len() - NAMED_IN_WARNINGS
                ));
            }
        }
        io_util::write_output(self.output, &principal, stdout)
            .map_err(|error| format!("cannot write output: {error}"))
    }
}

/// How many of the documents that are not written have a warning of their own.
const NAMED_IN_WARNINGS: usize = 10;
