use cargo_test_support::project;
use cargo_test_support::str;

use crate::prelude::*;

#[cargo_test(nightly, reason = "-Zhint-mostly-unused is unstable")]
fn named_profile_blanket() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.0.1"
edition = "2015"

[profile.dev]
hint-mostly-unused = true
"#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("check -v")
        .arg("-Zprofile-hint-mostly-unused")
        .masquerade_as_nightly_cargo(&["profile-hint-mostly-unused"])
        .with_stderr_data(str![[r#"
[WARNING] `hint-mostly-unused` is being blanket applied to all dependencies
 --> Cargo.toml:7:10
  |
7 | [profile.dev]
  |          ^^^
8 | hint-mostly-unused = true
  | -------------------------
  |
  = [NOTE] `cargo::blanket_hint_mostly_unused` is set to `warn` by default
[HELP] scope `hint-mostly-unused` to specific packages with a lot of unused object code
  |
7 | [profile.dev.package.<pkg_name>]
  |             +++++++++++++++++++
[WARNING] workspace (manifest) generated 1 warning
[CHECKING] foo v0.0.1 ([ROOT]/foo)
[RUNNING] `rustc --crate-name foo [..]`
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test(nightly, reason = "-Zhint-mostly-unused is unstable")]
fn profile_package_wildcard() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.0.1"
edition = "2015"

[profile.dev.package."*"]
hint-mostly-unused = true
"#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("check -v")
        .arg("-Zprofile-hint-mostly-unused")
        .masquerade_as_nightly_cargo(&["profile-hint-mostly-unused"])
        .with_stderr_data(str![[r#"
[WARNING] `hint-mostly-unused` is being blanket applied to all dependencies
 --> Cargo.toml:7:22
  |
7 | [profile.dev.package."*"]
  |                      ^^^
8 | hint-mostly-unused = true
  | -------------------------
  |
  = [HELP] scope `hint-mostly-unused` to specific packages with a lot of unused object code
  = [NOTE] `cargo::blanket_hint_mostly_unused` is set to `warn` by default
[WARNING] workspace (manifest) generated 1 warning
[CHECKING] foo v0.0.1 ([ROOT]/foo)
[RUNNING] `rustc --crate-name foo [..]`
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test(nightly, reason = "-Zhint-mostly-unused is unstable")]
fn profile_build_override() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.0.1"
edition = "2015"

[profile.dev.build-override]
hint-mostly-unused = true
"#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("check -v")
        .arg("-Zprofile-hint-mostly-unused")
        .masquerade_as_nightly_cargo(&["profile-hint-mostly-unused"])
        .with_stderr_data(str![[r#"
[WARNING] `hint-mostly-unused` is being blanket applied to all dependencies
 --> Cargo.toml:7:14
  |
7 | [profile.dev.build-override]
  |              ^^^^^^^^^^^^^^
8 | hint-mostly-unused = true
  | -------------------------
  |
  = [HELP] scope `hint-mostly-unused` to specific packages with a lot of unused object code
  = [NOTE] `cargo::blanket_hint_mostly_unused` is set to `warn` by default
[WARNING] workspace (manifest) generated 1 warning
[CHECKING] foo v0.0.1 ([ROOT]/foo)
[RUNNING] `rustc --crate-name foo [..]`
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test(nightly, reason = "-Zhint-mostly-unused is unstable")]
fn workspace_profile_package_wildcard() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[workspace]
members = ["foo"]

[profile.dev.package."*"]
hint-mostly-unused = true
"#,
        )
        .file(
            "foo/Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.0.1"
edition = "2015"
authors = []
"#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check -v")
        .arg("-Zprofile-hint-mostly-unused")
        .masquerade_as_nightly_cargo(&["profile-hint-mostly-unused"])
        .with_stderr_data(str![[r#"
[WARNING] `hint-mostly-unused` is being blanket applied to all dependencies
 --> Cargo.toml:5:22
  |
5 | [profile.dev.package."*"]
  |                      ^^^
6 | hint-mostly-unused = true
  | -------------------------
  |
  = [HELP] scope `hint-mostly-unused` to specific packages with a lot of unused object code
  = [NOTE] `cargo::blanket_hint_mostly_unused` is set to `warn` by default
[WARNING] workspace (manifest) generated 1 warning
[CHECKING] foo v0.0.1 ([ROOT]/foo/foo)
[RUNNING] `rustc --crate-name foo [..]`
[FINISHED] `dev` profile [unoptimized + partial debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test(nightly, reason = "-Zhint-mostly-unused is unstable")]
fn deny() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.0.1"
edition = "2015"

[profile.dev]
hint-mostly-unused = true

[lints.cargo]
default = { level = "allow", priority = -1 }
blanket_hint_mostly_unused = "deny"
"#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();
    p.cargo("check -v")
        .arg("-Zprofile-hint-mostly-unused")
        .masquerade_as_nightly_cargo(&["profile-hint-mostly-unused"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] `hint-mostly-unused` is being blanket applied to all dependencies
 --> Cargo.toml:7:10
  |
7 | [profile.dev]
  |          ^^^
8 | hint-mostly-unused = true
  | -------------------------
  |
  = [NOTE] `cargo::blanket_hint_mostly_unused` is set to `deny` in `[lints]`
[HELP] scope `hint-mostly-unused` to specific packages with a lot of unused object code
  |
7 | [profile.dev.package.<pkg_name>]
  |             +++++++++++++++++++
[ERROR] could not parse workspace (manifest) due to 1 previous error

"#]])
        .run();
}

#[cargo_test]
fn disabled_without_profile_hint_mostly_unused() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
[package]
name = "foo"
version = "0.0.1"
edition = "2015"

[profile.dev]
hint-mostly-unused = true

[lints.cargo]
default = { level = "allow", priority = -1 }
blanket_hint_mostly_unused = "warn"
"#,
        )
        .file("src/main.rs", "fn main() {}")
        .build();

    p.cargo("fetch")
        .with_stderr_data(str![[r#"
[WARNING] ignoring `hint-mostly-unused` profile option
 --> Cargo.toml:8:1
  |
7 | [profile.dev]
  |          ---
8 | hint-mostly-unused = true
  | ^^^^^^^^^^^^^^^^^^^^^^^^^
  |
  = [HELP] pass `-Zprofile-hint-mostly-unused` to enable it
[WARNING] workspace (manifest) generated 1 warning

"#]])
        .run();
}
