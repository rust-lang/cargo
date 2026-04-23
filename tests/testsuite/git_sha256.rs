//! Tests for git dependencies from SHA256 repositories.

use cargo_test_support::basic_manifest;
use cargo_test_support::git;
use cargo_test_support::paths;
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[WARNING] spurious network error (3 tries remaining): the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)
[WARNING] spurious network error (2 tries remaining): the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)
[WARNING] spurious network error (1 try remaining): the remote uses sha256 object ids, but the repository uses sha1; class=Net (12)
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [..] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn with_cached_db() {
    let (git_dep, _repo) = git::new_sha256_repo("dep1", |p| {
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

    // Populate the SHA256 db cache
    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Remove lockfile
    // so object format hint must derive from the local git db
    p.root().join("Cargo.lock").rm_rf();

    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[LOCKING] 1 package to highest compatible version
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn with_lockfile() {
    let (git_dep, _repo) = git::new_sha256_repo("dep1", |p| {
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

    // Generate a lockfile with a SHA256 rev
    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Remove local git db
    // so object format hint must derive from the lockfile's locked revision
    let git_dir = paths::cargo_home().join("git");
    std::fs::remove_dir_all(&git_dir).unwrap();

    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn lockfile_and_cache_db() {
    let (git_dep, _repo) = git::new_sha256_repo("dep1", |p| {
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

    // Generate a lockfile
    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Verify lockfile contains a 64-char SHA256 revision
    let lock = p.read_lockfile();
    let rev_line = lock
        .lines()
        .find(|l| l.contains("dep1") && l.contains('#'))
        .expect("lockfile must with a rev");
    let rev = rev_line.rsplit('#').next().unwrap().trim_matches('"');
    assert_eq!(rev.len(), 64, "expect SHA256 revision, got {rev:?}");

    // Verify cache db is a SHA256 repository
    let db_paths: Vec<_> = glob::glob(paths::cargo_home().join("git/db/dep1-*").to_str().unwrap())
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        db_paths.len(),
        1,
        "expected exactly one db dir: {db_paths:?}"
    );
    let db = git2::Repository::open(&db_paths[0]).unwrap();
    assert_eq!(db.object_format(), git2::ObjectFormat::Sha256);

    // Second build should not re-fetch
    p.cargo("check")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [..] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn dep_with_rev() {
    let (git_dep, repo) = git::new_sha256_repo("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let head = repo.revparse_single("HEAD").unwrap().id().to_string();
    assert_eq!(head.len(), 64, "SHA256 must be 64-chars hex");

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"
                    edition = "2021"

                    [dependencies]
                    dep1 = {{ git = '{}', rev = '{head}' }}
                "#,
                git_dep.url(),
            ),
        )
        .file("src/lib.rs", "use dep1 as _;")
        .build();

    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1?rev=[..]#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [..] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn update_dep() {
    let (git_dep, repo) = git::new_sha256_repo("dep1", |p| {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Modify dep and commit
    git_dep.change_file("src/lib.rs", "// updated");
    git::add(&repo);
    git::commit(&repo);

    // Update and rebuild
    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[LOCKING] 1 package to highest compatible version
[UPDATING] dep1 v1.0.0 ([ROOTURL]/dep1#[..]) -> #[..]

"#]])
        .run();

    p.cargo("check")
        .with_stderr_data(str![[r#"
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [..] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn offline_with_cached_db() {
    let (git_dep, _repo) = git::new_sha256_repo("dep1", |p| {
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

    // populates cache first
    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // offline works
    p.cargo("check --frozen")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [..] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn sha256_and_sha1_deps_coexist() {
    let (sha256_dep, _repo256) = git::new_sha256_repo("dep256", |p| {
        p.file("Cargo.toml", &basic_manifest("dep256", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let sha1_dep = git::new("dep1", |p| {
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
                    dep256 = {{ git = '{}' }}
                    dep1 = {{ git = '{}' }}
                "#,
                sha256_dep.url(),
                sha1_dep.url()
            ),
        )
        .file("src/lib.rs", "use dep1 as _; use dep256 as _;")
        .build();

    p.cargo("check")
        .with_stderr_data(
            str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[UPDATING] git repository `[ROOTURL]/dep256`
[LOCKING] 2 packages to highest compatible versions
[CHECKING] dep256 v1.0.0 ([ROOTURL]/dep256#[..])
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [..] target(s) in [ELAPSED]s
fatal: mismatched algorithms: client sha1; server sha256

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn update_after_remote_switched_from_sha1_to_sha256() {
    let git_dep = git::new("dep1", |p| {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    git::new_sha256("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[UPDATING] dep1 v1.0.0 ([ROOTURL]/dep1#[..]) -> #[..]

"#]])
        .run();
}

#[cargo_test]
fn update_after_remote_switched_from_sha256_to_sha1() {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    git::new("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha256; server sha1
[LOCKING] 1 package to highest compatible version
[UPDATING] dep1 v1.0.0 ([ROOTURL]/dep1#[..]) -> #[..]

"#]])
        .run();
}

#[cargo_test]
fn lockfile_with_cached_db_after_remote_switched_from_sha1_to_sha256() {
    let git_dep = git::new("dep1", |p| {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    let old_rev = git2::Repository::open(git_dep.root())
        .unwrap()
        .head()
        .unwrap()
        .target()
        .unwrap()
        .to_string();
    let (_, repo) = git::new_sha256_repo("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });
    let new_rev = repo.head().unwrap().target().unwrap().to_string();

    // As if the lockfile was updated elsewhere after the remote was re-created
    let lock = p.read_lockfile().replace(&old_rev, &new_rev);
    p.change_file("Cargo.lock", &lock);

    p.cargo("check")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn lockfile_without_cached_db_after_remote_switched_from_sha1_to_sha256() {
    let git_dep = git::new("dep1", |p| {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    git::new_sha256("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });
    std::fs::remove_dir_all(paths::cargo_home().join("git")).unwrap();

    p.cargo("check")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[ERROR] failed to get `dep1` as a dependency of package `foo v0.0.0 ([ROOT]/foo)`

Caused by:
  failed to load source for dependency `dep1`

Caused by:
  unable to update [ROOTURL]/dep1#[..]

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
fn lockfile_with_cached_db_after_remote_switched_from_sha256_to_sha1() {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    git::new("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });

    p.cargo("check")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn lockfile_without_cached_db_after_remote_switched_from_sha256_to_sha1() {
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
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha1; server sha256
[LOCKING] 1 package to highest compatible version
[CHECKING] dep1 v1.0.0 ([ROOTURL]/dep1#[..])
[CHECKING] foo v0.0.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    git::new("dep1", |p| {
        p.file("Cargo.toml", &basic_manifest("dep1", "1.0.0"))
            .file("src/lib.rs", "")
    });
    std::fs::remove_dir_all(paths::cargo_home().join("git")).unwrap();

    p.cargo("check")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/dep1`
fatal: mismatched algorithms: client sha256; server sha1
[ERROR] failed to get `dep1` as a dependency of package `foo v0.0.0 ([ROOT]/foo)`

Caused by:
  failed to load source for dependency `dep1`

Caused by:
  unable to update [ROOTURL]/dep1#[..]

Caused by:
  failed to clone into: [ROOT]/home/.cargo/git/db/dep1-[HASH]

Caused by:
  `git fetch` failed for [ROOTURL]/dep1

  [HELP] re-try with `net.git-fetch-with-cli = false` to see if it resolves the problem
  https://doc.rust-lang.org/cargo/reference/config.html#netgit-fetch-with-cli

"#]])
        .run();
}
