//! Tests for last-use tracking and auto-gc.
//!
//! Cargo supports an environment variable called `__CARGO_TEST_LAST_USE_NOW`
//! to have cargo pretend that the current time is the given time (in seconds
//! since the unix epoch). This is used throughout these tests to simulate
//! what happens when time passes. The [`days_ago_unix`] and
//! [`months_ago_unix`] functions help with setting this value.

use std::env;
use std::fmt::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use cargo::GlobalContext;
use cargo::util::cache_lock::CacheLockMode;
use cargo::workspace::global_cache_tracker::{
    self, DeferredGlobalLastUse, GlobalCacheTracker, WorkspaceBuildKind,
};
use cargo_test_support::compare::assert_e2e;
use cargo_test_support::paths;
use cargo_test_support::paths::ReadOnly;
use cargo_test_support::registry::{Package, RegistryBuilder};
use cargo_test_support::{
    Execs, Project, ProjectBuilder, basic_manifest, execs, git, process, project, retry,
    rustc_host, sleep_ms, str, symlink_supported, thread_wait_timeout,
};
use itertools::Itertools;

use super::config::GlobalContextBuilder;
use crate::prelude::*;
use crate::utils::cargo_process;

/// Helper to create a simple `foo` project which depends on a registry
/// dependency called `bar`.
fn basic_foo_bar_project() -> Project {
    Package::new("bar", "1.0.0").publish();
    project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "1.0"

                [lints.cargo]
                default = "allow"
            "#,
        )
        .file("src/lib.rs", "")
        .build()
}

/// Helper to get the names of files in a directory as strings.
fn get_names(glob: &str) -> Vec<String> {
    let mut names: Vec<_> = glob::glob(paths::home().join(glob).to_str().unwrap())
        .unwrap()
        .map(|p| p.unwrap().file_name().unwrap().to_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

fn get_registry_names(which: &str) -> Vec<String> {
    get_names(&format!(".cargo/registry/{which}/*/*"))
}

fn get_index_names() -> Vec<String> {
    get_names(&format!(".cargo/registry/index/*"))
}

fn get_git_db_names() -> Vec<String> {
    get_names(&format!(".cargo/git/db/*"))
}

fn get_git_checkout_names(db_name: &str) -> Vec<String> {
    get_names(&format!(".cargo/git/checkouts/{db_name}/*"))
}

fn workspace_build_dirs() -> Vec<(WorkspaceBuildKind, PathBuf)> {
    let gctx = GlobalContextBuilder::new().build();
    let _lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let mut dirs: Vec<_> = tracker
        .workspace_build_all()
        .unwrap()
        .into_iter()
        .map(|(workspace_build, _timestamp)| (workspace_build.kind, workspace_build.path))
        .collect();
    dirs.sort();
    dirs
}

/// Returns the recorded build units as the build directory, the unit
/// directory relative to it, and the last-use timestamp.
fn build_units() -> Vec<(PathBuf, PathBuf, u64)> {
    let gctx = GlobalContextBuilder::new().build();
    let _lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let mut units: Vec<_> = tracker
        .build_unit_all()
        .unwrap()
        .into_iter()
        .map(|(build_unit, timestamp)| (build_unit.build_dir, build_unit.path, timestamp))
        .collect();
    units.sort();
    units
}

#[track_caller]
fn assert_unit_timestamps(expected: &[(&str, String)]) {
    let units = build_units();
    let timestamps: Vec<_> = units
        .iter()
        .map(|(_, path, timestamp)| (unit_package(path), timestamp.to_string()))
        .sorted()
        .collect();
    assert_eq!(timestamps, expected);
}

/// Returns the host unit directories in `build_dir`, relative to it.
fn build_unit_dirs_on_disk(build_dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = glob::glob(build_dir.join("*/build/*/*").to_str().unwrap())
        .unwrap()
        .map(|p| p.unwrap().strip_prefix(build_dir).unwrap().to_owned())
        .collect();
    dirs.sort();
    dirs
}

/// Returns the package name in a unit path such as
/// `debug/build/foo/0123456789abcdef`.
fn unit_package(path: &Path) -> &str {
    path.iter().rev().nth(1).unwrap().to_str().unwrap()
}

fn days_ago(n: u64) -> SystemTime {
    now() - Duration::from_secs(60 * 60 * 24 * n)
}

fn now() -> SystemTime {
    // This captures the time once to avoid potential time boundaries or
    // inconsistencies affecting a test. For example, on a fast system
    // `days_ago(1)` called twice in a row will return the same answer.
    // However, on a slower system, or if the clock happens to flip over from
    // one second to the next, then it would return different answers. This
    // ensures that it always returns the same answer.
    static START: OnceLock<SystemTime> = OnceLock::new();
    *START.get_or_init(|| SystemTime::now())
}

/// Helper for simulating running cargo in the past. Use with the
/// `__CARGO_TEST_LAST_USE_NOW` environment variable.
pub fn days_ago_unix(n: u64) -> String {
    days_ago(n)
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .to_string()
}

/// Helper for simulating running cargo in the past. Use with the
/// `__CARGO_TEST_LAST_USE_NOW` environment variable.
fn months_ago_unix(n: u64) -> String {
    days_ago_unix(n * 30)
}

/// Populates last-use database and the cache files.
///
/// This makes it easier to more accurately specify exact sizes. Creating
/// specific sizes with `Package` is too difficult.
fn populate_cache(
    gctx: &GlobalContext,
    test_crates: &[(&str, u64, u64, u64)],
) -> (PathBuf, PathBuf) {
    let cache_dir = paths::home().join(".cargo/registry/cache/example.com-a6c4a5adcb232b9a");
    let src_dir = paths::home().join(".cargo/registry/src/example.com-a6c4a5adcb232b9a");

    GlobalCacheTracker::db_path(&gctx)
        .into_path_unlocked()
        .rm_rf();

    let _lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let mut tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let mut deferred = DeferredGlobalLastUse::new();

    cache_dir.rm_rf();
    cache_dir.mkdir_p();
    src_dir.rm_rf();
    src_dir.mkdir_p();
    paths::home()
        .join(".cargo/registry/index/example.com-a6c4a5adcb232b9a")
        .mkdir_p();
    let mut create = |name: &str, age, crate_size: u64, src_size: u64| {
        let crate_filename = format!("{name}.crate").into();
        deferred.mark_registry_crate_used_stamp(
            global_cache_tracker::RegistryCrate {
                encoded_registry_name: "example.com-a6c4a5adcb232b9a".into(),
                crate_filename,
                size: crate_size,
            },
            Some(&days_ago(age)),
        );
        deferred.mark_registry_src_used_stamp(
            global_cache_tracker::RegistrySrc {
                encoded_registry_name: "example.com-a6c4a5adcb232b9a".into(),
                package_dir: name.into(),
                size: Some(src_size),
            },
            Some(&days_ago(age)),
        );
        std::fs::write(
            cache_dir.join(crate_filename),
            "x".repeat(crate_size as usize),
        )
        .unwrap();
        let path = src_dir.join(name);
        path.mkdir_p();
        std::fs::write(path.join("data"), "x".repeat(src_size as usize)).unwrap()
    };

    for (name, age, crate_size, src_size) in test_crates {
        create(name, *age, *crate_size, *src_size);
    }
    deferred.save(&mut tracker).unwrap();

    (cache_dir, src_dir)
}

/// Returns an `Execs` that will run the rustup `cargo` proxy from the global
/// system's cargo home directory.
fn rustup_cargo() -> Execs {
    // Modify the PATH to ensure that `cargo` and `rustc` come from
    // CARGO_HOME rather than a build output directory on Windows.
    let real_cargo_home_bin = Path::new(&std::env::var_os("CARGO_HOME").unwrap()).join("bin");
    let mut paths = vec![real_cargo_home_bin];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let path = env::join_paths(paths).unwrap();
    let mut e = execs().with_process_builder(process("cargo"));
    e.env("PATH", path);
    e
}

#[cargo_test]
fn clean_gc_gated() {
    cargo_process("clean gc")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] the `cargo clean gc` command is unstable, and only available on the nightly channel of Cargo, but this is the `stable` channel
See https://doc.rust-lang.org/book/appendix-07-nightly-rust.html for more information about Rust release channels.
See https://github.com/rust-lang/cargo/issues/12633 for more information about the `cargo clean gc` command.

"#]]
        )
        .run();
}

#[cargo_test]
fn implies_source() {
    // Checks that when a src, crate, or checkout is marked as used, the
    // corresponding index or git db also gets marked as used.
    let gctx = GlobalContextBuilder::new().build();
    let _lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let mut deferred = DeferredGlobalLastUse::new();
    let mut tracker = GlobalCacheTracker::new(&gctx).unwrap();

    deferred.mark_registry_crate_used(global_cache_tracker::RegistryCrate {
        encoded_registry_name: "example.com-a6c4a5adcb232b9a".into(),
        crate_filename: "regex-1.8.4.crate".into(),
        size: 123,
    });
    deferred.mark_registry_src_used(global_cache_tracker::RegistrySrc {
        encoded_registry_name: "index.crates.io-6f17d22bba15001f".into(),
        package_dir: "rand-0.8.5".into(),
        size: None,
    });
    deferred.mark_git_checkout_used(global_cache_tracker::GitCheckout {
        encoded_git_name: "cargo-e7ff1db891893a9e".into(),
        short_name: "f0a4ee0".into(),
        size: None,
    });
    deferred.save(&mut tracker).unwrap();

    let mut indexes = tracker.registry_index_all().unwrap();
    assert_eq!(indexes.len(), 2);
    indexes.sort_by(|a, b| a.0.encoded_registry_name.cmp(&b.0.encoded_registry_name));
    assert_eq!(
        indexes[0].0.encoded_registry_name,
        "example.com-a6c4a5adcb232b9a"
    );
    assert_eq!(
        indexes[1].0.encoded_registry_name,
        "index.crates.io-6f17d22bba15001f"
    );

    let dbs = tracker.git_db_all().unwrap();
    assert_eq!(dbs.len(), 1);
    assert_eq!(dbs[0].0.encoded_git_name, "cargo-e7ff1db891893a9e");
}

#[cargo_test]
fn auto_gc_defaults() {
    // Checks that the auto-gc deletes old entries, and leaves new ones intact.
    Package::new("old", "1.0.0").publish();
    Package::new("new", "1.0.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                old = "1.0"
                new = "1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    // Populate the last-use data.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0", "old-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // Run again with just one package. Make sure the old src gets deleted,
    // but .crate does not.
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            new = "1.0"
        "#,
    );
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(2))
        .run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // Run again after the .crate should have aged out.
    p.cargo("check").run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0"]);
    assert_eq!(get_registry_names("cache"), ["new-1.0.0.crate"]);
}

#[cargo_test]
fn auto_gc_config_gated() {
    // gc.auto config options should be ignored without -Zgc
    Package::new("old", "1.0.0").publish();
    Package::new("new", "1.0.0").publish();
    let p = project()
        .file(
            ".cargo/config.toml",
            r#"
                [gc.auto]
                frequency = "always"
                max-src-age = "1 day"
                max-crate-age = "3 days"
                max-index-age = "3 days"
                max-git-co-age = "1 day"
                max-git-db-age = "3 days"
            "#,
        )
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                old = "1.0"
                new = "1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    // Populate the last-use data.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0", "old-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // Run again with just one package. Without -Zgc, it should use the
    // defaults and ignore the config. Nothing should get deleted since the
    // defaults are much greater than 4 days.
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            new = "1.0"
        "#,
    );

    p.cargo("check").run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0", "old-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["new-1.0.0.crate", "old-1.0.0.crate"]
    );
}

#[cargo_test]
fn auto_gc_config() {
    // Can configure auto gc settings.
    Package::new("old", "1.0.0").publish();
    Package::new("new", "1.0.0").publish();
    let p = project()
        .file(
            ".cargo/config.toml",
            r#"
                [cache]
                auto-clean-frequency = "always"
                [cache.global-clean]
                max-src-age = "1 day"
                max-crate-age = "3 days"
                max-index-age = "3 days"
                max-git-co-age = "1 day"
                max-git-db-age = "3 days"
            "#,
        )
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                old = "1.0"
                new = "1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    // Populate the last-use data.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0", "old-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // Run again with just one package. Make sure the old src gets deleted,
    // but .crate does not.
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            new = "1.0"
        "#,
    );
    p.cargo("check")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // Run again after the .crate should have aged out.
    p.cargo("check")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0"]);
    assert_eq!(get_registry_names("cache"), ["new-1.0.0.crate"]);
}

#[cargo_test]
fn frequency() {
    // cache.auto-clean-frequency settings
    let p = basic_foo_bar_project();
    p.change_file(
        ".cargo/config.toml",
        r#"
            [cache]
            auto-clean-frequency = "never"
        "#,
    );
    // Populate data in the past.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    assert_eq!(get_index_names().len(), 1);
    assert_eq!(get_registry_names("src"), ["bar-1.0.0"]);
    assert_eq!(get_registry_names("cache"), ["bar-1.0.0.crate"]);

    p.change_file("Cargo.toml", &basic_manifest("foo", "0.2.0"));

    // Try after the default expiration time, with "never" it shouldn't gc.
    p.cargo("check").run();
    assert_eq!(get_index_names().len(), 1);
    assert_eq!(get_registry_names("src"), ["bar-1.0.0"]);
    assert_eq!(get_registry_names("cache"), ["bar-1.0.0.crate"]);

    // Try again with a setting that allows it to run.
    p.cargo("check")
        .env("CARGO_CACHE_AUTO_CLEAN_FREQUENCY", "1 day")
        .run();
    assert_eq!(get_index_names().len(), 0);
    assert_eq!(get_registry_names("src").len(), 0);
    assert_eq!(get_registry_names("cache").len(), 0);
}

#[cargo_test]
fn auto_gc_index() {
    // Deletes the index if it hasn't been used in a while.
    let p = basic_foo_bar_project();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    assert_eq!(get_index_names().len(), 1);

    // Make sure it stays within the time frame.
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
        "#,
    );
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(2))
        .run();
    assert_eq!(get_index_names().len(), 1);

    // After it expires, it should be deleted.
    p.cargo("check").run();
    assert_eq!(get_index_names().len(), 0);
}

#[cargo_test]
fn auto_gc_git() {
    // auto-gc should delete git checkouts and dbs.

    // Returns the short git name of a checkout.
    let short_id = |repo: &git2::Repository| -> String {
        let head = repo.revparse_single("HEAD").unwrap();
        let short_id = head.short_id().unwrap();
        short_id.as_str().unwrap().to_owned()
    };

    // Set up a git dependency and fetch it and populate the database,
    // 6 months in the past.
    let (git_project, git_repo) = git::new_repo("bar", |p| {
        p.file("Cargo.toml", &basic_manifest("bar", "1.0.0"))
            .file("src/lib.rs", "")
    });
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = {{ git = '{}' }}
            "#,
                git_project.url()
            ),
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(6))
        .run();
    let db_names = get_git_db_names();
    assert_eq!(db_names.len(), 1);
    let first_short_oid = short_id(&git_repo);
    assert_eq!(
        get_git_checkout_names(&db_names[0]),
        [first_short_oid.clone()]
    );

    // Use a new git checkout, should keep both.
    git_project.change_file("src/lib.rs", "// modified");
    git::add(&git_repo);
    git::commit(&git_repo);
    p.cargo("update")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(6))
        .run();
    assert_eq!(get_git_db_names().len(), 1);
    let second_short_oid = short_id(&git_repo);
    let mut both = vec![first_short_oid, second_short_oid.clone()];
    both.sort();
    assert_eq!(get_git_checkout_names(&db_names[0]), both);

    // In the future, using the second checkout should delete the first.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    assert_eq!(get_git_db_names().len(), 1);
    assert_eq!(
        get_git_checkout_names(&db_names[0]),
        [second_short_oid.clone()]
    );

    // After three months, the db should get deleted.
    p.change_file("Cargo.toml", &basic_manifest("foo", "0.2.0"));
    p.cargo("check").run();
    assert_eq!(get_git_db_names().len(), 0);
    assert_eq!(get_git_checkout_names(&db_names[0]).len(), 0);
}

#[cargo_test]
fn auto_gc_various_commands() {
    // Checks that auto gc works with a variety of commands.
    //
    // Auto-gc is only run on a subset of commands. Generally it is run on
    // commands that are already doing a lot of work, or heavily involve the
    // use of the registry.
    Package::new("bar", "1.0.0").publish();
    let cmds = ["check", "fetch"];
    for cmd in cmds {
        eprintln!("checking command {cmd}");
        let p = project()
            .file(
                "Cargo.toml",
                r#"
                    [package]
                    name = "foo"
                    version = "0.1.0"
                    edition = "2015"

                    [dependencies]
                    bar = "1.0"
                "#,
            )
            .file("src/lib.rs", "")
            .build();
        // Populate the last-use data.
        p.cargo(cmd)
            .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
            .run();
        let gctx = GlobalContextBuilder::new().build();
        let lock = gctx
            .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
            .unwrap();
        let tracker = GlobalCacheTracker::new(&gctx).unwrap();
        let indexes = tracker.registry_index_all().unwrap();
        assert_eq!(indexes.len(), 1);
        let crates = tracker.registry_crate_all().unwrap();
        assert_eq!(crates.len(), 1);
        let srcs = tracker.registry_src_all().unwrap();
        assert_eq!(srcs.len(), 1);
        drop(lock);

        // After everything is aged out, it should all be deleted.
        p.change_file("Cargo.toml", &basic_manifest("foo", "0.2.0"));
        p.cargo(cmd).run();
        let lock = gctx
            .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
            .unwrap();
        let indexes = tracker.registry_index_all().unwrap();
        assert_eq!(indexes.len(), 0);
        let crates = tracker.registry_crate_all().unwrap();
        assert_eq!(crates.len(), 0);
        let srcs = tracker.registry_src_all().unwrap();
        assert_eq!(srcs.len(), 0);
        drop(tracker);
        drop(lock);
        paths::home().join(".cargo/registry").rm_rf();
        GlobalCacheTracker::db_path(&gctx)
            .into_path_unlocked()
            .rm_rf();
    }
}

#[cargo_test]
fn updates_last_use_various_commands() {
    // Checks that last-use tracking is updated by various commands.
    //
    // Not *all* commands update the index tracking, even though they
    // technically involve reading the index. There isn't a convenient place
    // to ensure it gets saved while avoiding saving too often in other
    // commands. For the most part, this should be fine, since these commands
    // usually aren't run without running one of the commands that does save
    // the tracking. Some of the commands are:
    //
    // - login, owner, yank, search
    // - report future-incompatibilities
    // - package --no-verify
    // - fetch --locked
    Package::new("bar", "1.0.0").publish();
    let cmds = [
        // name, expected_crates (0=doesn't download)
        ("check", 1),
        ("fetch", 1),
        ("tree", 1),
        ("generate-lockfile", 0),
        ("update", 0),
        ("metadata", 1),
        ("vendor --respect-source-config", 1),
    ];
    for (cmd, expected_crates) in cmds {
        eprintln!("checking command {cmd}");
        let p = project()
            .file(
                "Cargo.toml",
                r#"
                    [package]
                    name = "foo"
                    version = "0.1.0"
                    edition = "2015"

                    [dependencies]
                    bar = "1.0"
                "#,
            )
            .file("src/lib.rs", "")
            .build();
        // Populate the last-use data.
        p.cargo(cmd).run();
        let gctx = GlobalContextBuilder::new().build();
        let lock = gctx
            .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
            .unwrap();
        let tracker = GlobalCacheTracker::new(&gctx).unwrap();
        let indexes = tracker.registry_index_all().unwrap();
        assert_eq!(indexes.len(), 1);
        let crates = tracker.registry_crate_all().unwrap();
        assert_eq!(crates.len(), expected_crates);
        let srcs = tracker.registry_src_all().unwrap();
        assert_eq!(srcs.len(), expected_crates);
        drop(tracker);
        drop(lock);
        paths::home().join(".cargo/registry").rm_rf();
        GlobalCacheTracker::db_path(&gctx)
            .into_path_unlocked()
            .rm_rf();
    }
}

#[cargo_test]
fn both_git_and_http_index_cleans() {
    // Checks that either the git or http index cache gets cleaned.
    let _crates_io = RegistryBuilder::new().build();
    let _alternative = RegistryBuilder::new().alternative().http_index().build();
    Package::new("from_git", "1.0.0").publish();
    Package::new("from_http", "1.0.0")
        .alternative(true)
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                from_git = "1.0"
                from_http = { version = "1.0", registry = "alternative" }
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("update")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    let gctx = GlobalContextBuilder::new().build();
    let lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let indexes = tracker.registry_index_all().unwrap();
    assert_eq!(indexes.len(), 2);
    assert_eq!(get_index_names().len(), 2);
    drop(lock);

    // Running in the future without these indexes should delete them.
    p.change_file("Cargo.toml", &basic_manifest("foo", "0.2.0"));
    p.cargo("clean gc")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .run();
    let lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let indexes = tracker.registry_index_all().unwrap();
    assert_eq!(indexes.len(), 0);
    assert_eq!(get_index_names().len(), 0);
    drop(lock);
}

#[cargo_test]
fn clean_gc_dry_run() {
    // Basic `clean --gc --dry-run` test.
    let p = basic_foo_bar_project();
    // Populate the last-use data.
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();

    let registry_root = paths::home().join(".cargo/registry");
    let glob_registry = |name| -> PathBuf {
        let mut paths: Vec<_> = glob::glob(registry_root.join(name).join("*").to_str().unwrap())
            .unwrap()
            .map(|p| p.unwrap())
            .collect();
        assert_eq!(paths.len(), 1);
        paths.pop().unwrap()
    };
    let index = glob_registry("index").ls_r();
    let src = glob_registry("src").ls_r();
    let cache = glob_registry("cache").ls_r();
    let mut expected_files = index
        .iter()
        .chain(src.iter())
        .chain(cache.iter())
        .map(|p| p.to_str().unwrap())
        .join("\n");
    expected_files.push_str("\n");
    let expected_files = snapbox::filter::normalize_paths(&expected_files);
    let expected_files = assert_e2e().redactions().redact(&expected_files);

    p.cargo("clean gc --dry-run -v")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stdout_data(expected_files.as_str().unordered())
        .with_stderr_data(str![[r#"
[SUMMARY] [FILE_NUM] files, [FILE_SIZE]B total
[WARNING] no files deleted due to --dry-run

"#]])
        .run();

    // Again, make sure the information is still tracked.
    p.cargo("clean gc --dry-run -v")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stdout_data(expected_files.as_str().unordered())
        .with_stderr_data(str![[r#"
[SUMMARY] [FILE_NUM] files, [FILE_SIZE]B total
[WARNING] no files deleted due to --dry-run

"#]])
        .run();
}

#[cargo_test]
fn clean_default_gc() {
    // `clean gc` without options should also gc
    let p = basic_foo_bar_project();
    // Populate the last-use data.
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    p.cargo("clean gc -v")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(
            str![[r#"
[REMOVING] [ROOT]/home/.cargo/registry/index/-[HASH]
[REMOVING] [ROOT]/home/.cargo/registry/src/-[HASH]
[REMOVING] [ROOT]/home/.cargo/registry/cache/-[HASH]
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn tracks_sizes() {
    // Checks that sizes are properly tracked in the db.
    Package::new("dep1", "1.0.0")
        .file("src/lib.rs", "")
        .publish();
    Package::new("dep2", "1.0.0")
        .file("src/lib.rs", "")
        .file("data", &"abcdefghijklmnopqrstuvwxyz".repeat(1000))
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                dep1 = "1.0"
                dep2 = "1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("fetch").run();

    // Check that the crate sizes are the same as on disk.
    let gctx = GlobalContextBuilder::new().build();
    let _lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let mut crates = tracker.registry_crate_all().unwrap();
    crates.sort_by(|a, b| a.0.crate_filename.cmp(&b.0.crate_filename));
    let db_sizes: Vec<_> = crates.iter().map(|c| c.0.size).collect();

    let mut actual: Vec<_> = p
        .glob(paths::home().join(".cargo/registry/cache/*/*"))
        .map(|p| p.unwrap())
        .collect();
    actual.sort();
    let actual_sizes: Vec<_> = actual
        .iter()
        .map(|path| std::fs::metadata(path).unwrap().len())
        .collect();
    assert_eq!(db_sizes, actual_sizes);

    // Also check the src sizes are computed.
    let mut srcs = tracker.registry_src_all().unwrap();
    srcs.sort_by(|a, b| a.0.package_dir.cmp(&b.0.package_dir));
    let db_sizes: Vec<_> = srcs.iter().map(|c| c.0.size.unwrap()).collect();
    let mut actual: Vec<_> = p
        .glob(paths::home().join(".cargo/registry/src/*/*"))
        .map(|p| p.unwrap())
        .collect();
    actual.sort();
    // .cargo-ok is not tracked in the size.
    actual.iter().for_each(|p| p.join(".cargo-ok").rm_rf());
    let actual_sizes: Vec<_> = actual
        .iter()
        .map(|path| cargo_util::du(path, &[]).unwrap())
        .collect();
    assert_eq!(db_sizes, actual_sizes);
    assert!(db_sizes[1] > 26000);
}

#[cargo_test]
fn max_size() {
    // Checks --max-crate-size and --max-src-size with various cleaning thresholds.
    let gctx = GlobalContextBuilder::new().build();

    let test_crates = [
        // name, age, crate_size, src_size
        ("a-1.0.0", 5, 1, 1),
        ("b-1.0.0", 6, 2, 2),
        ("c-1.0.0", 3, 3, 3),
        ("d-1.0.0", 2, 4, 4),
        ("e-1.0.0", 2, 5, 5),
        ("f-1.0.0", 9, 6, 6),
        ("g-1.0.0", 1, 1, 1),
    ];

    // Determine the order things get deleted so they can be verified.
    let mut names_by_timestamp: Vec<_> = test_crates
        .iter()
        .map(|(name, age, _, _)| (days_ago_unix(*age), name))
        .collect();
    names_by_timestamp.sort();
    let names_by_timestamp: Vec<_> = names_by_timestamp
        .into_iter()
        .map(|(_, name)| name)
        .collect();

    // This exercises the different boundary conditions.
    for (clean_size, files) in [
        (22, 0),
        (21, 1),
        (16, 1),
        (15, 2),
        (14, 2),
        (13, 3),
        (12, 4),
        (10, 4),
        (9, 5),
        (6, 5),
        (5, 6),
        (1, 6),
        (0, 7),
    ] {
        let (removed, kept) = names_by_timestamp.split_at(files);
        // --max-crate-size
        let (cache_dir, src_dir) = populate_cache(&gctx, &test_crates);
        let mut stderr = String::new();
        for name in removed {
            writeln!(stderr, "[REMOVING] [..]{name}.crate").unwrap();
        }
        let total_display = if removed.is_empty() {
            ""
        } else {
            ", [FILE_SIZE]B total"
        };
        let files_display = if files == 0 {
            "0 files"
        } else if files == 1 {
            "1 file"
        } else {
            "[FILE_NUM] files"
        };
        writeln!(stderr, "[REMOVED] {files_display}{total_display}").unwrap();
        cargo_process(&format!("clean gc -Zgc -v --max-crate-size={clean_size}"))
            .masquerade_as_nightly_cargo(&["gc"])
            .with_stderr_data(stderr.unordered())
            .run();
        for name in kept {
            assert!(cache_dir.join(format!("{name}.crate")).exists());
        }
        for name in removed {
            assert!(!cache_dir.join(format!("{name}.crate")).exists());
        }

        // --max-src-size
        populate_cache(&gctx, &test_crates);
        let mut stderr = String::new();
        for name in removed {
            writeln!(stderr, "[REMOVING] [..]{name}").unwrap();
        }
        let total_display = if removed.is_empty() {
            ""
        } else {
            ", [FILE_SIZE]B total"
        };
        writeln!(stderr, "[REMOVED] {files_display}{total_display}").unwrap();
        cargo_process(&format!("clean gc -Zgc -v --max-src-size={clean_size}"))
            .masquerade_as_nightly_cargo(&["gc"])
            .with_stderr_data(stderr.unordered())
            .run();
        for name in kept {
            assert!(src_dir.join(name).exists());
        }
        for name in removed {
            assert!(!src_dir.join(name).exists());
        }
    }
}

#[cargo_test]
fn max_size_untracked_crate() {
    // When a .crate file exists from an older version of cargo that did not
    // track sizes, `clean --max-crate-size` should populate the db with the
    // sizes.
    let gctx = GlobalContextBuilder::new().build();
    let cache = paths::home().join(".cargo/registry/cache/example.com-a6c4a5adcb232b9a");
    cache.mkdir_p();
    paths::home()
        .join(".cargo/registry/index/example.com-a6c4a5adcb232b9a")
        .mkdir_p();
    // Create the `.crate files.
    let test_crates = [
        // name, size
        ("a-1.0.0.crate", 1234),
        ("b-1.0.0.crate", 42),
        ("c-1.0.0.crate", 0),
    ];
    for (name, size) in test_crates {
        std::fs::write(cache.join(name), "x".repeat(size as usize)).unwrap()
    }
    // This should scan the directory and populate the db with the size information.
    cargo_process("clean gc -Zgc -v --max-crate-size=100000")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    // Check that it stored the size data.
    let _lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let crates = tracker.registry_crate_all().unwrap();
    let mut actual: Vec<_> = crates
        .iter()
        .map(|(rc, _time)| (rc.crate_filename.as_str(), rc.size))
        .collect();
    actual.sort();
    assert_eq!(test_crates, actual.as_slice());
}

/// Helper to prepare the max-size test.
fn max_size_untracked_prepare() -> (GlobalContext, Project) {
    // First, publish and download a dependency.
    let p = basic_foo_bar_project();
    p.cargo("fetch").run();
    // Pretend it was an older version that did not track last-use.
    let gctx = GlobalContextBuilder::new().build();
    GlobalCacheTracker::db_path(&gctx)
        .into_path_unlocked()
        .rm_rf();
    (gctx, p)
}

/// Helper to verify the max-size test.
fn max_size_untracked_verify(gctx: &GlobalContext) {
    let actual: Vec<_> = glob::glob(
        paths::home()
            .join(".cargo/registry/src/*/*")
            .to_str()
            .unwrap(),
    )
    .unwrap()
    .map(|p| p.unwrap())
    .collect();
    assert_eq!(actual.len(), 1);
    let actual_size = cargo_util::du(&actual[0], &[]).unwrap();
    let lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let srcs = tracker.registry_src_all().unwrap();
    assert_eq!(srcs.len(), 1);
    assert_eq!(srcs[0].0.size, Some(actual_size));
    drop(lock);
}

#[cargo_test]
fn max_size_untracked_src_from_use() {
    // When a src directory exists from an older version of cargo that did not
    // track sizes, doing a build should populate the db with an entry with an
    // unknown size. `clean --max-src-size` should then fix the size.
    let (gctx, p) = max_size_untracked_prepare();

    // Run a command that will update the db with an unknown src size.
    p.cargo("tree").run();
    // Check that it is None.
    let lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let srcs = tracker.registry_src_all().unwrap();
    assert_eq!(srcs.len(), 1);
    assert_eq!(srcs[0].0.size, None);
    drop(lock);

    // Fix the size.
    p.cargo("clean gc -v --max-src-size=10000")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    max_size_untracked_verify(&gctx);
}

#[cargo_test]
fn max_size_untracked_src_from_clean() {
    // When a src directory exists from an older version of cargo that did not
    // track sizes, `clean --max-src-size` should populate the db with the
    // sizes.
    let (gctx, p) = max_size_untracked_prepare();

    // Clean should scan the src and update the db.
    p.cargo("clean gc -v --max-src-size=10000")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    max_size_untracked_verify(&gctx);
}

#[cargo_test]
fn max_download_size() {
    // --max-download-size
    //
    // This creates some sample crates of specific sizes, and then tries
    // deleting at various specific size thresholds that exercise different
    // edge conditions.
    let gctx = GlobalContextBuilder::new().build();

    let test_crates = [
        // name, age, crate_size, src_size
        ("d-1.0.0", 4, 4, 5),
        ("c-1.0.0", 3, 3, 3),
        ("a-1.0.0", 1, 2, 5),
        ("b-1.0.0", 1, 1, 7),
    ];

    for (max_size, num_deleted, files_deleted) in [
        (30, 0, 0),
        (29, 1, 1),
        (24, 2, 2),
        (20, 3, 3),
        (1, 7, 7),
        (0, 8, 8),
    ] {
        populate_cache(&gctx, &test_crates);
        // Determine the order things will be deleted.
        let delete_order: Vec<String> = test_crates
            .iter()
            .flat_map(|(name, _, _, _)| [name.to_string(), format!("{name}.crate")])
            .collect();
        let (removed, _kept) = delete_order.split_at(num_deleted);
        let mut stderr = String::new();
        for name in removed {
            writeln!(stderr, "[REMOVING] [..]{name}").unwrap();
        }
        let files_display = if files_deleted == 0 {
            "0 files"
        } else if files_deleted == 1 {
            "1 file"
        } else {
            "[FILE_NUM] files"
        };
        let total_display = if removed.is_empty() {
            ""
        } else {
            ", [FILE_SIZE]B total"
        };
        writeln!(stderr, "[REMOVED] {files_display}{total_display}",).unwrap();
        cargo_process(&format!("clean gc -Zgc -v --max-download-size={max_size}"))
            .masquerade_as_nightly_cargo(&["gc"])
            .with_stderr_data(stderr.unordered())
            .run();
    }
}

#[cargo_test]
fn package_cache_lock_during_build() {
    // Verifies that a shared lock is held during a build. Resolution and
    // downloads should be OK while that is held, but mutation should block.
    //
    // This works by launching a build with a build script that will pause.
    // Then it performs other cargo commands and verifies their behavior.
    Package::new("bar", "1.0.0").publish();
    let p_foo = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "1.0"

                [lints.cargo]
                default = "allow"
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "build.rs",
            r#"
                fn main() {
                    std::fs::write("blocking", "").unwrap();
                    let path = std::path::Path::new("ready");
                    loop {
                        if path.exists() {
                            break;
                        } else {
                            std::thread::sleep(std::time::Duration::from_millis(100))
                        }
                    }
                }
            "#,
        )
        .build();
    let p_foo2 = project()
        .at("foo2")
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo2"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "1.0"

                [lints.cargo]
                default = "allow"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    // Start a build that will pause once the build starts.
    let mut foo_child = p_foo
        .cargo("check")
        .build_command()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Wait for it to enter build script.
    retry(100, || p_foo.root().join("blocking").exists().then_some(()));

    // Start a build with a different target directory. It should not block,
    // even though it gets a download lock, and then a shared lock.
    //
    // Also verify that auto-gc gets disabled.
    p_foo2
        .cargo("check")
        .env("CARGO_CACHE_AUTO_CLEAN_FREQUENCY", "always")
        .env("CARGO_LOG", "gc=debug")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[ELAPSED]s DEBUG gc: unable to acquire mutate lock, auto gc disabled
[CHECKING] bar v1.0.0
[CHECKING] foo2 v0.1.0 ([ROOT]/foo2)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Ensure that the first build really blocked.
    assert!(matches!(foo_child.try_wait(), Ok(None)));

    // Cleaning while a command is running should block.
    let mut clean_cmd = p_foo2
        .cargo("clean gc --max-download-size=0")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .build_command();
    clean_cmd.stderr(Stdio::piped());
    let mut clean_child = clean_cmd.spawn().unwrap();

    // Give the clean command a chance to finish (it shouldn't).
    sleep_ms(500);
    // They should both still be running.
    assert!(matches!(foo_child.try_wait(), Ok(None)));
    assert!(matches!(clean_child.try_wait(), Ok(None)));

    // Let the original build finish.
    p_foo.change_file("ready", "");

    // Wait for clean to finish.
    let thread = std::thread::spawn(|| clean_child.wait_with_output().unwrap());
    let output = thread_wait_timeout(100, thread);
    assert!(output.status.success());
    // Validate the output of the clean.
    execs()
        .with_stderr_data(str![[r#"
[BLOCKING] waiting for file lock on package cache mutation
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run_output(&output);
}

#[cargo_test]
fn read_only_locking_auto_gc() {
    // Tests the behavior for auto-gc on a read-only directory.
    let p = basic_foo_bar_project();
    // Populate cache.
    p.cargo("fetch").run();
    let cargo_home = paths::cargo_home();
    // Test when it can't update auto-gc db.
    let readonly = ReadOnly::new(&cargo_home);
    p.cargo("check")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[CHECKING] bar v1.0.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
    // Try again without the last-use existing (such as if the cache was
    // populated by an older version of cargo).
    drop(readonly);
    let gctx = GlobalContextBuilder::new().build();
    GlobalCacheTracker::db_path(&gctx)
        .into_path_unlocked()
        .rm_rf();
    let _readonly = ReadOnly::new(&cargo_home);
    p.cargo("check")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn delete_index_also_deletes_crates() {
    // Checks that when an index is delete that src and cache directories also get deleted.
    let p = basic_foo_bar_project();
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();

    assert_eq!(get_registry_names("src"), ["bar-1.0.0"]);
    assert_eq!(get_registry_names("cache"), ["bar-1.0.0.crate"]);

    p.cargo("clean gc")
        .arg("--max-index-age=0 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();

    assert_eq!(get_registry_names("src").len(), 0);
    assert_eq!(get_registry_names("cache").len(), 0);
}

#[cargo_test]
fn clean_syncs_missing_files() {
    // When files go missing in the cache, clean operations that need to track
    // the size should also remove them from the database.
    Package::new("bar", "1.0.0").publish();
    Package::new("baz", "1.0.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "1.0"
                baz = "1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("fetch").run();

    // Verify things are tracked.
    let gctx = GlobalContextBuilder::new().build();
    let lock = gctx
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&gctx).unwrap();
    let crates = tracker.registry_crate_all().unwrap();
    assert_eq!(crates.len(), 2);
    let srcs = tracker.registry_src_all().unwrap();
    assert_eq!(srcs.len(), 2);
    drop(lock);

    // Remove the files.
    for pattern in [
        ".cargo/registry/cache/*/bar-1.0.0.crate",
        ".cargo/registry/src/*/bar-1.0.0",
    ] {
        p.glob(paths::home().join(pattern))
            .map(|p| p.unwrap())
            .next()
            .unwrap()
            .rm_rf();
    }

    // Clean should update the db.
    p.cargo("clean gc -v --max-download-size=1GB")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();

    // Verify
    let crates = tracker.registry_crate_all().unwrap();
    assert_eq!(crates.len(), 1);
    let srcs = tracker.registry_src_all().unwrap();
    assert_eq!(srcs.len(), 1);
}

#[cargo_test]
fn offline_doesnt_auto_gc() {
    // When running offline, auto-gc shouldn't run.
    let p = basic_foo_bar_project();
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    // Remove the dependency.
    p.change_file("Cargo.toml", &basic_manifest("foo", "0.1.0"));
    // Run offline, make sure it doesn't delete anything
    p.cargo("check --offline")
        .with_stderr_data(str![[r#"
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
    assert_eq!(get_registry_names("src"), ["bar-1.0.0"]);
    assert_eq!(get_registry_names("cache"), ["bar-1.0.0.crate"]);
    // Run online, make sure auto-gc runs.
    p.cargo("check")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
    assert_eq!(get_registry_names("src"), &[] as &[String]);
    assert_eq!(get_registry_names("cache"), &[] as &[String]);
}

#[cargo_test]
fn can_handle_future_schema() -> anyhow::Result<()> {
    // It should work when a future version of cargo has made schema changes
    // to the database.
    let p = basic_foo_bar_project();
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    // Modify the schema to pretend this is done by a future version of cargo.
    let gctx = GlobalContextBuilder::new().build();
    let db_path = GlobalCacheTracker::db_path(&gctx).into_path_unlocked();
    let conn = rusqlite::Connection::open(&db_path)?;
    let user_version: u32 =
        conn.query_row("SELECT user_version FROM pragma_user_version", [], |row| {
            row.get(0)
        })?;
    conn.execute("ALTER TABLE global_data ADD COLUMN foo DEFAULT 123", [])?;
    conn.pragma_update(None, "user_version", &(user_version + 1))?;
    drop(conn);
    // Verify it doesn't blow up.
    p.cargo("clean gc --max-download-size=0")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    Ok(())
}

#[cargo_test]
fn can_handle_future_workspace_build_kind() -> anyhow::Result<()> {
    // It should work when a future version of cargo has recorded a kind of
    // workspace directory that this version does not know.
    let p = project().file("src/lib.rs", "").build();
    p.cargo("check").run();
    // Change a kind to pretend this is done by a future version of cargo.
    let gctx = GlobalContextBuilder::new().build();
    let db_path = GlobalCacheTracker::db_path(&gctx).into_path_unlocked();
    rusqlite::Connection::open(&db_path)?.execute(
        "UPDATE workspace_build SET kind = 'future' WHERE kind = 'build'",
        [],
    )?;
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, p.build_dir()),
            (
                WorkspaceBuildKind::Unknown("future".to_owned()),
                p.build_dir()
            ),
        ]
    );
    Ok(())
}

#[cargo_test]
fn clean_max_git_age() {
    // --max-git-*-age flags
    let (git_a, git_a_repo) = git::new_repo("git_a", |p| {
        p.file("Cargo.toml", &basic_manifest("git_a", "1.0.0"))
            .file("src/lib.rs", "")
    });
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                git_a = {{ git = '{}' }}
            "#,
                git_a.url()
            ),
        )
        .file("src/lib.rs", "")
        .build();
    // Populate last-use tracking.
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    // Update git_a to create a separate checkout.
    git_a.change_file("src/lib.rs", "// test");
    git::add(&git_a_repo);
    git::commit(&git_a_repo);
    // Update last-use tracking, where the first git checkout will stay "old".
    p.cargo("update -p git_a")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/git_a`
[LOCKING] 1 package to highest compatible version
[UPDATING] git_a v1.0.0 ([ROOTURL]/git_a#[..]) -> #[..]

"#]])
        .run();

    let db_names = get_git_db_names();
    assert_eq!(db_names.len(), 1);
    let db_name = &db_names[0];
    let co_names = get_git_checkout_names(&db_name);
    assert_eq!(co_names.len(), 2);

    // Delete the first checkout
    p.cargo("clean gc -v")
        .arg("--max-git-co-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/checkouts/git_a-[HASH]/[..]
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();

    let db_names = get_git_db_names();
    assert_eq!(db_names.len(), 1);
    let co_names = get_git_checkout_names(&db_name);
    assert_eq!(co_names.len(), 1);

    // delete the second checkout
    p.cargo("clean gc -v")
        .arg("--max-git-co-age=0 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/checkouts/git_a-[HASH]/[..]
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();

    let db_names = get_git_db_names();
    assert_eq!(db_names.len(), 1);
    let co_names = get_git_checkout_names(&db_name);
    assert_eq!(co_names.len(), 0);

    // delete the db
    p.cargo("clean gc -v")
        .arg("--max-git-db-age=1 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/db/git_a-[HASH]
[REMOVING] [ROOT]/home/.cargo/git/checkouts/git_a-[HASH]
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();

    let db_names = get_git_db_names();
    assert_eq!(db_names.len(), 0);
    let co_names = get_git_checkout_names(&db_name);
    assert_eq!(co_names.len(), 0);
}

#[cargo_test]
fn clean_max_src_crate_age() {
    // --max-src-age and --max-crate-age flags
    let p = basic_foo_bar_project();
    // Populate last-use tracking.
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    // Update bar to create a separate copy with a different timestamp.
    Package::new("bar", "1.0.1").publish();
    p.cargo("update -p bar")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] bar v1.0.0 -> v1.0.1

"#]])
        .run();
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .with_stderr_data(str![[r#"
[DOWNLOADING] crates ...
[DOWNLOADED] bar v1.0.1 (registry `dummy-registry`)

"#]])
        .run();

    assert_eq!(get_registry_names("src"), ["bar-1.0.0", "bar-1.0.1"]);
    assert_eq!(
        get_registry_names("cache"),
        ["bar-1.0.0.crate", "bar-1.0.1.crate"]
    );

    // Delete the old src.
    p.cargo("clean gc -v")
        .arg("--max-src-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/registry/src/-[HASH]/bar-1.0.0
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();

    // delete the second src
    p.cargo("clean gc -v")
        .arg("--max-src-age=0 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/registry/src/-[HASH]/bar-1.0.1
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();

    // delete the old crate
    p.cargo("clean gc -v")
        .arg("--max-crate-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/registry/cache/-[HASH]/bar-1.0.0.crate
[REMOVED] 1 file, [FILE_SIZE]B total

"#]])
        .run();

    // delete the seecond crate
    p.cargo("clean gc -v")
        .arg("--max-crate-age=0 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/registry/cache/-[HASH]/bar-1.0.1.crate
[REMOVED] 1 file, [FILE_SIZE]B total

"#]])
        .run();
}

#[cargo_test]
fn clean_max_build_age() {
    let old = project().at("old").file("src/lib.rs", "").build();
    let new = project().at("new").file("src/lib.rs", "").build();
    old.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    new.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();

    cargo_process("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(!old.build_dir().is_dir());
    assert!(new.build_dir().is_dir());
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, new.build_dir()),
            (WorkspaceBuildKind::Build, new.build_dir()),
        ]
    );
    // The units of the deleted directory are deleted with it.
    let units = build_units();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].0, new.build_dir().canonicalize().unwrap());
}

#[cargo_test]
fn clean_max_build_age_shared_dir() {
    let new = project().at("new").file("src/lib.rs", "").build();
    let split = project().at("split").file("src/lib.rs", "").build();
    let shared = paths::root().join("shared");
    split
        .cargo("check")
        .env("CARGO_BUILD_BUILD_DIR", &shared)
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    new.cargo("check")
        .env("CARGO_TARGET_DIR", &shared)
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    // A use still counts when its workspace is gone.
    new.root().rm_rf();
    assert!(split.build_dir().is_dir());

    cargo_process("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(!split.build_dir().exists());
    assert!(shared.is_dir());
    // The row of the deleted `split` target dir is gone. `split` used `shared`
    // only as its build dir, and `new` used it as both.
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, shared.clone()),
            (WorkspaceBuildKind::Build, shared.clone()),
            (WorkspaceBuildKind::Build, shared.clone()),
        ]
    );

    cargo_process("clean gc")
        .arg("--max-build-age=0 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(!shared.exists());
    assert!(workspace_build_dirs().is_empty());
}

#[cargo_test]
fn clean_max_build_age_missing_dirs() {
    let old = project().at("old").file("src/lib.rs", "").build();
    let new = project().at("new").file("src/lib.rs", "").build();
    old.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    new.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    old.build_dir().rm_rf();
    new.build_dir().rm_rf();
    let before = workspace_build_dirs();
    assert_eq!(before.len(), 4);

    cargo_process("clean gc --dry-run")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[SUMMARY] 0 files
[WARNING] no files deleted due to --dry-run

"#]])
        .run();
    assert_eq!(workspace_build_dirs(), before);

    cargo_process("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, new.build_dir()),
            (WorkspaceBuildKind::Build, new.build_dir()),
        ]
    );
}

#[cargo_test]
fn clean_max_build_age_keeps_existing_workspace() {
    let existing = project().at("existing").file("src/lib.rs", "").build();
    let deleted = project().at("deleted").file("src/lib.rs", "").build();
    for p in [&existing, &deleted] {
        p.cargo("check")
            .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
            .run();
    }
    deleted.root().rm_rf();

    cargo_process("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(!existing.build_dir().is_dir());
    assert!(workspace_build_dirs().is_empty());

    // Neither workspace has a target or build directory record now, so only
    // the manifest decides which workspace record stays.
    let gctx = GlobalContextBuilder::new().build();
    let db_path = GlobalCacheTracker::db_path(&gctx).into_path_unlocked();
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let manifest_paths: Vec<_> = conn
        .prepare("SELECT manifest_path FROM workspace")
        .unwrap()
        .query_map([], |row| row.get::<_, Vec<u8>>(0))
        .unwrap()
        .map(|path| cargo_util::paths::bytes2path(&path.unwrap()).unwrap())
        .collect();
    assert_eq!(manifest_paths, [existing.root().join("Cargo.toml")]);
}

#[cargo_test]
fn clean_max_build_age_dry_run() {
    let p = project().file("src/lib.rs", "").build();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();

    p.cargo("clean gc --dry-run")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[SUMMARY] [FILE_NUM] files, [FILE_SIZE]B total
[WARNING] no files deleted due to --dry-run

"#]])
        .run();
    assert!(p.build_dir().is_dir());
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, p.build_dir()),
            (WorkspaceBuildKind::Build, p.build_dir()),
        ]
    );
}

#[cargo_test]
fn clean_max_build_age_untagged_dir() {
    let p = project().file("src/lib.rs", "").build();
    // Cargo does not add `CACHEDIR.TAG` to a directory that it did not create.
    p.build_dir().mkdir_p();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert!(p.build_dir().is_dir());
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, p.build_dir()),
            (WorkspaceBuildKind::Build, p.build_dir()),
        ]
    );
}

#[cargo_test]
fn clean_max_build_age_nested_dir() {
    let p = project().file("src/lib.rs", "").build();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    let nested = p.build_dir().join("rust-analyzer");
    nested.mkdir_p();
    p.cargo("check --target-dir target/rust-analyzer")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    assert!(!nested.join("CACHEDIR.TAG").exists());
    let before = workspace_build_dirs();
    assert_eq!(before.len(), 4);

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert!(nested.is_dir());
    assert_eq!(workspace_build_dirs(), before);

    p.cargo("clean gc")
        .arg("--max-build-age=0 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(!p.build_dir().exists());
    assert!(workspace_build_dirs().is_empty());
}

#[cfg(unix)]
#[cargo_test]
fn clean_max_build_age_removal_error() {
    let p = project().at("readonly").file("src/lib.rs", "").build();
    let missing = project().at("missing").file("src/lib.rs", "").build();
    for project in [&p, &missing] {
        project
            .cargo("check")
            .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
            .run();
    }
    missing.build_dir().rm_rf();
    let before = workspace_build_dirs();
    let readonly = ReadOnly::new(p.build_dir());
    // A privileged user may be able to write despite the permissions.
    if std::fs::write(p.build_dir().join("permission-probe"), "").is_ok() {
        return;
    }

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] failed to clean workspace target and build directories

Caused by:
  failed to remove [..] `[ROOT]/readonly/target/[..]`

Caused by:
  Permission denied (os error 13)

"#]])
        .run();
    assert!(p.build_dir().is_dir());
    assert_eq!(workspace_build_dirs(), before);
    drop(readonly);

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .run();
    assert!(!p.build_dir().exists());
    assert!(workspace_build_dirs().is_empty());
}

#[cargo_test]
fn clean_max_build_age_package() {
    let p = project().file("src/lib.rs", "").build();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.cargo("package")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
}

#[cargo_test(nightly, reason = "-Zscript is unstable")]
fn clean_max_build_age_script() {
    let p = project().file("echo.rs", "fn main() {}").build();
    p.cargo("-Zscript echo.rs")
        .masquerade_as_nightly_cargo(&["script"])
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    assert_eq!(get_names(".cargo/build/*/*").len(), 1);

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(get_names(".cargo/build/*/*").is_empty());
}

#[cargo_test]
fn clean_max_build_age_dir_under_symlink() {
    if !symlink_supported() {
        return;
    }
    let p = project().file("src/lib.rs", "").build();
    p.root().join("real").mkdir_p();
    p.symlink("real", "alias");
    p.cargo("check --target-dir alias/target")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();

    // The symlink points to the parent `real`, not to `real/target`.
    // Removing the stale, tagged target directory leaves `alias -> real`
    // intact, so it does not break the symlink.
    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert!(workspace_build_dirs().is_empty());
}

#[cargo_test]
fn clean_max_build_age_two_paths_one_dir() {
    if !symlink_supported() {
        return;
    }
    let p = project().file("src/lib.rs", "").build();
    p.cargo("check --target-dir real/target")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.symlink("real", "alias");
    // This is a recent use of `real/target` through another path.
    p.cargo("check --target-dir alias/target").run();

    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(workspace_build_dirs().len(), 4);
}

#[cargo_test]
fn clean_max_build_age_dir_is_symlink() {
    if !symlink_supported() {
        return;
    }
    let p = project().file("src/lib.rs", "").build();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    // Cargo created this directory, so it has a `CACHEDIR.TAG` and only the
    // symlink keeps it.
    std::fs::rename(p.build_dir(), p.root().join("real")).unwrap();
    p.symlink("real", "target");

    // Removing `real` would break `target -> real`, so cleanup must keep
    // the directory even though it is stale and has a valid cache tag.
    p.cargo("clean gc")
        .arg("--max-build-age=3 days")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(
        workspace_build_dirs(),
        [
            (WorkspaceBuildKind::Target, p.build_dir()),
            (WorkspaceBuildKind::Build, p.build_dir()),
        ]
    );
}

#[cargo_test]
fn install_temp_target_dir() {
    Package::new("foo", "1.0.0")
        .file("src/main.rs", "fn main() {}")
        .publish();

    cargo_process("install foo").run();
    assert!(workspace_build_dirs().is_empty());
    assert!(build_units().is_empty());
}

#[cargo_test]
fn install_temp_target_dir_separate_build_dir() {
    let git_project = git::new("foo", |p| {
        p.file("Cargo.toml", &basic_manifest("foo", "1.0.0"))
            .file("src/main.rs", "fn main() {}")
    });
    let build_dir = paths::root().join("build");

    cargo_process("install --git")
        .arg(git_project.url().to_string())
        .env("CARGO_BUILD_BUILD_DIR", &build_dir)
        .run();
    assert_eq!(
        workspace_build_dirs(),
        [(WorkspaceBuildKind::Build, build_dir.clone())]
    );
    let units = build_units();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].0, build_dir.canonicalize().unwrap());
    assert_eq!(unit_package(&units[0].1), "foo");
}

fn project_with_path_dep() -> ProjectBuilder {
    project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = { path = "bar" }
            "#,
        )
        .file("bar/Cargo.toml", &basic_manifest("bar", "0.1.0"))
        .file("bar/src/lib.rs", "")
}

#[cargo_test]
fn tracks_build_units() {
    // Cargo creates a unit directory for doctests even when the library
    // has no examples to run.
    let p = project_with_path_dep()
        .file("src/lib.rs", "extern crate bar;")
        .file("build.rs", "fn main() {}")
        .build();
    p.cargo("test").run();

    let units = build_units();
    let root = p.build_dir().canonicalize().unwrap();
    assert!(units.iter().all(|(dir, ..)| *dir == root));
    let paths: Vec<_> = units.into_iter().map(|(_, path, _)| path).collect();
    assert_eq!(
        paths
            .iter()
            .map(|path| unit_package(path))
            .collect::<Vec<_>>(),
        ["bar", "foo", "foo", "foo", "foo", "foo"]
    );
    assert_eq!(paths, build_unit_dirs_on_disk(&p.build_dir()));
}

#[cargo_test]
fn tracks_fresh_build_units() {
    // A rebuild records its fresh units again. A unit that the rebuild does
    // not use keeps its old timestamp.
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = { path = "bar" }

                [features]
                f = []
            "#,
        )
        .file("src/lib.rs", "extern crate bar;")
        .file("bar/Cargo.toml", &basic_manifest("bar", "0.1.0"))
        .file("bar/src/lib.rs", "")
        .build();
    p.cargo("check --features f")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();

    assert_unit_timestamps(&[
        ("bar", days_ago_unix(2)),
        ("foo", days_ago_unix(4)),
        ("foo", days_ago_unix(2)),
    ]);
}

#[cargo_test]
fn tracks_build_units_of_failed_build() {
    // A failed build still used its fresh units.
    let p = project_with_path_dep()
        .file("src/lib.rs", "extern crate bar;")
        .build();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.change_file("src/lib.rs", "invalid rust");
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .with_status(101)
        .with_stderr_data(str![[r#"
...
[ERROR] could not compile `foo` (lib) due to 1 previous error

"#]])
        .run();

    assert_unit_timestamps(&[("bar", days_ago_unix(2)), ("foo", days_ago_unix(2))]);
}

#[cargo_test]
fn tracks_build_units_with_target() {
    let p = project().file("src/lib.rs", "").build();
    let host = rustc_host();
    p.cargo("check --target").arg(host).run();

    let units = build_units();
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].0, p.build_dir().canonicalize().unwrap());
    let prefix = Path::new(host).join("debug/build/foo");
    assert!(units[0].1.starts_with(prefix));
}

/// Builds `foo` with feature `f` four days ago and without it two days ago.
/// Only the older build uses `bar`.
///
/// Returns the project and the older build's unit paths in eviction order.
/// Both units have the same timestamp, so `bar` sorts before `foo` by path.
fn old_build_units_project() -> (Project, Vec<PathBuf>) {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = { path = "bar", optional = true }

                [features]
                f = ["dep:bar"]
            "#,
        )
        .file("src/lib.rs", r#"#[cfg(feature = "f")] extern crate bar;"#)
        .file("bar/Cargo.toml", &basic_manifest("bar", "0.1.0"))
        .file("bar/src/lib.rs", "")
        .build();
    p.cargo("check --features f")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    let root = p.build_dir().canonicalize().unwrap();
    let old: Vec<_> = build_units()
        .into_iter()
        .filter(|(dir, _, timestamp)| *dir == root && timestamp.to_string() == days_ago_unix(4))
        .map(|(_, path, _)| path)
        .collect();
    assert_eq!(
        old.iter()
            .map(|path| unit_package(path))
            .collect::<Vec<_>>(),
        ["bar", "foo"]
    );
    (p, old)
}

/// Deletes the record of a unit. An interrupted build and a Cargo version
/// without tracking also leave units that have no record.
pub fn forget_build_unit(build_dir: &Path, unit: &Path) {
    let build_dir = build_dir.canonicalize().unwrap();
    let gctx = GlobalContextBuilder::new().build();
    let db_path = GlobalCacheTracker::db_path(&gctx).into_path_unlocked();
    let deleted = rusqlite::Connection::open(db_path)
        .unwrap()
        .execute(
            "DELETE FROM build_unit WHERE path = ?1
             AND dir_id = (SELECT id FROM build_cache_dir WHERE path = ?2)",
            [unit, &build_dir].map(|path| path.to_str().unwrap().as_bytes()),
        )
        .unwrap();
    assert_eq!(deleted, 1);
}

/// Returns the size of a directory as GC calculates it.
fn dir_size(path: &Path) -> u64 {
    cargo_util::du(path, &[]).unwrap()
}

fn clean_gc_build_dir_size(p: &Project, max_size: u64, args: &str) -> Execs {
    let mut execs = p.cargo("clean gc -Zgc");
    execs
        .arg(format!("--max-build-dir-size={max_size}"))
        .arg_line(args)
        .masquerade_as_nightly_cargo(&["gc"]);
    execs
}

#[cargo_test]
fn clean_max_build_dir_size() {
    let (p, old) = old_build_units_project();
    let build_dir = p.build_dir();
    let dirs = build_unit_dirs_on_disk(&build_dir);
    assert_eq!(dirs.len(), 3);

    // A directory exactly at the limit needs no cleanup.
    clean_gc_build_dir_size(&p, dir_size(&build_dir), "")
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(build_unit_dirs_on_disk(&build_dir), dirs);

    // Each time, the directory is one byte too large, so GC deletes one
    // unit. Both are from the older build, with the path breaking the tie.
    for (deleted, kept) in [(&old[0], 2), (&old[1], 1)] {
        clean_gc_build_dir_size(&p, dir_size(&build_dir) - 1, "")
            .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
            .run();
        let dirs = build_unit_dirs_on_disk(&build_dir);
        assert_eq!(dirs.len(), kept);
        assert!(!dirs.contains(deleted));
        assert_eq!(
            build_units()
                .into_iter()
                .map(|(_, path, _)| path)
                .collect::<Vec<_>>(),
            dirs
        );
    }
    // The package directory of `bar` had only the deleted unit.
    assert!(!build_dir.join("debug/build/bar").exists());

    // Only the configuration with `f` should need to rebuild.
    p.cargo("check")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
    p.cargo("check --features f")
        .with_stderr_data(str![[r#"
[CHECKING] bar v0.1.0 ([ROOT]/foo/bar)
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn clean_max_build_dir_size_zero() {
    // Even a limit of zero must not evict the last successful build.
    let (p, old) = old_build_units_project();
    let dirs = build_unit_dirs_on_disk(&p.build_dir());
    let units = build_units();

    clean_gc_build_dir_size(&p, 0, "--dry-run")
        .with_stderr_data(str![[r#"
[SUMMARY] [FILE_NUM] files, [FILE_SIZE]B total
[WARNING] no files deleted due to --dry-run

"#]])
        .run();
    assert_eq!(build_unit_dirs_on_disk(&p.build_dir()), dirs);
    assert_eq!(build_units(), units);

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    let dirs = build_unit_dirs_on_disk(&p.build_dir());
    assert_eq!(dirs.len(), 1);
    assert!(!old.contains(&dirs[0]));
    assert_eq!(build_units().len(), 1);
    assert!(p.build_dir().join("CACHEDIR.TAG").is_file());

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
}

#[cargo_test]
fn clean_max_build_dir_size_noop_build() {
    // Switching back to a cached configuration advances the protection
    // boundary even when Cargo does not run rustc.
    let (p, old) = old_build_units_project();
    p.cargo("check --features f")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    clean_gc_build_dir_size(&p, 0, "").run();
    assert_eq!(build_unit_dirs_on_disk(&p.build_dir()), old);
}

#[cargo_test]
fn clean_max_build_dir_size_failed_build() {
    let (p, _) = old_build_units_project();
    p.change_file("src/lib.rs", "invalid rust");
    p.cargo("check --features f")
        .with_status(101)
        .with_stderr_data(str![[r#"
...
[ERROR] could not compile `foo` (lib) due to 1 previous error

"#]])
        .run();

    // The failed build refreshed the two units of the older configuration.
    // It must not displace the successful build without features.
    let units = build_units();
    assert_eq!(units.len(), 3);
    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(build_units(), units);
}

#[cargo_test]
fn clean_max_build_dir_size_no_successful_build() {
    let p = project().file("src/lib.rs", "invalid rust").build();
    for (profile, age) in [("", 4), ("--release", 2)] {
        p.cargo("check")
            .arg_line(profile)
            .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(age))
            .with_status(101)
            .with_stderr_data(str![[r#"
...
[ERROR] could not compile `foo` (lib) due to 1 previous error

"#]])
            .run();
    }
    let units = build_units();
    assert_eq!(units.len(), 2);
    clean_gc_build_dir_size(&p, 0, "").run();
    assert_eq!(build_units(), units);
}

#[cargo_test]
fn clean_max_build_dir_size_counts_non_unit_files() {
    let (p, old) = old_build_units_project();
    let root = p.build_dir();
    p.cargo("check --release").run();
    std::fs::write(root.join(".ignore"), ".extra\n").unwrap();
    let limit = dir_size(&root);
    let bytes = old
        .iter()
        .map(|path| dir_size(&root.join(path)))
        .sum::<u64>();
    // Hidden and ignored files still count. Evicting both units of the
    // oldest build brings the directory exactly to the limit.
    let extra = root.join(".extra");
    std::fs::write(&extra, vec![0; bytes as usize]).unwrap();

    clean_gc_build_dir_size(&p, limit, "").run();
    assert!(extra.is_file());
    assert_eq!(dir_size(&root), limit);
    let dirs = build_unit_dirs_on_disk(&root);
    assert_eq!(dirs.len(), 2);
    assert!(old.iter().all(|path| !dirs.contains(path)));
}

#[cargo_test]
fn clean_max_build_dir_size_symlink_in_unit_path() {
    if !symlink_supported() {
        return;
    }
    let (p, old) = old_build_units_project();
    let package = p.build_dir().join("debug/build/bar");
    let other = p.root().join("outside");
    std::fs::rename(&package, &other).unwrap();
    p.symlink(&other, &package);

    clean_gc_build_dir_size(&p, 0, "").run();
    assert!(other.join(old[0].file_name().unwrap()).is_dir());
    assert!(!p.build_dir().join(&old[1]).exists());
}

#[cargo_test]
fn clean_max_build_dir_size_skips_locked_build_dir() {
    let (p, _) = old_build_units_project();
    p.cargo("check --target")
        .arg(rustc_host())
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(1))
        .run();
    p.cargo("check").run();

    let root = p.build_dir();
    let target = root.join(rustc_host());
    let units = build_units();
    assert_eq!(units.len(), 4);
    let locks = [&root, &target].map(|dir| {
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("debug/.cargo-build-lock"))
            .unwrap();
        lock.lock().unwrap();
        lock
    });

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(
            str![[r#"
[NOTE] skipping build units in `[..][ROOT]/foo/target/debug` because a build is using it
[NOTE] skipping build units in `[..][ROOT]/foo/target/[HOST_TARGET]/debug` because a build is using it
[REMOVED] 0 files

"#]]
            .unordered(),
        )
        .run();
    assert_eq!(build_units(), units);
    assert!(units.iter().all(|(dir, path, _)| dir.join(path).is_dir()));

    drop(locks);
    clean_gc_build_dir_size(&p, 0, "").run();
    assert_eq!(build_unit_dirs_on_disk(&root).len(), 1);
    assert!(build_unit_dirs_on_disk(&target).is_empty());
    assert_eq!(build_units().len(), 1);
}

#[cfg(unix)]
#[cargo_test]
fn clean_max_build_dir_size_lock_error() {
    // A profile directory whose lock cannot be opened, for example because
    // another user owns the lock file, does not stop GC of the others.
    let p = project().file("src/lib.rs", "").build();
    for args in ["", "--release"] {
        p.cargo("check")
            .arg_line(args)
            .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
            .run();
    }
    p.cargo("check --target").arg(rustc_host()).run();
    let lock = p.build_dir().join("debug/.cargo-build-lock");
    let _readonly = ReadOnly::new(&lock);
    // A privileged user may still be able to open the lock for writing.
    if std::fs::OpenOptions::new().write(true).open(&lock).is_ok() {
        return;
    }

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[WARNING] failed to lock build directory `[ROOT]/foo/target/debug`
...
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    let dirs = build_unit_dirs_on_disk(&p.build_dir());
    assert_eq!(dirs.len(), 1);
    assert!(dirs[0].starts_with("debug"));
}

#[cfg(unix)]
#[cargo_test]
fn clean_max_build_dir_size_unreadable_dir() {
    // A directory that GC cannot measure must not prevent cleanup elsewhere.
    use std::os::unix::fs::PermissionsExt;
    let unreadable = project().at("unreadable").file("src/lib.rs", "").build();
    unreadable
        .cargo("check --release")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    unreadable.cargo("check").run();
    let (p, _) = old_build_units_project();
    let private_dir = unreadable.build_dir().join("private");
    private_dir.mkdir_p();
    // The test harness must be able to remove the directory even if the test fails.
    let permissions = private_dir.metadata().unwrap().permissions();
    let _restore = std::mem::DropGuard::new(permissions, |permissions| {
        std::fs::set_permissions(&private_dir, permissions).unwrap();
    });
    std::fs::set_permissions(&private_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    if private_dir.read_dir().is_ok() {
        return;
    }

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[WARNING] failed to get the size of build directory `[ROOT]/unreadable/target`
...
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert_eq!(build_unit_dirs_on_disk(&unreadable.build_dir()).len(), 2);
    assert_eq!(build_unit_dirs_on_disk(&p.build_dir()).len(), 1);
}

#[cargo_test]
fn clean_max_build_dir_size_missing_unit_dir() {
    // GC also deletes the row of a unit that is already gone, although this
    // frees no space.
    let (p, old) = old_build_units_project();
    let build_dir = p.build_dir();
    build_dir.join(&old[0]).rm_rf();

    clean_gc_build_dir_size(&p, dir_size(&build_dir) - 1, "")
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    let dirs = build_unit_dirs_on_disk(&build_dir);
    assert_eq!(dirs.len(), 1);
    assert!(!old.contains(&dirs[0]));
    assert_eq!(
        build_units()
            .into_iter()
            .map(|(_, path, _)| path)
            .collect::<Vec<_>>(),
        dirs
    );
}

#[cargo_test]
fn clean_max_build_dir_size_missing_build_dir() {
    // The drive of a build directory can be temporarily disconnected, so the
    // rows of its units stay.
    let (p, _) = old_build_units_project();
    let units = build_units();
    std::fs::rename(p.build_dir(), paths::root().join("moved")).unwrap();

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(build_units(), units);
}

#[cargo_test]
fn clean_max_build_dir_size_symlinked_build_dir() {
    if !symlink_supported() {
        return;
    }
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [features]
                f = []
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("check --features f --target-dir real/target")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.cargo("check --target-dir real/target")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    p.symlink("real", "alias");
    // This is a recent use of the oldest unit through another path.
    p.cargo("check --features f --target-dir alias/target")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(1))
        .run();
    let build_dir = p.root().join("real/target");
    let recent: Vec<_> = build_units()
        .into_iter()
        .filter(|(_, _, timestamp)| timestamp.to_string() == days_ago_unix(1))
        .map(|(_, path, _)| path)
        .collect();
    assert_eq!(recent.len(), 1);

    // The recent use counts, so GC deletes the other unit.
    clean_gc_build_dir_size(&p, dir_size(&build_dir) - 1, "")
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert_eq!(build_unit_dirs_on_disk(&build_dir), recent);
    // Both paths share a single unit record.
    assert_eq!(build_units().len(), 1);
    p.cargo("check --target-dir real/target").run();

    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    assert_eq!(build_unit_dirs_on_disk(&build_dir).len(), 1);
    assert_eq!(build_units().len(), 1);
    assert_ne!(build_units()[0].1, recent[0]);
}

#[cargo_test]
fn clean_max_build_dir_size_retargeted_symlink() {
    if !symlink_supported() {
        return;
    }
    let p = project().file("src/lib.rs", "").build();
    for dir in ["a", "b"] {
        p.cargo("check --target-dir")
            .arg(dir)
            .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
            .run();
    }
    p.symlink("a", "latest");
    p.cargo("check --release --target-dir latest").run();
    cargo_util::paths::remove_file(p.root().join("latest")).unwrap();
    p.symlink("b", "latest");

    // The release build replaced the debug build in a, not in b.
    clean_gc_build_dir_size(&p, 0, "").run();
    let a = build_unit_dirs_on_disk(&p.root().join("a"));
    let b = build_unit_dirs_on_disk(&p.root().join("b"));
    assert_eq!(b.len(), 1);
    assert!(b[0].starts_with("debug"));
    assert_eq!(a.len(), 1);
    assert!(a[0].starts_with("release"));
}

#[cargo_test]
fn clean_max_build_dir_size_untagged_dir() {
    let p = project().file("src/lib.rs", "").build();
    // If rust-analyzer builds first, Cargo creates target/ as a parent
    // directory and only tags target/rust-analyzer/.
    p.cargo("check --target-dir target/rust-analyzer")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    p.cargo("check --release")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    p.cargo("check").run();
    let root = p.build_dir();
    assert!(!root.join("CACHEDIR.TAG").exists());
    assert_eq!(build_unit_dirs_on_disk(&root).len(), 2);
    std::fs::write(root.join("untracked"), "keep").unwrap();

    clean_gc_build_dir_size(&p, 0, "").run();
    let units = build_unit_dirs_on_disk(&root);
    assert_eq!(units.len(), 1);
    assert!(units[0].starts_with("debug"));
    assert!(root.join("untracked").is_file());
    let nested = root.join("rust-analyzer");
    assert_eq!(build_unit_dirs_on_disk(&nested).len(), 1);
}

#[cargo_test]
fn clean_max_build_dir_size_nested_build_dir() {
    let p = project().file("src/lib.rs", "").build();
    let root = p.build_dir();
    let nested = root.join("nested");

    // The outer debug unit sorts first by path, but the nested release
    // unit is older. Both are eligible once each directory has a newer build.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(3))
        .run();
    p.cargo("check --release --target-dir target/nested")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    let oldest = nested
        .join(&build_unit_dirs_on_disk(&nested)[0])
        .canonicalize()
        .unwrap();
    p.cargo("check --release").run();
    p.cargo("check --target-dir target/nested").run();

    // Make the nested directory exceed the limit even on its own.
    // Removing the oldest unit brings the whole tree exactly to the limit.
    let padding = vec![0; dir_size(&root) as usize];
    std::fs::write(oldest.join("padding"), padding).unwrap();
    let size = dir_size(&root);
    let limit = size - dir_size(&oldest);
    assert!(dir_size(&nested) > limit);

    // Whether only the parent or both directories are over the limit,
    // a dry run must list the oldest unit exactly once.
    let expected = oldest.ls_r();
    for max_size in [size - 1, limit] {
        let output = clean_gc_build_dir_size(&p, max_size, "--dry-run -v").run();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let paths: Vec<_> = stdout.lines().map(PathBuf::from).sorted().collect();
        assert_eq!(paths, expected);
    }

    clean_gc_build_dir_size(&p, limit, "").run();
    assert!(!oldest.exists());
    assert_eq!(build_unit_dirs_on_disk(&root).len(), 2);
    assert_eq!(build_unit_dirs_on_disk(&nested).len(), 1);
    assert_eq!(build_units().len(), 3);
}

#[cargo_test]
fn clean_max_build_dir_size_nested_in_failed_build_dir() {
    // No build in the outer directory was successful, so GC cannot delete its
    // units. Its size must not count against the nested directory.
    let p = project().file("src/lib.rs", "").build();
    let nested = p.build_dir().join("nested");
    p.cargo("check --release --target-dir target/nested")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();
    p.cargo("check --target-dir target/nested").run();
    p.change_file("src/lib.rs", "invalid rust");
    p.cargo("check")
        .with_status(101)
        .with_stderr_data(str![[r#"
...
[ERROR] could not compile `foo` (lib) due to 1 previous error

"#]])
        .run();

    let limit = dir_size(&nested);
    clean_gc_build_dir_size(&p, limit, "").run();
    assert_eq!(build_unit_dirs_on_disk(&nested).len(), 2);
    clean_gc_build_dir_size(&p, limit - 1, "").run();
    assert_eq!(build_unit_dirs_on_disk(&nested).len(), 1);
    assert_eq!(build_unit_dirs_on_disk(&p.build_dir()).len(), 1);
}

#[cargo_test]
fn clean_max_build_dir_size_build_dir_in_unit() {
    let (p, old) = old_build_units_project();
    let root = p.build_dir();
    let unit = root.join(&old[0]);
    let nested = unit.join("out/nested");
    p.cargo("check --release --target-dir")
        .arg(&nested)
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(3))
        .run();
    p.cargo("check --target-dir").arg(&nested).run();

    // The entire unit counts toward the limit, including both nested builds.
    let limit = dir_size(&root) - dir_size(&unit);
    let output = clean_gc_build_dir_size(&p, limit, "--dry-run -v").run();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.lines().all_unique(), "{stdout}");
    assert_eq!(stdout.lines().count(), unit.ls_r().len());

    clean_gc_build_dir_size(&p, limit, "").run();
    assert!(!unit.exists());
    assert!(root.join(&old[1]).is_dir());
}

#[cargo_test]
fn clean_max_build_dir_size_protects_dependencies() {
    // A fresh dependency can have a timestamp up to one update resolution
    // older than the successful build, even if GC runs much later.
    let p = project_with_path_dep()
        .file("src/lib.rs", "invalid rust")
        .build();
    let first = days_ago_unix(30).parse::<u64>().unwrap();
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", first.to_string())
        .with_status(101)
        .with_stderr_data(str![[r#"
...
[ERROR] could not compile `foo` (lib) due to 1 previous error

"#]])
        .run();
    p.change_file("src/lib.rs", "extern crate bar;");
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", (first + 300).to_string())
        .run();
    let units = build_units();
    assert_eq!(units.len(), 2);
    assert_eq!(units[0].2, first);
    let build_dir = p.build_dir();

    clean_gc_build_dir_size(&p, dir_size(&build_dir) - 1, "")
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(build_units(), units);
    p.cargo("check")
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn clean_max_build_dir_size_untracked_units() {
    let (p, old) = old_build_units_project();
    let build_dir = p.build_dir();
    for path in &old {
        forget_build_unit(&build_dir, path);
    }
    let units = build_units();
    clean_gc_build_dir_size(&p, 0, "--dry-run").run();
    assert_eq!(build_units(), units);

    // Without a record, GC cannot tell when these units were last used.
    clean_gc_build_dir_size(&p, 0, "")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(1))
        .with_stderr_data(str![[r#"
[REMOVED] 0 files

"#]])
        .run();
    assert_eq!(build_unit_dirs_on_disk(&build_dir).len(), 3);
    assert_eq!(build_units().len(), 3);

    // A later successful build does not use them.
    p.cargo("check").run();
    clean_gc_build_dir_size(&p, 0, "")
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
    let dirs = build_unit_dirs_on_disk(&build_dir);
    assert_eq!(dirs.len(), 1);
    assert!(old.iter().all(|path| !dirs.contains(path)));
}

#[cargo_test]
fn clean_max_build_dir_size_untracked_units_in_nested_dirs() {
    let p = project().file("src/lib.rs", "").build();
    // The unit in `nested` is also visible from `target`.
    p.cargo("check").run();
    p.cargo("check --target-dir target/nested").run();
    let tracked = || {
        build_units()
            .into_iter()
            .map(|(dir, path, _)| (dir, path))
            .collect::<Vec<_>>()
    };
    let units = tracked();
    assert_eq!(units.len(), 2);
    for (dir, path) in &units {
        forget_build_unit(dir, path);
    }

    clean_gc_build_dir_size(&p, 0, "").run();
    assert_eq!(tracked(), units);
}

#[cargo_test]
fn clean_max_build_dir_size_with_max_build_age() {
    // Age selects the whole `old` directory. It also has a unit that size
    // would select, because a later build did not use it.
    let old = project().at("old").file("src/lib.rs", "").build();
    for (args, age) in [("--release", 5), ("", 4)] {
        old.cargo("check")
            .arg_line(args)
            .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(age))
            .run();
    }
    let (p, units) = old_build_units_project();

    let output = clean_gc_build_dir_size(&p, 0, "--max-build-age=3days --dry-run -v").run();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.lines().all_unique(), "{stdout}");
    let root = p.build_dir().canonicalize().unwrap();
    for path in units
        .iter()
        .map(|unit| root.join(unit))
        .chain([old.build_dir().canonicalize().unwrap()])
    {
        assert!(
            stdout.lines().any(|line| Path::new(line) == path),
            "{stdout}"
        );
    }

    clean_gc_build_dir_size(&p, 0, "--max-build-age=3days").run();
    assert!(!old.build_dir().exists());
    assert_eq!(build_unit_dirs_on_disk(&p.build_dir()).len(), 1);
    assert_eq!(build_units().len(), 1);
}

#[cargo_test]
fn clean_max_build_dir_size_with_max_build_age_nested_dir() {
    let (p, _) = old_build_units_project();
    let root = p.build_dir();
    p.cargo("check --target-dir target/nested")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();
    let nested = root.join("nested").canonicalize().unwrap();
    let limit = dir_size(&root) - dir_size(&nested);
    let dirs = build_unit_dirs_on_disk(&root);

    // Without the expired nested directory, the outer directory fits.
    let output = clean_gc_build_dir_size(&p, limit, "--max-build-age=3days --dry-run -v").run();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let paths: Vec<_> = stdout.lines().map(PathBuf::from).sorted().collect();
    assert_eq!(paths, nested.ls_r());

    clean_gc_build_dir_size(&p, limit, "--max-build-age=3days").run();
    assert!(!nested.exists());
    assert_eq!(build_unit_dirs_on_disk(&root), dirs);
}

#[cargo_test]
fn clean_max_build_dir_size_with_max_build_age_dir_in_unit() {
    let (p, old) = old_build_units_project();
    let unit = p.build_dir().join(&old[0]);
    let nested = unit.join("out/nested");
    p.cargo("check --target-dir")
        .arg(&nested)
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(4))
        .run();

    // Age selects the nested directory. Size also selects its enclosing unit.
    let output = clean_gc_build_dir_size(&p, 0, "--max-build-age=3days --dry-run -v").run();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.lines().all_unique(), "{stdout}");
    let expected: usize = old
        .iter()
        .map(|path| p.build_dir().join(path).ls_r().len())
        .sum();
    assert_eq!(stdout.lines().count(), expected);

    clean_gc_build_dir_size(&p, 0, "--max-build-age=3days").run();
    assert!(!unit.exists());
    assert_eq!(build_unit_dirs_on_disk(&p.build_dir()).len(), 1);
}

#[cargo_test]
fn clean_max_git_size() {
    // clean --max-git-size
    //
    // Creates two checkouts. The sets a size threshold to delete one. And
    // then with 0 max size to delete everything.
    let (git_project, git_repo) = git::new_repo("bar", |p| {
        p.file("Cargo.toml", &basic_manifest("bar", "1.0.0"))
            .file("src/lib.rs", "")
    });
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = {{ git = '{}' }}
            "#,
                git_project.url()
            ),
        )
        .file("src/lib.rs", "")
        .build();
    // Fetch and populate db.
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(3))
        .run();

    // Figure out the name of the first checkout.
    let git_root = paths::home().join(".cargo/git");
    let db_names = get_git_db_names();
    assert_eq!(db_names.len(), 1);
    let db_name = &db_names[0];
    let co_names = get_git_checkout_names(&db_name);
    assert_eq!(co_names.len(), 1);
    let first_co_name = &co_names[0];

    // Make an update and create a new checkout.
    git_project.change_file("src/lib.rs", "// modified");
    git::add(&git_repo);
    git::commit(&git_repo);
    p.cargo("update")
        // Use a different time so that the first checkout timestamp is less
        // than the second.
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(2))
        .run();

    // Figure out the threshold to use.
    let mut co_names = get_git_checkout_names(&db_name);
    assert_eq!(co_names.len(), 2);
    co_names.retain(|name| name != first_co_name);
    assert_eq!(co_names.len(), 1);
    let second_co_name = &co_names[0];
    let second_co_path = git_root
        .join("checkouts")
        .join(db_name)
        .join(second_co_name);
    let second_co_size = cargo_util::du(&second_co_path, &["!.git"]).unwrap();

    let db_size = cargo_util::du(&git_root.join("db").join(db_name), &[]).unwrap();

    let threshold = db_size + second_co_size;

    p.cargo(&format!("clean gc --max-git-size={threshold} -v"))
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(&format!(
            "\
[REMOVING] [ROOT]/home/.cargo/git/checkouts/bar-[HASH]/{first_co_name}
[REMOVED] [..]
"
        ))
        .run();

    // And then try cleaning everything.
    p.cargo("clean gc --max-git-size=0 -v")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(
            format!(
                "\
[REMOVING] [ROOT]/home/.cargo/git/checkouts/bar-[HASH]/{second_co_name}
[REMOVING] [ROOT]/home/.cargo/git/db/bar-[HASH]
[REMOVED] [..]
"
            )
            .unordered(),
        )
        .run();
}

// Helper for setting up fake git sizes for git size cleaning.
fn setup_fake_git_sizes(db_name: &str, db_size: usize, co_sizes: &[usize]) {
    let base_git = paths::home().join(".cargo/git");
    let db_path = base_git.join("db").join(db_name);
    db_path.mkdir_p();
    std::fs::write(db_path.join("test"), "x".repeat(db_size)).unwrap();
    let base_co = base_git.join("checkouts").join(db_name);
    for (i, size) in co_sizes.iter().enumerate() {
        let co_name = format!("co{i}");
        let co_path = base_co.join(co_name);
        co_path.mkdir_p();
        std::fs::write(co_path.join("test"), "x".repeat(*size)).unwrap();
    }
}

#[cargo_test]
fn clean_max_git_size_untracked() {
    // If there are git directories that aren't tracked in the database,
    // `--max-git-size` should pick it up.
    //
    // The db_name of "example" depends on the sorting order of the names ("e"
    // should be after "c"), so that the db comes after the checkouts.
    setup_fake_git_sizes("example", 5000, &[1000, 2000]);
    cargo_process(&format!("clean gc -Zgc -v --max-git-size=7000"))
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/checkouts/example/co0
[REMOVED] 1 file, [FILE_SIZE]B total

"#]])
        .run();
    cargo_process(&format!("clean gc -Zgc -v --max-git-size=5000"))
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/checkouts/example/co1
[REMOVED] 1 file, [FILE_SIZE]B total

"#]])
        .run();
    cargo_process(&format!("clean gc -Zgc -v --max-git-size=0"))
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/db/example
[REMOVED] 1 file, [FILE_SIZE]B total

"#]])
        .run();
}

#[cargo_test]
fn clean_max_git_size_deletes_co_from_db() {
    // In the scenario where it thinks it needs to delete the db, it should
    // also delete all the checkouts.
    //
    // The db_name of "abc" depends on the sorting order of the names ("a"
    // should be before "c"), so that the db comes before the checkouts.
    setup_fake_git_sizes("abc", 5000, &[1000, 2000]);
    // This deletes everything because it tries to delete the db, which then
    // deletes all checkouts.
    cargo_process(&format!("clean gc -Zgc -v --max-git-size=3000"))
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/db/abc
[REMOVING] [ROOT]/home/.cargo/git/checkouts/abc/co1
[REMOVING] [ROOT]/home/.cargo/git/checkouts/abc/co0
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
}

#[cargo_test]
fn handles_missing_index() {
    // Checks behavior when index is missing.
    let p = basic_foo_bar_project();
    p.cargo("fetch").run();
    paths::home().join(".cargo/registry/index").rm_rf();
    cargo_process("clean gc -v --max-download-size=0 -Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(
            str![[r#"
[REMOVING] [ROOT]/home/.cargo/registry/cache/-[HASH]
[REMOVING] [ROOT]/home/.cargo/registry/src/-[HASH]
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn handles_missing_git_db() {
    // Checks behavior when git db is missing.
    let git_project = git::new("bar", |p| {
        p.file("Cargo.toml", &basic_manifest("bar", "1.0.0"))
            .file("src/lib.rs", "")
    });
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = {{ git = '{}' }}
            "#,
                git_project.url()
            ),
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("fetch").run();
    paths::home().join(".cargo/git/db").rm_rf();
    cargo_process("clean gc -v --max-git-size=0 -Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVING] [ROOT]/home/.cargo/git/checkouts/bar-[HASH]
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
}

#[cargo_test]
fn clean_gc_quiet_is_quiet() {
    // Checks that --quiet works with `cargo clean gc`, since there was a
    // subtle issue with how the flag is defined as a global flag.
    let p = basic_foo_bar_project();
    p.cargo("fetch")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    p.cargo("clean gc --quiet --dry-run")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stdout_data("")
        .with_stderr_data("")
        .run();
    // Verify exact same command without -q would actually display something.
    p.cargo("clean gc --dry-run")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stdout_data("")
        .with_stderr_data(str![[r#"
[SUMMARY] [FILE_NUM] files, [FILE_SIZE]B total
[WARNING] no files deleted due to --dry-run

"#]])
        .run();
}

#[cargo_test(requires_rustup_stable)]
fn compatible_with_older_cargo() {
    // Ensures that db stays backwards compatible across versions.

    // T-4 months: Current version, build the database.
    Package::new("old", "1.0.0").publish();
    Package::new("middle", "1.0.0").publish();
    Package::new("new", "1.0.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                old = "1.0"
                middle = "1.0"
                new = "1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    // Populate the last-use data.
    p.cargo("check")
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();
    assert_eq!(
        get_registry_names("src"),
        ["middle-1.0.0", "new-1.0.0", "old-1.0.0"]
    );
    assert_eq!(
        get_registry_names("cache"),
        ["middle-1.0.0.crate", "new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // T-2 months: Stable version, make sure it reads and deletes old src.
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            new = "1.0"
            middle = "1.0"
        "#,
    );
    rustup_cargo()
        .args(&["+stable", "check"])
        .cwd(p.root())
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(2))
        .run();
    assert_eq!(get_registry_names("src"), ["middle-1.0.0", "new-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["middle-1.0.0.crate", "new-1.0.0.crate", "old-1.0.0.crate"]
    );

    // T-0 months: Current version, make sure it can read data from stable,
    // deletes old crate and middle src.
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            new = "1.0"
        "#,
    );
    p.cargo("check").run();
    assert_eq!(get_registry_names("src"), ["new-1.0.0"]);
    assert_eq!(
        get_registry_names("cache"),
        ["middle-1.0.0.crate", "new-1.0.0.crate"]
    );
}

#[cargo_test(requires_rustup_stable)]
fn forward_compatible() {
    // Checks that db created in an older version can be read in a newer version.
    Package::new("bar", "1.0.0").publish();
    let git_project = git::new("from_git", |p| {
        p.file("Cargo.toml", &basic_manifest("from_git", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"

                    [dependencies]
                    bar = "1.0.0"
                    from_git = {{ git = '{}' }}
                "#,
                git_project.url()
            ),
        )
        .file("src/lib.rs", "")
        .build();

    rustup_cargo()
        .args(&["+stable", "check"])
        .cwd(p.root())
        .run();

    let config = GlobalContextBuilder::new().build();
    let lock = config
        .acquire_package_cache_lock(CacheLockMode::MutateExclusive)
        .unwrap();
    let tracker = GlobalCacheTracker::new(&config).unwrap();
    // Don't want to check the actual index name here, since although the
    // names are semi-stable, they might change over long periods of time.
    let indexes = tracker.registry_index_all().unwrap();
    assert_eq!(indexes.len(), 1);
    let crates = tracker.registry_crate_all().unwrap();
    let names: Vec<_> = crates
        .iter()
        .map(|(krate, _timestamp)| krate.crate_filename)
        .collect();
    assert_eq!(names, &["bar-1.0.0.crate"]);
    let srcs = tracker.registry_src_all().unwrap();
    let names: Vec<_> = srcs
        .iter()
        .map(|(src, _timestamp)| src.package_dir)
        .collect();
    assert_eq!(names, &["bar-1.0.0"]);
    let dbs: Vec<_> = tracker.git_db_all().unwrap();
    assert_eq!(dbs.len(), 1);
    let cos: Vec<_> = tracker.git_checkout_all().unwrap();
    assert_eq!(cos.len(), 1);
    drop(lock);
}

#[cargo_test]
fn resilient_to_unexpected_files() {
    // Tests that it doesn't choke on unexpected files.
    Package::new("bar", "1.0.0").publish();
    let git_project = git::new("from_git", |p| {
        p.file("Cargo.toml", &basic_manifest("from_git", "1.0.0"))
            .file("src/lib.rs", "")
    });

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"

                    [dependencies]
                    bar = "1.0.0"
                    from_git = {{ git = '{}' }}
                "#,
                git_project.url()
            ),
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("fetch")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .env("__CARGO_TEST_LAST_USE_NOW", months_ago_unix(4))
        .run();

    let root = paths::cargo_home();
    std::fs::write(root.join("registry/index/foo"), "").unwrap();
    std::fs::write(root.join("registry/cache/foo"), "").unwrap();
    std::fs::write(root.join("registry/src/foo"), "").unwrap();
    std::fs::write(root.join("git/db/foo"), "").unwrap();
    std::fs::write(root.join("git/checkouts/foo"), "").unwrap();

    p.cargo("clean gc")
        .arg("-Zgc")
        .masquerade_as_nightly_cargo(&["gc"])
        .with_stderr_data(str![[r#"
[REMOVED] [FILE_NUM] files, [FILE_SIZE]B total

"#]])
        .run();
}
