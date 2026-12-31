use cargo_test_support::file;

use crate::prelude::*;

#[cargo_test]
fn case() {
    // Valid parent command `report`, but invalid subcommand `foo`
    snapbox::cmd::Command::cargo_ui()
        .arg("help")
        .arg("report")
        .arg("foo")
        .assert()
        .code(101)
        .stdout_eq(file!["stdout.term.txt"])
        .stderr_eq(file!["stderr.term.svg"]);
}
