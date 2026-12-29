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
