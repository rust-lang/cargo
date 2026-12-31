//! Tests for `-Zregistry-overlay`, which selects overlay versions from a separate registry.

use std::fs::File;

use cargo_test_support::publish::validate_crate_contents;
use cargo_test_support::registry::{self, Dependency, Package, RegistryBuilder, TestRegistry};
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
[WARNING] ignoring `source.crates-io.overlay-with` without `-Zregistry-overlay`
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
    for (config, expected) in [
        // The overlay must be a configured source.
        (
            &["source.crates-io.overlay-with='missing'"][..],
            str![[r#"
[ERROR] `source.crates-io.overlay-with` refers to unknown source or registry `missing`

"#]],
        ),
        // The overlay must be a registry.
        (
            &[
                "source.crates-io.overlay-with='vendor'",
                "source.vendor.directory='vendor'",
            ][..],
            str![[r#"
[ERROR] `source.crates-io.overlay-with` must refer to a separate registry

"#]],
        ),
        // The overlay must be a different registry.
        (
            &["source.crates-io.overlay-with='crates-io'"][..],
            str![[r#"
[ERROR] `source.crates-io.overlay-with` must refer to a separate registry

"#]],
        ),
        // crates.io is the same registry under either protocol.
        (
            &[
                "source.crates-io.overlay-with='crates-io-git'",
                "registries.crates-io-git.index='https://github.com/rust-lang/crates.io-index'",
            ][..],
            str![[r#"
[ERROR] `source.crates-io.overlay-with` must refer to a separate registry

"#]],
        ),
        // The overlay and primary can't be replaced by the same source. The test harness
        // replaces crates.io with `dummy-registry`.
        (
            &["source.acme.replace-with='dummy-registry'"][..],
            str![[r#"
[ERROR] `source.crates-io` and its overlay `source.acme` are replaced by the same source

"#]],
        ),
        // Only one source can set `overlay-with`.
        (
            &[
                "source.other.registry='https://other.invalid/index.git'",
                "source.other.overlay-with='acme'",
            ][..],
            str![[r#"
[ERROR] only one source can set `overlay-with`, found `source.crates-io.overlay-with`, `source.other.overlay-with`

"#]],
        ),
    ] {
        let mut cmd = p.cargo("generate-lockfile -Zregistry-overlay");
        cmd.masquerade_as_nightly_cargo(&["registry-overlay"]);
        for arg in config {
            cmd.arg("--config").arg(arg);
        }
        cmd.with_status(101).with_stderr_data(expected).run();
    }

    // Only registries can be overlaid.
    p.change_file(
        ".cargo/config.toml",
        &p.read_file(".cargo/config.toml").replace(
            "[source.crates-io]",
            "[source.vendor]\ndirectory = 'vendor'",
        ),
    );
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] `source.vendor.overlay-with` is only supported on registries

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
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/foo/absent"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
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
[UPDATING] `dummy-registry` index
[UPDATING] `alternative` index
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
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "sparse+http://127.0.0.1:[..]/index/"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn newer_upstream_version_wins_over_overlay_versions() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    // Upstream `1.2.4` supersedes overlay versions of `1.2.3`, which is why they use the next
    // patch number.
    Package::new("foo", "1.2.4").publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn skips_ineligible_overlay_versions() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.9").publish();
    for version in [
        // Upstream also published this version.
        "1.2.4-0.acme.9",
        // A stable version isn't an overlay version.
        "1.2.4",
        // The label after `-0.` must be letters.
        "1.2.4-0.16",
        // Patch 0 has no upstream base.
        "1.3.0-0.acme.1",
        // Its base, `1.2.4`, doesn't exist upstream.
        "1.2.5-0.acme.1",
    ] {
        Package::new("foo", version).alternative(true).publish();
    }
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn overlay_version_can_replace_a_yanked_base() {
    let p = consumer();
    // Only the yanked `1.2.3` matches the requirement.
    Package::new("foo", "1.2.3").yanked(true).publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] `acme` index
[LOCKING] 1 package to highest compatible version
[ADDING] foo v1.2.4-0.acme.1 (registry `acme`) (overlay version)

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn overlay_version_can_replace_an_unavailable_base() {
    let p = consumer();
    // Only the unavailable `1.2.3` matches the requirement.
    Package::new("foo", "1.2.3")
        .availability(Package::UNAVAILABLE)
        .publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay -Zversion-availability")
        .masquerade_as_nightly_cargo(&["registry-overlay", "version-availability"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] `acme` index
[LOCKING] 1 package to highest compatible version
[ADDING] foo v1.2.4-0.acme.1 (registry `acme`) (overlay version)

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn overlay_version_dependencies_come_from_upstream() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("bar", "1.0.0").publish();
    Package::new("baz", "1.0.0").publish();
    // `acme` also serves an overlay version of `baz`.
    Package::new("baz", "1.0.1-0.acme.1")
        .alternative(true)
        .publish();
    Package::new("bar-fork", "1.0.0")
        .alternative(true)
        .publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .dep("bar", "1.0.0")
        .dep("baz", "1.0.0")
        .publish();
    // `bar-fork` only exists in `acme`, which only serves overlay versions.
    Package::new("foo", "1.2.4-0.acme.2")
        .alternative(true)
        .add_dep(Dependency::new("bar-fork", "1.0.0").registry("alternative"))
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "bar"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
name = "baz"
version = "1.0.1-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn overlay_version_can_depend_on_sparse_crates_io() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("bar", "1.0.0").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .dep("bar", "1.0.0")
        .publish();
    // Rewrite the overlay version's dependency to name crates.io by its sparse index, which is
    // still the upstream registry.
    let index = registry::alt_registry_path().join("3/f/foo");
    let line = std::fs::read_to_string(&index).unwrap().replace(
        "https://github.com/rust-lang/crates.io-index",
        "sparse+https://index.crates.io/",
    );
    index.rm_rf();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .index_line(line.trim())
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "bar"
version = "1.0.0"
source = "sparse+https://index.crates.io/"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn exact_pin_selects_an_overlay_version() {
    let p = consumer_with(r#"foo = "=1.2.4-0.acme.1""#, &registry::alt_init());
    Package::new("foo", "1.2.3").publish();
    for version in ["1.2.4-0.acme.1", "1.2.4-0.acme.2"] {
        Package::new("foo", version).alternative(true).publish();
    }
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] `acme` index
[LOCKING] 1 package to highest compatible version
[ADDING] foo v1.2.4-0.acme.1 (registry `acme`) (overlay version) (available: v1.2.4-0.acme.2)

"#]])
        .run();
}

#[cargo_test]
fn transitive_dependency_selects_an_overlay_version() {
    let p = consumer_with(r#"bar = "1.0.0""#, &registry::alt_init());
    Package::new("foo", "1.2.3").publish();
    Package::new("bar", "1.0.0").dep("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "bar"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn path_patch_wins_over_overlay_versions() {
    let p = consumer_with(
        r#"
        foo = "1.2.3"
        bar = "1.0.0"
        "#,
        &registry::alt_init(),
    );
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\n[patch.crates-io]\nfoo = { path = \"foo\" }\n"),
    );
    p.change_file("foo/Cargo.toml", &basic_manifest("foo", "1.2.3"));
    p.change_file("foo/src/lib.rs", "");
    Package::new("foo", "1.2.3").publish();
    Package::new("bar", "1.0.0").publish();
    // `bar 1.1.0` needs `foo`'s `extra` feature, which only the overlay version has.
    Package::new("bar", "1.1.0")
        .add_dep(Dependency::new("foo", "1.2.3").enable_features(&["extra"]))
        .publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .feature("extra", &[])
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "bar"
version = "1.0.0"
...
name = "foo"
version = "1.2.3"

"#]],
    );
}

#[cargo_test]
fn offline_overlay_version_needs_no_downloaded_base() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    p.cargo("fetch").run();
    Package::new("foo", "1.2.4").publish();
    Package::new("foo", "1.2.5-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("update -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.cargo("fetch -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    // Offline, Cargo can only select versions it has downloaded.
    // Only `1.2.3` and the overlay version are downloaded. The overlay version's base, `1.2.4`,
    // isn't, but its index entry is enough to select the overlay version offline.
    p.cargo("generate-lockfile --offline -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.5-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"#]],
    );
}

#[cargo_test]
fn direct_dependency_on_the_overlay_registry_has_no_overlay_of() {
    // The dependency names this registry directly, so the registry isn't acting as an overlay.
    let p = consumer_with(
        r#"foo = { version = "1.2.3", registry = "alternative" }"#,
        &registry::alt_init(),
    );
    Package::new("foo", "1.2.3").alternative(true).publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.3"
source = "registry+[ROOTURL]/alternative-registry"
checksum = "[..]"

"#]],
    );
}

#[cargo_test]
fn patch_from_the_overlay_registry_has_no_overlay_of() {
    let p = consumer();
    // A `[patch]` from the overlay registry isn't an overlay version.
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml")
            + r#"
            [patch.crates-io]
            foo = { version = "=1.2.4", registry = "alternative" }
            "#),
    );
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4").alternative(true).publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4"
source = "registry+[ROOTURL]/alternative-registry"
checksum = "[..]"

"#]],
    );
}

#[cargo_test]
fn direct_and_transitive_dependents_share_an_overlay_version() {
    // `foo` is requested directly from the overlay registry, and from crates.io through `bar`.
    let p = consumer_with(
        r#"
        foo = { version = "=1.2.4-0.acme.1", registry = "alternative" }
        bar = "1.0.0"
        "#,
        &registry::alt_init(),
    );
    Package::new("foo", "1.2.3").publish();
    Package::new("bar", "1.0.0").dep("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r#"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"#]],
    );
}

/// Lock `foo 1.2.4-0.acme.1` from `acme` over upstream `1.2.3`.
fn locked_consumer() -> Project {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p
}

#[cargo_test]
fn locked_overlay_version_is_kept() {
    let p = locked_consumer();
    Package::new("foo", "1.2.4-0.acme.2")
        .alternative(true)
        .publish();
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
...
"##]],
    );
}

#[cargo_test]
fn locked_overlay_version_builds_offline() {
    let p = locked_consumer();
    p.cargo("fetch -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.cargo("check --frozen -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[CHECKING] foo v1.2.4-0.acme.1 (registry `acme`)
...
"#]])
        .run();
}

#[cargo_test]
fn locked_overlay_version_requires_the_flag() {
    let p = locked_consumer();
    p.cargo("check")
        .with_status(101)
        .with_stderr_data(str![[r#"
[WARNING] ignoring `source.crates-io.overlay-with` without `-Zregistry-overlay`
[ERROR] failed to get `foo` as a dependency of package `consumer v0.0.0 ([ROOT]/foo)`

Caused by:
  locked overlay version `foo v1.2.4-0.acme.1 (registry `acme`)` is not enabled by `overlay-with`
  [NOTE] `Cargo.lock` locks `foo` from registry `acme` in place of registry `crates-io`
  [HELP] to select a different version, run `cargo update foo@1.2.4-0.acme.1`

"#]])
        .run();
    p.cargo("update foo@1.2.4-0.acme.1")
        .with_stderr_data(str![[r#"
[WARNING] ignoring `source.crates-io.overlay-with` without `-Zregistry-overlay`
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] `[ROOT]/alternative-registry` index
[REMOVING] foo v1.2.4-0.acme.1 (registry `[ROOT]/alternative-registry`)
[ADDING] foo v1.2.3

"#]])
        .run();
}

#[cargo_test]
fn locked_overlay_version_requires_overlay_with() {
    let p = locked_consumer();
    p.change_file(".cargo/config.toml", "");
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] failed to get `foo` as a dependency of package `consumer v0.0.0 ([ROOT]/foo)`

Caused by:
  locked overlay version `foo v1.2.4-0.acme.1 (registry `[ROOT]/alternative-registry`)` is not enabled by `overlay-with`
  [NOTE] `Cargo.lock` locks `foo` from registry `[ROOT]/alternative-registry` in place of registry `crates-io`
  [HELP] to select a different version, run `cargo update foo@1.2.4-0.acme.1`

"#]])
        .run();
}

#[cargo_test]
fn locked_overlay_version_requires_the_same_overlay_registry() {
    let p = locked_consumer();
    // `other` is an empty overlay registry.
    p.change_file("empty/.keep", "");
    p.change_file(
        ".cargo/config.toml",
        &format!(
            r#"
            [source.crates-io]
            overlay-with = "other"

            [source.other]
            registry = "{}"
            replace-with = "empty"

            [source.empty]
            directory = "empty"
            "#,
            p.root().join("other").to_url()
        ),
    );
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] failed to get `foo` as a dependency of package `consumer v0.0.0 ([ROOT]/foo)`

Caused by:
  locked overlay version `foo v1.2.4-0.acme.1 (registry `[ROOT]/alternative-registry`)` is not from the configured `overlay-with` registry (`other`)
  [NOTE] `Cargo.lock` locks `foo` from registry `[ROOT]/alternative-registry` in place of registry `crates-io`
  [HELP] to select a different version, run `cargo update foo@1.2.4-0.acme.1`

"#]])
        .run();
}

#[cargo_test]
fn update_returns_to_upstream_without_overlay_with() {
    let p = locked_consumer();
    p.change_file(".cargo/config.toml", "");
    p.cargo("update -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[REMOVING] foo v1.2.4-0.acme.1 (registry `[ROOT]/alternative-registry`)
[ADDING] foo v1.2.3

"#]])
        .run();
}

#[cargo_test]
fn unused_locked_overlay_version_does_not_require_overlay_with() {
    let p = locked_consumer();
    p.change_file(".cargo/config.toml", "");
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml").replace(r#"foo = "1.2.3""#, ""),
    );
    // Nothing depends on `foo` anymore, so its lock entry is dropped instead of checked.
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "consumer"
version = "0.0.0"

"##]],
    );
}

#[cargo_test]
fn patch_replaces_a_locked_overlay_version_without_overlay_with() {
    let p = locked_consumer();
    p.change_file(".cargo/config.toml", "");
    p.change_file("patched/Cargo.toml", &basic_manifest("foo", "1.2.3"));
    p.change_file("patched/src/lib.rs", "");
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\n[patch.crates-io]\nfoo = { path = \"patched\" }\n"),
    );
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "consumer"
version = "0.0.0"
dependencies = [
 "foo",
]

[[package]]
name = "foo"
version = "1.2.3"

"##]],
    );
}

#[cargo_test]
fn patch_replaces_a_locked_overlay_version_alongside_another_major() {
    let p = consumer_with(
        r#"
        foo = "1.2.3"
        bar = "1.0.0"
        "#,
        &registry::alt_init(),
    );
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "2.0.0").publish();
    // `bar` pulls in upstream `foo` 2, which the overlay registry doesn't serve.
    Package::new("bar", "1.0.0").dep("foo", "2.0.0").publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.change_file(".cargo/config.toml", "");
    p.change_file("patched/Cargo.toml", &basic_manifest("foo", "1.2.3"));
    p.change_file("patched/src/lib.rs", "");
    p.change_file(
        "Cargo.toml",
        &(p.read_file("Cargo.toml") + "\n[patch.crates-io]\nfoo = { path = \"patched\" }\n"),
    );
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "1.2.3"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"##]],
    );
}

#[cargo_test]
fn locked_overlay_version_is_dropped_when_the_requirement_changes() {
    let p = locked_consumer();
    Package::new("foo", "2.0.0").publish();
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml")
            .replace(r#"foo = "1.2.3""#, r#"foo = "2.0.0""#),
    );
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"##]],
    );
}

#[cargo_test]
fn locked_overlay_version_survives_a_later_collision() {
    let p = locked_consumer();
    // Upstream later publishes the same version.
    Package::new("foo", "1.2.4-0.acme.1").publish();
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"##]],
    );
}

#[cargo_test]
fn locked_overlay_version_survives_being_yanked() {
    let p = locked_consumer();
    registry::alt_registry_path().join("3").rm_rf();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .yanked(true)
        .publish();
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"##]],
    );
}

#[cargo_test]
fn two_locked_overlay_versions_of_one_crate_are_kept() {
    let p = consumer_with(
        r#"
        foo = "1.2.3"
        bar = "1.0.0"
        "#,
        &registry::alt_init(),
    );
    Package::new("foo", "1.2.3").publish();
    Package::new("foo", "2.0.0").publish();
    // `bar` pulls in `foo` 2, so `foo` is locked once per major version.
    Package::new("bar", "1.0.0").dep("foo", "2.0.0").publish();
    for version in ["1.2.4-0.acme.1", "2.0.1-0.acme.1"] {
        Package::new("foo", version).alternative(true).publish();
    }
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    for version in ["1.2.4-0.acme.2", "2.0.1-0.acme.2"] {
        Package::new("foo", version).alternative(true).publish();
    }
    p.cargo("tree -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stdout_data(str![[r#"
consumer v0.0.0 ([ROOT]/foo)
├── bar v1.0.0
│   └── foo v2.0.1-0.acme.1 (registry `acme`)
└── foo v1.2.4-0.acme.1 (registry `acme`)

"#]])
        .run();
}

#[cargo_test]
fn update_picks_an_overlay_version_over_a_locked_upstream_version() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("update -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] `acme` index
[LOCKING] 1 package to highest compatible version
[ADDING] foo v1.2.4-0.acme.1 (registry `acme`) (overlay version)
[REMOVING] foo v1.2.3

"#]])
        .run();
}

#[cargo_test]
fn exact_pin_downgrades_to_an_older_overlay_version() {
    let p = consumer();
    Package::new("foo", "1.2.3").publish();
    for version in ["1.2.4-0.acme.1", "1.2.4-0.acme.2"] {
        Package::new("foo", version).alternative(true).publish();
    }
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.change_file(
        "Cargo.toml",
        &p.read_file("Cargo.toml")
            .replace(r#"foo = "1.2.3""#, r#"foo = "=1.2.4-0.acme.1""#),
    );
    p.cargo("check -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] `acme` index
[LOCKING] 1 package to highest compatible version
[DOWNGRADING] foo v1.2.4-0.acme.2 (registry `acme`) -> v1.2.4-0.acme.1 (overlay version) (available: v1.2.4-0.acme.2)
...
"#]])
        .run();
}

#[cargo_test]
fn package_replaces_overlay_versions_with_upstream() {
    let p = locked_consumer();
    p.cargo("package -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    let f = File::open(p.root().join("target/package/consumer-0.0.0.crate")).unwrap();
    validate_crate_contents(
        f,
        "consumer-0.0.0.crate",
        &["Cargo.lock", "Cargo.toml", "Cargo.toml.orig", "src/lib.rs"],
        [(
            "Cargo.lock",
            str![[r##"
...
name = "foo"
version = "1.2.3"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"##]],
        )],
    );
    p.assert_file(
        "Cargo.lock",
        str![[r##"
...
name = "foo"
version = "1.2.4-0.acme.1"
source = "registry+[ROOTURL]/alternative-registry"
overlay-of = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"

"##]],
    );
}

#[cargo_test]
fn package_fails_without_a_resolvable_upstream_version() {
    let p = consumer();
    // Only the yanked `1.2.3` matches upstream.
    Package::new("foo", "1.2.3").yanked(true).publish();
    Package::new("foo", "1.2.4-0.acme.1")
        .alternative(true)
        .publish();
    p.cargo("generate-lockfile -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .run();
    p.cargo("package --no-verify -Zregistry-overlay")
        .masquerade_as_nightly_cargo(&["registry-overlay"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] `acme` index
[WARNING] manifest has no description, license, license-file, documentation, homepage or repository
 |
 = [NOTE] see https://doc.rust-lang.org/cargo/reference/manifest.html#package-metadata for more info
[PACKAGING] consumer v0.0.0 ([ROOT]/foo)
[ERROR] failed to prepare local package for uploading

Caused by:
  failed to select a version for the requirement `foo = "^1.2.3"`
    version 1.2.3 is yanked
  location searched: `dummy-registry` index (which is replacing registry `crates-io`)
  required by package `consumer v0.0.0 ([ROOT]/foo)`

"#]])
        .run();
}
