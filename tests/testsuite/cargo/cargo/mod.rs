use cargo_test_support::file;
use cargo_test_support::str;
use std::fs;

use crate::prelude::*;
use crate::utils::cargo_exe;

#[cargo_test]
fn case() {
    let dir = tempfile::tempdir().unwrap();
    let cargo_cargo = dir
        .path()
        .join("cargo-cargo")
        .with_extension(std::env::consts::EXE_EXTENSION);
    fs::copy(cargo_exe(), cargo_cargo).unwrap();
    snapbox::cmd::Command::cargo_ui()
        .arg("cargo")
        .env("PATH", dir.path())
        .env_remove("RUSTUP_HOME") // consistent behavior with/without
        .env_remove("RUSTUP_TOOLCHAIN")
        .assert()
        .failure()
        .stdout_eq(str![""])
        .stderr_eq(file!["stderr.term.svg"]);
}
