//! [`FilesystemResolver`] reads regular files only, and no more of one than its limit allows.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use oxixml_dtd::{EntityResolver, ExternalKind, FilesystemResolver, ResolveRequest, ResolverError};

/// A fresh directory under [`std::env::temp_dir`], removed when dropped.
struct Directory {
    path: PathBuf,
}

impl Directory {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "oxixml-dtd-resolver-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("creates the directory");
        Self { path }
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A request for the general entity `system_id`.
fn request(system_id: &str) -> ResolveRequest<'_> {
    ResolveRequest {
        kind: ExternalKind::GeneralEntity,
        name: Some("e"),
        public_id: None,
        system_id,
        base: None,
    }
}

#[test]
fn a_regular_file_is_read_as_before() {
    let directory = Directory::new("regular");
    std::fs::write(directory.path.join("a.ent"), "\u{feff}text of a").expect("writes the file");
    let mut resolver = FilesystemResolver::new(&directory.path);
    let resolved = resolver.resolve(&request("a.ent")).expect("reads the file");
    assert_eq!(resolved.text, "text of a");
    assert_eq!(resolved.base.as_deref(), Some("a.ent"));
    assert_eq!(
        resolver.max_file_size(),
        FilesystemResolver::DEFAULT_MAX_FILE_SIZE
    );
}

#[test]
fn a_file_larger_than_the_limit_is_refused() {
    let directory = Directory::new("large");
    std::fs::write(directory.path.join("at.ent"), "a".repeat(1_000)).expect("writes the file");
    std::fs::write(directory.path.join("over.ent"), "a".repeat(1_001)).expect("writes the file");
    let mut resolver = FilesystemResolver::new(&directory.path).with_max_file_size(1_000);
    assert_eq!(
        resolver
            .resolve(&request("at.ent"))
            .map(|resolved| resolved.text.len()),
        Ok(1_000)
    );
    assert_eq!(
        resolver.resolve(&request("over.ent")),
        Err(ResolverError::Unavailable(
            "`over.ent` is larger than 1000 bytes, the most this resolver reads of a file"
                .to_owned()
        ))
    );
}

#[test]
fn a_directory_is_refused() {
    let directory = Directory::new("directory");
    std::fs::create_dir_all(directory.path.join("sub")).expect("creates the directory");
    let mut resolver = FilesystemResolver::new(&directory.path);
    assert_eq!(
        resolver.resolve(&request("sub")),
        Err(ResolverError::Unavailable(
            "`sub` is not a regular file".to_owned()
        ))
    );
}

#[cfg(unix)]
#[test]
fn a_fifo_is_refused_without_waiting_for_a_writer() {
    use std::time::Duration;

    let directory = Directory::new("fifo");
    let fifo = directory.path.join("fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .is_ok_and(|status| status.success());
    if !made {
        // No way to make a FIFO here: nothing to check.
        return;
    }
    let root = directory.path.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut resolver = FilesystemResolver::new(root);
        let _ = sender.send(resolver.resolve(&request("fifo")));
    });
    let outcome = match receiver.recv_timeout(Duration::from_secs(60)) {
        Ok(outcome) => outcome,
        Err(_) => {
            // The resolver is waiting for a writer: give it one, so that the test ends.
            let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
            panic!("the resolver opened the FIFO and waited for a writer");
        }
    };
    assert_eq!(
        outcome,
        Err(ResolverError::Unavailable(
            "`fifo` is not a regular file".to_owned()
        ))
    );
}
