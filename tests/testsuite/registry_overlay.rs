//! Tests for `-Zregistry-overlay`, which selects overlay versions from a separate registry.

use cargo_test_support::registry::{self, Package};
use cargo_test_support::{Project, project, str};

use crate::prelude::*;

fn consumer() -> Project {
    let acme = registry::alt_init();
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
