//! The scripts in the workflow that publishes `oxixml` for pip and uv, `pypi-publish.yml`.
//!
//! The published crate comes without the workflow, and the tests of it do nothing there.

#![cfg(unix)]

mod support;

use std::path::PathBuf;
use std::process::{Command, Stdio};

use support::Directory;

/// The script of the step `id`, or `None` where there is no workflow or no program that runs it.
fn step(id: &str) -> Option<String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = std::fs::read_to_string(root.join(".github/workflows/pypi-publish.yml")).ok()?;
    for program in ["bash", "git"] {
        let found = Command::new(program)
            .arg("--version")
            .stdout(Stdio::null())
            .status();
        if found.is_err() {
            eprintln!("SKIPPED: this test needs {program}");
            return None;
        }
    }
    let (_, step) = workflow
        .split_once(&format!("\n        id: {id}\n"))
        .expect("a step with this id");
    let (_, script) = step
        .split_once("\n        run: |\n")
        .expect("a script in it");
    let lines = script
        .lines()
        .map_while(|line| line.strip_prefix("          "))
        .fold(String::new(), |script, line| script + line + "\n");
    Some(lines)
}

/// Runs `script` in `directory`; returns whether it succeeds, and its standard output.
fn run(script: &str, directory: &Directory, variables: &[(&str, &str)]) -> (bool, String) {
    let output = Command::new("bash")
        .args(["-c", script])
        .envs(variables.iter().copied())
        .current_dir(directory.name(""))
        .output()
        .expect("bash runs the script");
    let text = String::from_utf8(output.stdout).expect("stdout is utf8");
    (output.status.success(), text)
}

/// Runs `git` in `directory`; returns what it prints.
fn git(directory: &Directory, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.org"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(arguments)
        .current_dir(directory.name(""))
        .output()
        .expect("git runs");
    assert!(output.status.success(), "{arguments:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Makes a commit in `directory`; returns its name.
fn commit(directory: &Directory) -> String {
    git(
        directory,
        &["commit", "--quiet", "--allow-empty", "-m", "commit"],
    );
    git(directory, &["rev-parse", "HEAD"])
}

/// A push publishes nothing, and neither does a manual run elsewhere than on the tag.
#[test]
fn only_a_manual_run_on_the_tag_of_the_version_publishes() {
    let Some(script) = step("decide") else {
        return;
    };
    let directory = Directory::new("pypi-decide");
    let result = directory.file("output", "");
    let decide = |target: &str, reference: &str| {
        std::fs::write(&result, "").expect("empties the file");
        let variables = [
            ("TARGET", target),
            ("GITHUB_REF", reference),
            ("GITHUB_OUTPUT", result.as_str()),
        ];
        let (is_good, text) = run(&script, &directory, &variables);
        let written = std::fs::read_to_string(&result).expect("reads the file");
        assert_eq!(is_good, !written.is_empty(), "{text}");
        if is_good { written } else { text }
    };
    git(&directory, &["init", "--quiet"]);
    let commit = commit(&directory);

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("reads the manifest");
    directory.file("Cargo.toml", &manifest);
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("refs/tags/v{version}");
    let branch = format!("refs/heads/v{version}");
    let decided =
        |publish: bool| format!("version={version}\ncommit={commit}\npublish={publish}\n");
    assert_eq!(decide("", &branch), decided(false), "a push");
    assert_eq!(decide("none", &tag), decided(false));
    assert_eq!(decide("pypi", &tag), decided(true));
    let elsewhere = format!("::error::this run is not on the tag v{version}\n");
    for reference in [branch, format!("{tag}0")] {
        assert_eq!(decide("pypi", &reference), elsewhere, "{reference}");
    }

    directory.file("Cargo.toml", "[package]\nversion = \"9.9.9\"\n");
    assert_eq!(decide("pypi", &tag), "::error::Cargo.toml has no version\n");
}

/// The job that publishes can be run again on its own, long after the tag was looked at.
#[test]
fn what_was_built_is_not_published_when_the_tag_has_moved() {
    let Some(script) = step("tag") else {
        return;
    };
    let directory = Directory::new("pypi-tag");
    git(&directory, &["init", "--quiet"]);
    let first = commit(&directory);
    let second = commit(&directory);
    let server = directory.name("");
    let is_on = |commit: &str| {
        let variables = [
            ("VERSION", "1.2.3"),
            ("COMMIT", commit),
            ("GITHUB_SERVER_URL", server.as_str()),
            ("GITHUB_REPOSITORY", "."),
        ];
        let (is_good, text) = run(&script, &directory, &variables);
        let error = format!("::error::the tag v1.2.3 is not on {commit}\n");
        assert_eq!(text, if is_good { "" } else { &error });
        is_good
    };
    git(&directory, &["tag", "v1.2.30"]);
    assert!(!is_on(&second), "no tag v1.2.3");
    git(&directory, &["tag", "v1.2.3", &first]);
    assert!(is_on(&first) && !is_on(&second));
    git(
        &directory,
        &["tag", "--force", "-a", "v1.2.3", &second, "-m", "moved"],
    );
    assert!(is_on(&second) && !is_on(&first), "an annotated tag");
}

#[test]
fn all_files_of_one_version_are_published_and_nothing_else() {
    let Some(script) = step("files") else {
        return;
    };
    let directory = Directory::new("pypi-files");
    let check = || run(&script, &directory, &[("VERSION", "1.2.3")]);
    for platform in [
        "manylinux_2_17_x86_64.manylinux2014_x86_64",
        "manylinux_2_17_aarch64.manylinux2014_aarch64",
        "musllinux_1_2_x86_64",
        "musllinux_1_2_aarch64",
        "macosx_10_12_x86_64",
        "macosx_11_0_arm64",
        "win_amd64",
    ] {
        directory.file(&format!("dist/oxixml-1.2.3-py3-none-{platform}.whl"), "");
    }
    let (is_good, text) = check();
    assert!(!is_good && text.contains("7 files in place of"), "{text}");
    directory.file("dist/oxixml-1.2.3.tar.gz", "");
    assert!(check().0, "{}", check().1);
    let other = directory.file("dist/oxixml-1.2.4-py3-none-win_amd64.whl", "");
    let (is_good, text) = check();
    assert!(
        !is_good && text.ends_with("win_amd64.whl is not of version 1.2.3\n"),
        "{text}"
    );
    std::fs::remove_file(other).expect("removes the file");
    assert!(check().0);
}
