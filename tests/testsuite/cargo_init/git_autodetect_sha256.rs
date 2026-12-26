use cargo_test_support::git;
use cargo_test_support::paths;
use cargo_test_support::str;

use crate::prelude::*;

#[cargo_test]
fn case() {
    let project_root = paths::root().join("foo");
    git::init_sha256(&project_root);

    snapbox::cmd::Command::cargo_ui()
        .arg_line("init --lib --color=never")
        .current_dir(&project_root)
        .assert()
        .success()
        .stdout_eq(str![""])
        .stderr_eq(str![[r#"
    Creating library package
note: see more `Cargo.toml` keys and their definitions at https://doc.rust-lang.org/cargo/reference/manifest.html

"#]]);

    assert!(project_root.join(".gitignore").is_file());
}
