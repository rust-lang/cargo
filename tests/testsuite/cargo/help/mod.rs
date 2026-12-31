use cargo_test_support::file;
use cargo_test_support::str;

use crate::prelude::*;

#[cargo_test]
fn case() {
    snapbox::cmd::Command::cargo_ui()
        .arg("--help")
        .env_remove("RUSTUP_HOME") // consistent behavior with/without
        .env_remove("RUSTUP_TOOLCHAIN")
        .assert()
        .success()
        .stdout_eq(file!["stdout.term.svg"])
        .stderr_eq(str![""]);
}
