//! Reading files from below one directory, and nothing outside it.
//!
//! The resolvers of external entities promise that whatever a document names, only a file below
//! the directory the application gave them is read. [`read_within`] is where that promise is kept.

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Why [`read_within`] did not read a file.
#[derive(Debug)]
#[non_exhaustive]
pub enum ReadError {
    /// The file is outside the directory, once every symbolic link is followed.
    Outside,
    /// The path names a directory, a FIFO, a socket or a device.
    NotAFile,
    /// The file holds more bytes than this limit.
    TooLarge(u64),
    /// The file system refused.
    Io(std::io::Error),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Outside => f.write_str("is outside the directory"),
            Self::NotAFile => f.write_str("is not a regular file"),
            Self::TooLarge(limit) => write!(f, "is larger than {limit} bytes"),
            Self::Io(error) => write!(f, "cannot be read: {error}"),
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ReadError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// The bytes of the regular file `path` names in the directory `root`, of which there may be at
/// most `limit`. An empty `root` is the current directory.
///
/// Every symbolic link is followed before the file is looked at, those of `root` too, and a file
/// that is outside `root` then is refused, whether links or `..` lead there. No more than one byte
/// past `limit` is read.
///
/// The checks are made on the path before the file is opened, and its type is checked again once
/// it is open. That confines what a document can name; it is no defence against another process
/// that replaces a directory by a symbolic link at the same moment.
///
/// # Errors
///
/// A [`ReadError`], whose kind tells what was wrong.
///
/// # Examples
///
/// ```
/// use oxixml_support::fs::{ReadError, read_within};
///
/// let base = std::env::temp_dir().join(format!("oxixml-doc-within-{}", std::process::id()));
/// std::fs::create_dir_all(base.join("inside"))?;
/// std::fs::write(base.join("inside/a.ent"), "text")?;
/// std::fs::write(base.join("secret"), "secret")?;
///
/// let root = base.join("inside");
/// assert_eq!(read_within(&root, "a.ent", 4)?, b"text");
/// assert!(matches!(read_within(&root, "a.ent", 3), Err(ReadError::TooLarge(3))));
/// assert!(matches!(read_within(&root, "../secret", 100), Err(ReadError::Outside)));
/// # std::fs::remove_dir_all(&base)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn read_within(
    root: impl AsRef<Path>,
    path: impl AsRef<Path>,
    limit: u64,
) -> Result<Vec<u8>, ReadError> {
    let root = root.as_ref();
    let root = match root.as_os_str().is_empty() {
        true => Path::new("."),
        false => root,
    };
    let target: PathBuf = root.join(path).canonicalize()?;
    if !target.starts_with(root.canonicalize()?) {
        return Err(ReadError::Outside);
    }
    // Opening a device may do something, so the path is looked at first. The file opened is looked
    // at again, in case another file took the path in between.
    if !target.metadata()?.is_file() {
        return Err(ReadError::NotAFile);
    }
    let file = open_without_waiting(&target)?;
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Err(ReadError::NotAFile);
    }
    read_at_most(file, limit, opened.len())
}

/// `O_NONBLOCK`, which the standard library does not name, where its value is known.
#[cfg(any(target_os = "linux", target_os = "android"))]
const OPEN_WITHOUT_WAITING: Option<i32> = Some(
    if cfg!(any(
        target_arch = "mips",
        target_arch = "mips32r6",
        target_arch = "mips64",
        target_arch = "mips64r6"
    )) {
        0x80
    } else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
        0x4000
    } else {
        0o4000
    },
);
#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
    target_os = "dragonfly"
))]
const OPEN_WITHOUT_WAITING: Option<i32> = Some(0x4);
#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))
))]
const OPEN_WITHOUT_WAITING: Option<i32> = None;

/// Opens the file at `path` for reading, without waiting for a writer when it is a FIFO. Reading
/// a regular file is the same as without the flag this takes.
fn open_without_waiting(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    if let Some(flag) = OPEN_WITHOUT_WAITING {
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, flag);
    }
    options.open(path)
}

/// The bytes `reader` holds, which may be at most `limit`: no more than one byte past it is
/// read. `expected` sizes the buffer, so that it is not copied as it grows.
fn read_at_most(reader: impl Read, limit: u64, expected: u64) -> Result<Vec<u8>, ReadError> {
    let capacity = usize::try_from(expected.min(limit.saturating_add(1))).unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(ReadError::TooLarge(limit));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own for one test, with `root` and a file `secret` beside it.
    fn directory(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("oxixml-fs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("root/sub")).expect("a writable temporary directory");
        std::fs::write(base.join("secret"), "secret").expect("a writable temporary directory");
        std::fs::write(base.join("root/a"), "a").expect("a writable temporary directory");
        base
    }

    #[test]
    fn dots_and_absolute_paths_do_not_lead_out() {
        let base = directory("dots");
        let root = base.join("root");
        for path in [
            PathBuf::from("../secret"),
            PathBuf::from("sub/../../secret"),
            base.join("secret"),
        ] {
            let read = read_within(&root, &path, 100);
            assert!(
                matches!(read, Err(ReadError::Outside)),
                "{path:?}: {read:?}"
            );
        }
        assert!(matches!(read_within(&root, "sub/../a", 100), Ok(read) if read == b"a"));
        assert!(matches!(
            read_within(&root, "sub", 100),
            Err(ReadError::NotAFile)
        ));
        assert!(matches!(
            read_within(&root, "nothing", 100),
            Err(ReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound
        ));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    #[cfg(unix)]
    fn symbolic_links_are_followed_inside_the_root_only() {
        use std::os::unix::fs::symlink;

        let base = directory("links");
        let root = base.join("root");
        symlink(base.join("secret"), root.join("file")).expect("a link");
        symlink(&base, root.join("up")).expect("a link");
        symlink(root.join("a"), root.join("sub/inside")).expect("a link");
        symlink(&root, base.join("alias")).expect("a link");
        for path in ["file", "up/secret"] {
            let read = read_within(&root, path, 100);
            assert!(matches!(read, Err(ReadError::Outside)), "{path}: {read:?}");
        }
        for root in [root, base.join("alias")] {
            assert!(matches!(read_within(&root, "sub/inside", 100), Ok(read) if read == b"a"));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_empty_root_is_the_current_directory() {
        // Tests run in the directory of their crate.
        assert!(read_within("", "Cargo.toml", 1 << 20).is_ok());
        assert!(matches!(
            read_within("", "../../Cargo.toml", 1 << 20),
            Err(ReadError::Outside)
        ));
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    fn a_fifo_that_took_the_place_of_a_file_is_opened_without_waiting() {
        use std::os::unix::fs::FileTypeExt;

        let path = std::env::temp_dir().join(format!("oxixml-support-fifo-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            // No way to make a FIFO here: nothing to check.
            return;
        }
        // `read_within` refuses what it finds to be a FIFO before it opens it; this is the
        // open of one that was a regular file then.
        let (sender, receiver) = std::sync::mpsc::channel();
        let opened = path.clone();
        std::thread::spawn(move || {
            let kind = open_without_waiting(&opened)
                .and_then(|file| file.metadata())
                .map(|metadata| metadata.file_type().is_fifo() && !metadata.is_file());
            let _ = sender.send(kind.unwrap_or(false));
        });
        let outcome = receiver.recv_timeout(std::time::Duration::from_secs(60));
        if outcome.is_err() {
            // The thread is waiting for a writer: give it one, so that the test ends.
            let _ = std::fs::OpenOptions::new().write(true).open(&path);
        }
        let _ = std::fs::remove_file(&path);
        assert_eq!(outcome, Ok(true));
    }

    /// An endless source that counts the bytes it hands out.
    struct Counting<'a>(&'a mut u64);

    impl Read for Counting<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            buffer.fill(b'a');
            *self.0 += u64::try_from(buffer.len()).unwrap_or(u64::MAX);
            Ok(buffer.len())
        }
    }

    #[test]
    fn no_more_than_one_byte_past_the_limit_is_read() {
        let mut handed_out = 0;
        let refused = read_at_most(Counting(&mut handed_out), 1_000, u64::MAX);
        assert!(
            matches!(refused, Err(ReadError::TooLarge(1_000))),
            "{refused:?}"
        );
        assert_eq!(handed_out, 1_001);
        let mut handed_out = 0;
        let read = read_at_most(Counting(&mut handed_out).take(1_000), 1_000, 1_000);
        assert!(matches!(read, Ok(bytes) if bytes.len() == 1_000));
    }
}
