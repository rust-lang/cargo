//! Tests for git dependencies from SHA256 repositories.

use cargo_test_support::basic_manifest;
use cargo_test_support::git;
use cargo_test_support::project;
use cargo_test_support::str;

use crate::prelude::*;

#[cargo_test(requires = "git")]
fn fetch_with_git_cli() {
    let git_dep = git::new_sha256("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"
                    edition = "2021"

                    [dependencies]
                    dep1 = {{ git = '{}' }}
                "#,
                git_dep.url()
            ),
        )
        .file("src/lib.rs", "use dep1 as _;")
        .build();

    p.cargo("check")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[ERROR] failed to get `dep1` as a dependency of package `foo v0.0.0 ([ROOT]/foo)`

Caused by:
  failed to load source for dependency `dep1`

Caused by:
  unable to update [ROOTURL]/dep1

Caused by:
  failed to clone into: [ROOT]/home/.cargo/git/db/dep1-[HASH]

Caused by:
  `git fetch` failed for [ROOTURL]/dep1

  [HELP] re-try with `net.git-fetch-with-cli = false` to see if it resolves the problem
  https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli

"#]])
        .run();
}

#[cargo_test]
fn fetch_with_libgit2() {
    let git_dep = git::new_sha256("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"
                    edition = "2021"

                    [dependencies]
                    dep1 = {{ git = '{}' }}
                "#,
                git_dep.url()
            ),
        )
        .file("src/lib.rs", "use dep1 as _;")
        .build();

    p.cargo("check")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[WARNING] spurious network error (3 tries remaining): the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)
[WARNING] spurious network error (2 tries remaining): the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)
[WARNING] spurious network error (1 try remaining): the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)
[ERROR] failed to get `dep1` as a dependency of package `foo v0.0.0 ([ROOT]/foo)`

Caused by:
  failed to load source for dependency `dep1`

Caused by:
  unable to update [ROOTURL]/dep1

Caused by:
  failed to clone into: [ROOT]/home/.cargo/git/db/dep1-[HASH]

Caused by:
  network failure seems to have happened
  if a proxy or similar is necessary `net.git-fetch-with-cli` may help here
  https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli

Caused by:
  the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)

"#]])
        .run();
}

#[cargo_test]
fn fetch_with_gitoxide() {
    let git_dep = git::new_sha256("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"
                    edition = "2021"

                    [dependencies]
                    dep1 = {{ git = '{}' }}
                "#,
                git_dep.url()
            ),
        )
        .file("src/lib.rs", "use dep1 as _;")
        .build();

    p.cargo("check -Zgitoxide=fetch")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .masquerade_as_nightly_cargo(&["gitoxide=fetch"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[ERROR] failed to get `dep1` as a dependency of package `foo v0.0.0 ([ROOT]/foo)`

Caused by:
  failed to load source for dependency `dep1`

Caused by:
  unable to update [ROOTURL]/dep1

Caused by:
  failed to clone into: [ROOT]/home/.cargo/git/db/dep1-[HASH]

Caused by:
  Cannot fetch from a remote that uses sha256 while local repository uses sha1 for object hashes

"#]])
        .run();
}
