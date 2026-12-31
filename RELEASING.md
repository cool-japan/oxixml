# Releasing OxiXML

**Publishing is a maintainer-only action.** Nothing in this repository — no script, no CI job —
may run `cargo publish` (without `--dry-run`), `git push` to this repository, or `cargo yank`. The commands
below are documentation for the maintainer to execute deliberately. Of the two workflows, `release.yml` starts
with the tag of a version and attaches the program `oxixml` to the release on GitHub (see
[Programs](#programs-for-macos-and-linux)), and `pypi-publish.yml` uploads to PyPI only when the maintainer
starts it for that (see [PyPI](#pypi)).

## Scope

The workspace has **46 member crates**. **45** are published to crates.io; `oxixml-testsuite`
carries `publish = false` (it is a development-only conformance harness that drives externally
provisioned W3C/oxigraph suites and ships no reusable API).

All crates share one version, defined once in `[workspace.package]` of the root `Cargo.toml`, and
depend on each other through `[workspace.dependencies]` entries that carry both a `version` and a
`path`. Cargo rewrites those to plain version requirements at package time, so **every sibling
dependency must already be live on crates.io before the depending crate can be published.**

## Pre-flight gates

Run all of these green before starting. `OXIXML_XML_SUITES_DIR` / `OXIXML_TESTSUITE_DIR` point at
the externally provisioned conformance corpora. Without them the conformance tests, and not only the
`#[ignore]`d heavy ones, pass without having tested anything; each says so with a line that begins with
`SKIPPED:` on standard error (`cargo test … 2>&1 | grep SKIPPED:`; `cargo nextest` hides it). `TODO.md`
names the cases that fail when the variables are set.

```bash
cargo check --workspace --all-features
cargo check --workspace
cargo clippy --workspace --all-targets --all-features
cargo test  --workspace --all-features
cargo deny  check
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo fmt --all --check
```

The `rust-version` of the root `Cargo.toml` is the lowest version that builds. Check it with that
toolchain, without a warning, whenever the code may use something newer:

```bash
cargo +1.88 check --workspace --all-features --all-targets
cargo +1.88 check --workspace
```

### Purity invariant

A **default-feature** build of every crate must resolve to zero third-party dependencies. Verify
with:

```bash
cargo tree -p oxixml --edges normal,build --prefix none | grep -v '^oxixml' | sort -u
```

The output must be empty. `serde` and `tokio` are permitted only behind off-by-default features
(`oxixml-xml`'s `serialize` / `serde-types` / `async-tokio`, and the corresponding
`oxixml-quickxml-compat` re-exports) and as dev-dependencies.

## Publish order

Topological order of the dependency graph. Publish strictly top to bottom; after each crate, wait
for the crates.io index to catch up (`cargo publish` blocks on this automatically, but a manual
pause is safer when the index is lagging).

```bash
# Tier 1 — leaves (no intra-workspace dependencies)
cargo publish -p oxixml-encoding
cargo publish -p oxixml-langtag
cargo publish -p oxixml-support
cargo publish -p oxixml-unicode
cargo publish -p oxixml-xsd

# Tier 2
cargo publish -p oxixml-json
cargo publish -p oxixml-qname
cargo publish -p oxixml-regex
cargo publish -p oxixml-text
cargo publish -p oxixml-xml

# Tier 3
cargo publish -p oxixml-dom
cargo publish -p oxixml-dtd
cargo publish -p oxixml-iri
cargo publish -p oxixml-quickxml-compat
cargo publish -p oxixml-sax

# Tier 4
cargo publish -p oxixml-c14n
cargo publish -p oxixml-catalog
cargo publish -p oxixml-enc
cargo publish -p oxixml-fo
cargo publish -p oxixml-html
cargo publish -p oxixml-infoset
cargo publish -p oxixml-model
cargo publish -p oxixml-relaxng
cargo publish -p oxixml-svg
cargo publish -p oxixml-xinclude

# Tier 5
cargo publish -p oxixml-dsig
cargo publish -p oxixml-fn
cargo publish -p oxixml-hdt
cargo publish -p oxixml-sparql-results
cargo publish -p oxixml-sparql-syntax
cargo publish -p oxixml-turtle
cargo publish -p oxixml-vocab

# Tier 6
cargo publish -p oxixml-canon
cargo publish -p oxixml-jsonld
cargo publish -p oxixml-rdfa
cargo publish -p oxixml-rdfxml
cargo publish -p oxixml-trix
cargo publish -p oxixml-xpath

# Tier 7
cargo publish -p oxixml-io
cargo publish -p oxixml-schema
cargo publish -p oxixml-schematron
cargo publish -p oxixml-xquery
cargo publish -p oxixml-xslt

# Tier 8 — facade and binary
cargo publish -p oxixml
cargo publish -p oxixml-cli

# NOT PUBLISHED: oxixml-testsuite (publish = false)
```

The tiers above are the exact rounds of a Kahn topological sort over the intra-workspace
dependency graph (normal + build + dev edges), and can be regenerated with:

```bash
cargo metadata --format-version 1 --all-features
```

`oxixml-cli` sits in tier 8 because it depends on the individual component crates directly rather
than on the `oxixml` facade; it and `oxixml` are mutually independent.

Crates inside a single tier have no dependency on one another and may be published in any order
(or concurrently).

## Dry runs

```bash
cargo publish --dry-run --workspace
```

Cargo 1.90 and later package and verify all 45 crates this way, each against the packages of its
siblings, whether or not those are on crates.io. For 0.2.0 all 45 passed on 30 December 2026.

One crate at a time:

```bash
cargo publish --dry-run -p <crate>
```

Before the siblings of the same version are published, a dry run of one crate with at least one
intra-workspace dependency **will fail** — Cargo finds no matching version of the sibling on
crates.io yet. That failure is expected and is not a defect; it disappears tier by tier as the
real publish proceeds. Only the tier-1 leaf crates can be dry-run meaningfully ahead of time.

Baseline for the 0.1.0 release (`cargo publish --dry-run -p <crate> --allow-dirty`, run over the
44 crates publishable at that version — `oxixml-svg` was added in 0.1.1, making 45): the three
crates listed as tier 1 then — `oxixml-support`, `oxixml-unicode`, `oxixml-xsd` — package and verify
cleanly; the other 41 stop at
`failed to prepare local package for uploading / no matching package named 'oxixml-…' found`.
No crate failed for any other reason.

## Yanking 0.1.0 — DONE

0.1.1 broke API and behaviour compatibility with 0.1.0 on purpose and shipped no compatibility
shims — the list is the `### Breaking` section at the head of the 0.1.1 entry in
[`CHANGELOG.md`](CHANGELOG.md). 0.1.0 has been **yanked** across all 44 crates that had a 0.1.0
release (`oxixml-svg` didn't exist yet at 0.1.0 — added in 0.1.1 — so it was never published at
that version and has nothing to yank). Verified live via the crates.io API on 2026-08-10:

```bash
curl -s -A "<identifying UA>" https://crates.io/api/v1/crates/<crate>/0.1.0
# every one of the 44 returns "yanked": true
```

For reference, this is how a yank is done (already executed, kept here for the next major-breaking
release):

```bash
# Maintainer action, one crate at a time.
cargo yank <crate>@0.1.0
```

A yank does not delete the version and does not break an existing `Cargo.lock`; it stops new
resolutions from choosing it. Yank in the reverse of the publish order (facade and binary first,
leaves last) so that no intermediate state advertises a crate whose dependencies are already
yanked.

## Programs for macOS and Linux

When the tag of a version is pushed, `.github/workflows/release.yml` builds `oxixml` for macOS (arm64 and x86_64) and
for Linux (x86_64 and aarch64, static with musl), tries each program on its system, and attaches four archives and
`SHA256SUMS.txt` to the release on GitHub, which it creates if there is none. It compiles the package `oxixml-cli`
from crates.io, whose `Cargo.lock` this repository does not have. So **push the tag after the crates are published**.

For a tag that is there already, or to replace the files of a release:

```bash
gh workflow run release.yml --ref 0.2.2 -f tag=v0.2.1
```

`--ref` is any branch or tag that has the workflow. A push to a development branch that changes the workflow
builds and tries the programs, and uploads nothing.

The last job writes the new version into the formula of
[cool-japan/homebrew-tap](https://github.com/cool-japan/homebrew-tap), if this repository has the secret
`HOMEBREW_TAP_TOKEN`: a fine-grained personal access token for `homebrew-tap` alone, with the permission
*Contents: read and write*. Without it, run this in a checkout of `homebrew-tap`, then commit and push:

```bash
scripts/update-homebrew-formula.sh oxixml
```

## PyPI

`pyproject.toml` makes the program `oxixml` a package for pip and uv: `uvx oxixml` runs it, and no Rust is needed.
The version is that of `Cargo.toml`. `.github/workflows/pypi-publish.yml` builds seven wheels (Linux with glibc
and with musl, each for x86_64 and aarch64; macOS for x86_64 and arm64; Windows for x86_64) and the source
distribution, installs each one, and runs `tools/oxixml-cli/tests/wheel.py` with it. It does so for each push to
a development branch that changes the packaging. **It publishes only by a manual run that asks for it, on the
tag of the version.** Nothing is on PyPI yet.

Once, before the first time:

1. On GitHub, under *Settings → Environments* of the repository, create the environment `pypi`: with yourself as
   a required reviewer, and under *Deployment branches and tags* with the tags `v*` alone. **Do this before the
   next step.** PyPI knows a publisher by the repository and the names of the workflow and the environment, not
   by the branch: without these rules everybody who can push a branch can publish, with a workflow changed there.
2. On PyPI, under *Your account → Publishing*, add a pending publisher for GitHub: project `oxixml`, owner
   `cool-japan`, repository `oxixml`, workflow `pypi-publish.yml`, environment `pypi`. This does not reserve
   the name; the first upload does.
3. Add `uvx oxixml` and `pip install oxixml` to *Install* in `tools/oxixml-cli/README.md`, which is the page of
   the package on PyPI too, in the commit that is released.

For a release, after its tag is pushed:

```bash
gh workflow run pypi-publish.yml --ref v0.2.2 -f publish_target=pypi
```

The upload waits for the approval of the reviewer. If it breaks off, run the failed job of the same run again,
with `gh run rerun <RUN> --failed`: PyPI takes a file a second time only if it is the same, and a new run builds
other files. With `publish_target=none` the workflow builds and tests only. To try it on this machine:

```bash
uvx --from 'maturin>=1.9.4,<2.0' maturin build --release --out dist
uvx --no-index --find-links dist oxixml --version
```

## After the release

- Tag and push the release commit (user action).
- Confirm every crate rendered on docs.rs. Each crate sets
  `[package.metadata.docs.rs] all-features = true` plus `--cfg docsrs`, so feature-gated items
  carry their availability badges.
