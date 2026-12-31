//! `oxixml transform --result-documents`: the files that the documents of `xsl:result-document`
//! go to.
//!
//! What they are called is up to the stylesheet, which may well be written by somebody else than
//! the one who runs it. So all of them go below the one directory that the command line names, and
//! none replaces a file that the run has read. Every address is checked before the first file is
//! written.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use oxixml_iri::Iri;
use oxixml_text::percent::percent_decode_to_string;

use crate::io_util;

/// The files that a run has read: those of its command line, and what a stylesheet imports, a
/// document that it opens, or a part that XInclude brings in.
#[derive(Debug, Clone, Default)]
pub struct FilesRead(Arc<Mutex<HashSet<PathBuf>>>);

impl FilesRead {
    /// Adds the file `path`.
    pub fn add(&self, path: &Path) {
        if let Ok(real) = fs::canonicalize(path) {
            let mut files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            files.insert(real);
        }
    }

    /// Whether `path`, which has no symbolic links, is one of them.
    fn contains(&self, path: &Path) -> bool {
        let files = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        files.contains(path)
    }
}

/// The directory that the documents go to.
#[derive(Debug)]
pub struct ResultDirectory {
    /// Its path, without symbolic links.
    path: PathBuf,
    /// Its URI, which ends in a slash.
    uri: String,
}

/// A file to write.
#[derive(Debug)]
struct ResultFile<'a> {
    /// What it is called in an error.
    label: String,
    /// Its path, without symbolic links.
    path: PathBuf,
    /// Whether there is such a file already, which is replaced.
    replaces: bool,
    bytes: &'a [u8],
}

impl ResultDirectory {
    /// The directory `path`, which is created if there is none.
    ///
    /// # Errors
    ///
    /// A message for the user when it can be neither created nor used.
    pub fn open(path: &str) -> Result<Self, String> {
        let open = || {
            fs::create_dir_all(path)?;
            Ok((fs::canonicalize(path)?, std::path::absolute(path)?))
        };
        let (real, absolute) = open().map_err(|error: io::Error| {
            format!("cannot use `{path}` as the directory of the result documents: {error}")
        })?;
        // The addresses of the documents have no `..` left, and neither has the one of the
        // directory once it is resolved like them.
        let base = format!("{}/", io_util::path_to_file_uri(&absolute));
        Ok(Self {
            path: real,
            uri: oxixml_xslt::resolve_uri(".", Some(&base)),
        })
    }

    /// The URI of the directory, which the transformation needs as its base output URI.
    pub fn uri(&self) -> &str {
        &self.uri
    }

    /// Writes `documents`, each an address and its content, and the principal result to its own
    /// file, if it has one.
    ///
    /// The files `read` stay as they are.
    ///
    /// # Errors
    ///
    /// A message for the user: an address is not one of a file below the directory, two results
    /// have the same file, one has a file where another needs a directory, or a file cannot be
    /// written. Only in the last case, and where the file system takes two names for one, are
    /// there files that have been written already.
    pub fn write(
        &self,
        documents: &[(&str, Vec<u8>)],
        output: Option<(&str, &[u8])>,
        read: &FilesRead,
    ) -> Result<(), String> {
        let mut files = Vec::with_capacity(documents.len() + 1);
        if let Some((name, bytes)) = output {
            let path = std::path::absolute(name).unwrap_or_else(|_| PathBuf::from(name));
            let path = real_path(&path).unwrap_or(path);
            files.push(ResultFile::new(format!("`{name}`"), path, bytes));
        }
        for (uri, bytes) in documents {
            let label = format!("the result document `{uri}`");
            let path = self
                .file(uri)
                .and_then(|path| match read.contains(&path) {
                    true => Err("that would replace a file that has been read".to_owned()),
                    false => Ok(path),
                })
                .map_err(|reason| format!("cannot write {label}: {reason}"))?;
            files.push(ResultFile::new(label, path, bytes));
        }
        let mut paths = HashSet::new();
        for file in &files {
            if !paths.insert(file.path.as_path()) {
                return Err(format!(
                    "cannot write {}: another result has the same file",
                    file.label
                ));
            }
        }
        for file in &files {
            let mut directories = file.path.ancestors().skip(1);
            if let Some(directory) = directories.find(|path| paths.contains(path)) {
                return Err(format!(
                    "cannot write {}: `{}` is the file of another result",
                    file.label,
                    directory.display()
                ));
            }
        }
        for file in &files {
            file.write()
                .map_err(|reason| format!("cannot write {}: {reason}", file.label))?;
        }
        Ok(())
    }

    /// The file below the directory that `uri` is the address of, or why there is none.
    fn file(&self, uri: &str) -> Result<PathBuf, String> {
        let below = match uri.strip_prefix(self.uri.as_str()) {
            Some(below) => below,
            // An `href` that is no URI, for a space in it perhaps, has not been resolved. It can
            // still be the name of a file in the directory.
            None if Iri::parse(uri).is_err() => uri,
            None => return Err("it is not below the directory of --result-documents".to_owned()),
        };
        if below.contains(['?', '#']) {
            return Err(
                "a query or a fragment is not part of a file name, in which `?` is written `%3F` \
                 and `#` is written `%23`"
                    .to_owned(),
            );
        }
        let mut path = self.path.clone();
        for segment in below.split('/') {
            path.push(file_name(segment)?);
        }
        let path = real_path(&path).map_err(|error| error.to_string())?;
        if !path.starts_with(&self.path) {
            return Err(
                "a symbolic link leads out of the directory of --result-documents".to_owned(),
            );
        }
        if path.is_dir() {
            return Err("there is a directory of that name".to_owned());
        }
        Ok(path)
    }
}

impl<'a> ResultFile<'a> {
    fn new(label: String, path: PathBuf, bytes: &'a [u8]) -> Self {
        Self {
            replaces: path.exists(),
            label,
            path,
            bytes,
        }
    }

    fn write(&self) -> Result<(), String> {
        if let Some(directory) = self.path.parent() {
            fs::create_dir_all(directory)
                .map_err(|error| format!("there is no directory for it: {error}"))?;
        }
        let mut options = OpenOptions::new();
        options.write(true);
        if self.replaces {
            options.create(true).truncate(true);
        } else {
            options.create_new(true);
        }
        options
            .open(&self.path)
            .and_then(|mut file| file.write_all(self.bytes))
            .map_err(|error| match error.kind() {
                // `a.xml` and `A.xml` are one file on many systems, and were not there before.
                io::ErrorKind::AlreadyExists => {
                    "another result has the same file on this file system".to_owned()
                }
                _ => error.to_string(),
            })
    }
}

/// The name of the file or directory that `segment` of a URI stands for, or why it is none.
fn file_name(segment: &str) -> Result<String, String> {
    let name = percent_decode_to_string(segment).map_err(|error| error.to_string())?;
    let mut components = Path::new(&name).components();
    let is_one_name = matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(only)), None) if only == OsStr::new(&name)
    );
    // A backslash separates directories on Windows, where a colon stands before the name of a
    // drive or of a stream.
    let misleading =
        |character| matches!(character, '/' | '\\' | '\0') || (cfg!(windows) && character == ':');
    if is_one_name && !name.contains(misleading) {
        Ok(name)
    } else {
        Err(format!("{name:?} is not the name of a file"))
    }
}

/// The absolute `path` without symbolic links. The end of it need not exist.
fn real_path(path: &Path) -> io::Result<PathBuf> {
    let mut missing = Vec::new();
    let mut existing = path;
    loop {
        let error = match fs::canonicalize(existing) {
            Ok(mut real) => {
                real.extend(missing.iter().rev());
                return Ok(real);
            }
            Err(error) => error,
        };
        // A symbolic link that leads nowhere is there, although it is not found.
        let is_missing =
            error.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(existing).is_err();
        match (existing.file_name(), existing.parent()) {
            (Some(name), Some(parent)) if is_missing => {
                missing.push(name);
                existing = parent;
            }
            _ => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_the_name_of_one_file() {
        for (segment, name) in [
            ("a.xml", "a.xml"),
            ("a%20b.xml", "a b.xml"),
            ("a b.xml", "a b.xml"),
            ("%E6%97%A5.xml", "\u{65e5}.xml"),
            ("\u{65e5}.xml", "\u{65e5}.xml"),
            ("...", "..."),
            (".hidden", ".hidden"),
        ] {
            assert_eq!(file_name(segment).as_deref(), Ok(name), "{segment}");
        }
        for segment in [
            "", ".", "..", "%2E%2E", "a%2Fb", "%2Fetc", "a%5Cb", "a\\b", "a%00", "%", "%zz", "%FF",
        ] {
            assert!(file_name(segment).is_err(), "{segment}");
        }
    }
}
