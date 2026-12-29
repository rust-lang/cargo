//! Tests for `-Zregistry-overlay`, which selects overlay versions from a separate registry.

use cargo_test_support::registry::{self, Package, RegistryBuilder, TestRegistry};
use cargo_test_support::{Project, basic_manifest, project, str};

use crate::prelude::*;

fn consumer() -> Project {
    consumer_with(r#"foo = "1.2.3""#, &registry::alt_init())
}

/// A package that depends on `deps`, with crates.io's `overlay-with` naming `acme`.
fn consumer_with(deps: &str, acme: &TestRegistry) -> Project {
    project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                [package]
                name = "consumer"
                edition = "2021"

                [dependencies]
                {deps}
                "#
            ),
        )
        .file("src/lib.rs", "")
        .file(
            ".cargo/config.toml",
            &format!(
                r#"
                [source.crates-io]
                overlay-with = "acme"

                [source.acme]
                registry = "{}"
                "#,
                acme.index_url()
            ),
        )
        .build()
}

#[cargo_test]
fn overlay_with_is_ignored_without_the_flag() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
}

#[cargo_test]
fn z_registry_overlay_implies_prerelease() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    // A prerelease from the primary registry, not an overlay version.
    Package::new("foo", "1.2.4-beta.1").publish();
    p.cargo("generate-lockfile").run();

    p.cargo("update foo --precise 1.2.4-beta.1 -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[UPDATING] foo v1.2.3 -> v1.2.4-beta.1

"#]])
        .run();
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "1.2.4-beta.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
"##]],
    );
}

#[cargo_test]
fn overlay_with_requires_a_separate_registry() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    // Each config is invalid, but Cargo ignores `overlay-with` and accepts it.
    for (config, expected) in [
        // The overlay must be a configured source.
        (
            &["source.crates-io.overlay-with='missing'"][..],
            str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `--config cli option`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]],
        ),
        // The overlay must be a registry.
        (
            &[
                "source.crates-io.overlay-with='vendor'",
                "source.vendor.directory='vendor'",
            ][..],
            str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `--config cli option`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]],
        ),
        // The overlay must be a different registry.
        (
            &["source.crates-io.overlay-with='crates-io'"][..],
            str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `--config cli option`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]],
        ),
        // crates.io is the same registry under either protocol.
        (
            &[
                "source.crates-io.overlay-with='crates-io-git'",
                "registries.crates-io-git.index='https://github.com/rust-lang/crates.io-index'",
            ][..],
            str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `--config cli option`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]],
        ),
        // The overlay and primary can't be replaced by the same source. The test harness
        // replaces crates.io with `dummy-registry`.
        (
            &["source.acme.replace-with='dummy-registry'"][..],
            str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]],
        ),
        // Only one source can set `overlay-with`.
        (
            &[
                "source.other.registry='https://other.invalid/index.git'",
                "source.other.overlay-with='acme'",
            ][..],
            str![[r#"
[WARNING] unused config key `source.other.overlay-with` in `--config cli option`
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]],
        ),
    ] {
        let mut cmd = p.cargo("generate-lockfile -Zregistry-overlay");
        cmd.masquerade_as_nightly_cargo(&["registry-overlay"]);
        for arg in config {
            cmd.arg("--config").arg(arg);
        }
        cmd.with_stderr_data(expected).run();
    }

    // Only registries can be overlaid.
    p.change_file(
        ".cargo/config.toml",
        &p.read_file(".cargo/config.toml").replace(
            "[source.crates-io]",
            "[source.vendor]\ndirectory = 'vendor'",
        ),
    );
    // `overlay-with` on a non-registry source is accepted too.
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[WARNING] unused config key `source.vendor.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
}

#[cargo_test]
fn overlay_with_accepts_a_vendored_mirror() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    // Nothing is published at `acme`'s URL, so it is only reachable through its vendored mirror.
    p.change_file(
        ".cargo/config.toml",
        &format!(
            r#"
            [source.crates-io]
            overlay-with = "acme"

            [source.acme]
            registry = "{}"
            replace-with = "vendor"

            [source.vendor]
            directory = "vendor"
            "#,
            p.root().join("absent").to_url()
        ),
    );
    p.change_file(
        "vendor/foo/Cargo.toml",
        &basic_manifest("foo", "1.2.4-0.acme.1"),
    );
    p.change_file("vendor/foo/src/lib.rs", "");
    p.change_file(
        "vendor/foo/.cargo-checksum.json",
        r#"{"files":{},"package":null}"#,
    );
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
}

#[cargo_test]
fn overlay_with_accepts_a_registries_entry() {
    let p = consumer();
    // The test harness defines `alternative` in `[registries]`.
    p.change_file(
        ".cargo/config.toml",
        "[source.crates-io]\noverlay-with = \"alternative\"\n",
    );
    Package::new("foo", "1.2.3").publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
}

#[cargo_test]
fn overlay_with_accepts_a_sparse_index() {
    registry::init();
    let acme = RegistryBuilder::new().http_index().alternative().build();
    let p = consumer_with(r#"foo = "1.2.3""#, &acme);
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[WARNING] unused config key `source.crates-io.overlay-with` in `[ROOT]/foo/.cargo/config.toml`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
}
