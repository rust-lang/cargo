//! Tests for profiles defined in config files.

use cargo_test_support::registry::Package;
use cargo_test_support::{ProjectBuilder, basic_lib_manifest, paths, project, rustc_host, str};
use cargo_util_schemas::manifest::TomlDebugInfo;

use crate::prelude::*;

// TODO: this should be remove once -Zprofile-rustflags is stabilized
#[cargo_test]
fn rustflags_works_with_zflag() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev]
                rustflags = ["-C", "link-dead-code=yes"]
            "#,
        )
        .build();

    p.cargo("check -v")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] config profile `dev` is not valid (defined in `[ROOT]/foo/.cargo/config.toml`)

Caused by:
  feature `profile-rustflags` is required
...
"#]])
        .run();

    p.cargo("check -v")
        .arg("-Zprofile-rustflags")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[CHECKING] foo v0.0.1 ([ROOT]/foo)
[RUNNING] `rustc --crate-name foo [..] -C link-dead-code=yes [..]`
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.change_file(
        ".cargo/config.toml",
        r#"
            [unstable]
            profile-rustflags = true

            [profile.dev]
            rustflags = ["-C", "link-dead-code=yes"]
        "#,
    );

    p.cargo("check -v")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[FRESH] foo v0.0.1 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn profile_config_validate_warnings() {
    let p = project()
        .file("Cargo.toml", &basic_lib_manifest("foo"))
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.test]
                opt-level = 3

                [profile.asdf]
                opt-level = 3

                [profile.dev]
                bad-key = true

                [profile.dev.build-override]
                bad-key-bo = true

                [profile.dev.package.bar]
                bad-key-bar = true
            "#,
        )
        .build();

    p.cargo("build").with_stderr_data(str![[r#"
[WARNING] unused config key `profile.dev.bad-key` in `[ROOT]/foo/.cargo/config.toml`
[WARNING] unused config key `profile.dev.build-override.bad-key-bo` in `[ROOT]/foo/.cargo/config.toml`
[WARNING] unused config key `profile.dev.package.bar.bad-key-bar` in `[ROOT]/foo/.cargo/config.toml`
[COMPILING] foo v0.5.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]].unordered()).run();
}

#[cargo_test]
fn profile_config_error_paths() {
    // Errors in config show where the error is located.
    let p = project()
        .file("Cargo.toml", &basic_lib_manifest("foo"))
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev]
                opt-level = 3
            "#,
        )
        .file(
            paths::home().join(".cargo/config.toml"),
            r#"
            [profile.dev]
            rpath = "foo"
            "#,
        )
        .build();

    p.cargo("build")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] error in [ROOT]/foo/.cargo/config.toml: could not load config key `profile.dev`

Caused by:
  error in [ROOT]/home/.cargo/config.toml: `profile.dev.rpath` expected true/false, but found a string

"#]])
        .run();
}

#[cargo_test]
fn profile_config_validate_errors() {
    let p = project()
        .file("Cargo.toml", &basic_lib_manifest("foo"))
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev.package.foo]
                panic = "abort"
            "#,
        )
        .build();

    p.cargo("build")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] config profile `dev` is not valid (defined in `[ROOT]/foo/.cargo/config.toml`)

Caused by:
  `panic` may not be specified in a `package` profile

"#]])
        .run();
}

#[cargo_test]
fn profile_config_syntax_errors() {
    let p = project()
        .file("Cargo.toml", &basic_lib_manifest("foo"))
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev]
                codegen-units = "foo"
            "#,
        )
        .build();

    p.cargo("build")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] error in [ROOT]/foo/.cargo/config.toml: could not load config key `profile.dev`

Caused by:
  error in [ROOT]/foo/.cargo/config.toml: `profile.dev.codegen-units` expected an integer, but found a string

"#]])
        .run();
}

#[cargo_test]
fn profile_config_override_spec_multiple() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.0.1"
            edition = "2015"

            [dependencies]
            bar = { path = "bar" }
            "#,
        )
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev.package.bar]
                opt-level = 3

                [profile.dev.package."bar:0.5.0"]
                opt-level = 3
            "#,
        )
        .file("src/lib.rs", "")
        .file("bar/Cargo.toml", &basic_lib_manifest("bar"))
        .file("bar/src/lib.rs", "")
        .build();

    // Unfortunately this doesn't tell you which file, hopefully it's not too
    // much of a problem.
    p.cargo("build -v")
        .with_status(101)
        .with_stderr_data(str![[r#"
[LOCKING] 1 package to highest compatible version
[ERROR] multiple package overrides in profile `dev` match package `bar v0.5.0 ([ROOT]/foo/bar)`
found package specs: bar, bar@0.5.0

"#]])
        .run();
}

#[cargo_test]
fn profile_config_all_options() {
    // Ensure all profile options are supported.
    let p = project()
        .file("src/main.rs", "fn main() {}")
        .file(
            ".cargo/config.toml",
            r#"
            [profile.release]
            opt-level = 1
            debug = true
            debug-assertions = true
            overflow-checks = false
            rpath = true
            lto = true
            codegen-units = 2
            panic = "abort"
            incremental = true
            "#,
        )
        .build();

    p.cargo("build --release -v")
        .env_remove("CARGO_INCREMENTAL")
        .with_stderr_data(str![[r#"
[COMPILING] foo v0.0.1 ([ROOT]/foo)
[RUNNING] `rustc --crate-name foo [..] -C opt-level=1 -C panic=abort -C lto[..]-C codegen-units=2 -C debuginfo=2 [..]-C debug-assertions=on -C overflow-checks=off [..]-C rpath --out-dir [ROOT]/foo/target/release/build/foo/[HASH]/out -C incremental=[ROOT]/foo/target/release/incremental[..]`
[FINISHED] `release` profile [optimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn profile_config_override_precedence() {
    // Config values take precedence over manifest values.
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"

                [dependencies]
                bar = {path = "bar"}

                [profile.dev]
                codegen-units = 2

                [profile.dev.package.bar]
                opt-level = 3

                [lints.cargo]
                default = "allow"
            "#,
        )
        .file("src/lib.rs", "")
        .file("bar/Cargo.toml", &basic_lib_manifest("bar"))
        .file("bar/src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev.package.bar]
                opt-level = 2
            "#,
        )
        .build();

    p.cargo("build -v")
        .with_stderr_data(str![[r#"
[LOCKING] 1 package to highest compatible version
[COMPILING] bar v0.5.0 ([ROOT]/foo/bar)
[RUNNING] `rustc --crate-name bar [..] -C opt-level=2[..]-C codegen-units=2 [..]`
[COMPILING] foo v0.0.1 ([ROOT]/foo)
[RUNNING] `rustc --crate-name foo [..]-C codegen-units=2 [..]`
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn profile_config_no_warn_unknown_override() {
    let p = project()
        .file("Cargo.toml", &basic_lib_manifest("foo"))
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev.package.bar]
                codegen-units = 4
            "#,
        )
        .build();

    p.cargo("build")
        .with_stderr_does_not_contain("[..]warning[..]")
        .run();
}

#[cargo_test]
fn profile_config_mixed_types() {
    let p = project()
        .file("Cargo.toml", &basic_lib_manifest("foo"))
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev]
                opt-level = 3
            "#,
        )
        .file(
            paths::home().join(".cargo/config.toml"),
            r#"
            [profile.dev]
            opt-level = 's'
            "#,
        )
        .build();

    p.cargo("build -v")
        .with_stderr_data(str![[r#"
[COMPILING] foo v0.5.0 ([ROOT]/foo)
[RUNNING] `rustc [..]-C opt-level=3 [..]`
[FINISHED] `dev` profile [optimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn named_config_profile() {
    // Exercises config named profiles.
    // foo -> middle -> bar -> dev
    // middle exists in Cargo.toml, the others in .cargo/config.toml
    use std::fs;

    use cargo::compiler::CompileKind;
    use cargo::workspace::profiles::{Profiles, UnitFor};
    use cargo::workspace::{PackageId, Workspace};

    use super::config::GlobalContextBuilder;
    paths::root().join(".cargo").mkdir_p();
    fs::write(
        paths::root().join(".cargo/config.toml"),
        r#"
            [profile.foo]
            inherits = "middle"
            codegen-units = 2
            [profile.foo.build-override]
            codegen-units = 6
            [profile.foo.package.dep]
            codegen-units = 7

            [profile.middle]
            inherits = "bar"
            codegen-units = 3

            [profile.bar]
            inherits = "dev"
            codegen-units = 4
            debug = 1
        "#,
    )
    .unwrap();
    fs::write(
        paths::root().join("Cargo.toml"),
        r#"
            [workspace]

            [profile.middle]
            inherits = "bar"
            codegen-units = 1
            opt-level = 1
            [profile.middle.package.dep]
            overflow-checks = false

            [profile.foo.build-override]
            codegen-units = 5
            debug-assertions = false
            [profile.foo.package.dep]
            codegen-units = 8
        "#,
    )
    .unwrap();
    let gctx = GlobalContextBuilder::new().build();
    let profile_name = "foo".into();
    let ws = Workspace::new(&paths::root().join("Cargo.toml"), &gctx).unwrap();
    let profiles = Profiles::new(&ws, profile_name).unwrap();

    let crates_io = cargo::workspace::SourceId::crates_io(&gctx).unwrap();
    let a_pkg = PackageId::try_new("a", "0.1.0", crates_io).unwrap();
    let dep_pkg = PackageId::try_new("dep", "0.1.0", crates_io).unwrap();

    // normal package
    let kind = CompileKind::Host;
    let p = profiles.get_profile(a_pkg, None, true, true, UnitFor::new_normal(kind), kind);
    assert_eq!(p.name, "foo");
    assert_eq!(p.codegen_units, Some(2)); // "foo" from config
    assert_eq!(p.opt_level, "1"); // "middle" from manifest
    assert_eq!(p.debuginfo.into_inner(), TomlDebugInfo::Limited); // "bar" from config
    assert_eq!(p.debug_assertions, true); // "dev" built-in (ignore build-override)
    assert_eq!(p.overflow_checks, true); // "dev" built-in (ignore package override)

    // build-override
    let bo = profiles.get_profile(
        a_pkg,
        None,
        true,
        true,
        UnitFor::new_host(false, kind),
        kind,
    );
    assert_eq!(bo.name, "foo");
    assert_eq!(bo.codegen_units, Some(6)); // "foo" build override from config
    assert_eq!(bo.opt_level, "0"); // default to zero
    assert_eq!(bo.debuginfo.into_inner(), TomlDebugInfo::Limited); // SAME as normal
    assert_eq!(bo.debug_assertions, false); // "foo" build override from manifest
    assert_eq!(bo.overflow_checks, true); // SAME as normal

    // package overrides
    let po = profiles.get_profile(dep_pkg, None, false, true, UnitFor::new_normal(kind), kind);
    assert_eq!(po.name, "foo");
    assert_eq!(po.codegen_units, Some(7)); // "foo" package override from config
    assert_eq!(po.opt_level, "1"); // SAME as normal
    assert_eq!(po.debuginfo.into_inner(), TomlDebugInfo::Limited); // SAME as normal
    assert_eq!(po.debug_assertions, true); // SAME as normal
    assert_eq!(po.overflow_checks, false); // "middle" package override from manifest
}

#[cargo_test]
fn named_env_profile() {
    // Environment variables used to define a named profile.
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("build -v --profile=other")
        .env("CARGO_PROFILE_OTHER_CODEGEN_UNITS", "1")
        .env("CARGO_PROFILE_OTHER_INHERITS", "dev")
        .with_stderr_data(str![[r#"
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[RUNNING] `rustc [..]-C codegen-units=1 [..]`
[FINISHED] `other` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn check_uses_build_profile() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("check")
        .env("CARGO_BUILD_PROFILE", "release")
        .with_stderr_data(str![[r#"
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `release` profile [optimized] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn check_ignores_install_profile() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("check")
        .env("CARGO_INSTALL_PROFILE", "release")
        .with_stderr_data(str![[r#"
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn test_uses_build_profile() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("test --no-run")
        .env("CARGO_BUILD_PROFILE", "release")
        .with_stderr_data(str![[r#"
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `release` profile [optimized] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/main.rs (target/release/build/foo/[HASH]/out/foo-[HASH][EXE])

"#]])
        .run();
}

#[cargo_test]
fn test_ignores_install_profile() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("test --no-run")
        .env("CARGO_INSTALL_PROFILE", "release")
        .with_stderr_data(str![[r#"
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `test` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/main.rs (target/debug/build/foo/[HASH]/out/foo-[HASH][EXE])

"#]])
        .run();
}

#[cargo_test]
fn install_uses_install_profile() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("install")
        .env("CARGO_INSTALL_PROFILE", "debug")
        .with_stderr_data(str![[r#"
[WARNING] using `cargo install` to install the binaries from the package in current working directory is deprecated, use `cargo install --path .` instead. [NOTE] use `cargo build` if you want to simply build the package.
[INSTALLING] foo v0.1.0 ([ROOT]/foo)
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `debug` profile [unoptimized + full debuginfo] target(s) in [ELAPSED]s
[INSTALLING] [ROOT]/home/.cargo/bin/foo[EXE]
[INSTALLED] package `foo v0.1.0 ([ROOT]/foo)` (executable `foo[EXE]`)
[WARNING] be sure to add `[ROOT]/home/.cargo/bin` to your PATH to be able to run the installed binaries

"#]])
        .run();
}

#[cargo_test]
fn install_ignores_build_profile() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"
            "#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("install")
        .env("CARGO_BUILD_PROFILE", "dev")
        .with_stderr_data(str![[r#"
[WARNING] using `cargo install` to install the binaries from the package in current working directory is deprecated, use `cargo install --path .` instead. [NOTE] use `cargo build` if you want to simply build the package.
[INSTALLING] foo v0.1.0 ([ROOT]/foo)
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `release` profile [optimized] target(s) in [ELAPSED]s
[INSTALLING] [ROOT]/home/.cargo/bin/foo[EXE]
[INSTALLED] package `foo v0.1.0 ([ROOT]/foo)` (executable `foo[EXE]`)
[WARNING] be sure to add `[ROOT]/home/.cargo/bin` to your PATH to be able to run the installed binaries

"#]])
        .run();
}

fn with_path_dep(p: ProjectBuilder, name: &str, lib_rs: &str) -> ProjectBuilder {
    p.file(&format!("{name}/Cargo.toml"), &basic_lib_manifest(name))
        .file(&format!("{name}/src/lib.rs"), lib_rs)
}

#[cargo_test]
fn rustflags_target_cfg_dependency() {
    let p = with_path_dep(
        project()
            .file(
                "Cargo.toml",
                r#"
                    cargo-features = ["profile-rustflags"]
                    [package]
                    name = "foo"
                    version = "0.1.0"
                    edition = "2021"
                    [lints.rust]
                    unexpected_cfgs = { level = "warn", check-cfg = ['cfg(unstable)'] }
                    [target.'cfg(unstable)'.dependencies]
                    bar = { path = "bar" }
                    [profile.dev-unstable]
                    inherits = "dev"
                    rustflags = ["--cfg=unstable"]
                "#,
            )
            .file(
                "src/lib.rs",
                "#[cfg(unstable)] pub fn f() -> u32 { bar::val() }",
            ),
        "bar",
        "pub fn val() -> u32 { 42 }",
    )
    .build();

    p.cargo("check")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[LOCKING] 1 package to highest compatible version
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --profile=dev-unstable")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[CHECKING] bar v0.5.0 ([ROOT]/foo/bar)
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev-unstable` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --release")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `release` profile [optimized] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn rustflags_config_dev_does_not_leak_to_release() {
    let p = with_path_dep(
        project()
            .file(
                "Cargo.toml",
                r#"
                    [package]
                    name = "foo"
                    version = "0.1.0"
                    edition = "2021"
                    [lints.rust]
                    unexpected_cfgs = { level = "warn", check-cfg = ['cfg(dev_only)'] }
                    [target.'cfg(dev_only)'.dependencies]
                    bar = { path = "bar" }
                "#,
            )
            .file(
                "src/lib.rs",
                "#[cfg(dev_only)] pub fn f() -> u32 { bar::val() }",
            )
            .file(
                ".cargo/config.toml",
                "[profile.dev]\nrustflags = [\"--cfg=dev_only\"]\n",
            ),
        "bar",
        "pub fn val() -> u32 { 42 }",
    )
    .build();

    p.cargo("check -Zprofile-rustflags")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[LOCKING] 1 package to highest compatible version
[CHECKING] bar v0.5.0 ([ROOT]/foo/bar)
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();

    p.cargo("check --release -Zprofile-rustflags")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(str![[r#"
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `release` profile [optimized] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn rustflags_build_override_isolation() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2021"
                [lints.rust]
                unexpected_cfgs = { level = "warn", check-cfg = ['cfg(target_flag)', 'cfg(host_flag)'] }
                [target.'cfg(target_flag)'.dependencies]
                target_dep = { path = "target_dep" }
                [target.'cfg(target_flag)'.build-dependencies]
                leaked_build_dep = { path = "leaked_build_dep" }
                [target.'cfg(host_flag)'.build-dependencies]
                host_dep = { path = "host_dep" }
            "#,
        )
        .file(
            "build.rs",
            r#"
                #[cfg(target_flag)] compile_error!("target_flag leaked to build.rs");
                #[cfg(not(host_flag))] compile_error!("host_flag missing in build.rs");
                fn main() { let _ = host_dep::val(); }
            "#,
        )
        .file(
            "src/lib.rs",
            r#"
                #[cfg(host_flag)] compile_error!("host_flag leaked to lib");
                #[cfg(not(target_flag))] compile_error!("target_flag missing in lib");
                pub fn f() -> u32 { target_dep::val() }
            "#,
        )
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev]
                rustflags = ["--cfg=target_flag"]
                [profile.dev.build-override]
                rustflags = ["--cfg=host_flag"]
            "#,
        );
    let p = with_path_dep(p, "target_dep", "pub fn val() -> u32 { 1 }");
    let p = with_path_dep(p, "host_dep", "pub fn val() -> u32 { 2 }");
    let p = with_path_dep(
        p,
        "leaked_build_dep",
        r#"compile_error!("must not build");"#,
    )
    .build();

    // Without `--target` and with `--target <host>`: host and target cfgs must stay isolated.
    p.cargo("check -Zprofile-rustflags")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(
            str![[r#"
[LOCKING] 3 packages to highest compatible versions
[COMPILING] host_dep v0.5.0 ([ROOT]/foo/host_dep)
[CHECKING] target_dep v0.5.0 ([ROOT]/foo/target_dep)
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();

    p.cargo("check -Zprofile-rustflags")
        .arg("--target")
        .arg(rustc_host())
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(
            str![[r#"
[COMPILING] host_dep v0.5.0 ([ROOT]/foo/host_dep)
[CHECKING] target_dep v0.5.0 ([ROOT]/foo/target_dep)
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn rustflags_optional_registry_dep_with_build_override() {
    Package::new("reg_dep", "1.0.0")
        .feature("feat", &[])
        .file(
            "src/lib.rs",
            "#[cfg(feature = \"feat\")] pub fn val() -> u32 { 7 }",
        )
        .publish();
    Package::new("host_reg_dep", "1.0.0")
        .file("src/lib.rs", "pub fn val() -> u32 { 9 }")
        .publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2021"
                [lints.rust]
                unexpected_cfgs = { level = "warn", check-cfg = ['cfg(target_flag)', 'cfg(host_flag)'] }
                [features]
                default = ["enable_reg"]
                enable_reg = ["dep:reg_dep", "reg_dep?/feat"]
                [target.'cfg(target_flag)'.dependencies]
                reg_dep = { version = "1.0", optional = true }
                [target.'cfg(host_flag)'.build-dependencies]
                host_reg_dep = "1.0"
            "#,
        )
        .file("build.rs", "fn main() { let _ = host_reg_dep::val(); }")
        .file("src/lib.rs", "pub fn f() -> u32 { reg_dep::val() }")
        .file(
            ".cargo/config.toml",
            r#"
                [profile.dev]
                rustflags = ["--cfg=target_flag"]
                [profile.dev.build-override]
                rustflags = ["--cfg=host_flag"]
            "#,
        )
        .build();

    // Exercises `download_accessible` and `FeatureResolver` without `--target`.
    p.cargo("check -Zprofile-rustflags")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(
            str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[DOWNLOADING] crates ...
[DOWNLOADED] host_reg_dep v1.0.0 (registry `dummy-registry`)
[DOWNLOADED] reg_dep v1.0.0 (registry `dummy-registry`)
[COMPILING] host_reg_dep v1.0.0
[CHECKING] reg_dep v1.0.0
[COMPILING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}

#[cargo_test]
fn rustflags_profile_vs_env_precedence() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2021"
                [lints.rust]
                unexpected_cfgs = { level = "warn", check-cfg = ['cfg(from_profile)', 'cfg(from_env)'] }
                [target.'cfg(all(from_profile, from_env))'.dependencies]
                both_dep = { path = "both_dep" }
                [target.'cfg(panic = "unwind")'.dependencies]
                unwind_dep = { path = "unwind_dep" }
                [target.'cfg(panic = "abort")'.dependencies]
                abort_dep = { path = "abort_dep" }
            "#,
        )
        .file("src/lib.rs", "pub fn f() -> u32 { both_dep::val() + unwind_dep::val() }")
        .file(
            ".cargo/config.toml",
            "[profile.dev]\nrustflags = [\"--cfg=from_profile\", \"-C\", \"panic=abort\"]\n",
        );
    let p = with_path_dep(p, "both_dep", "pub fn val() -> u32 { 1 }");
    let p = with_path_dep(p, "unwind_dep", "pub fn val() -> u32 { 2 }");
    let p = with_path_dep(p, "abort_dep", r#"compile_error!("must not build");"#).build();

    // `RUSTFLAGS` follows `profile.rustflags`, so `-C panic=unwind` overrides `-C panic=abort`.
    p.cargo("check -Zprofile-rustflags")
        .env("RUSTFLAGS", "--cfg=from_env -C panic=unwind")
        .masquerade_as_nightly_cargo(&["profile-rustflags"])
        .with_stderr_data(
            str![[r#"
[LOCKING] 3 packages to highest compatible versions
[CHECKING] both_dep v0.5.0 ([ROOT]/foo/both_dep)
[CHECKING] unwind_dep v0.5.0 ([ROOT]/foo/unwind_dep)
[CHECKING] foo v0.1.0 ([ROOT]/foo)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}
