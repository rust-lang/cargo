use cargo_test_support::file;

use crate::prelude::*;

#[cargo_test]
fn case() {
    snapbox::cmd::Command::cargo_ui()
        .args(["report", "sessions"])
        .arg("--help")
        .assert()
        .success()
        .stdout_eq(file!["stdout.term.svg"]);
}
