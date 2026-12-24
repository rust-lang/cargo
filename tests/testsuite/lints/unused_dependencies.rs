use cargo_test_support::project;
use cargo_test_support::registry::Package;
use cargo_test_support::rustc_host;
use cargo_test_support::str;

use crate::prelude::*;

const CARGO_LOG: &str =
    "cargo::compiler::unused_deps=debug,cargo::diagnostics::rules::unused_dependencies=debug";

#[cargo_test]
fn unused_dep_normal_bin() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the bin is built only as a unit test
    p.cargo("test --no-run")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] unused v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/main.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])

"#]])
        .run();

    // Incomplete coverage: the bin is checked only as a unit test
    p.cargo("check --profile test")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the bin is checked only as a unit test
    p.cargo("check --profile test --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_normal_lib() {
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:8:13
  |
8 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    // Incomplete coverage: the regular lib is a non-root unit
    p.cargo("test --no-run")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to a missing normal root
[COMPILING] unused v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[EXECUTABLE] unittests src/lib.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]].unordered())
        .run();

    // Incomplete coverage: the lib is checked only as a unit test
    p.cargo("check --profile test")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the lib is checked only as a unit test
    p.cargo("check --profile test --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_build() {
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [build-dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "build.rs",
            r#"
            fn main() {}
            "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[COMPILING] unused v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_build_no_build_rs() {
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [build-dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[WARNING] unused build dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^^^^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_lib_bins() {
    // Make sure that dependency uses by both binaries and libraries
    // are being registered as used
    Package::new("unused", "0.1.0").publish();
    Package::new("lib_used", "0.1.0").publish();
    Package::new("bins_used", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"
            lib_used = "0.1.0"
            bins_used = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/lib.rs",
            r#"
            use lib_used as _;
            "#,
        )
        .file(
            "src/bin/foo.rs",
            r#"
            use bins_used as _;
            fn main() {}
            "#,
        )
        .file(
            "src/bin/bar.rs",
            r#"
            use bins_used as _;
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 3 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] lib_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] bins_used v0.1.0 (registry `dummy-registry`)
[CHECKING] bins_used v0.1.0
[CHECKING] unused v0.1.0
[CHECKING] lib_used v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    p.cargo("check --lib")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `bins_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the lib is built as a non-root unit
    p.cargo("check --bins")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --bin foo")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, inherited from normal dependency
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the regular bins are omitted
    p.cargo("test --no-run")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to a missing normal root
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] bins_used v0.1.0
[COMPILING] unused v0.1.0
[COMPILING] lib_used v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `bins_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[EXECUTABLE] unittests src/lib.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[EXECUTABLE] unittests src/bin/bar.rs (target/debug/build/foo/[HASH]/out/bar-[HASH][EXE])
[EXECUTABLE] unittests src/bin/foo.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn unused_dep_static_lib_only() {
    // Make sure that dependency uses by both binaries and libraries
    // are being registered as used
    Package::new("unused", "0.1.0").publish();
    Package::new("lib_used", "0.1.0").publish();
    Package::new("bins_used", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [lib]
            crate-type = ["staticlib"]

            [dependencies]
            unused = "0.1.0"
            lib_used = "0.1.0"
            bins_used = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/lib.rs",
            r#"
            use lib_used as _;
            "#,
        )
        .file(
            "src/bin/foo.rs",
            r#"
            use bins_used as _;
            fn main() {}
            "#,
        )
        .file(
            "src/bin/bar.rs",
            r#"
            use bins_used as _;
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 3 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] bins_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] lib_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] bins_used v0.1.0
[CHECKING] unused v0.1.0
[CHECKING] lib_used v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
  --> Cargo.toml:12:13
   |
12 |             unused = "0.1.0"
   |             ^^^^^^
   |
   = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    p.cargo("check --lib")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `bins_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the static lib is not selected as a root and is skipped entirely
    p.cargo("check --bins")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `lib_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --bin foo")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `lib_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
  --> Cargo.toml:12:13
   |
12 |             unused = "0.1.0"
   |             ^^^^^^
   |
   = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, inherited from normal dependency
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: the static lib is built only as a unit test
    p.cargo("test --no-run")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] lib_used v0.1.0
[COMPILING] bins_used v0.1.0
[COMPILING] unused v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[EXECUTABLE] unittests src/lib.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[EXECUTABLE] unittests src/bin/bar.rs (target/debug/build/foo/[HASH]/out/bar-[HASH][EXE])
[EXECUTABLE] unittests src/bin/foo.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn unused_dep_build_with_used_dep_normal() {
    // Check sharing of a dependency
    // between build and proper deps
    Package::new("unused_build", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [build-dependencies]
            unused_build = "0.1.0"

            [dependencies]
            unused_build = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "build.rs",
            r#"
            fn main() {}
            "#,
        )
        .file(
            "src/main.rs",
            r#"
            use unused_build as _;
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused_build v0.1.0 (registry `dummy-registry`)
[COMPILING] unused_build v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused_build`
 --> Cargo.toml:9:13
  |
9 |             unused_build = "0.1.0"
  |             ^^^^^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused_build`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_normal_but_implicit_used_dep_dev() {
    Package::new("used_dev", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            used_dev = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .file(
            "tests/foo.rs",
            r#"
            #[test]
            fn foo() {
                use used_dev as _;
            }
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] used_dev v0.1.0 (registry `dummy-registry`)
[CHECKING] used_dev v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `used_dev`
 --> Cargo.toml:9:13
  |
9 |             used_dev = "0.1.0"
  |             ^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `used_dev`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `used_dev`
 --> Cargo.toml:9:13
  |
9 |             used_dev = "0.1.0"
  |             ^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `used_dev`
[HELP] to still use for development builds, move to `dev-dependencies`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn dev_deps_dont_count_to_bins() {
    Package::new("used", "0.1.0")
        .file("src/lib.rs", "pub fn run() {}")
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2018"

            [dev-dependencies]
            used = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file("src/main.rs", "fn main() {}")
        .file("tests/foo.rs", "#[test] fn foo() { used::run(); }")
        .build();

    // Dev-dependency used: the integration test calls `used::run`
    p.cargo("check --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] used v0.1.0 (registry `dummy-registry`)
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] used v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Dev-dependency used: the integration test calls `used::run`
    p.cargo("check --all-targets --profile test")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn dev_dep_used_only_by_bench_in_bin_package() {
    Package::new("used", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2018"

            [dev-dependencies]
            used = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file("src/main.rs", "fn main() {}")
        .file("benches/foo.rs", "use used as _;")
        .build();

    // Incomplete coverage: the bench is omitted
    p.cargo("test --no-run")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] used v0.1.0 (registry `dummy-registry`)
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] used v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `used`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/main.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])

"#]])
        .run();

    // Dev-dependency used: the bench imports `used`
    p.cargo("test --no-run --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/main.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[EXECUTABLE] benches/foo.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])

"#]])
        .run();
}

#[cargo_test]
fn normal_dep_used_only_by_bin_unit_tests() {
    Package::new("used_dev", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2018"

            [dependencies]
            used_dev = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            #[cfg(test)]
            use used_dev as _;

            fn main() {}
            "#,
        )
        .build();

    p.cargo("build --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] used_dev v0.1.0 (registry `dummy-registry`)
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] used_dev v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `used_dev`
 --> Cargo.toml:8:13
  |
8 |             used_dev = "0.1.0"
  |             ^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `used_dev`
[HELP] to still use for development builds, move to `dev-dependencies`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] used_dev v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `used_dev`
 --> Cargo.toml:8:13
  |
8 |             used_dev = "0.1.0"
  |             ^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `used_dev`
[HELP] to still use for development builds, move to `dev-dependencies`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_normal_but_explicit_used_dep_dev() {
    Package::new("used_once", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            used_once = "0.1.0"

            [dev-dependencies]
            used_once = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .file(
            "tests/foo.rs",
            r#"
            #[test]
            fn foo {
                use used_once as _;
            }
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] used_once v0.1.0 (registry `dummy-registry`)
[CHECKING] used_once v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `used_once`
 --> Cargo.toml:9:13
  |
9 |             used_once = "0.1.0"
  |             ^^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `used_once`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_dev_but_explicit_used_dep_normal() {
    Package::new("used_once", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            used_once = "0.1.0"

            [dev-dependencies]
            used_once = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {
                use used_once as _;
            }
            "#,
        )
        .file(
            "tests/foo.rs",
            r#"
            #[test]
            fn foo {
            }
            "#,
        )
        .build();

    // Normal dependency used: the bin imports `used_once` and dev targets are omitted
    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] used_once v0.1.0 (registry `dummy-registry`)
[CHECKING] used_once v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn optional_dependency() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    Package::new("used", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = { version = "0.1.0", optional = true }
            used = { version = "0.1.0", optional = true }

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            #[cfg(feature = "used")]
            use used as _;

            fn main() {}
            "#,
        )
        .build();

    // Inactive dependencies: neither optional dependency is enabled
    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check -F used,unused")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[DOWNLOADING] crates ...
[DOWNLOADED] used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] used v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = { version = "0.1.0", optional = true }
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn unused_dep_renamed() {
    // Make sure that package renaming works
    Package::new("bar", "0.1.0").publish();
    Package::new("baz", "0.2.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            baz = { package = "bar", version = "0.1.0" }
            bar = { package = "baz", version = "0.2.0" }

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            use bar as _;
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] baz v0.2.0 (registry `dummy-registry`)
[DOWNLOADED] bar v0.1.0 (registry `dummy-registry`)
[CHECKING] baz v0.2.0
[CHECKING] bar v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `baz`
 --> Cargo.toml:9:13
  |
9 |             baz = { package = "bar", version = "0.1.0" }
  |             ^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `baz`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn warning_replay() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_target() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    Package::new("used", "0.1.0").publish();
    let host = rustc_host();
    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [target.{host}.dependencies]
            unused = "0.1.0"
            used = "0.1.0"

            [lints.cargo]
            default = {{ level = "allow", priority = -1 }}
            unused_dependencies = "warn"
        "#
            ),
        )
        .file(
            "src/main.rs",
            r#"
            use used as _;
            fn main() {}
            "#,
        )
        .build();

    p.cargo(&format!("check --target {host}"))
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] used v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn unused_dev_deps() {
    // Test for unused dev dependencies
    Package::new("unit_used", "0.1.0").publish();
    Package::new("doctest_used", "0.1.0").publish();
    Package::new("test_used", "0.1.0").publish();
    Package::new("example_used", "0.1.0").publish();
    Package::new("bench_used", "0.1.0").publish();
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dev-dependencies]
            unit_used = "0.1.0"
            doctest_used = "0.1.0"
            test_used = "0.1.0"
            example_used = "0.1.0"
            bench_used = "0.1.0"
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/lib.rs",
            r#"
            /// ```
            /// use doctest_used as _;
            /// ```
            pub fn foo() {}

            #[test]
            fn test() {
                use unit_used as _;
            }
        "#,
        )
        .file(
            "tests/hello.rs",
            r#"
            use test_used as _;
            "#,
        )
        .file(
            "examples/hello.rs",
            r#"
            use example_used as _;
            fn main() {}
            "#,
        )
        .file(
            "benches/hello.rs",
            r#"
            use bench_used as _;
            fn main() {}
            "#,
        )
        .build();

    // Incomplete coverage: dev targets are omitted
    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 6 packages to highest compatible versions
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    // Incomplete coverage: doctests are omitted
    p.cargo("check --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] unit_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] test_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] example_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] doctest_used v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] bench_used v0.1.0 (registry `dummy-registry`)
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[CHECKING] bench_used v0.1.0
[CHECKING] unused v0.1.0
[CHECKING] doctest_used v0.1.0
[CHECKING] example_used v0.1.0
[CHECKING] unit_used v0.1.0
[CHECKING] test_used v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `doctest_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    // Incomplete coverage: doctests and benches are omitted
    p.cargo("test --no-run")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to a missing normal root
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] example_used v0.1.0
[COMPILING] unit_used v0.1.0
[COMPILING] unused v0.1.0
[COMPILING] test_used v0.1.0
[COMPILING] bench_used v0.1.0
[COMPILING] doctest_used v0.1.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `bench_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `doctest_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[EXECUTABLE] unittests src/lib.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[EXECUTABLE] tests/hello.rs (target/debug/build/foo/[HASH]/out/hello-[HASH][EXE])
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    // Incomplete coverage: doctests are omitted
    p.cargo("test --no-run --all-targets")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `doctest_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/lib.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[EXECUTABLE] tests/hello.rs (target/debug/build/foo/[HASH]/out/hello-[HASH][EXE])
[EXECUTABLE] benches/hello.rs (target/debug/build/foo/[HASH]/out/hello-[HASH][EXE])
[EXECUTABLE] unittests examples/hello.rs (target/debug/build/foo/[HASH]/out/hello-[HASH][EXE])

"#]])
        .run();

    // Incomplete coverage: benches are omitted
    p.cargo("test")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Normal): ignoring unused deps due to a missing normal root
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG UnusedDepState::new: cargo::compiler::unused_deps: pkg foo v0.1.0 (Development): ignoring unused deps due to non-exhaustive units
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `bench_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `doctest_used`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Development): ignoring unused extern `unused`, untracked dependent
[FINISHED] `test` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s
[RUNNING] unittests src/lib.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])
[RUNNING] tests/hello.rs (target/debug/build/foo/[HASH]/out/hello-[HASH][EXE])
[DOCTEST] foo

"#]])
        .run();
}

#[cargo_test]
fn package_selection() {
    // Make sure that workspaces are supported,
    // --all params, -p params, etc.
    Package::new("used_bar", "0.1.0").publish();
    Package::new("used_foo", "0.1.0").publish();
    Package::new("used_external", "0.1.0").publish();
    Package::new("unused_bar", "0.1.0").publish();
    Package::new("unused_foo", "0.1.0").publish();
    Package::new("unused_external", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [workspace]
            members = ["foo", "bar"]
            exclude = ["external"]
        "#,
        )
        .file(
            "foo/Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused_foo = "0.1.0"
            used_foo = "0.1.0"
            bar.path = "../bar"
            external.path = "../external"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
            "#,
        )
        .file(
            "foo/src/lib.rs",
            r#"
            use used_foo as _;
            "#,
        )
        .file(
            "bar/Cargo.toml",
            r#"
            [package]
            name = "bar"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused_bar = "0.1.0"
            used_bar = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
            "#,
        )
        .file(
            "bar/src/lib.rs",
            r#"
            use used_bar as _;
            "#,
        )
        .file(
            "external/Cargo.toml",
            r#"
            [package]
            name = "external"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused_external = "0.1.0"
            used_external = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
            "#,
        )
        .file(
            "external/src/lib.rs",
            r#"
            use used_external as _;
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 7 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] unused_bar v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] unused_external v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] unused_foo v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] used_bar v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] used_external v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] used_foo v0.1.0 (registry `dummy-registry`)
[CHECKING] used_bar v0.1.0
[CHECKING] unused_external v0.1.0
[CHECKING] used_external v0.1.0
[CHECKING] unused_bar v0.1.0
[CHECKING] used_foo v0.1.0
[CHECKING] unused_foo v0.1.0
[CHECKING] bar v0.1.0 ([ROOT]/foo/bar)
[CHECKING] external v0.1.0 ([ROOT]/foo/external)
[CHECKING] foo v0.1.0 ([ROOT]/foo/foo)
[WARNING] unused dependency `unused_bar`
 --> bar/Cargo.toml:9:13
  |
9 |             unused_bar = "0.1.0"
  |             ^^^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused_bar`
  |
  |
[WARNING] unused dependency `bar`
  --> foo/Cargo.toml:11:13
   |
11 |             bar.path = "../bar"
   |             ^^^
   |
   = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `bar`
   |
   |
[WARNING] unused dependency `external`
  --> foo/Cargo.toml:12:13
12 |             external.path = "../external"
   |             ^^^^^^^^
[HELP] consider removing the dependency on `external`
[WARNING] unused dependency `unused_foo`
 --> foo/Cargo.toml:9:13
9 |             unused_foo = "0.1.0"
  |             ^^^^^^^^^^
[HELP] consider removing the dependency on `unused_foo`
[WARNING] `bar` (manifest) generated 1 warning
[WARNING] `foo` (manifest) generated 3 warnings
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg external v0.1.0 (Normal): ignoring unused extern `unused_external`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    p.cargo("check -p foo")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[WARNING] unused dependency `bar`
  --> foo/Cargo.toml:11:13
   |
11 |             bar.path = "../bar"
   |             ^^^
   |
   = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `bar`
   |
   |
[WARNING] unused dependency `external`
  --> foo/Cargo.toml:12:13
12 |             external.path = "../external"
   |             ^^^^^^^^
[HELP] consider removing the dependency on `external`
[WARNING] unused dependency `unused_foo`
 --> foo/Cargo.toml:9:13
  |
9 |             unused_foo = "0.1.0"
  |             ^^^^^^^^^^
  |
[HELP] consider removing the dependency on `unused_foo`
[WARNING] `foo` (manifest) generated 3 warnings
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg external v0.1.0 (Normal): ignoring unused extern `unused_external`, untracked dependent
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg bar v0.1.0 (Normal): ignoring unused extern `unused_bar`, untracked dependent
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    p.cargo("check -p bar")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[WARNING] unused dependency `unused_bar`
 --> bar/Cargo.toml:9:13
  |
9 |             unused_bar = "0.1.0"
  |             ^^^^^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused_bar`
[WARNING] `bar` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn pinned_transitive_dep() {
    // The most basic case where there is an unused dependency
    Package::new("transitive", "0.1.0")
        .file("src/lib.rs", "pub fn fun() {}")
        .publish();
    Package::new("transitive", "0.1.1")
        .file("src/lib.rs", "pub fn fun() {}")
        .publish();
    Package::new("intermediate", "0.1.0")
        .dep("transitive", "0.1")
        .file("src/lib.rs", "pub fn fun() { transitive::fun(); }")
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            intermediate = "0.1.0"

            [target."cfg(false)".dependencies]
            transitive = "=0.1.1"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() { intermediate::fun(); }
            "#,
        )
        .build();

    // Inactive direct dependency: the pin on `transitive` is behind `cfg(false)`
    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] intermediate v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] transitive v0.1.1 (registry `dummy-registry`)
[CHECKING] transitive v0.1.1
[CHECKING] intermediate v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn activated_transitive_dep() {
    // The most basic case where there is an unused dependency
    Package::new("transitive", "0.1.1")
        .feature("a", &[])
        .file(
            "src/lib.rs",
            r#"
pub fn fun() -> &'static str {
    #[cfg(feature = "a")]
    {
        "a"
    }
    #[cfg(not(feature = "a"))]
    {
        "not a"
    }
}
"#,
        )
        .publish();
    Package::new("intermediate", "0.1.0")
        .dep("transitive", "0.1")
        .file(
            "src/lib.rs",
            "pub fn fun() -> &'static str { transitive::fun() }",
        )
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            intermediate = "0.1.0"
            transitive = { version = "0.1.1", features = ["a"] }

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() { assert_eq!(intermediate::fun(), "a"); }
            "#,
        )
        .build();

    // Transitive dependency: the direct declaration enables `transitive/a` for `intermediate`
    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] intermediate v0.1.0 (registry `dummy-registry`)
[DOWNLOADED] transitive v0.1.1 (registry `dummy-registry`)
[CHECKING] transitive v0.1.1
[CHECKING] intermediate v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[ELAPSED]s DEBUG lint_build_results: cargo::diagnostics::rules::unused_dependencies: pkg foo v0.1.0 (Normal): ignoring unused extern `transitive`, may be activating features
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn allow_rustflags() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .env("RUSTFLAGS", "-Aunused_crate_dependencies")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn allow_attribute() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            #![allow(unused_crate_dependencies)]
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn deny_in_manifest() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            unused_dependencies = "deny"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[ERROR] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `deny` in `[lints]`
[HELP] consider removing the dependency on `unused`
[ERROR] could not finalize `foo` (manifest) due to 1 previous error

"#]])
        .run();
}

#[cargo_test]
fn deny_rustflags() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .env("RUSTFLAGS", "-Dunused_crate_dependencies")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn deny_attribute() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            #![deny(unused_crate_dependencies)]
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn forbid_rustflags() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .env("RUSTFLAGS", "-Funused_crate_dependencies")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn forbid_attribute() {
    // The most basic case where there is an unused dependency
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            authors = []
            edition = "2018"

            [dependencies]
            unused = "0.1.0"

            [lints.cargo]
            default = { level = "allow", priority = -1 }
            unused_dependencies = "warn"
        "#,
        )
        .file(
            "src/main.rs",
            r#"
            #![forbid(unused_crate_dependencies)]
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:9:13
  |
9 |             unused = "0.1.0"
  |             ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn unused_dep_table_format() {
    Package::new("unused", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.1.0"
authors = []
edition = "2018"

[dependencies.unused]
version = "0.1.0"

[lints.cargo]
default = { level = "allow", priority = -1 }
unused_dependencies = "warn"
"#,
        )
        .file(
            "src/main.rs",
            r#"
            fn main() {}
            "#,
        )
        .build();

    p.cargo("check")
        .env("CARGO_LOG", CARGO_LOG)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNLOADING] crates ...
[DOWNLOADED] unused v0.1.0 (registry `dummy-registry`)
[CHECKING] unused v0.1.0
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[WARNING] unused dependency `unused`
 --> Cargo.toml:8:15
  |
8 | [dependencies.unused]
  |               ^^^^^^
  |
  = [NOTE] `cargo::unused_dependencies` is set to `warn` in `[lints]`
[HELP] consider removing the dependency on `unused`
[WARNING] `foo` (manifest) generated 1 warning
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}
