//! `oxixml validate --dtd`: validating an instance against a DTD given on the command line, which
//! takes the place of the external subset the instance names.

use std::path::{Component, Path, PathBuf};

use oxixml_catalog::Catalog;
use oxixml_dtd::{
    DocumentValidator, EntityResolver, ExternalKind, FilesystemResolver, ResolveRequest,
    ResolvedEntity, ResolverError,
};
use oxixml_iri::{Iri, IriRef};

use crate::catalog_support::uri_to_path;
use crate::diagnostics::Diagnostic;
use crate::io_util;
use crate::well_formed::internal_subset;

/// What `--dtd` validates, and where the files it needs are.
pub struct DtdRun<'a> {
    /// The DTD, as given on the command line.
    pub dtd: &'a str,
    /// The instance, as given on the command line.
    pub input: &'a str,
    /// Its text, well-formed.
    pub text: &'a str,
    /// Whether `text` is what XInclude processing made of the instance, so that no line of it is
    /// one of the instance.
    pub included: bool,
    /// `--dtd-root`: the directory below which all files are read.
    pub root: Option<&'a str>,
    /// `--base`: the base IRI of the instance.
    pub base: Option<&'a str>,
    pub catalog: Option<Catalog>,
}

/// Validates as `run` says.
///
/// # Errors
///
/// A human-readable message when the DTD or the instance cannot be read.
pub fn validate(run: DtdRun<'_>) -> Result<Vec<Diagnostic>, String> {
    if run.dtd == io_util::STDIN {
        return Err("--dtd cannot be `-`: the external DTD must be a real file".to_owned());
    }
    let dtd_path = Path::new(run.dtd);
    if !dtd_path.is_file() {
        return Err(format!("cannot read `{}`: not a file", dtd_path.display()));
    }
    let root = run
        .root
        .map(|root| {
            std::fs::canonicalize(root)
                .ok()
                .filter(|root| root.is_dir())
                .ok_or_else(|| format!("--dtd-root: `{root}` is not a directory"))
        })
        .transpose()?;

    let dtd = Place::of_file(dtd_path)
        .ok_or_else(|| format!("`{}` has no file name", dtd_path.display()))?;
    let dtd = match &root {
        None => dtd,
        Some(root) => dtd.below(root).ok_or_else(|| {
            format!(
                "`{}` is not below the directory --dtd-root names",
                dtd_path.display()
            )
        })?,
    };
    if dtd.name.contains('"') {
        return Err(format!(
            "`{}` cannot be used as a SYSTEM identifier (its name contains a `\"`)",
            dtd_path.display()
        ));
    }

    // The entities the instance's internal subset declares are read from the instance's
    // directory, or from that of --base, against which their relative system identifiers resolve.
    // An instance read from stdin has no directory of its own.
    let instance = match run.base {
        Some(base) => {
            let iri = Iri::parse(base).map_err(|error| format!("--base: {error}"))?;
            (iri.scheme() == "file").then(|| Place::of_base(&uri_to_path(base, Path::new("."))))
        }
        None if run.input == io_util::STDIN => None,
        None => Place::of_file(Path::new(run.input)),
    };
    // Not below --dtd-root, the instance keeps its own directory.
    let instance = instance.map(|place| {
        root.as_deref()
            .and_then(|root| place.below(root))
            .unwrap_or(place)
    });

    let document = with_external_subset(run.text, &dtd.name)?;
    let instance_base = instance.as_ref().map_or_else(
        || NO_DIRECTORY.to_owned(),
        |place| tagged(INSTANCE, &place.name),
    );
    let mut files = Files {
        dtd: dtd.name,
        directories: vec![Directory::new(dtd.directory)],
        base: run.base.map(str::to_owned),
        catalog: run.catalog,
    };
    files
        .directories
        .extend(instance.map(|place| Directory::new(place.directory)));

    let mut validator = DocumentValidator::new().with_resolver(Box::new(files));
    let report = validator
        .validate_str_with_base(&document, Some(&instance_base))
        .map_err(|error| match &error {
            // Not a line of the instance, unless it is one of an entity.
            oxixml_dtd::Error::Dtd(error) if run.included && error.entity_stack().is_empty() => {
                error.kind().to_string()
            }
            error => error.to_string(),
        })?;
    let label = io_util::display_path(run.input);
    Ok(report
        .errors()
        .iter()
        .map(|error| {
            let message = if run.included {
                error.kind().to_string()
            } else {
                error.to_string()
            };
            Diagnostic::error(label, message)
        })
        .collect())
}

/// A directory, and the path of a file relative to it with `/` between the segments.
#[derive(Debug, PartialEq, Eq)]
struct Place {
    directory: PathBuf,
    name: String,
}

impl Place {
    /// The directory a file is in, and its name.
    fn of_file(path: &Path) -> Option<Self> {
        Some(Self {
            directory: path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
            name: path.file_name()?.to_string_lossy().into_owned(),
        })
    }

    /// The directory against which a reference with the base `path` is resolved: that `path` names
    /// when it ends with a `/`, and else the one it is in.
    fn of_base(path: &Path) -> Self {
        let is_directory = path
            .to_string_lossy()
            .ends_with(['/', std::path::MAIN_SEPARATOR]);
        let directory = Self {
            directory: path.to_path_buf(),
            name: String::new(),
        };
        if is_directory {
            directory
        } else {
            Self::of_file(path).unwrap_or(directory)
        }
    }

    /// The same file, relative to `root`, a canonical path; `None` when it is not below it.
    fn below(&self, root: &Path) -> Option<Self> {
        let directory = std::fs::canonicalize(&self.directory).ok()?;
        let segments: Vec<String> = directory
            .strip_prefix(root)
            .ok()?
            .components()
            .map(|segment| segment.as_os_str().to_string_lossy().into_owned())
            .chain([self.name.clone()])
            .collect();
        Some(Self {
            directory: root.to_path_buf(),
            name: segments.join("/"),
        })
    }
}

/// A directory files are read below.
struct Directory {
    path: PathBuf,
    resolver: FilesystemResolver,
}

impl Directory {
    fn new(path: PathBuf) -> Self {
        Self {
            resolver: FilesystemResolver::new(path.clone()),
            path,
        }
    }
}

/// Which of [`Files::directories`] the DTD is read from, and which the instance.
const DTD: usize = 0;
const INSTANCE: usize = 1;

/// The base of an instance that has no directory.
const NO_DIRECTORY: &str = "-:";

/// The base of the file `name` in the directory `index`.
fn tagged(index: usize, name: &str) -> String {
    format!("{index}:{name}")
}

/// Reads what the DTD given refers to from below its directory, and what the instance's internal
/// subset refers to from below the instance's, as each would be read were the DTD the instance's
/// own external subset: a relative system identifier is resolved against the file that holds it,
/// and nothing outside the two directories is read, except a file the catalog names, and what that
/// refers to from below the directory it is in. The base of each entity read records which
/// directory it came from.
struct Files {
    /// The DTD given, in the directory [`DTD`].
    dtd: String,
    /// The directory of the DTD, that of the instance if it has one, and those of the files the
    /// catalog named.
    directories: Vec<Directory>,
    /// The base IRI given for the instance.
    base: Option<String>,
    catalog: Option<Catalog>,
}

impl Files {
    /// The directory and the name in it that `base` records.
    fn located<'b>(&self, base: Option<&'b str>) -> Option<(usize, &'b str)> {
        let (index, name) = base?.split_once(':')?;
        let index = index.parse().ok()?;
        (index < self.directories.len()).then_some((index, name))
    }

    /// `system_id` in absolute form, resolved against the entity that holds it.
    fn absolute(&self, system_id: &str, place: Option<(usize, &str)>) -> Option<String> {
        let base = match (place, &self.base) {
            (None | Some((INSTANCE, _)), Some(base)) => base.clone(),
            (Some((index, name)), _) => {
                let path = self.directories.get(index)?.path.join(name);
                io_util::path_to_file_uri(&std::path::absolute(path).ok()?)
            }
            (None, None) => return None,
        };
        let reference = IriRef::parse(system_id).ok()?;
        let resolved = Iri::parse(base).ok()?.resolve(&reference).ok()?;
        Some(resolved.as_str().to_owned())
    }

    /// What the catalog gives for an external identifier: for the system identifier in absolute
    /// form, as XML Catalogs 1.1 §7.1.1 asks for it, or else as written.
    fn in_catalog(
        &self,
        request: &ResolveRequest<'_>,
        place: Option<(usize, &str)>,
    ) -> Option<String> {
        let catalog = self.catalog.as_ref()?;
        let look_up = |system_id: &str| match request.public_id {
            Some(public_id) => catalog.resolve_public(public_id, Some(system_id)),
            None => catalog.resolve_system(system_id),
        };
        self.absolute(request.system_id, place)
            .and_then(|absolute| look_up(&absolute))
            .or_else(|| look_up(request.system_id))
    }

    /// Reads `system_id` from the directory `index`.
    fn read(
        &mut self,
        index: usize,
        base: Option<&str>,
        system_id: &str,
        request: &ResolveRequest<'_>,
    ) -> Result<ResolvedEntity, ResolverError> {
        let directory = self
            .directories
            .get_mut(index)
            .ok_or_else(|| ResolverError::Unavailable("its directory is not known".to_owned()))?;
        let mut resolved = directory.resolver.resolve(&ResolveRequest {
            base,
            system_id,
            ..*request
        })?;
        resolved.base = resolved.base.map(|name| tagged(index, &name));
        Ok(resolved)
    }
}

impl EntityResolver for Files {
    fn resolve(&mut self, request: &ResolveRequest<'_>) -> Result<ResolvedEntity, ResolverError> {
        // The external subset the declaration put into the document names is the DTD given.
        if request.kind == ExternalKind::Subset {
            let dtd = self.dtd.clone();
            return self.read(DTD, None, &dtd, request);
        }
        let place = self.located(request.base);
        if let Some(uri) = self.in_catalog(request, place) {
            if Iri::parse(uri.as_str()).is_ok_and(|iri| iri.scheme() != "file") {
                return Err(ResolverError::Unavailable(format!(
                    "the catalog gives `{uri}` for it, which is not a file"
                )));
            }
            let path = uri_to_path(&uri, Path::new("."));
            // An entry that rewrites a prefix keeps the rest of the identifier, which the document
            // chose: a `..` there, `%2e%2e` or behind a `%2f` when the identifier was resolved,
            // would lead out of the directory the catalog names.
            if path.components().any(|part| part == Component::ParentDir) {
                return Err(ResolverError::Unavailable(format!(
                    "the catalog gives `{uri}` for it, which has a `..` in its path"
                )));
            }
            let Some(target) = Place::of_file(&path) else {
                return Err(ResolverError::Unavailable(format!(
                    "the catalog gives `{uri}` for it, which names no file"
                )));
            };
            let index = self
                .directories
                .iter()
                .skip(INSTANCE + 1)
                .position(|directory| directory.path == target.directory)
                .map_or(self.directories.len(), |found| found + INSTANCE + 1);
            if index == self.directories.len() {
                self.directories.push(Directory::new(target.directory));
            }
            return self.read(index, None, &target.name, request);
        }
        match place {
            Some((index, name)) => self.read(index, Some(name), request.system_id, request),
            // The error names the entity already: the reason says why its file is not looked for.
            None => Err(ResolverError::Unavailable(
                if self.base.is_some() {
                    "the base given is no `file:` IRI, and no catalog names a file for it"
                } else {
                    "the document came from standard input, which has no directory for the files \
                     its internal subset names"
                }
                .to_owned(),
            )),
        }
    }
}

/// Gives `text` the external subset `system_id`, by [`inject_doctype`].
///
/// The declaration keeps the name the document's own has, which the document element must match (XML
/// 1.0 §2.8, VC: Root Element Type). A document without one has no name to match, and is given that
/// of its document element.
fn with_external_subset(text: &str, system_id: &str) -> Result<String, String> {
    let name = match declared_name(text)? {
        Some(name) => name,
        None => document_element_name(text)?,
    };
    inject_doctype(text, &name, system_id)
}

/// The name in the document type declaration of `text`, if it has one.
fn declared_name(text: &str) -> Result<Option<String>, String> {
    use oxixml_xml::events::Event;
    use oxixml_xml::reader::Reader;

    let mut reader = Reader::from_str(text);
    loop {
        match reader
            .read_event()
            .map_err(|error| format!("cannot read the document prolog: {error}"))?
        {
            Event::DocType(declaration) => {
                let content =
                    std::str::from_utf8(&declaration).map_err(|error| error.to_string())?;
                return Ok(content
                    .trim_start()
                    .split([' ', '\t', '\r', '\n', '['])
                    .next()
                    .map(str::to_owned));
            }
            Event::Start(_) | Event::Empty(_) | Event::Eof => return Ok(None),
            _ => {}
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_element_name_finds_a_prefixed_root() {
        let name = document_element_name(r#"<?xml version="1.0"?><a:root xmlns:a="urn:x"/>"#)
            .expect("finds the root");
        assert_eq!(name, "a:root");
    }

    /// XML 1.0 §2.8, VC: Root Element Type.
    #[test]
    fn the_declared_name_stays_and_a_document_without_one_gets_its_element() {
        for (text, expected) in [
            (
                "<!DOCTYPE a\n[<!ELEMENT a ANY>]><b/>",
                "<!DOCTYPE a SYSTEM \"x.dtd\"\n[<!ELEMENT a ANY>]><b/>",
            ),
            ("<!DOCTYPE a[]><b/>", "<!DOCTYPE a SYSTEM \"x.dtd\" []><b/>"),
            ("<b/>", "<!DOCTYPE b SYSTEM \"x.dtd\"><b/>"),
        ] {
            assert_eq!(
                with_external_subset(text, "x.dtd").as_deref(),
                Ok(expected),
                "{text}"
            );
        }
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
