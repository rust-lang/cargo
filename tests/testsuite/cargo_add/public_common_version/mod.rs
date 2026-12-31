use cargo_test_support::Project;
use cargo_test_support::compare::assert_ui;
use cargo_test_support::current_dir;
use cargo_test_support::file;
use cargo_test_support::registry::Dependency;
use cargo_test_support::str;

use crate::prelude::*;

#[cargo_test]
fn case() {
    cargo_test_support::registry::init();
    cargo_test_support::registry::Package::new("my-package-dep", "0.1.0").publish();
    cargo_test_support::registry::Package::new("my-package-dep", "0.2.0").publish();
    cargo_test_support::registry::Package::new("my-package", "0.1.0")
        .add_dep(Dependency::new("my-package-dep", "0.1.0").public(true))
        .publish();
    cargo_test_support::registry::Package::new("my-package", "0.2.0")
        .add_dep(Dependency::new("my-package-dep", "0.2.0").public(true))
        .publish();
    let project = Project::from_template(current_dir!().join("in"));
    let project_root = project.root();
    let cwd = &project_root;

    snapbox::cmd::Command::cargo_ui()
        .arg("add")
        .arg_line("my-package-dep")
        .current_dir(cwd)
        .masquerade_as_nightly_cargo(&["public-dependency"])
        .assert()
        .success()
        .stdout_eq(str![""])
        .stderr_eq(file!["stderr.term.svg"]);

    assert_ui().subset_matches(current_dir!().join("out"), &project_root);
}
