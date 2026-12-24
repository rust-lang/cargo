//! Downstream releases selected by a shared prerelease prefix.

use cargo_test_support::registry::Package;
use cargo_test_support::{Project, basic_manifest, project, str};

use crate::prelude::*;

fn consumer(config: &str) -> Project {
    project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "consumer"
            edition = "2021"

            [dependencies]
            foo = "1.2.3"
            "#,
        )
        .file("src/lib.rs", "")
        .file(".cargo/config.toml", config)
        .build()
}

#[cargo_test]
fn precise_prerelease_and_rollback() {
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-beta.1").publish();
    let p = consumer("[registries.dummy-registry]\noverlay = 'manual'");

    p.cargo("tree -Zprerelease")
        .masquerade_as_nightly_cargo(&["prerelease"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3

"#]])
        .run();
    p.cargo("update foo --precise 1.2.4-beta.1 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] foo v1.2.3 -> v1.2.4-beta.1

"#]])
        .run();
    // A lockfile written with `-Zoverlay=convention` builds with `-Zprerelease`.
    p.cargo("tree --locked -Zprerelease")
        .masquerade_as_nightly_cargo(&["prerelease"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-beta.1

"#]])
        .run();
    p.cargo("update foo --precise 1.2.3 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[DOWNGRADING] foo v1.2.4-beta.1 -> v1.2.3

"#]])
        .run();
}

#[cargo_test]
fn overlay_requires_a_known_value() {
    let p = consumer("");
    p.cargo("tree -Zoverlay")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] unstable 'overlay' only takes [..] as valid inputs

"#]])
        .run();
    p.cargo("tree -Zoverlay=other")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] unstable 'overlay' only takes [..] as valid inputs

"#]])
        .run();
}

#[cargo_test]
fn update_does_not_retain_unrelated_prereleases() {
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-beta.1").publish();
    Package::new("foo", "1.2.4-0.debian.1").publish();
    Package::new("foo", "1.3.0-0.acme.1").publish();
    let p = consumer("");
    // A plain `cargo update` drops each pinned pre-release, because none is a locked
    // downstream release.
    for (flag, version) in [
        // An ordinary pre-release.
        ("overlay=convention", "1.2.4-beta.1"),
        // A patch number of 0 doesn't follow the convention.
        ("overlay=convention", "1.3.0-0.acme.1"),
        ("prerelease", "1.2.4-beta.1"),
        // `-Zprerelease` alone treats this as an ordinary pre-release.
        ("prerelease", "1.2.4-0.debian.1"),
    ] {
        p.cargo("update foo --precise")
            .arg(version)
            .arg(format!("-Z{flag}"))
            .masquerade_as_nightly_cargo(&[flag])
            .run();
        p.assert_file(
            "Cargo.lock",
            format!("...\nname = \"foo\"\nversion = \"{version}\"\n...\n"),
        );
        p.cargo("update")
            .arg(format!("-Z{flag}"))
            .masquerade_as_nightly_cargo(&[flag])
            .run();
        p.assert_file(
            "Cargo.lock",
            str![[r#"
...
name = "foo"
version = "1.2.3"
...
"#]],
        );
    }
}

#[cargo_test]
fn directory_with_only_a_prerelease() {
    let p = consumer(
        r#"
        [source.crates-io]
        replace-with = "debian"

        [source.debian]
        directory = "vendor"
        overlay = "auto"
        "#,
    );
    // Like a distribution that patches `foo 1.2.3` and vendors only its patched
    // release, so Cargo can't fall back to upstream `1.2.3`.
    p.change_file(
        "vendor/foo/Cargo.toml",
        &basic_manifest("foo", "1.2.4-0.debian.1"),
    );
    p.change_file("vendor/foo/src/lib.rs", "");
    p.change_file("vendor/foo/.cargo-checksum.json", r#"{"files":{}}"#);

    p.cargo("tree --offline -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.debian.1

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.debian.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );

    // Without `-Zoverlay=convention`, the locked version is just a pre-release of
    // `1.2.4`, which the requirement doesn't match.
    p.cargo("tree --offline")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] failed to select a version for the requirement `foo = "^1.2.3"`
candidate versions found which didn't match: 1.2.4-0.debian.1
location searched: directory source `[ROOT]/foo/vendor` (which is replacing registry `crates-io`)
required by package `consumer v0.0.0 ([ROOT]/foo)`
[HELP] if you are looking for the prerelease package it needs to be specified explicitly
    foo = { version = "1.2.4-0.debian.1" }
[NOTE] perhaps a crate was updated and forgotten to be re-vendored?
[NOTE] offline mode (via `--offline`) can sometimes cause surprising resolution failures
[HELP] if this error is too confusing you may wish to retry without `--offline`

"#]])
        .run();
    // In manual mode, an update keeps the locked downstream release.
    p.change_file(
        ".cargo/config.toml",
        r#"
        [source.crates-io]
        replace-with = "debian"

        [source.debian]
        directory = "vendor"
        "#,
    );
    p.cargo("update --offline -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --frozen -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.debian.1

"#]])
        .run();
}

#[cargo_test]
fn local_registry_selects_composed_revision() {
    // Numeric identifiers sort numerically, so `debian.10` is newer than `debian.2`, and
    // `debian.10.ubuntu.1` is newer than both.
    for version in [
        "1.2.3",
        "1.2.4-0.debian.2",
        "1.2.4-0.debian.10",
        "1.2.4-0.debian.10.ubuntu.1",
        "1.2.5-rc.1",
    ] {
        Package::new("foo", version).local(true).publish();
    }

    let p = consumer(
        r#"
        [source.crates-io]
        replace-with = "debian"

        [source.debian]
        local-registry = "../registry"
        overlay = "auto"
        "#,
    );
    p.cargo("tree --offline -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.debian.10.ubuntu.1

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.debian.10.ubuntu.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

fn auto_consumer() -> Project {
    consumer("[registries.dummy-registry]\noverlay = 'auto'")
}

#[cargo_test]
fn retain_locked_base_until_update() {
    Package::new("foo", "1.2.3").publish();
    let p = auto_consumer();
    // Lock upstream `1.2.3` before any downstream release is published.
    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    Package::new("foo", "1.2.4-0.debian").publish();
    Package::new("foo", "1.2.5-rc.1").publish();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3

"#]])
        .run();
    // An update adopts the downstream release, but not the unrelated `1.2.5-rc.1`.
    p.cargo("update -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.debian

"#]])
        .run();
    // Switching to manual mode keeps the locked downstream release.
    p.change_file(
        ".cargo/config.toml",
        "[registries.dummy-registry]\noverlay = 'manual'",
    );
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.debian

"#]])
        .run();
}

#[cargo_test]
fn manual_overlay_update() {
    for version in ["1.2.3", "1.2.4-0.debian.1", "1.2.4-0.debian.2"] {
        Package::new("foo", version).publish();
    }
    let p = consumer("[registries.dummy-registry]\noverlay = 'manual'");
    // `bar` also depends on `foo`, so updating `bar` unlocks `foo` too.
    p.change_file("Cargo.toml", &(p.read_file("Cargo.toml") + "bar = '1'\n"));
    Package::new("bar", "1.0.0").dep("foo", "1.2.3").publish();
    // Each kind of update keeps the locked downstream release.
    for cmd in [
        "update -Zoverlay=convention",
        "update foo -Zoverlay=convention",
        "update bar -Zoverlay=convention",
        "update bar --precise 1.0.0 -Zoverlay=convention",
    ] {
        p.cargo("update foo --precise 1.2.4-0.debian.1 -Zoverlay=convention")
            .masquerade_as_nightly_cargo(&["overlay"])
            .run();
        p.cargo(cmd).masquerade_as_nightly_cargo(&["overlay"]).run();
        p.assert_file(
            "Cargo.lock",
            str![[r#"
...
name = "foo"
version = "1.2.4-0.debian.1"
...
"#]],
        );
        p.cargo("update foo --precise 1.2.3 -Zoverlay=convention")
            .masquerade_as_nightly_cargo(&["overlay"])
            .run();
        p.assert_file(
            "Cargo.lock",
            str![[r#"
...
name = "foo"
version = "1.2.3"
...
"#]],
        );
    }

    p.cargo("update foo --precise 1.2.4-0.debian.1 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    // An ordinary update still moves to a newer upstream release.
    Package::new("foo", "1.2.4").publish();
    p.cargo("update -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] foo v1.2.4-0.debian.1 -> v1.2.4

"#]])
        .run();
}

#[cargo_test]
fn source_opt_in_and_requirement_bounds() {
    Package::new("foo", "1.2.3")
        .dep("exact", "=1.2.3")
        .dep("zero", "0.0.3")
        .dep("inclusive", ">=1.2.3, <=1.2.3")
        .dep("exclusive", ">=1.2.3, <1.2.4")
        .publish();
    for name in ["exact", "inclusive", "exclusive"] {
        Package::new(name, "1.2.3").publish();
        Package::new(name, "1.2.4-0.debian.1").publish();
    }
    Package::new("zero", "0.0.3").publish();
    Package::new("zero", "0.0.4-0.debian.1").publish();
    let p = auto_consumer();
    // Without `-Zoverlay=convention`, `overlay = "auto"` has no effect.
    p.cargo("tree")
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3
    ├── exact v1.2.3
    ├── exclusive v1.2.3
    ├── inclusive v1.2.3
    └── zero v0.0.3

"#]])
        .run();
    // Each requirement accepts a downstream release when it accepts that release's
    // upstream version.
    p.cargo("update -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3
    ├── exact v1.2.4-0.debian.1
    ├── exclusive v1.2.4-0.debian.1
    ├── inclusive v1.2.4-0.debian.1
    └── zero v0.0.4-0.debian.1

"#]])
        .run();
}

#[cargo_test]
fn opt_in_is_local_to_one_registry() {
    cargo_test_support::registry::init();
    let _alternative = cargo_test_support::registry::RegistryBuilder::new()
        .alternative()
        .build();
    for version in ["1.2.3", "1.2.4-0.acme.1"] {
        Package::new("foo", version).publish();
        Package::new("bar", version).alternative(true).publish();
    }
    // Only the alternative registry, which supplies `bar`, sets `overlay = "auto"`.
    let p = consumer("[registries.alternative]\noverlay = 'auto'");
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\nbar = { version = '1', registry = 'alternative' }\n"),
    );
    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "bar"
version = "1.2.4-0.acme.1"
...
name = "foo"
version = "1.2.3"
...
"#]],
    );
}

#[cargo_test]
fn automatic_selection_requires_an_overlay_label() {
    // Apart from `1.2.3`, none of these follow the convention: digits only after `-0.`,
    // letters mixed with digits or `-`, or a patch number of 0.
    for version in [
        "1.2.3",
        "1.2.4-0.16.0",
        "1.2.4-0.dev3",
        "1.2.4-0.dev-build.1",
        "1.3.0-0.acme.1",
    ] {
        Package::new("foo", version).publish();
    }
    let p = auto_consumer();
    p.cargo("tree -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3

"#]])
        .run();
}

#[cargo_test]
fn exact_pin_and_precise_rollback() {
    let p = auto_consumer();
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml").replace("1.2.3", "=1.2.3"),
    );
    let original = Package::new("foo", "1.2.3").publish();
    let overlay = Package::new("foo", "1.2.4-0.acme.1").publish();
    // `=1.2.3` selects the downstream release of `1.2.3`.
    p.cargo("check -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        format!(
            r#"...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{overlay}"
"#
        ),
    );
    p.cargo("update -p foo --precise 1.2.3 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[DOWNGRADING] foo v1.2.4-0.acme.1 -> v1.2.3

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        format!(
            r#"...
name = "foo"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{original}"
"#
        ),
    );
    p.cargo("check --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
}

#[cargo_test]
fn strict_lower_bound() {
    let p = auto_consumer();
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml").replace("1.2.3", ">1.2.3"),
    );
    Package::new("foo", "1.2.4-0.acme.1").publish();
    // `>1.2.3` excludes downstream releases of `1.2.3`.
    p.cargo("check -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
...
[ERROR] failed to select a version for the requirement `foo = ">1.2.3"`
...
"#]])
        .run();
}

#[cargo_test]
fn mixed_bounds() {
    let p = auto_consumer();
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml")
            .replace("\"1.2.3\"", "\">=1.2.4-0.acme.1, <=1.2.4\""),
    );
    Package::new("foo", "1.2.4").publish();
    Package::new("foo", "1.2.5-0.acme.1").publish();
    // `<=1.2.4` applies to the upstream version of `1.2.5-0.acme.1`, which is `1.2.4`.
    p.cargo("tree -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.5-0.acme.1

"#]])
        .run();
}

#[cargo_test]
fn explicit_revision() {
    let p = auto_consumer();
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml")
            .replace("1.2.3", "=1.2.4-0.acme.1"),
    );
    Package::new("foo", "1.2.3").publish();
    let first = Package::new("foo", "1.2.4-0.acme.1").publish();
    Package::new("foo", "1.2.4-0.acme.2").publish();
    p.cargo("check -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        format!(
            r#"...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{first}"
"#
        ),
    );
}

#[cargo_test]
fn exact_pin_with_path_patch() {
    let p = consumer("");
    let manifest = p.read_file("Cargo.toml").replace("1.2.3", "=1.2.3");
    p.change_file(
        "Cargo.toml",
        &(manifest + "\n[patch.crates-io]\nfoo = { path = 'fork' }\n"),
    );
    p.change_file("fork/Cargo.toml", &basic_manifest("foo", "1.2.4-0.acme.1"));
    p.change_file("fork/src/lib.rs", "");
    Package::new("foo", "1.2.3").publish();
    // The patch applies even though `=1.2.3` names the upstream version.
    p.cargo("tree -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.acme.1 ([ROOT]/foo/fork)

"#]])
        .run();
    p.cargo("check --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
}

#[cargo_test]
fn exact_pin_with_only_a_vendored_downstream_release() {
    let p = consumer(
        r#"
        [source.crates-io]
        replace-with = "debian"

        [source.debian]
        directory = "vendor"
        overlay = "auto"
        "#,
    );
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml").replace("1.2.3", "=1.2.3"),
    );
    p.change_file(
        "vendor/foo/Cargo.toml",
        &basic_manifest("foo", "1.2.4-0.debian.1"),
    );
    p.change_file("vendor/foo/src/lib.rs", "");
    p.change_file("vendor/foo/.cargo-checksum.json", r#"{"files":{}}"#);

    p.cargo("tree --offline -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.debian.1

"#]])
        .run();
}
