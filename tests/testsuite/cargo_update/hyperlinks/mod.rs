use cargo_test_support::file;
use cargo_test_support::project;
use cargo_test_support::registry::{Package, RegistryBuilder};
use cargo_test_support::str;

use crate::prelude::*;

#[cargo_test]
fn case() {
    let _registry = RegistryBuilder::new().http_index().build();
    let _alternative = RegistryBuilder::new().http_index().alternative().build();

    Package::new("alt", "1.0.0").alternative(true).publish();
    Package::new("downgraded", "1.0.0").publish();
    Package::new("downgraded", "1.0.1").publish();
    Package::new("removed", "1.0.0").publish();
    Package::new("unchanged", "1.0.0").publish();
    Package::new("upgraded", "1.0.0")
        .dep("downgraded", "1")
        .dep("removed", "1")
        .publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.0"
                edition = "2015"

                [dependencies]
                alt = { version = "1", registry = "alternative" }
                unchanged = "1"
                upgraded = "1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("generate-lockfile").run();

    Package::new("added", "1.0.0").publish();
    Package::new("alt", "1.0.1").alternative(true).publish();
    Package::new("unchanged", "2.0.0").publish();
    Package::new("upgraded", "1.0.1")
        .dep("added", "1")
        .dep("downgraded", "=1.0.0")
        .publish();

    snapbox::cmd::Command::cargo_ui()
        .env("CARGO_TERM_HYPERLINKS", "false")
        .args(["update", "--dry-run", "--verbose"])
        .current_dir(p.root())
        .assert()
        .success()
        .stdout_eq(str![""])
        .stderr_eq(file!["disabled-stderr.term.svg"]);

    snapbox::cmd::Command::cargo_ui()
        .args(["update", "--dry-run", "--verbose"])
        .current_dir(p.root())
        .assert()
        .success()
        .stdout_eq(str![""])
        .stderr_eq(file!["enabled-stderr.term.svg"]);
}
