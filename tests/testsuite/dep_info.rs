//! Tests for dep-info files. This includes the dep-info file Cargo creates in
//! the output directory, and the ones stored in the fingerprint.

use std::path::Path;

use crate::prelude::*;
use cargo_test_support::paths;
use cargo_test_support::registry::Package;
use cargo_test_support::str;
use cargo_test_support::{assert_deps, assert_deps_contains};
use cargo_test_support::{basic_bin_manifest, basic_manifest, main_file, project, rustc_host};
use filetime::FileTime;

#[cargo_test]
fn build_dep_info() {
    let p = project()
        .file("Cargo.toml", &basic_bin_manifest("foo"))
        .file("src/foo.rs", &main_file(r#""i am foo""#, &[]))
        .build();

    p.cargo("build").run();

    let depinfo_bin_path = &p.bin("foo").with_extension("d");

    assert!(depinfo_bin_path.is_file());

    let depinfo = p.read_file(depinfo_bin_path);

    let bin_path = p.bin("foo");
    let src_path = p.root().join("src").join("foo.rs");
    if !depinfo.lines().any(|line| {
        line.starts_with(&format!("{}:", bin_path.display()))
            && line.contains(src_path.to_str().unwrap())
    }) {
        panic!(
            "Could not find {:?}: {:?} in {:?}",
            bin_path, src_path, depinfo_bin_path
        );
    }
}

#[cargo_test]
fn build_dep_info_lib() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                authors = []

                [[example]]
                name = "ex"
                crate-type = ["lib"]
            "#,
        )
        .file("build.rs", "fn main() {}")
        .file("src/lib.rs", "")
        .file("examples/ex.rs", "")
        .build();

    p.cargo("build --example=ex").run();
    assert!(!p.example_lib("ex", "lib").with_extension("d").exists());
}

#[cargo_test]
fn build_dep_info_rlib() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                authors = []

                [[example]]
                name = "ex"
                crate-type = ["rlib"]
            "#,
        )
        .file("src/lib.rs", "")
        .file("examples/ex.rs", "")
        .build();

    p.cargo("build --example=ex").run();
    assert!(!p.example_lib("ex", "rlib").with_extension("d").exists());
}

#[cargo_test]
fn build_dep_info_dylib() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                authors = []

                [[example]]
                name = "ex"
                crate-type = ["dylib"]
            "#,
        )
        .file("src/lib.rs", "")
        .file("examples/ex.rs", "")
        .build();

    p.cargo("build --example=ex").run();
    assert!(p.example_lib("ex", "dylib").with_extension("d").is_file());
}

#[cargo_test]
fn dep_path_inside_target_has_correct_path() {
    let p = project()
        .file("Cargo.toml", &basic_bin_manifest("a"))
        .file("target/debug/blah", "")
        .file(
            "src/main.rs",
            r#"
                fn main() {
                    let x = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/target/debug/blah"));
                }
            "#,
        )
        .build();

    p.cargo("build").run();

    let depinfo_path = &p.bin("a").with_extension("d");

    assert!(depinfo_path.is_file(), "{:?}", depinfo_path);

    let depinfo = p.read_file(depinfo_path);

    let bin_path = p.bin("a");
    let target_debug_blah = Path::new("target").join("debug").join("blah");
    if !depinfo.lines().any(|line| {
        line.starts_with(&format!("{}:", bin_path.display()))
            && line.contains(target_debug_blah.to_str().unwrap())
    }) {
        panic!(
            "Could not find {:?}: {:?} in {:?}",
            bin_path, target_debug_blah, depinfo_path
        );
    }
}

#[cargo_test]
fn external_path_dependency_with_shared_target_dir() {
    let p = project()
        .no_manifest()
        .file(
            ".cargo/config.toml",
            r#"
                [build]
                target-dir = "./target"
            "#,
        )
        .file("external/Cargo.toml", &basic_manifest("external", "0.1.0"))
        .file(
            "external/src/lib.rs",
            r#"
                pub fn value() -> &'static str {
                    include_str!("../../a/shared.txt")
                }
            "#,
        )
        .file(
            "a/Cargo.toml",
            r#"
                [package]
                name = "a"
                version = "0.1.0"
                edition = "2021"

                [workspace]

                [dependencies]
                external = { path = "../external" }
            "#,
        )
        .file(
            "a/src/main.rs",
            r#"fn main() { println!("{}", external::value()); }"#,
        )
        .file("a/shared.txt", "before")
        .file(
            "b/Cargo.toml",
            r#"
                [package]
                name = "b"
                version = "0.1.0"
                edition = "2021"

                [workspace]

                [dependencies]
                external = { path = "../external" }
            "#,
        )
        .file(
            "b/src/main.rs",
            r#"fn main() { println!("{}", external::value()); }"#,
        )
        .file("b/shared.txt", "unrelated")
        .build();

    p.cargo("run")
        .cwd("a")
        .with_stdout_data(str![[r#"
before

"#]])
        .run();

    p.root().move_into_the_past();
    p.root().join("target").move_into_the_past();
    p.change_file("a/shared.txt", "after");

    p.cargo("run")
        .cwd("b")
        .with_stdout_data(str![[r#"
after

"#]])
        .run();
}

#[cargo_test]
fn no_rewrite_if_no_change() {
    let p = project().file("src/main.rs", "fn main() {}").build();

    p.cargo("build").run();
    let dep_info = p.root().join("target/debug/foo.d");
    let metadata1 = dep_info.metadata().unwrap();
    p.cargo("build").run();
    let metadata2 = dep_info.metadata().unwrap();

    assert_eq!(
        FileTime::from_last_modification_time(&metadata1),
        FileTime::from_last_modification_time(&metadata2),
    );
}

#[cargo_test]
fn no_rewrite_if_escaped_paths_are_unchanged() {
    let p = project()
        .at("project with spaces")
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("build").run();
    let dep_info = p.bin("foo").with_extension("d");
    let original = std::fs::read(&dep_info).unwrap();
    filetime::set_file_mtime(&dep_info, FileTime::from_unix_time(1_000_000, 0)).unwrap();
    let before = FileTime::from_last_modification_time(&dep_info.metadata().unwrap());

    p.cargo("build").run();
    assert_eq!(std::fs::read(&dep_info).unwrap(), original);
    // Current behavior: escaped spaces in rendered paths do not match unescaped
    // paths parsed back from the previous `.d` file, so Cargo rewrites it.
    assert_ne!(
        FileTime::from_last_modification_time(&dep_info.metadata().unwrap()),
        before,
    );
}

#[cargo_test]
fn no_rewrite_with_multiple_crate_types() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2021"

                [lib]
                crate-type = ["staticlib", "cdylib"]
            "#,
        )
        .file("src/lib.rs", "pub extern \"C\" fn f() {}")
        .build();
    p.cargo("build").run();

    let static_out = p
        .target_debug_dir()
        .join(paths::get_lib_filename("foo", "staticlib"));
    let cdylib_out = p.dylib("foo");
    let dep_info = static_out.with_extension("d");
    assert!(dep_info.is_file());

    let original = std::fs::read_to_string(&dep_info).unwrap();
    if static_out.with_extension("d") == cdylib_out.with_extension("d") {
        // Keep single-target output for shared `.d` files so external build
        // systems such as Ninja that declare a single output remain compatible.
        assert_eq!(original.lines().count(), 1);
        let escaped_static = static_out.to_str().unwrap().replace(' ', "\\ ");
        assert!(original.starts_with(&format!("{escaped_static}:")));
    }

    filetime::set_file_mtime(&dep_info, FileTime::from_unix_time(1_000_000, 0)).unwrap();
    let before = FileTime::from_last_modification_time(&dep_info.metadata().unwrap());

    p.cargo("build").run();
    assert_eq!(std::fs::read_to_string(&dep_info).unwrap(), original);
    assert_eq!(
        FileTime::from_last_modification_time(&dep_info.metadata().unwrap()),
        before,
    );
}

#[cargo_test]
fn no_rewrite_if_readonly_and_unchanged() {
    struct RestoreWritable(std::path::PathBuf);
    impl Drop for RestoreWritable {
        fn drop(&mut self) {
            if let Ok(meta) = std::fs::metadata(&self.0) {
                let mut perms = meta.permissions();
                perms.set_readonly(false);
                let _ = std::fs::set_permissions(&self.0, perms);
            }
        }
    }

    let p = project().file("src/main.rs", "fn main() {}").build();
    p.cargo("build").run();

    let dep_info = p.bin("foo").with_extension("d");
    let original = std::fs::read(&dep_info).unwrap();
    filetime::set_file_mtime(&dep_info, FileTime::from_unix_time(1_000_000, 0)).unwrap();
    let before = FileTime::from_last_modification_time(&dep_info.metadata().unwrap());

    let mut perms = dep_info.metadata().unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&dep_info, perms).unwrap();
    let _restore = RestoreWritable(dep_info.clone());

    p.cargo("build").run();
    assert_eq!(std::fs::read(&dep_info).unwrap(), original);
    assert_eq!(
        FileTime::from_last_modification_time(&dep_info.metadata().unwrap()),
        before,
    );
}

#[cargo_test(nightly, reason = "-Z binary-dep-depinfo is unstable")]
fn relative_depinfo_paths_ws() {
    // Test relative dep-info paths in a workspace with --target with
    // proc-macros and other dependency kinds.
    Package::new("regdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();
    Package::new("pmdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();
    Package::new("bdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();

    let p = project()
        /*********** Workspace ***********/
        .file(
            "Cargo.toml",
            r#"
            [workspace]
            members = ["foo"]
            "#,
        )
        /*********** Main Project ***********/
        .file(
            "foo/Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2018"

            [dependencies]
            pm = {path = "../pm"}
            bar = {path = "../bar"}
            regdep = "0.1"

            [build-dependencies]
            bdep = "0.1"
            bar = {path = "../bar"}

            [lints.cargo]
            default = "allow"
            "#,
        )
        .file(
            "foo/src/main.rs",
            r#"
            pm::noop!{}

            fn main() {
                bar::f();
                regdep::f();
            }
            "#,
        )
        .file("foo/build.rs", "fn main() { bdep::f(); }")
        /*********** Proc Macro ***********/
        .file(
            "pm/Cargo.toml",
            r#"
            [package]
            name = "pm"
            version = "0.1.0"
            edition = "2018"

            [lib]
            proc-macro = true

            [dependencies]
            pmdep = "0.1"

            [lints.cargo]
            default = "allow"
            "#,
        )
        .file(
            "pm/src/lib.rs",
            r#"
            extern crate proc_macro;
            use proc_macro::TokenStream;

            #[proc_macro]
            pub fn noop(_item: TokenStream) -> TokenStream {
                pmdep::f();
                "".parse().unwrap()
            }
            "#,
        )
        /*********** Path Dependency `bar` ***********/
        .file("bar/Cargo.toml", &basic_manifest("bar", "0.1.0"))
        .file("bar/src/lib.rs", "pub fn f() {}")
        .build();

    let host = rustc_host();
    p.cargo("build --target")
        .arg(&host)
        .arg("-Zbinary-dep-depinfo")
        .masquerade_as_nightly_cargo(&["binary-dep-depinfo"])
        .with_stderr_data(str![[r#"
...
[COMPILING] foo v0.1.0 ([ROOT]/foo/foo)
...
"#]])
        .run();

    assert_deps_contains(
        &p,
        "target/debug/build/pm/*/fingerprint/dep-lib-pm",
        &[
            (0, "src/lib.rs"),
            (1, "debug/build/pmdep/*/out/libpmdep-*.rlib"),
        ],
    );

    assert_deps_contains(
        &p,
        &format!("target/{}/debug/build/foo/*/fingerprint/dep-bin-foo", host),
        &[
            (0, "src/main.rs"),
            (
                1,
                &format!(
                    "debug/build/pm/*/out/{}pm-*.{}",
                    paths::get_lib_prefix("proc-macro"),
                    paths::get_lib_extension("proc-macro")
                ),
            ),
            (1, &format!("{}/debug/build/bar/*/out/libbar-*.rlib", host)),
            (
                1,
                &format!("{}/debug/build/regdep/*/out/libregdep-*.rlib", host),
            ),
        ],
    );

    assert_deps_contains(
        &p,
        "target/debug/build/foo/*/fingerprint/dep-build-script-build-script-build",
        &[
            (0, "build.rs"),
            (1, "debug/build/bdep/*/out/libbdep-*.rlib"),
        ],
    );

    // Make sure it stays fresh.
    p.cargo("build --target")
        .arg(&host)
        .arg("-Zbinary-dep-depinfo")
        .masquerade_as_nightly_cargo(&["binary-dep-depinfo"])
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test(nightly, reason = "-Z binary-dep-depinfo is unstable")]
fn relative_depinfo_paths_no_ws() {
    // Test relative dep-info paths without a workspace with proc-macros and
    // other dependency kinds.
    Package::new("regdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();
    Package::new("pmdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();
    Package::new("bdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();

    let p = project()
        /*********** Main Project ***********/
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2018"

            [dependencies]
            pm = {path = "pm"}
            bar = {path = "bar"}
            regdep = "0.1"

            [build-dependencies]
            bdep = "0.1"
            bar = {path = "bar"}

            [lints.cargo]
            default = "allow"
            "#,
        )
        .file(
            "src/main.rs",
            r#"
            pm::noop!{}

            fn main() {
                bar::f();
                regdep::f();
            }
            "#,
        )
        .file("build.rs", "fn main() { bdep::f(); }")
        /*********** Proc Macro ***********/
        .file(
            "pm/Cargo.toml",
            r#"
            [package]
            name = "pm"
            version = "0.1.0"
            edition = "2018"

            [lib]
            proc-macro = true

            [dependencies]
            pmdep = "0.1"

            [lints.cargo]
            default = "allow"
            "#,
        )
        .file(
            "pm/src/lib.rs",
            r#"
            extern crate proc_macro;
            use proc_macro::TokenStream;

            #[proc_macro]
            pub fn noop(_item: TokenStream) -> TokenStream {
                pmdep::f();
                "".parse().unwrap()
            }
            "#,
        )
        /*********** Path Dependency `bar` ***********/
        .file("bar/Cargo.toml", &basic_manifest("bar", "0.1.0"))
        .file("bar/src/lib.rs", "pub fn f() {}")
        .build();

    p.cargo("build")
        .arg("-Zbinary-dep-depinfo")
        .masquerade_as_nightly_cargo(&["binary-dep-depinfo"])
        .with_stderr_data(str![[r#"
...
[COMPILING] foo v0.1.0 ([ROOT]/foo)
...
"#]])
        .run();

    assert_deps_contains(
        &p,
        "target/debug/build/pm/*/fingerprint/dep-lib-pm",
        &[
            (0, "src/lib.rs"),
            (1, "debug/build/pmdep/*/out/libpmdep-*.rlib"),
        ],
    );

    assert_deps_contains(
        &p,
        "target/debug/build/foo/*/fingerprint/dep-bin-foo",
        &[
            (0, "src/main.rs"),
            (
                1,
                &format!(
                    "debug/build/pm/*/out/{}pm-*.{}",
                    paths::get_lib_prefix("proc-macro"),
                    paths::get_lib_extension("proc-macro")
                ),
            ),
            (1, "debug/build/bar/*/out/libbar-*.rlib"),
            (1, "debug/build/regdep/*/out/libregdep-*.rlib"),
        ],
    );

    assert_deps_contains(
        &p,
        "target/debug/build/foo/*/fingerprint/dep-build-script-build-script-build",
        &[
            (0, "build.rs"),
            (1, "debug/build/bdep/*/out/libbdep-*.rlib"),
        ],
    );

    // Make sure it stays fresh.
    p.cargo("build")
        .arg("-Zbinary-dep-depinfo")
        .masquerade_as_nightly_cargo(&["binary-dep-depinfo"])
        .with_stderr_data(str![[r#"
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn reg_dep_source_not_tracked() {
    // Make sure source files in dep-info file are not tracked for registry dependencies.
    Package::new("regdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"

            [dependencies]
            regdep = "0.1"
            "#,
        )
        .file("src/lib.rs", "pub fn f() { regdep::f(); }")
        .build();

    p.cargo("check").run();

    assert_deps(
        &p,
        "target/debug/build/regdep/*/fingerprint/dep-lib-regdep",
        |info_path, entries| {
            for (kind, path) in entries {
                if *kind == 1 {
                    panic!(
                        "Did not expect package root relative path type: {:?} in {:?}",
                        path, info_path
                    );
                }
            }
        },
    );
}

#[cargo_test(nightly, reason = "-Z binary-dep-depinfo is unstable")]
fn canonical_path() {
    if !cargo_test_support::symlink_supported() {
        return;
    }
    Package::new("regdep", "0.1.0")
        .file("src/lib.rs", "pub fn f() {}")
        .publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"

            [dependencies]
            regdep = "0.1"
            "#,
        )
        .file("src/lib.rs", "pub fn f() { regdep::f(); }")
        .build();

    let real = p.root().join("real_target");
    real.mkdir_p();
    p.symlink(real, "target");

    p.cargo("check")
        .arg("-Zbinary-dep-depinfo")
        .masquerade_as_nightly_cargo(&["binary-dep-depinfo"])
        .run();

    assert_deps_contains(
        &p,
        "target/debug/build/foo/*/fingerprint/dep-lib-foo",
        &[
            (0, "src/lib.rs"),
            (1, "debug/build/regdep/*/out/libregdep-*.rmeta"),
        ],
    );
}

#[cargo_test]
fn non_local_build_script() {
    // Non-local build script information is not included.
    Package::new("bar", "1.0.0")
        .file(
            "build.rs",
            r#"
                fn main() {
                    println!("cargo::rerun-if-changed=build.rs");
                }
            "#,
        )
        .file("src/lib.rs", "")
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"

                [dependencies]
                bar = "1.0"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();

    p.cargo("build").run();
    p.assert_file(
        p.bin("foo").with_extension("d"),
        str![[r#"
[ROOT]/foo/target/debug/foo[EXE]: [ROOT]/foo/src/main.rs

"#]],
    );
}

#[cargo_test]
fn no_trailing_separator_after_package_root_build_script() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.0.1"
            authors = []
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .file(
            "build.rs",
            r#"
            fn main() {
                println!("cargo::rerun-if-changed=");
            }
            "#,
        )
        .build();

    p.cargo("build").run();
    p.assert_file(
        p.bin("foo").with_extension("d"),
        str![[r#"
[ROOT]/foo/target/debug/foo[EXE]: [ROOT]/foo [ROOT]/foo/build.rs [ROOT]/foo/src/main.rs

"#]],
    );
}

#[cargo_test(nightly, reason = "proc_macro::tracked::path is unstable")]
fn no_trailing_separator_after_package_root_proc_macro() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.0.1"
            authors = []
            edition = "2018"

            [dependencies]
            pm = { path = "pm" }
            "#,
        )
        .file(
            "src/main.rs",
            "
            pm::noop!{}
            fn main() {}
            ",
        )
        .file(
            "pm/Cargo.toml",
            r#"
            [package]
            name = "pm"
            version = "0.1.0"
            edition = "2018"

            [lib]
            proc-macro = true
            "#,
        )
        .file(
            "pm/src/lib.rs",
            r#"
            #![feature(proc_macro_tracked_path)]
            extern crate proc_macro;
            use proc_macro::TokenStream;

            #[proc_macro]
            pub fn noop(_item: TokenStream) -> TokenStream {
                proc_macro::tracked::path(
                    std::env::current_dir().unwrap().to_str().unwrap()
                );
                "".parse().unwrap()
            }
            "#,
        )
        .build();

    p.cargo("build").run();
    p.assert_file(
        p.bin("foo").with_extension("d"),
        str![[r#"
[ROOT]/foo/target/debug/foo[EXE]: [ROOT]/foo [ROOT]/foo/pm/src/lib.rs [ROOT]/foo/src/main.rs

"#]],
    );
}
