use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use cargo_test_support::paths::ReadOnly;
use cargo_test_support::registry::Package;
use cargo_test_support::{Execs, Project, paths, prelude::*, project, str, t};

use super::global_cache_tracker::{days_ago_unix, forget_build_unit};
use crate::prelude::*;

#[cargo_test]
fn disabled_without_unstable_flag() {
    Package::new("bar", "0.1.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("build").run();

    assert!(!paths::home().join(".cargo/storage").exists());
}

#[cargo_test]
fn readonly_cargo_home_still_works() {
    Package::new("bar", "0.1.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();
    p.cargo("fetch --locked").run();

    let _readonly = ReadOnly::new(paths::cargo_home());
    p.cargo("build")
        .arg("-Zshared-object-storage")
        .masquerade_as_nightly_cargo(&["shared-object-storage"])
        .run();
}

#[cargo_test]
fn should_deduplicate_basic_rustc_artifacts() {
    Package::new("bar", "0.1.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    let verify_files_deduplicated = || {
        for extension in ["rlib", "rmeta"] {
            let artifact = p
                .glob(&format!(
                    "target/debug/build/bar/*/out/libbar-*.{extension}"
                ))
                .next()
                .unwrap()
                .unwrap();
            let contents = t!(fs::read(&artifact));
            let hash = blake3::hash(&contents).to_hex();
            let object = object(hash.as_str());
            assert!(object.is_file(), "missing object: {}", object.display());
            assert_eq!(t!(fs::read(&object)), contents);
            assert_linked(&artifact, &object);
        }
    };

    // Build and verify the files are deduplicated.
    // Then clean and reverify the files are deduplicated from the previous run.

    p.cargo("build")
        .env("__CARGO_TEST_SHARED_STORAGE_FORCE_HARDLINK", "1")
        .arg("-Zshared-object-storage")
        .masquerade_as_nightly_cargo(&["shared-object-storage"])
        .run();

    verify_files_deduplicated();

    p.cargo("clean").run();

    p.cargo("build")
        .env("__CARGO_TEST_SHARED_STORAGE_FORCE_HARDLINK", "1")
        .arg("-Zshared-object-storage")
        .masquerade_as_nightly_cargo(&["shared-object-storage"])
        .run();

    verify_files_deduplicated();
}

#[cargo_test]
fn stores_dependency_artifact_by_content_hash() {
    Package::new("bar", "0.1.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("build")
        .arg("-Zshared-object-storage")
        .masquerade_as_nightly_cargo(&["shared-object-storage"])
        .run();

    let artifact = p
        .glob("target/debug/build/bar/*/out/libbar-*.rlib")
        .next()
        .unwrap()
        .unwrap();
    let contents = t!(fs::read(artifact));
    let hash = blake3::hash(&contents).to_hex();
    let hash = hash.as_str();
    let object = shared_storage()
        .join("objects")
        .join(&hash[..2])
        .join(&hash[2..]);
    assert_eq!(t!(fs::read(object)), contents);
}

#[cargo_test]
fn fresh_unit_restores_deleted_storage() {
    Package::new("bar", "0.1.0").publish();
    let p = project_with_bar();
    build_shared(&p).run();
    let count = objects().count();

    shared_storage().rm_rf();
    build_shared(&p)
        .with_stderr_data(str![[r#"
[FRESH] bar v0.1.0
[FRESH] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
    let rlib = bar_rlib(&p);
    assert_linked(&rlib, object_for(&rlib));
    // The object list itself is not an object.
    assert_eq!(objects().count(), count);
}

#[cargo_test]
fn rebuild_without_shared_storage() {
    Package::new("bar", "0.1.0")
        .file("src/lib.rs", r#"pub const BAR: &str = env!("BAR");"#)
        .publish();
    let p = project_with_bar();
    build_shared(&p).env("BAR", "1").run();
    p.cargo("build")
        .env("BAR", "2")
        .masquerade_as_nightly_cargo(&["shared-object-storage"])
        .run();

    // The second build must not leave an outdated object list.
    build_shared(&p).env("BAR", "2").run();
    let rlib = bar_rlib(&p);
    assert_linked(&rlib, object_for(&rlib));
}

#[cargo_test]
fn gc_deletes_objects_of_deleted_units() {
    let p = project_with_optional_baz();
    build_days_ago(&p, 4, "--features baz");
    build_days_ago(&p, 2, "");
    // GC must not need a last-use record to keep the objects of a unit.
    let build_dir = p.build_dir();
    for path in p.glob("target/debug/build/bar/*") {
        forget_build_unit(&build_dir, path.unwrap().strip_prefix(&build_dir).unwrap());
    }
    let bar = unit_objects(&p, "bar");
    let baz = unit_objects(&p, "baz");

    let dry_run = clean_gc(&p, "--max-build-dir-size=0 --dry-run");
    assert!(bar.iter().chain(&baz).all(|object| object.is_file()));
    assert_eq!(clean_gc(&p, "--max-build-dir-size=0"), dry_run);
    assert!(bar.iter().all(|object| object.is_file()));
    assert!(baz.iter().all(|object| object.is_file()));
}

#[cargo_test]
fn gc_deletes_objects_of_replaced_files() {
    Package::new("bar", "0.1.0")
        .file("src/lib.rs", r#"pub const BAR: &str = env!("BAR");"#)
        .publish();
    let p = project_with_bar();
    // Both builds use the same unit directory.
    let [old, new] = ["1", "2"].map(|bar| {
        build_shared(&p).env("BAR", bar).run();
        object_for(&bar_rlib(&p))
    });
    assert_ne!(old, new);

    clean_gc(&p, "--max-build-dir-size=0");
    assert!(old.is_file());
    assert!(new.is_file());
}

#[cargo_test]
fn gc_keeps_objects_until_no_workspace_uses_them() {
    let old = project_with_optional_baz();
    let new = project_with_bar();
    build_days_ago(&old, 4, "--features baz");
    build_days_ago(&new, 2, "");
    let bar = unit_objects(&new, "bar");
    let baz = unit_objects(&old, "baz");
    let old_bar = unit_objects(&old, "bar");
    assert!(old_bar.iter().any(|object| bar.contains(object)));

    let dry_run = clean_gc(&new, "--max-build-age=3days --dry-run");
    assert_eq!(clean_gc(&new, "--max-build-age=3days"), dry_run);
    assert!(!old.build_dir().exists());
    assert!(bar.iter().all(|object| object.is_file()));
    assert!(baz.iter().all(|object| object.is_file()));

    // Download cache GC does not delete objects, even if no unit uses them.
    new.cargo("clean").run();
    clean_gc(&new, "--max-download-age=1day");
    assert!(bar.iter().all(|object| object.is_file()));
    clean_gc(&new, "--max-build-age=3days");
    assert!(bar.iter().all(|object| object.is_file()));
}

#[cargo_test]
fn should_not_rebuild_when_output_mtimes_are_older_than_dependencies() {
    Package::new("bar", "0.1.0")
        .file("src/lib.rs", "pub fn foo() {}")
        .file(
            "build.rs",
            r#"fn main() { println!("cargo::rerun-if-env-changed=FOO") }"#,
        )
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
                bar = "0.1.0"
            "#,
        )
        .file("src/main.rs", "extern crate bar; fn main() { bar::foo(); }")
        .build();

    let check = |foo: &str, stderr_data: Option<snapbox::data::Inline>| {
        let mut exec = p.cargo("check -v");
        exec.env("FOO", foo)
            .env("__CARGO_TEST_SHARED_STORAGE_FORCE_HARDLINK", "1")
            .arg("-Zshared-object-storage")
            .masquerade_as_nightly_cargo(&["shared-object-storage"]);

        if let Some(stderr_data) = stderr_data {
            exec.with_stderr_data(stderr_data);
        }

        exec.run();
    };

    // Check causing the artifacts to be linked into object storage
    check("1", None);

    let past = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        - 3600;
    p.root().move_in_time(|_, _| (past, 0));
    p.build_dir().move_in_time(|_, _| (past, 0));

    // Check again and verify that we are fresh
    check(
        "1",
        Some(str![[r#"
[FRESH] bar v0.1.0
[FRESH] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]),
    );

    // Check again, this time changing FOO which will cause an expected rebuild
    check("2", None);

    // Verify that we are fresh, even when outputs deduplicated from object storage
    check(
        "2",
        Some(str![[r#"
[FRESH] bar v0.1.0
[FRESH] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]),
    );
}

#[cargo_test]
fn skips_shared_storage_on_different_filesystems() {
    Package::new("bar", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("build")
        .arg("-Zshared-object-storage")
        .env("__CARGO_TEST_SHARED_STORAGE_DIFFERENT_FILESYSTEM", "1")
        .masquerade_as_nightly_cargo(&["shared-object-storage"])
        .run();

    assert!(
        shared_storage().read_dir().unwrap().next().is_none(),
        "expected empty shared storage"
    );
}

#[cargo_test]
fn should_not_deduplicate_build_script_outputs() {
    Package::new("bar", "0.1.0")
        .file(
            "build.rs",
            r#"
                use std::io::Write;

                fn main() {
                    println!("cargo::rerun-if-env-changed=BUILD_SCRIPT_OUTPUT");
                    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
                    let mut file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(out.join("generated.txt"))
                        .unwrap();
                    writeln!(file, "{}", std::env::var("BUILD_SCRIPT_OUTPUT").unwrap()).unwrap();
                }
            "#,
        )
        .file(
            "src/lib.rs",
            r#"pub const GENERATED: &str = include_str!(concat!(env!("OUT_DIR"), "/generated.txt"));"#,
        )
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
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    // OUT_DIR is not wiped before reruns so build scripts can mutate previously written files.
    for (value, expected) in [("first", "first\n"), ("second", "first\nsecond\n")] {
        p.cargo("build")
            .env("BUILD_SCRIPT_OUTPUT", value)
            .env("__CARGO_TEST_SHARED_STORAGE_FORCE_HARDLINK", "1")
            .arg("-Zshared-object-storage")
            .masquerade_as_nightly_cargo(&["shared-object-storage"])
            .run();

        let output = p
            .glob("target/debug/build/bar/*/out/generated.txt")
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read_to_string(&output).unwrap(), expected);
        let hash = blake3::hash(expected.as_bytes()).to_hex();
        assert!(!object(hash.as_str()).exists());

        // Compiled artifacts are still eligible for object storage.
        let artifact = p
            .glob("target/debug/build/bar/*/out/libbar-*.rlib")
            .next()
            .unwrap()
            .unwrap();
        let contents = t!(fs::read(&artifact));
        let hash = blake3::hash(&contents).to_hex();
        assert_linked(&artifact, object(hash.as_str()));
    }
}

#[cargo_test(nightly, reason = "rustdoc JSON output is unstable")]
fn rebuild_rustdoc_json() {
    Package::new("bar", "0.1.0")
        .file(
            "build.rs",
            r#"
                fn main() {
                    println!("cargo::rerun-if-env-changed=BAR");
                    println!("cargo::rustc-env=BAR_DOC={}", std::env::var("BAR").unwrap());
                }
            "#,
        )
        .file("src/lib.rs", r#"#[doc = env!("BAR_DOC")] pub fn bar() {}"#)
        .publish();
    let p = project_with_bar();

    for bar in ["1", "2"] {
        p.cargo("doc --output-format=json -Zunstable-options -Zshared-object-storage")
            .env("BAR", bar)
            .env("__CARGO_TEST_SHARED_STORAGE_FORCE_HARDLINK", "1")
            .masquerade_as_nightly_cargo(&["rustdoc-output-format", "shared-object-storage"])
            .run();
    }
    assert!(objects().all(|object| object == object_for(&object)));
}

fn project_with_bar() -> Project {
    project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
            "#,
        )
        .file("src/lib.rs", "extern crate bar;")
        .build()
}

fn project_with_optional_baz() -> Project {
    // Empty crates can share objects. `baz` needs objects that no other unit uses.
    for name in ["bar", "baz"] {
        Package::new(name, "0.1.0")
            .file("src/lib.rs", &format!("pub fn {name}() {{}}"))
            .publish();
    }

    project()
        .at("old")
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "old"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1.0"
                baz = { version = "0.1.0", optional = true }
            "#,
        )
        .file(
            "src/lib.rs",
            r#"
                extern crate bar;
                #[cfg(feature = "baz")]
                extern crate baz;
            "#,
        )
        .build()
}

/// Builds with shared storage. Uses hardlinks so that tests can detect sharing.
fn build_shared(p: &Project) -> Execs {
    let mut cargo = p.cargo("build -v -Zshared-object-storage");
    cargo
        .env("__CARGO_TEST_SHARED_STORAGE_FORCE_HARDLINK", "1")
        .masquerade_as_nightly_cargo(&["shared-object-storage"]);
    cargo
}

fn build_days_ago(p: &Project, days: u64, args: &str) {
    build_shared(p)
        .arg_line(args)
        .env("__CARGO_TEST_LAST_USE_NOW", days_ago_unix(days))
        .run();
}

/// Runs the GC and returns its summary, such as `2 files, 1.0KiB total`.
fn clean_gc(p: &Project, args: &str) -> String {
    let output = p
        .cargo("clean gc -Zgc")
        .arg_line(args)
        .masquerade_as_nightly_cargo(&["gc"])
        .run();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let summary = stderr.lines().next().unwrap().trim_start();
    summary.split_once(' ').unwrap().1.to_owned()
}

fn bar_rlib(p: &Project) -> PathBuf {
    p.glob("target/debug/build/bar/*/out/libbar-*.rlib")
        .next()
        .unwrap()
        .unwrap()
}

fn shared_storage() -> PathBuf {
    paths::home().join(".cargo/storage/v1")
}

/// Returns all files in the object storage.
fn objects() -> impl Iterator<Item = PathBuf> {
    shared_storage()
        .join("objects")
        .ls_r()
        .into_iter()
        .filter(|path| path.is_file())
}

fn object(hash: &str) -> PathBuf {
    shared_storage()
        .join("objects")
        .join(&hash[..2])
        .join(&hash[2..])
}

/// Returns the path of the object with the same contents as `path`.
fn object_for(path: &Path) -> PathBuf {
    object(blake3::hash(&t!(fs::read(path))).to_hex().as_str())
}

/// Returns the objects of all files that the units of `package` contain.
fn unit_objects(p: &Project, package: &str) -> Vec<PathBuf> {
    let objects: Vec<_> = p
        .glob(format!("target/debug/build/{package}/*/out/[!.]*"))
        .map(|path| object_for(&path.unwrap()))
        .collect();
    assert!(!objects.is_empty());
    objects
}

#[track_caller]
fn assert_linked(a: impl AsRef<Path>, b: impl AsRef<Path>) {
    let a = a.as_ref();
    let b = b.as_ref();
    assert!(
        same_file::is_same_file(a, b).expect("failed to compare file identities"),
        "{} and {} are not hardlinked",
        a.display(),
        b.display()
    );
}
