//! The DTD `oxixml validate --dtd` is given takes the place of the external subset the instance
//! names; the internal subset the instance declares stays internal, with what it declares and
//! what its `standalone` declaration means, and the files it refers to are found from the
//! instance, as the files the DTD refers to are found from the DTD.

mod support;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use support::{run, run_no_stdin};

/// A fresh directory under [`std::env::temp_dir`], removed when dropped.
struct Directory {
    path: PathBuf,
}

impl Directory {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "oxixml-cli-it-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).expect("creates the directory");
        Self { path }
    }

    /// Writes `contents` to `name` in this directory, and returns its path.
    fn file(&self, name: &str, contents: &str) -> String {
        let path = self.path.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("creates the directory");
        }
        std::fs::write(&path, contents).expect("writes the file");
        path.to_string_lossy().into_owned()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn a_standalone_instance_keeps_the_entities_its_internal_subset_declares() {
    let directory = Directory::new("subset-standalone");
    let dtd = directory.file("doc.dtd", "<!ELEMENT doc (#PCDATA)>\n");
    let instance = directory.file(
        "doc.xml",
        "<?xml version=\"1.0\" standalone=\"yes\"?>\n\
         <!DOCTYPE doc SYSTEM \"elsewhere.dtd\" [<!ENTITY e \"text\">]>\n<doc>&e;</doc>\n",
    );
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");
    assert!(stdout.ends_with(": valid\n"), "{stdout}");
}

#[test]
fn a_standalone_instance_may_not_take_an_attribute_default_from_the_dtd_given() {
    let directory = Directory::new("subset-standalone-default");
    let dtd = directory.file(
        "doc.dtd",
        "<!ELEMENT doc EMPTY>\n<!ATTLIST doc kind CDATA \"default\">\n",
    );
    let instance = directory.file(
        "doc.xml",
        "<?xml version=\"1.0\" standalone=\"yes\"?>\n<!DOCTYPE doc [<!ENTITY e \"x\">]>\n<doc/>\n",
    );
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 3, "{stdout} {stderr}");
    assert!(
        stdout.contains("standalone=\"yes\" is violated"),
        "{stdout}"
    );
}

#[test]
fn what_the_internal_subset_declares_counts_with_what_the_dtd_given_declares() {
    let directory = Directory::new("subset-twice");
    let dtd = directory.file("doc.dtd", "<!ELEMENT doc (#PCDATA)>\n");
    let instance = directory.file("doc.xml", "<!DOCTYPE doc [<!ELEMENT doc ANY>]>\n<doc/>\n");
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 3, "{stdout} {stderr}");
}

#[test]
fn the_files_of_the_instance_and_of_the_dtd_are_found_from_each() {
    let schemas = Directory::new("subset-schemas");
    let documents = Directory::new("subset-documents");
    let dtd = schemas.file(
        "doc.dtd",
        "<!ENTITY % more SYSTEM \"parts/more.dtd\">\n%more;\n",
    );
    schemas.file("parts/more.dtd", "<!ELEMENT doc (#PCDATA)>\n");
    documents.file("parts/text.ent", "text from the instance's directory");
    let instance = documents.file(
        "doc.xml",
        "<!DOCTYPE doc [<!ENTITY e SYSTEM \"parts/text.ent\">]>\n<doc>&e;</doc>\n",
    );
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 0, "{stdout} {stderr}");

    // Nothing outside the two directories is read.
    let outside = Directory::new("subset-outside");
    let elsewhere = outside.file("secret.ent", "secret");
    let instance = documents.file(
        "outside.xml",
        &format!(
            "<!DOCTYPE doc [<!ENTITY e SYSTEM \"../{}\">]>\n<doc>&e;</doc>\n",
            {
                let name = PathBuf::from(&elsewhere);
                let directory = name
                    .parent()
                    .and_then(|parent| parent.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("{directory}/secret.ent")
            }
        ),
    );
    let (status, stdout, stderr) = run_no_stdin(&["validate", "--dtd", &dtd, &instance]);
    assert_eq!(status, 2, "{stdout} {stderr}");
    assert!(stderr.contains("outside the resolver root"), "{stderr}");
}

#[test]
fn an_instance_read_from_standard_input_has_no_files_read_for_it() {
    // Run from a directory holding the file the instance names, as a shell would run it there.
    let directory = Directory::new("subset-stdin");
    let dtd = directory.file("doc.dtd", "<!ELEMENT doc ANY>\n");
    directory.file("secret.ent", "<SECRETTAG>TOKEN123SECRET</SECRETTAG>");
    for instance in [
        "<!DOCTYPE doc [<!ENTITY e SYSTEM \"secret.ent\">]>\n<doc>&e;</doc>\n",
        "<!DOCTYPE doc [<!ENTITY % p SYSTEM \"secret.ent\">%p;]>\n<doc/>\n",
    ] {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_oxixml"))
            .args(["validate", "--dtd", &dtd, "-"])
            .current_dir(&directory.path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("runs the command");
        if let Some(mut stdin) = child.stdin.take() {
            std::io::Write::write_all(&mut stdin, instance.as_bytes()).expect("writes stdin");
        }
        let output = child.wait_with_output().expect("the command ends");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{instance}: {stdout} {stderr}"
        );
        assert!(
            stderr.contains(
                "external entity `secret.ent` could not be read: the document came from standard \
                 input, which has no directory for the files its internal subset names"
            ),
            "{instance}: {stderr}"
        );
        // Nothing of the file reaches the output.
        for text in [&stdout, &stderr] {
            assert!(!text.contains("SECRETTAG"), "{instance}: {text}");
            assert!(!text.contains("TOKEN123SECRET"), "{instance}: {text}");
        }
    }
}

#[test]
fn an_instance_read_from_standard_input_without_external_entities_is_validated_as_before() {
    let directory = Directory::new("subset-stdin-internal");
    let dtd = directory.file("doc.dtd", "<!ELEMENT doc (#PCDATA)>\n");
    let (status, stdout, stderr) = run(
        &["validate", "--dtd", &dtd, "-"],
        b"<!DOCTYPE doc [<!ENTITY e \"text\">]>\n<doc>&e;</doc>\n",
    );
    assert_eq!(status, 0, "{stdout} {stderr}");
    assert!(stdout.ends_with("<stdin>: valid\n"), "{stdout}");
}
