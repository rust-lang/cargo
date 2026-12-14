use cargo_test_support::{
    file,
    registry::{Package, RegistryBuilder},
};

use crate::prelude::*;

#[cargo_test]
fn case() {
    let _ = RegistryBuilder::new().no_configure_token().build();

    Package::new("bar", "0.0.1")
        .availability(Package::UNAVAILABLE)
        .publish();

    Package::new("bar", "0.0.2").yanked(true).publish();

    Package::new("bar", "0.0.3")
        .availability(Package::UNAVAILABLE)
        .publish();

    // only yanked is shown in failure
    snapbox::cmd::Command::cargo_ui()
        .arg("install")
        .arg("bar")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .assert()
        .failure()
        .stdout_eq("")
        .stderr_eq(file!["stderr.term.svg"]);
}
