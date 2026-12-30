//! The catalogs that other catalogs name: each is asked for and parsed once.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use oxixml_iri::Iri;

use crate::CatalogError;
use crate::model::{CatalogFile, Prefer};
use crate::parser::parse_document;
use crate::resolve::CatalogLoader;

/// Why a lookup went on without a catalog that a `nextCatalog` or `delegate*` entry names.
///
/// A [`CatalogLoader`] is told through [`CatalogLoader::unusable`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum UnusableCatalog {
    /// [`CatalogLoader::load`] returned `None`.
    Unavailable,
    /// It was loaded, and is not a catalog.
    Malformed(Arc<CatalogError>),
    /// The lookup had gone through [`MAX_DELEGATE_DEPTH`](crate::MAX_DELEGATE_DEPTH) delegations
    /// already.
    TooManyDelegations,
    /// The lookup had come across [`MAX_CATALOGS`](crate::MAX_CATALOGS) catalogs already.
    TooManyCatalogs,
}

impl fmt::Display for UnusableCatalog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("it is not available"),
            Self::Malformed(error) => write!(f, "it is not a catalog: {error}"),
            Self::TooManyDelegations => write!(
                f,
                "one lookup follows no more than {} delegations",
                crate::MAX_DELEGATE_DEPTH
            ),
            Self::TooManyCatalogs => write!(
                f,
                "one lookup considers no more than {} catalogs",
                crate::MAX_CATALOGS
            ),
        }
    }
}

impl std::error::Error for UnusableCatalog {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Malformed(error) => Some(&**error),
            _ => None,
        }
    }
}

/// What became of the text of a catalog.
type Parsed = Result<Arc<CatalogFile>, Arc<CatalogError>>;

/// What has been loaded for a [`Catalog`](crate::Catalog) and its clones, by URI.
#[derive(Clone, Default)]
pub(crate) struct Loaded {
    files: Arc<Mutex<HashMap<String, Parsed>>>,
}

impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_set().entries(files.keys()).finish()
    }
}

impl Loaded {
    /// The catalog at `uri`. `loader` is asked for it unless it has supplied the text before.
    ///
    /// The lock is not held while the loader is asked: it may use a catalog itself, and may be
    /// slow. Two threads can then ask for the same one, and the first to return wins.
    pub(crate) fn get(
        &self,
        uri: &str,
        loader: &dyn CatalogLoader,
        default_prefer: Prefer,
    ) -> Result<Arc<CatalogFile>, UnusableCatalog> {
        let known = self.lock(|files| files.get(uri).cloned());
        let parsed = match known {
            Some(parsed) => parsed,
            None => {
                let text = loader.load(uri).ok_or(UnusableCatalog::Unavailable)?;
                let parsed = parse(&text, uri, default_prefer);
                self.lock(|files| files.entry(uri.to_owned()).or_insert(parsed).clone())
            }
        };
        parsed.map_err(UnusableCatalog::Malformed)
    }

    pub(crate) fn clear(&self) {
        self.lock(HashMap::clear);
    }

    fn lock<T>(&self, body: impl FnOnce(&mut HashMap<String, Parsed>) -> T) -> T {
        body(&mut self.files.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn parse(text: &str, uri: &str, default_prefer: Prefer) -> Parsed {
    Iri::parse(uri.to_owned())
        .map_err(|source| CatalogError::InvalidIri {
            value: uri.to_owned(),
            source,
        })
        .and_then(|base| parse_document(text, base, default_prefer))
        .map(Arc::new)
        .map_err(Arc::new)
}
