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
        .with_stderr_data(str![[r#"
...
[ADDING] bar v1.2.4-0.acme.1 (registry `alternative`) (downstream release)
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.3 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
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
    // The exact pin rules out `1.2.4-0.acme.2`.
    let lock = p.read_lockfile();
    p.cargo("update -Zoverlay=convention --config")
        .arg("registries.dummy-registry.overlay='manual'")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions

"#]])
        .run();
    assert_eq!(lock, p.read_lockfile());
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

#[cargo_test]
fn recursive_overlay_only_update() {
    let p = consumer("");
    Package::new("foo", "1.2.3")
        .dep("bar", "1")
        .dep("baz", "1")
        .publish();
    Package::new("bar", "1.0.0").dep("leaf", "1").publish();
    Package::new("leaf", "1.0.0").publish();
    Package::new("baz", "1.0.0").publish();
    p.cargo("generate-lockfile").run();

    // Publish a downstream release and a newer upstream release of each dependency.
    for version in ["1.0.1-0.acme.1", "1.0.1"] {
        Package::new("bar", version).dep("leaf", "1").publish();
        Package::new("leaf", version).publish();
        Package::new("baz", version).publish();
    }

    // `--recursive` also covers `bar`'s dependency `leaf`, but not `baz`.
    p.cargo("update -p bar --recursive --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3
    ├── bar v1.0.1-0.acme.1
    │   └── leaf v1.0.1-0.acme.1
    └── baz v1.0.0

"#]])
        .run();
}

#[cargo_test]
fn overlay_only_updates() {
    let p = consumer("");
    Package::new("foo", "1.2.3")
        .dep("bar", "1")
        .dep("baz", "1")
        .publish();
    Package::new("bar", "1.0.0").publish();
    Package::new("baz", "1.0.0").publish();
    p.cargo("generate-lockfile").run();

    // `foo 1.2.5-0.acme.1` is a downstream release of `1.2.4`, not of the locked `1.2.3`,
    // and `baz 1.0.1-0.dev1.1` doesn't follow the convention.
    Package::new("foo", "1.2.4-0.acme.1")
        .dep("bar", "1")
        .dep("baz", "1")
        .publish();
    Package::new("bar", "1.0.1-0.acme.1").publish();
    Package::new("foo", "1.2.5-0.acme.1").publish();
    Package::new("foo", "1.2.4").publish();
    Package::new("bar", "1.0.1").publish();
    Package::new("baz", "1.0.1-0.dev1.1").publish();
    Package::new("baz", "1.0.1").publish();

    p.cargo("update -p bar --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.3
    ├── bar v1.0.1-0.acme.1
    └── baz v1.0.0

"#]])
        .run();

    // Then switch to automatic mode and update every package.
    p.change_file(
        ".cargo/config.toml",
        "[registries.dummy-registry]\noverlay = 'auto'",
    );
    Package::new("bar", "1.0.1-0.acme.2").publish();
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.acme.1
    ├── bar v1.0.1-0.acme.2
    └── baz v1.0.0

"#]])
        .run();
}

#[cargo_test]
fn overlay_can_add_and_upgrade_dependencies() {
    let p = consumer("");
    p.change_file("Cargo.toml", &(p.read_file("Cargo.toml") + "\nbar = '1'\n"));
    Package::new("foo", "1.2.3").dep("baz", "1").publish();
    Package::new("baz", "1.0.0").publish();
    Package::new("bar", "1.0.0").publish();
    p.cargo("generate-lockfile").run();
    let locked = p.read_lockfile();

    // The downstream release adds `new-dep`, needs `baz 1.1`, and depends on `bar 2`
    // alongside the root's `bar 1`.
    Package::new("foo", "1.2.4-0.acme.1")
        .dep("bar", "2")
        .dep("baz", "1.1")
        .dep("new-dep", "1")
        .publish();
    Package::new("bar", "1.1.0").publish();
    Package::new("bar", "2.0.0").publish();
    Package::new("baz", "1.1.0").publish();
    Package::new("new-dep", "1.0.0").publish();

    for command in ["update -p foo", "update"] {
        p.change_file("Cargo.lock", &locked);
        p.cargo(command)
            .args(&["--overlay-only", "-Zoverlay=convention"])
            .masquerade_as_nightly_cargo(&["overlay"])
            .run();
        p.cargo("tree --locked -Zoverlay=convention")
            .masquerade_as_nightly_cargo(&["overlay"])
            .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.0.0
└── foo v1.2.4-0.acme.1
    ├── bar v2.0.0
    ├── baz v1.1.0
    └── new-dep v1.0.0

"#]])
            .run();
    }
}

#[cargo_test]
fn overlay_only_updates_multiple_locked_versions() {
    let p = consumer("");
    // Both requirements match both locked versions. Each feature needs a different range.
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\nbar = { version = '>=1', features = ['legacy'] }\n"),
    );
    Package::new("foo", "1.2.3")
        .feature_dep("bar", ">=1", &["modern"])
        .publish();
    Package::new("bar", "1.0.0")
        .feature("legacy", &[])
        .publish();
    Package::new("bar", "2.0.0")
        .feature("modern", &[])
        .publish();
    p.cargo("generate-lockfile").run();

    // `2.0.2-0.acme.1` is a downstream release of `2.0.1`, not of the locked `2.0.0`.
    Package::new("bar", "1.0.1-0.acme.1")
        .feature("legacy", &[])
        .publish();
    Package::new("bar", "2.0.1-0.acme.1")
        .feature("modern", &[])
        .publish();
    Package::new("bar", "2.0.2-0.acme.1")
        .feature("modern", &[])
        .publish();
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.0.1-0.acme.1
└── foo v1.2.3
    └── bar v2.0.1-0.acme.1

"#]])
        .run();
}

#[cargo_test]
fn overlay_only_skips_an_overlay_requiring_a_shared_upgrade() {
    let p = consumer("");
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\nbar = '1'\nbaz = '1'\n"),
    );
    Package::new("foo", "1.2.3")
        .dep("bar", "1")
        .dep("baz", "1")
        .publish();
    Package::new("bar", "1.0.0").publish();
    Package::new("baz", "1.0.0").publish();
    p.cargo("generate-lockfile").run();
    let locked = p.read_lockfile();

    // The downstream release needs `bar 1.1` and `baz 1.1`, which the root's requirements
    // also allow.
    Package::new("foo", "1.2.4-0.acme.1")
        .dep("bar", "1.1")
        .dep("baz", "1.1")
        .publish();
    Package::new("bar", "1.1.0").publish();
    Package::new("baz", "1.1.0").publish();
    // In manual mode, Cargo suggests `--overlay-only` for the downstream release.
    p.cargo("update -p foo -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 2 unchanged dependencies behind latest
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.3 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    assert_eq!(p.read_lockfile(), locked);
    // The root still accepts `bar 1.0` and `baz 1.0`, so their queries exclude `1.1`.
    p.cargo("update -p foo@1.2.3 --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 2 unchanged dependencies behind latest
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) was skipped, possibly because it needs other packages upgraded
[HELP] to select skipped downstream releases, and upgrade their dependencies as needed, try:
        cargo update -p foo@1.2.3 --precise 1.2.4-0.acme.1 -Zoverlay=convention

"#]])
        .run();
    assert_eq!(p.read_lockfile(), locked);
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) was skipped, possibly because it needs other packages upgraded
[HELP] to select skipped downstream releases, and upgrade their dependencies as needed, try:
        cargo update -p foo@1.2.3 --precise 1.2.4-0.acme.1 -Zoverlay=convention

"#]])
        .run();
    assert_eq!(p.read_lockfile(), locked);
    // `--precise` upgrades `bar` and `baz` along with `foo`.
    p.cargo("update -p foo@1.2.3 --precise 1.2.4-0.acme.1 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] bar v1.0.0 -> v1.1.0
[UPDATING] baz v1.0.0 -> v1.1.0
[UPDATING] foo v1.2.3 -> v1.2.4-0.acme.1

"#]])
        .run();
}

#[cargo_test]
fn overlay_only_skips_only_the_blocked_downstream_release() {
    let p = consumer("");
    p.change_file("Cargo.toml", &(p.read_file("Cargo.toml") + "\nbar = '1'\n"));
    Package::new("foo", "1.2.3").dep("bar", "1").publish();
    Package::new("bar", "1.0.0").publish();
    p.cargo("generate-lockfile").run();

    Package::new("foo", "1.2.4-0.acme.1")
        .dep("bar", "1")
        .publish();
    // `acme.2` needs `bar 1.1`, which `--overlay-only` doesn't upgrade.
    Package::new("foo", "1.2.4-0.acme.2")
        .dep("bar", "1.1")
        .publish();
    Package::new("bar", "1.1.0").publish();
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] foo v1.2.3 -> v1.2.4-0.acme.1 (downstream release)
[NOTE] downstream release foo v1.2.4-0.acme.2 (for v1.2.3) was skipped, possibly because it needs other packages upgraded
[HELP] to select skipped downstream releases, and upgrade their dependencies as needed, try:
        cargo update -p foo@1.2.4-0.acme.1 --precise 1.2.4-0.acme.2 -Zoverlay=convention

"#]])
        .run();
    p.cargo("update -p foo@1.2.4-0.acme.1 --precise 1.2.4-0.acme.2 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.1.0
└── foo v1.2.4-0.acme.2
    └── bar v1.1.0

"#]])
        .run();
}

#[cargo_test]
fn overlay_only_skips_several_blocked_downstream_releases() {
    let p = consumer("");
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\nqux = '1'\nbar = '1'\nbaz = '1'\n"),
    );
    Package::new("foo", "1.2.3").dep("bar", "1").publish();
    Package::new("qux", "1.0.0").dep("baz", "1").publish();
    Package::new("bar", "1.0.0").publish();
    Package::new("baz", "1.0.0").publish();
    p.cargo("generate-lockfile").run();

    // Each downstream release needs a newer version of a dependency the root also uses.
    Package::new("foo", "1.2.4-0.acme.1")
        .dep("bar", "1.1")
        .publish();
    Package::new("qux", "1.0.1-0.acme.1")
        .dep("baz", "1.1")
        .publish();
    Package::new("bar", "1.1.0").publish();
    Package::new("baz", "1.1.0").publish();
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) was skipped, possibly because it needs other packages upgraded
[NOTE] downstream release qux v1.0.1-0.acme.1 (for v1.0.0) was skipped, possibly because it needs other packages upgraded
[HELP] to select skipped downstream releases, and upgrade their dependencies as needed, try:
        cargo update -p foo@1.2.3 --precise 1.2.4-0.acme.1 -Zoverlay=convention
        cargo update -p qux@1.0.0 --precise 1.0.1-0.acme.1 -Zoverlay=convention

"#]])
        .run();
    p.cargo("update -p foo@1.2.3 --precise 1.2.4-0.acme.1 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("update -p qux@1.0.0 --precise 1.0.1-0.acme.1 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.1.0
├── baz v1.1.0
├── foo v1.2.4-0.acme.1
│   └── bar v1.1.0
└── qux v1.0.1-0.acme.1
    └── baz v1.1.0

"#]])
        .run();
}

#[cargo_test]
fn overlay_only_requires_opt_in_and_a_lockfile() {
    let p = consumer("");
    // On the stable channel.
    p.cargo("update --overlay-only")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] the `--overlay-only` flag is unstable, and only available on the nightly channel of Cargo, but this is the `stable` channel
See https://doc.rust-lang.org/book/appendix-07-nightly-rust.html for more information about Rust release channels.
See https://github.com/rust-lang/cargo/issues/17994 for more information about the `--overlay-only` flag.

"#]])
        .run();
    // On nightly, without `-Zoverlay=convention`.
    p.cargo("update --overlay-only")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] the `--overlay-only` flag is unstable, pass `-Z overlay=convention` to enable it
See https://github.com/rust-lang/cargo/issues/17994 for more information about the `--overlay-only` flag.

"#]])
        .run();
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] a Cargo.lock must exist for `--overlay-only`

"#]])
        .run();
}

#[cargo_test]
fn report_available_overlay_in_manual_mode() {
    let p = consumer("");
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1").publish();
    Package::new("foo", "1.2.4-0.acme.2").publish();
    // Releases Cargo shouldn't suggest: a yanked downstream release, an ordinary
    // pre-release, and a downstream release of `1.2.4`.
    Package::new("foo", "1.2.4-0.acme.3").yanked(true).publish();
    Package::new("foo", "1.2.4-rc.1").publish();
    Package::new("foo", "1.2.5-0.acme.1").publish();

    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[NOTE] downstream release foo v1.2.4-0.acme.2 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.3 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    let lock = p.read_lockfile();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[DOWNLOADING] crates ...
[DOWNLOADED] foo v1.2.3 (registry `dummy-registry`)

"#]])
        .run();
    p.cargo("tree --frozen -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data("")
        .run();
    p.cargo("update -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] downstream release foo v1.2.4-0.acme.2 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.3 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    assert_eq!(lock, p.read_lockfile());
    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions

"#]])
        .run();
}

#[cargo_test]
fn report_newer_overlay_on_manual_update() {
    let p = consumer("[registries.dummy-registry]\noverlay = 'manual'");
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1").publish();
    Package::new("foo", "1.2.4-0.acme.2").publish();
    p.cargo("generate-lockfile").run();
    p.cargo("update foo --precise 1.2.4-0.acme.1 -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] foo v1.2.3 -> v1.2.4-0.acme.1

"#]])
        .run();
    let lock = p.read_lockfile();
    p.cargo("update foo -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] downstream release foo v1.2.4-0.acme.2 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.4-0.acme.1 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    assert_eq!(lock, p.read_lockfile());
    p.cargo("update -p foo@1.2.4-0.acme.1 --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] foo v1.2.4-0.acme.1 -> v1.2.4-0.acme.2 (downstream release)

"#]])
        .run();
    p.cargo("update -p foo@1.2.4-0.acme.2 --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions

"#]])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.acme.2

"#]])
        .run();
}

#[cargo_test]
fn suggestion_respects_transitive_overlay_range() {
    let p = consumer("[registries.dummy-registry]\noverlay = 'manual'");
    p.change_file("Cargo.toml", &(p.read_file("Cargo.toml") + "\nbar = '1'\n"));
    // `bar` allows only `1.2.4-0.acme.1` through `1.2.4-0.acme.2` of `foo`.
    Package::new("bar", "1.0.0")
        .dep("foo", ">=1.2.4-0.acme.1, <=1.2.4-0.acme.2")
        .publish();
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1").publish();
    // Lock `1.2.4-0.acme.1`, using automatic mode for this command only.
    p.cargo("generate-lockfile -Zoverlay=convention --config")
        .arg("registries.dummy-registry.overlay='auto'")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    // `bar` allows only the first of these.
    Package::new("foo", "1.2.4-0.acme.2").publish();
    Package::new("foo", "1.2.4-0.acme.3").publish();
    for cmd in ["update -p foo", "update -p bar"] {
        p.cargo(cmd)
            .arg("-Zoverlay=convention")
            .masquerade_as_nightly_cargo(&["overlay"])
            .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] downstream release foo v1.2.4-0.acme.2 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.4-0.acme.1 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
            .run();
    }
    p.cargo("update -p foo@1.2.4-0.acme.1 --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.0.0
│   └── foo v1.2.4-0.acme.2
└── foo v1.2.4-0.acme.2

"#]])
        .run();
}

#[cargo_test]
fn report_downstream_release_when_syncing_a_changed_manifest() {
    let p = consumer("");
    Package::new("foo", "1.2.3").publish();
    p.cargo("generate-lockfile").run();

    Package::new("bar", "1.0.0").publish();
    Package::new("bar", "1.0.1-0.acme.1").publish();
    p.change_file("Cargo.toml", &(p.read_file("Cargo.toml") + "bar = '1'\n"));
    p.cargo("tree -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
...
[ADDING] bar v1.0.0
[NOTE] downstream release bar v1.0.1-0.acme.1 (for v1.0.0) is available
[HELP] run `cargo update -p bar@1.0.0 --overlay-only -Zoverlay=convention` to adopt downstream releases
...
"#]])
        .run();
}

#[cargo_test]
fn one_update_hint_for_multiple_downstream_releases() {
    let p = consumer("");
    p.change_file("Cargo.toml", &(p.read_file("Cargo.toml") + "bar = '1'\n"));
    for name in ["foo", "bar"] {
        Package::new(name, "1.2.3").publish();
        Package::new(name, "1.2.4-0.acme.1").publish();
    }
    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[NOTE] downstream release bar v1.2.4-0.acme.1 (for v1.2.3) is available
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) is available
[HELP] run `cargo update --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    p.cargo("update --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.2.4-0.acme.1
└── foo v1.2.4-0.acme.1

"#]])
        .run();
}

#[cargo_test]
fn report_automatic_downstream_release_on_fresh_resolution() {
    let p = auto_consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1").publish();
    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[ADDING] foo v1.2.4-0.acme.1 (downstream release)

"#]])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
└── foo v1.2.4-0.acme.1

"#]])
        .with_stderr_data(str![[r#"
[DOWNLOADING] crates ...
[DOWNLOADED] foo v1.2.4-0.acme.1 (registry `dummy-registry`)

"#]])
        .run();
}

#[cargo_test]
fn update_hint_targets_the_version_with_a_downstream_release() {
    let p = consumer("");
    // Depend on both `foo 1` and `foo 2`. Only `1.2.3` has a downstream release.
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "foo2 = { package = 'foo', version = '2' }\n"),
    );
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "2.0.0").publish();
    Package::new("foo", "1.2.4-0.acme.1").publish();

    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
...
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) is available
[HELP] run `cargo update -p foo@1.2.3 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    p.cargo("update -p foo@1.2.3 --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── foo v1.2.4-0.acme.1
└── foo v2.0.0

"#]])
        .run();
}

#[cargo_test]
fn update_hint_disambiguates_identical_versions_from_different_registries() {
    cargo_test_support::registry::init();
    let _alternative = cargo_test_support::registry::RegistryBuilder::new()
        .alternative()
        .build();
    // Both registries publish `foo 1.2.3`, but only crates.io has a downstream release.
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.3").alternative(true).publish();
    Package::new("foo", "1.2.4-0.acme.1").publish();
    let p = consumer("");
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml")
            + "foo2 = { package = 'foo', version = '1', registry = 'alternative' }\n"),
    );

    p.cargo("generate-lockfile -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stderr_data(str![[r#"
...
[NOTE] downstream release foo v1.2.4-0.acme.1 (for v1.2.3) is available
[HELP] run `cargo update -p registry+https://github.com/rust-lang/crates.io-index#foo@1.2.3 --overlay-only -Zoverlay=convention` to adopt downstream releases

"#]])
        .run();
    p.cargo("update -p registry+https://github.com/rust-lang/crates.io-index#foo@1.2.3 --overlay-only -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .run();
    p.cargo("tree --locked -Zoverlay=convention")
        .masquerade_as_nightly_cargo(&["overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── foo v1.2.3 (registry `alternative`)
└── foo v1.2.4-0.acme.1

"#]])
        .run();
}
