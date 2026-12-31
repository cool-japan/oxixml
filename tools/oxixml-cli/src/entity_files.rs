//! Where the external subset of a DTD and the external entities of a document are read from: below
//! the directories given for them, and wherever `--catalog` says, but nowhere else.

use std::path::{Component, Path, PathBuf};

use oxixml_dtd::{
    EntityResolver, ExternalKind, FilesystemResolver, ResolveRequest, ResolvedEntity, ResolverError,
};
use oxixml_iri::{Iri, IriRef};

use crate::catalog_support::{Catalogs, uri_to_path};
use crate::io_util;

/// A directory, and the path of a file relative to it with `/` between the segments.
#[derive(Debug, PartialEq, Eq)]
pub struct Place {
    pub directory: PathBuf,
    pub name: String,
}

impl Place {
    /// The directory a file is in, and its name.
    pub fn of_file(path: &Path) -> Option<Self> {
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
    pub fn of_base(path: &Path) -> Self {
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
    pub fn below(&self, root: &Path) -> Option<Self> {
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
pub struct Files {
    /// The DTD given, in the directory [`DTD`]. Without one, the external subset is that which the
    /// instance names, and an entity like any other.
    dtd: Option<String>,
    /// The directory of the DTD given and that of the instance, if there are such, and those of the
    /// files the catalog named.
    directories: Vec<Option<Directory>>,
    /// The base IRI of the instance, against which the catalog is asked for its references.
    base: Option<String>,
    catalog: Option<Catalogs>,
    /// Why there is no directory for a file that the instance refers to.
    no_directory: &'static str,
}

impl Files {
    /// For an instance to validate against `dtd`: `base` is the base IRI given for it.
    pub fn with_dtd(
        dtd: Place,
        instance: Option<Place>,
        base: Option<String>,
        catalog: Option<Catalogs>,
    ) -> Self {
        Self {
            no_directory: if base.is_some() {
                "the base given is no `file:` IRI, and no catalog names a file for it"
            } else {
                "the document came from standard input, which has no directory for the files its \
                 internal subset names"
            },
            dtd: Some(dtd.name),
            directories: vec![
                Some(Directory::new(dtd.directory)),
                instance.map(|place| Directory::new(place.directory)),
            ],
            base,
            catalog,
        }
    }

    /// For a document of which only the catalog says where the files are that it refers to; `base`
    /// is its base IRI.
    pub fn of_catalog(base: Option<String>, catalog: Option<Catalogs>) -> Self {
        Self {
            no_directory: "no --catalog names a file for it",
            dtd: None,
            directories: vec![None, None],
            base,
            catalog,
        }
    }

    /// What tells the resolver that a reference is in the document `instance`: the base to parse
    /// its document type declaration with.
    pub fn base_of(instance: Option<&Place>) -> String {
        instance.map_or_else(
            // The base of an instance that has no directory.
            || "-:".to_owned(),
            |place| tagged(INSTANCE, &place.name),
        )
    }

    /// The directory and the name in it that `base` records.
    fn located<'b>(&self, base: Option<&'b str>) -> Option<(usize, &'b str)> {
        let (index, name) = base?.split_once(':')?;
        let index = index.parse().ok()?;
        let known = matches!(self.directories.get(index), Some(Some(_)));
        known.then_some((index, name))
    }

    /// `system_id` in absolute form, resolved against the entity that holds it.
    fn absolute(&self, system_id: &str, place: Option<(usize, &str)>) -> Option<String> {
        let base = match (place, &self.base) {
            (None | Some((INSTANCE, _)), Some(base)) => base.clone(),
            (Some((index, name)), _) => {
                let path = self.directories.get(index)?.as_ref()?.path.join(name);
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
        let look_up = |system_id: &str| catalog.resolve_entity(request.public_id, system_id);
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
            .and_then(Option::as_mut)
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
        if request.kind == ExternalKind::Subset
            && let Some(dtd) = self.dtd.clone()
        {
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
                .flatten()
                .position(|directory| directory.path == target.directory)
                .map_or(self.directories.len(), |found| found + INSTANCE + 1);
            if index == self.directories.len() {
                self.directories
                    .push(Some(Directory::new(target.directory)));
            }
            return self.read(index, None, &target.name, request);
        }
        match place {
            Some((index, name)) => self.read(index, Some(name), request.system_id, request),
            // The error names the entity already: the reason says why its file is not looked for.
            None => Err(ResolverError::Unavailable(self.no_directory.to_owned())),
        }
    }
}
