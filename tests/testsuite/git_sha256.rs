//! Tests for SHA256 git repository support (`-Zgit=sha256`).

use cargo_test_support::basic_manifest;
use cargo_test_support::git;
use cargo_test_support::project;

use crate::prelude::*;

#[cargo_test]
fn sha256_gated_libgit2() {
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

    p.cargo("check")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .with_status(101)
        .with_stderr_contains(
            "[..]the remote uses sha256 object ids, but the repository uses sha1[..]",
        )
        .run();
}

#[cargo_test]
fn sha256_gated_with_cached_db() {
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
    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();

    p.cargo("check")
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}

#[cargo_test]
fn sha256_gated_with_lockfile() {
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
    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();

    p.cargo("check")
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}

#[cargo_test]
fn sha256_gated_gitoxide_with_sha256_flag() {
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

    p.cargo("check -Zgit=sha256 -Zgitoxide=fetch")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .masquerade_as_nightly_cargo(&["git=sha256", "gitoxide=fetch"])
        .with_status(101)
        .with_stderr_contains("[..]A hash sized 64 hexadecimal characters is invalid[..]")
        .run();
}

#[cargo_test]
fn sha256_gated_gitoxide_without_sha256_flag() {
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

    p.cargo("check -Zgitoxide=fetch")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .masquerade_as_nightly_cargo(&["gitoxide=fetch"])
        .with_status(101)
        .with_stderr_contains("[..]A hash sized 64 hexadecimal characters is invalid[..]")
        .run();
}

#[cargo_test]
fn sha256_basic() {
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

    p.cargo("check -Zgit=sha256")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "false")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains(
            "[..]the remote uses sha256 object ids, but the repository uses sha1[..]",
        )
        .run();
}

#[cargo_test]
fn sha256_dep_with_rev() {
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

    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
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

    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}

#[cargo_test]
fn sha256_lockfile_and_cache_dir() {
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

    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}

#[cargo_test]
fn sha256_update_dep() {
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

    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}

#[cargo_test]
fn sha256_offline_with_cached_db() {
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

    p.cargo("check -Zgit=sha256")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}

#[cargo_test]
fn sha256_fetch_with_cli() {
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

    p.cargo("check -v -Zgit=sha256")
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        .masquerade_as_nightly_cargo(&["git=sha256"])
        .with_status(101)
        .with_stderr_contains("[..]mismatched algorithms: client sha1; server sha256[..]")
        .run();
}
