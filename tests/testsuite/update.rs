//! Tests for the `cargo update` command.

use cargo_test_support::registry::{self, Package, registry_path};
use cargo_test_support::{basic_lib_manifest, basic_manifest, git, paths, project, str};

use crate::prelude::*;

#[cargo_test]
fn minor_update_two_places() {
    Package::new("log", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                log = "0.1"
                foo = { path = "foo" }
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                log = "0.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();
    Package::new("log", "0.1.1").publish();

    p.change_file(
        "foo/Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.0.1"
            edition = "2015"
            authors = []

            [dependencies]
            log = "0.1.1"
        "#,
    );

    p.cargo("check").run();
}

#[cargo_test]
fn transitive_minor_update() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.1.0").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
                log = "0.1"
                foo = { path = "foo" }
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.1.1").dep("log", "0.1.1").publish();

    // Note that `serde` isn't actually updated here! The default behavior for
    // `update` right now is to as conservatively as possible attempt to satisfy
    // an update. In this case we previously locked the dependency graph to `log
    // 0.1.0`, but nothing on the command line says we're allowed to update
    // that. As a result the update of `serde` here shouldn't update to `serde
    // 0.1.1` as that would also force an update to `log 0.1.1`.
    //
    // Also note that this is probably counterintuitive and weird. We may wish
    // to change this one day.
    p.cargo("update serde")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 2 unchanged dependencies behind latest

"#]])
        .run();
}
#[cargo_test]
fn conservative() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.1.0").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
                log = "0.1"
                foo = { path = "foo" }
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.1.1").dep("log", "0.1").publish();

    p.cargo("update serde")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] serde v0.1.0 -> v0.1.1
[NOTE] pass `--verbose` to see 1 unchanged dependency behind latest

"#]])
        .run();
}

#[cargo_test]
fn update_via_new_dep() {
    Package::new("log", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                log = "0.1"
                # foo = { path = "foo" }
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                log = "0.1.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();
    Package::new("log", "0.1.1").publish();

    p.uncomment_root_manifest();
    p.cargo("check").env("CARGO_LOG", "cargo=trace").run();
}

#[cargo_test]
fn update_via_new_member() {
    Package::new("log", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [workspace]
                # members = [ "foo" ]

                [dependencies]
                log = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                log = "0.1.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();
    Package::new("log", "0.1.1").publish();

    p.uncomment_root_manifest();
    p.cargo("check").run();
}

#[cargo_test]
fn add_dep_deep_new_requirement() {
    Package::new("log", "0.1.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                log = "0.1"
                # bar = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("bar", "0.1.0").dep("log", "0.1.1").publish();

    p.uncomment_root_manifest();
    p.cargo("check").run();
}

#[cargo_test]
fn everything_real_deep() {
    Package::new("log", "0.1.0").publish();
    Package::new("foo", "0.1.0").dep("log", "0.1").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                foo = "0.1"
                # bar = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("bar", "0.1.0").dep("log", "0.1.1").publish();

    p.uncomment_root_manifest();
    p.cargo("check").run();
}

#[cargo_test]
fn change_package_version() {
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "a-foo"
                version = "0.2.0-alpha"
                edition = "2015"
                authors = []

                [dependencies]
                bar = { path = "bar", version = "0.2.0-alpha" }
            "#,
        )
        .file("src/lib.rs", "")
        .file("bar/Cargo.toml", &basic_manifest("bar", "0.2.0-alpha"))
        .file("bar/src/lib.rs", "")
        .file(
            "Cargo.lock",
            r#"
                [[package]]
                name = "foo"
                version = "0.2.0"
                dependencies = ["bar 0.2.0"]

                [[package]]
                name = "bar"
                version = "0.2.0"
            "#,
        )
        .build();

    p.cargo("check").run();
}

#[cargo_test]
fn update_precise() {
    Package::new("serde", "0.1.0").publish();
    Package::new("serde", "0.2.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.2"
                foo = { path = "foo" }
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("serde", "0.2.0").publish();

    p.cargo("update serde:0.2.1 --precise 0.2.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[DOWNGRADING] serde v0.2.1 -> v0.2.0

"#]])
        .run();
}

#[cargo_test]
fn update_precise_mismatched() {
    Package::new("serde", "1.2.0").publish();
    Package::new("serde", "1.2.1").publish();
    Package::new("serde", "1.6.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "~1.2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    // `1.6.0` does not match `"~1.2"`
    p.cargo("update serde:1.2 --precise 1.6.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] failed to select a version for the requirement `serde = "~1.2"`
candidate versions found which didn't match: 1.6.0
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `bar v0.0.1 ([ROOT]/foo)`
[NOTE] perhaps a crate was updated and forgotten to be re-vendored?

"#]])
        .with_status(101)
        .run();

    // `1.9.0` does not exist
    p.cargo("update serde:1.2 --precise 1.9.0")
        // This terrible error message has been the same for a long time. A fix is more than welcome!
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] no matching package named `serde` found
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `bar v0.0.1 ([ROOT]/foo)`

"#]])
        .with_status(101)
        .run();
}

#[cargo_test]
fn update_precise_build_metadata() {
    Package::new("serde", "0.0.1+first").publish();
    Package::new("serde", "0.0.1+second").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.0"
                edition = "2015"

                [dependencies]
                serde = "0.0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();
    p.cargo("update serde --precise 0.0.1+first").run();

    p.cargo("update serde --precise 0.0.1+second")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] serde v0.0.1+first -> v0.0.1+second

"#]])
        .run();

    // This is not considered "Downgrading". Build metadata are not assumed to
    // be ordered.
    p.cargo("update serde --precise 0.0.1+first")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] serde v0.0.1+second -> v0.0.1+first

"#]])
        .run();
}

#[cargo_test]
fn update_precise_do_not_force_update_deps() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.2.1").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.2.2").dep("log", "0.1").publish();

    p.cargo("update serde:0.2.1 --precise 0.2.2")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] serde v0.2.1 -> v0.2.2
[NOTE] pass `--verbose` to see 1 unchanged dependency behind latest

"#]])
        .run();
}

#[cargo_test]
fn update_fixing_unavailable() {
    Package::new("serde", "0.1.0").publish();

    let p = project()
        .file("src/lib.rs", "")
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "=0.1"
            "#,
        )
        .build();

    p.cargo("check")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .run();

    // make the version unavailable but publish an alternative
    registry_path().join("se/rd/serde").rm_rf();
    Package::new("serde", "0.1.0")
        .availability(Package::UNAVAILABLE)
        .publish();
    Package::new("serde", "0.1.1").publish();

    // Force the next check to see the change to the locked version availability.
    paths::cargo_home().join("registry/index").rm_rf();

    p.cargo("check")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] failed to select a version for the requirement `serde = "=0.1"` (locked to 0.1.0)
  version 0.1.0 is unavailable
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.0.1 ([ROOT]/foo)`
[NOTE] for more information about serde 0.1.0, visit https://crates.io/crates/serde/0.1.0
[HELP] to select a different version, run `cargo update serde@0.1.0`
[HELP] alternatively, change the requirement in Cargo.toml

"#]])
        .run();

    // now fix it with an update
    p.cargo("update serde@0.1.0")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] serde v0.1.0 -> v0.1.1

"#]])
        .run();
}

#[cargo_test]
fn update_not_fixing_unavailable() {
    Package::new("serde", "0.1.0").publish();

    let p = project()
        .file("src/lib.rs", "")
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "=0.1"
            "#,
        )
        .build();

    p.cargo("check")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .run();

    // publish unavailable versions instead
    registry_path().join("se/rd/serde").rm_rf();
    Package::new("serde", "0.1.0")
        .availability(Package::UNAVAILABLE)
        .publish();
    Package::new("serde", "0.1.1")
        .availability(Package::UNAVAILABLE)
        .publish();

    // Force the next check to see the change to the locked version availability.
    paths::cargo_home().join("registry/index").rm_rf();

    p.cargo("check")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] failed to select a version for the requirement `serde = "=0.1"` (locked to 0.1.0)
  version 0.1.0 is unavailable
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.0.1 ([ROOT]/foo)`
[NOTE] for more information about serde 0.1.0, visit https://crates.io/crates/serde/0.1.0
[HELP] to select a different version, run `cargo update serde@0.1.0`
[HELP] alternatively, change the requirement in Cargo.toml

"#]])
        .run();

    // update continues to fail
    p.cargo("update serde@0.1.0")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] failed to select a version for the requirement `serde = "=0.1"`
  version 0.1.0 is unavailable
  version 0.1.1 is unavailable
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.0.1 ([ROOT]/foo)`
[NOTE] for more information about serde 0.1.1, visit https://crates.io/crates/serde/0.1.1

"#]])
        .run();
}

#[cargo_test]
fn update_downgrades_unavailable() {
    Package::new("serde", "0.1.0").publish();
    Package::new("serde", "0.1.1").publish();

    let p = project()
        .file("src/lib.rs", "")
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"

                [lints.cargo]
                default = "allow"
            "#,
        )
        .build();

    p.cargo("generate-lockfile")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .run();

    // make the locked newer version unavailable, keeping the older version available
    registry_path().join("se/rd/serde").rm_rf();
    Package::new("serde", "0.1.0").publish();
    Package::new("serde", "0.1.1")
        .availability(Package::UNAVAILABLE)
        .publish();

    // Force the next check to see the change to the locked version availability.
    paths::cargo_home().join("registry/index").rm_rf();

    p.cargo("check")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] failed to select a version for the requirement `serde = "^0.1"` (locked to 0.1.1)
  version 0.1.1 is unavailable
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.0.1 ([ROOT]/foo)`
[NOTE] for more information about serde 0.1.1, visit https://crates.io/crates/serde/0.1.1
[HELP] to select a different version, run `cargo update serde@0.1.1`
[HELP] alternatively, change the requirement in Cargo.toml

"#]])
        .run();

    let lockfile = p.read_lockfile();

    // a full update downgrades to the available version
    p.cargo("update")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNGRADING] serde v0.1.1 -> v0.1.0

"#]])
        .run();

    // so does a targeted update of the unavailable version
    p.change_file("Cargo.lock", &lockfile);
    p.cargo("update serde@0.1.1")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[DOWNGRADING] serde v0.1.1 -> v0.1.0

"#]])
        .run();
}

#[cargo_test]
fn update_recursive() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.2.1").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.2.2").dep("log", "0.1").publish();

    p.cargo("update serde:0.2.1 --recursive")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[UPDATING] log v0.1.0 -> v0.1.1
[UPDATING] serde v0.2.1 -> v0.2.2

"#]])
        .run();
}

#[cargo_test]
fn update_aggressive_alias_for_recursive() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.2.1").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.2.2").dep("log", "0.1").publish();

    p.cargo("update serde:0.2.1 --aggressive")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 2 packages to highest compatible versions
[UPDATING] log v0.1.0 -> v0.1.1
[UPDATING] serde v0.2.1 -> v0.2.2

"#]])
        .run();
}

#[cargo_test]
fn update_recursive_conflicts_with_precise() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.2.1").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("check").run();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.2.2").dep("log", "0.1").publish();

    p.cargo("update serde:0.2.1 --precise 0.2.2 --recursive")
        .with_status(1)
        .with_stderr_data(str![[r#"
[ERROR] the argument '--precise <PRECISE>' cannot be used with '--recursive'

Usage: cargo[EXE] update --precise <PRECISE> <SPEC|--package [<SPEC>]>

For more information, try '--help'.

"#]])
        .run();
}

// cargo update should respect its arguments even without a lockfile.
// See issue "Running cargo update without a Cargo.lock ignores arguments"
// at <https://github.com/rust-lang/cargo/issues/6872>.
#[cargo_test]
fn update_precise_first_run() {
    Package::new("serde", "0.1.0").publish();
    Package::new("serde", "0.2.0").publish();
    Package::new("serde", "0.2.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"

                [dependencies]
                serde = "0.2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("update serde --precise 0.2.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[DOWNGRADING] serde v0.2.1 -> v0.2.0

"#]])
        .run();

    // Assert `cargo metadata` shows serde 0.2.0
    p.cargo("metadata")
        .with_stdout_data(
            str![[r#"
{
  "metadata": null,
  "packages": [
    {
      "authors": [],
      "categories": [],
      "default_run": null,
      "dependencies": [
        {
          "features": [],
          "kind": null,
          "name": "serde",
          "optional": false,
          "registry": null,
          "rename": null,
          "req": "^0.2",
          "source": "registry+https://github.com/rust-lang/crates.io-index",
          "target": null,
          "uses_default_features": true
        }
      ],
      "description": null,
      "documentation": null,
      "edition": "2015",
      "features": {},
      "homepage": null,
      "id": "path+[ROOTURL]/foo#bar@0.0.1",
      "keywords": [],
      "license": null,
      "license_file": null,
      "links": null,
      "manifest_path": "[ROOT]/foo/Cargo.toml",
      "metadata": null,
      "name": "bar",
      "publish": null,
      "readme": null,
      "repository": null,
      "rust_version": null,
      "source": null,
      "targets": [
        {
          "crate_types": [
            "lib"
          ],
          "doc": true,
          "doctest": true,
          "edition": "2015",
          "kind": [
            "lib"
          ],
          "name": "bar",
          "src_path": "[ROOT]/foo/src/lib.rs",
          "test": true
        }
      ],
      "version": "0.0.1"
    },
    {
      "authors": [],
      "categories": [],
      "default_run": null,
      "dependencies": [],
      "description": null,
      "documentation": null,
      "edition": "2015",
      "features": {},
      "homepage": null,
      "id": "registry+https://github.com/rust-lang/crates.io-index#serde@0.2.0",
      "keywords": [],
      "license": null,
      "license_file": null,
      "links": null,
      "manifest_path": "[ROOT]/home/.cargo/registry/src/-[HASH]/serde-0.2.0/Cargo.toml",
      "metadata": null,
      "name": "serde",
      "publish": null,
      "readme": null,
      "repository": null,
      "rust_version": null,
      "source": "registry+https://github.com/rust-lang/crates.io-index",
      "targets": [
        {
          "crate_types": [
            "lib"
          ],
          "doc": true,
          "doctest": true,
          "edition": "2015",
          "kind": [
            "lib"
          ],
          "name": "serde",
          "src_path": "[ROOT]/home/.cargo/registry/src/-[HASH]/serde-0.2.0/src/lib.rs",
          "test": true
        }
      ],
      "version": "0.2.0"
    }
  ],
  "resolve": {
    "nodes": [
      {
        "dependencies": [
          "registry+https://github.com/rust-lang/crates.io-index#serde@0.2.0"
        ],
        "deps": [
          {
            "dep_kinds": [
              {
                "kind": null,
                "target": null
              }
            ],
            "name": "serde",
            "pkg": "registry+https://github.com/rust-lang/crates.io-index#serde@0.2.0"
          }
        ],
        "features": [],
        "id": "path+[ROOTURL]/foo#bar@0.0.1"
      },
      {
        "dependencies": [],
        "deps": [],
        "features": [],
        "id": "registry+https://github.com/rust-lang/crates.io-index#serde@0.2.0"
      }
    ],
    "root": "path+[ROOTURL]/foo#bar@0.0.1"
  },
  "target_directory": "[ROOT]/foo/target",
  "build_directory": "[ROOT]/foo/target",
  "version": 1,
  "workspace_default_members": [
    "path+[ROOTURL]/foo#bar@0.0.1"
  ],
  "workspace_members": [
    "path+[ROOTURL]/foo#bar@0.0.1"
  ],
  "workspace_root": "[ROOT]/foo"
}
"#]]
            .is_json(),
        )
        .run();

    p.cargo("update serde --precise 0.2.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index

"#]])
        .run();
}

#[cargo_test]
fn preserve_top_comment() {
    let p = project().file("src/lib.rs", "").build();

    p.cargo("update").run();

    let lockfile = p.read_lockfile();
    assert!(lockfile.starts_with("# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\n"));

    let mut lines = lockfile.lines().collect::<Vec<_>>();
    lines.insert(2, "# some other comment");
    let mut lockfile = lines.join("\n");
    lockfile.push('\n'); // .lines/.join loses the last newline
    println!("saving Cargo.lock contents:\n{}", lockfile);

    p.change_file("Cargo.lock", &lockfile);

    p.cargo("update").run();

    let lockfile2 = p.read_lockfile();
    println!("loaded Cargo.lock contents:\n{}", lockfile2);

    assert_eq!(lockfile, lockfile2);
}

#[cargo_test]
fn dry_run_update() {
    Package::new("log", "0.1.0").publish();
    Package::new("serde", "0.1.0").dep("log", "0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
                log = "0.1"
                foo = { path = "foo" }
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "foo/Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2015"
                authors = []

                [dependencies]
                serde = "0.1"
            "#,
        )
        .file("foo/src/lib.rs", "")
        .build();

    p.cargo("check").run();
    let old_lockfile = p.read_lockfile();

    Package::new("log", "0.1.1").publish();
    Package::new("serde", "0.1.1").dep("log", "0.1").publish();

    p.cargo("update serde --dry-run")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] serde v0.1.0 -> v0.1.1
[NOTE] pass `--verbose` to see 1 unchanged dependency behind latest
[WARNING] not updating lockfile due to dry run

"#]])
        .run();
    let new_lockfile = p.read_lockfile();
    assert_eq!(old_lockfile, new_lockfile)
}

#[cargo_test]
fn workspace_only() {
    let p = project().file("src/main.rs", "fn main() {}").build();
    p.cargo("generate-lockfile").run();
    let lock1 = p.read_lockfile();

    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            authors = []
            version = "0.0.2"
            edition = "2015"
        "#,
    );
    p.cargo("update --workspace").run();
    let lock2 = p.read_lockfile();

    assert_ne!(lock1, lock2);
    assert!(lock1.contains("0.0.1"));
    assert!(lock2.contains("0.0.2"));
    assert!(!lock1.contains("0.0.2"));
    assert!(!lock2.contains("0.0.1"));
}

#[cargo_test]
fn precise_with_build_metadata() {
    // +foo syntax shouldn't be necessary with --precise
    Package::new("bar", "0.1.0+extra-stuff.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                bar = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("generate-lockfile").run();
    Package::new("bar", "0.1.1+extra-stuff.1").publish();
    Package::new("bar", "0.1.2+extra-stuff.2").publish();

    p.cargo("update bar --precise 0.1")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] invalid version format for precise version `0.1`

Caused by:
  unexpected end of input while parsing minor version number

"#]])
        .run();

    p.cargo("update bar --precise 0.1.1+does-not-match")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] no matching package named `bar` found
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.1.0 ([ROOT]/foo)`

"#]])
        .run();

    p.cargo("update bar --precise 0.1.1")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] bar v0.1.0+extra-stuff.0 -> v0.1.1+extra-stuff.1

"#]])
        .run();

    Package::new("bar", "0.1.3").publish();
    p.cargo("update bar --precise 0.1.3+foo")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] no matching package named `bar` found
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.1.0 ([ROOT]/foo)`

"#]])
        .run();

    p.cargo("update bar --precise 0.1.3")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] bar v0.1.1+extra-stuff.1 -> v0.1.3

"#]])
        .run();
}

#[cargo_test]
fn update_only_members_order_one() {
    let git_project = git::new("rustdns", |project| {
        project
            .file("Cargo.toml", &basic_lib_manifest("rustdns"))
            .file("src/lib.rs", "pub fn bar() {}")
    });

    let workspace_toml = format!(
        r#"
[workspace.package]
version = "2.29.8"
edition = "2021"
publish = false

[workspace]
members = [
    "rootcrate",
    "subcrate",
]
resolver = "2"

[workspace.dependencies]
# Internal crates
subcrate = {{ version = "*", path = "./subcrate" }}

# External dependencies
rustdns = {{ version = "0.5.0", default-features = false, git = "{}" }}
                "#,
        git_project.url()
    );
    let p = project()
        .file("Cargo.toml", &workspace_toml)
        .file(
            "rootcrate/Cargo.toml",
            r#"
[package]
name = "rootcrate"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
subcrate.workspace = true
"#,
        )
        .file("rootcrate/src/main.rs", "fn main() {}")
        .file(
            "subcrate/Cargo.toml",
            r#"
[package]
name = "subcrate"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
rustdns.workspace = true
"#,
        )
        .file("subcrate/src/lib.rs", "pub foo() {}")
        .build();

    // First time around we should compile both foo and bar
    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/rustdns`
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
    // Modify a file manually, shouldn't trigger a recompile
    git_project.change_file("src/lib.rs", r#"pub fn bar() { println!("hello!"); }"#);
    // Commit the changes and make sure we don't trigger a recompile because the
    // lock file says not to change
    let repo = git2::Repository::open(&git_project.root()).unwrap();
    git::add(&repo);
    git::commit(&repo);
    p.change_file("Cargo.toml", &workspace_toml.replace("2.29.8", "2.29.81"));

    p.cargo("update -p rootcrate")
        .with_stderr_data(str![[r#"
[LOCKING] 2 packages to highest compatible versions
[UPDATING] rootcrate v2.29.8 ([ROOT]/foo/rootcrate) -> v2.29.81
[UPDATING] subcrate v2.29.8 ([ROOT]/foo/subcrate) -> v2.29.81

"#]])
        .run();
}

#[cargo_test]
fn update_only_members_order_two() {
    let git_project = git::new("rustdns", |project| {
        project
            .file("Cargo.toml", &basic_lib_manifest("rustdns"))
            .file("src/lib.rs", "pub fn bar() {}")
    });

    let workspace_toml = format!(
        r#"
[workspace.package]
version = "2.29.8"
edition = "2021"
publish = false

[workspace]
members = [
    "crate2",
    "crate1",
]
resolver = "2"

[workspace.dependencies]
# Internal crates
crate1 = {{ version = "*", path = "./crate1" }}

# External dependencies
rustdns = {{ version = "0.5.0", default-features = false, git = "{}" }}
                "#,
        git_project.url()
    );
    let p = project()
        .file("Cargo.toml", &workspace_toml)
        .file(
            "crate2/Cargo.toml",
            r#"
[package]
name = "crate2"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
crate1.workspace = true
"#,
        )
        .file("crate2/src/main.rs", "fn main() {}")
        .file(
            "crate1/Cargo.toml",
            r#"
[package]
name = "crate1"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
rustdns.workspace = true
"#,
        )
        .file("crate1/src/lib.rs", "pub foo() {}")
        .build();

    // First time around we should compile both foo and bar
    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/rustdns`
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
    // Modify a file manually, shouldn't trigger a recompile
    git_project.change_file("src/lib.rs", r#"pub fn bar() { println!("hello!"); }"#);
    // Commit the changes and make sure we don't trigger a recompile because the
    // lock file says not to change
    let repo = git2::Repository::open(&git_project.root()).unwrap();
    git::add(&repo);
    git::commit(&repo);
    p.change_file("Cargo.toml", &workspace_toml.replace("2.29.8", "2.29.81"));

    p.cargo("update -p crate2")
        .with_stderr_data(str![[r#"
[LOCKING] 2 packages to highest compatible versions
[UPDATING] crate1 v2.29.8 ([ROOT]/foo/crate1) -> v2.29.81
[UPDATING] crate2 v2.29.8 ([ROOT]/foo/crate2) -> v2.29.81

"#]])
        .run();
}

#[cargo_test]
fn update_only_members_with_workspace() {
    let git_project = git::new("rustdns", |project| {
        project
            .file("Cargo.toml", &basic_lib_manifest("rustdns"))
            .file("src/lib.rs", "pub fn bar() {}")
    });

    let workspace_toml = format!(
        r#"
[workspace.package]
version = "2.29.8"
edition = "2021"
publish = false

[workspace]
members = [
    "crate2",
    "crate1",
]
resolver = "2"

[workspace.dependencies]
# Internal crates
crate1 = {{ version = "*", path = "./crate1" }}

# External dependencies
rustdns = {{ version = "0.5.0", default-features = false, git = "{}" }}
                "#,
        git_project.url()
    );
    let p = project()
        .file("Cargo.toml", &workspace_toml)
        .file(
            "crate2/Cargo.toml",
            r#"
[package]
name = "crate2"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
crate1.workspace = true
"#,
        )
        .file("crate2/src/main.rs", "fn main() {}")
        .file(
            "crate1/Cargo.toml",
            r#"
[package]
name = "crate1"
version.workspace = true
edition.workspace = true
publish.workspace = true

[dependencies]
rustdns.workspace = true
"#,
        )
        .file("crate1/src/lib.rs", "pub foo() {}")
        .build();

    // First time around we should compile both foo and bar
    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/rustdns`
[LOCKING] 1 package to highest compatible version

"#]])
        .run();
    // Modify a file manually, shouldn't trigger a recompile
    git_project.change_file("src/lib.rs", r#"pub fn bar() { println!("hello!"); }"#);
    // Commit the changes and make sure we don't trigger a recompile because the
    // lock file says not to change
    let repo = git2::Repository::open(&git_project.root()).unwrap();
    git::add(&repo);
    git::commit(&repo);
    p.change_file("Cargo.toml", &workspace_toml.replace("2.29.8", "2.29.81"));

    p.cargo("update --workspace")
        .with_stderr_data(str![[r#"
[LOCKING] 2 packages to highest compatible versions
[UPDATING] crate1 v2.29.8 ([ROOT]/foo/crate1) -> v2.29.81
[UPDATING] crate2 v2.29.8 ([ROOT]/foo/crate2) -> v2.29.81

"#]])
        .run();
}

#[cargo_test]
fn update_precise_git_revisions() {
    let (git_project, git_repo) = git::new_repo("git", |p| {
        p.file("Cargo.toml", &basic_lib_manifest("git"))
            .file("src/lib.rs", "")
    });
    let tag_name = "Nazgûl";
    git::tag(&git_repo, tag_name);
    let tag_commit_id = git_repo.head().unwrap().target().unwrap().to_string();

    git_project.change_file("src/lib.rs", "fn f() {}");
    git::add(&git_repo);
    let head_id = git::commit(&git_repo).to_string();
    let short_id = &head_id[..8];
    let url = git_project.url();

    let p = project()
        .file(
            "Cargo.toml",
            &format!(
                r#"
                    [package]
                    name = "foo"
                    version = "0.1.0"
                    edition = "2015"

                    [dependencies]
                    git = {{ git = '{url}' }}
                "#
            ),
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("fetch")
        .with_stderr_data(str![[r#"
[UPDATING] git repository `[ROOTURL]/git`
[LOCKING] 1 package to highest compatible version

"#]])
        .run();

    assert!(p.read_lockfile().contains(&head_id));

    p.cargo("update git --precise")
        .arg(tag_name)
        .with_stderr_data(format!(
            "\
[UPDATING] git repository `[ROOTURL]/git`
[UPDATING] git v0.5.0 ([ROOTURL]/git#[..]) -> #{}
",
            &tag_commit_id[..8],
        ))
        .run();

    assert!(p.read_lockfile().contains(&tag_commit_id));
    assert!(!p.read_lockfile().contains(&head_id));

    p.cargo("update git --precise")
        .arg(short_id)
        .with_stderr_data(format!(
            "\
[UPDATING] git repository `[ROOTURL]/git`
[UPDATING] git v0.5.0 ([ROOTURL]/git[..]) -> #{short_id}
",
        ))
        .run();

    assert!(p.read_lockfile().contains(&head_id));
    assert!(!p.read_lockfile().contains(&tag_commit_id));

    // updating back to tag still requires a git fetch,
    // as the ref may change over time.
    p.cargo("update git --precise")
        .arg(tag_name)
        .with_stderr_data(format!(
            "\
[UPDATING] git repository `[ROOTURL]/git`
[UPDATING] git v0.5.0 ([ROOTURL]/git#[..]) -> #{}
",
            &tag_commit_id[..8],
        ))
        .run();

    assert!(p.read_lockfile().contains(&tag_commit_id));
    assert!(!p.read_lockfile().contains(&head_id));

    // Now make a tag looks like an oid.
    // It requires a git fetch, as the oid cannot be found in preexisting git db.
    let arbitrary_tag: String = "a".repeat(head_id.len());
    git::tag(&git_repo, &arbitrary_tag);

    p.cargo("update git --precise")
        .arg(&arbitrary_tag)
        .with_stderr_data(format!(
            "\
[UPDATING] git repository `[ROOTURL]/git`
[UPDATING] git v0.5.0 ([ROOTURL]/git#[..]) -> #{}
",
            &head_id[..8],
        ))
        .run();

    assert!(p.read_lockfile().contains(&head_id));
    assert!(!p.read_lockfile().contains(&tag_commit_id));
}

#[cargo_test]
fn precise_yanked() {
    Package::new("bar", "0.1.0").publish();
    Package::new("bar", "0.1.1").yanked(true).publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"

                [dependencies]
                bar = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();

    // Use non-yanked version.
    let lockfile = p.read_lockfile();
    assert!(lockfile.contains("\nname = \"bar\"\nversion = \"0.1.0\""));

    p.cargo("update --precise 0.1.1 bar")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[WARNING] selected package `bar@0.1.1` was yanked by the author
 |
 = [HELP] if possible, try a compatible non-yanked version
[UPDATING] bar v0.1.0 -> v0.1.1

"#]])
        .run();

    // Use yanked version.
    let lockfile = p.read_lockfile();
    assert!(lockfile.contains("\nname = \"bar\"\nversion = \"0.1.1\""));
}

#[cargo_test]
fn precise_unavailable() {
    Package::new("bar", "0.1.0").publish();
    Package::new("bar", "0.1.1")
        .availability(Package::UNAVAILABLE)
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"

                [dependencies]
                bar = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .run();

    let lockfile = p.read_lockfile();
    assert!(lockfile.contains("\nname = \"bar\"\nversion = \"0.1.0\""));

    p.cargo("update --precise 0.1.1 bar")
        .arg("-Zversion-availability")
        .masquerade_as_nightly_cargo(&["version-availability"])
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] failed to select a version for the requirement `bar = "^0.1"`
  version 0.1.1 is unavailable
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.0.0 ([ROOT]/foo)`
[NOTE] for more information about bar 0.1.1, visit https://crates.io/crates/bar/0.1.1

"#]])
        .run();

    let lockfile = p.read_lockfile();
    assert!(lockfile.contains("\nname = \"bar\"\nversion = \"0.1.0\""));
}

#[cargo_test]
fn precise_yanked_then_update_all() {
    Package::new("bar", "0.1.0").publish();
    Package::new("bar", "0.1.1").yanked(true).publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"

                [dependencies]
                bar = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();

    p.cargo("update --precise 0.1.1 bar")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[WARNING] selected package `bar@0.1.1` was yanked by the author
 |
 = [HELP] if possible, try a compatible non-yanked version
[UPDATING] bar v0.1.0 -> v0.1.1

"#]])
        .run();

    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "bar"
version = "0.1.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "066d47ecb87b8f5fecfbf8767aab6f6dc392b248d8e7f2c3f3bf547577cdc1b0"

[[package]]
name = "foo"
version = "0.0.0"
dependencies = [
 "bar",
]

"##]],
    );

    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 1 unchanged dependency yanked

"#]])
        .run();

    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "bar"
version = "0.1.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "066d47ecb87b8f5fecfbf8767aab6f6dc392b248d8e7f2c3f3bf547577cdc1b0"

[[package]]
name = "foo"
version = "0.0.0"
dependencies = [
 "bar",
]

"##]],
    );

    p.cargo("update --verbose")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[RUNNING] `git [..] fetch [..]`
From [ROOTURL]/registry
 = [up to date]      HEAD       -> origin/HEAD
[LOCKING] 0 packages to highest compatible versions
[UNCHANGED] bar v0.1.1 (yanked)
[NOTE] to see how you depend on a package, run `cargo tree --invert <dep>@<ver>`

"#]])
        .run();

    // A newer non-yanked version is published.
    Package::new("bar", "0.1.2").publish();

    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] bar v0.1.1 -> v0.1.2

"#]])
        .run();
}

#[cargo_test]
fn precise_yanked_multiple_presence() {
    Package::new("bar", "0.1.0").publish();
    Package::new("bar", "0.1.1").yanked(true).publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"

                [dependencies]
                bar = "0.1"
                baz = { package = "bar", version = "0.1" }
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();

    // Use non-yanked version.
    let lockfile = p.read_lockfile();
    assert!(lockfile.contains("\nname = \"bar\"\nversion = \"0.1.0\""));

    p.cargo("update --precise 0.1.1 bar")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[WARNING] selected package `bar@0.1.1` was yanked by the author
 |
 = [HELP] if possible, try a compatible non-yanked version
[UPDATING] bar v0.1.0 -> v0.1.1

"#]])
        .run();

    // Use yanked version.
    let lockfile = p.read_lockfile();
    assert!(lockfile.contains("\nname = \"bar\"\nversion = \"0.1.1\""));
}

#[cargo_test]
fn update_yanked_transitive_dependency_with_exact_requirement() {
    Package::new("bar", "0.1.0").publish();
    Package::new("bar", "0.1.1").publish();
    Package::new("parent", "0.1.0")
        .dep("bar", "=0.1.1")
        .publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"

                [dependencies]
                parent = "0.1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();

    registry::registry_path().join("3").rm_rf();
    Package::new("bar", "0.1.0").publish();
    Package::new("bar", "0.1.1").yanked(true).publish();

    p.cargo("update bar")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 1 unchanged dependency yanked

"#]])
        .run();
}

/// This pins down today's behavior.
/// Unsure if it is intended or an overlook or a bug.
///
/// When multiple SPECs share the same registry source,
/// only the first SPEC ends up with `--precise` applied to it.
/// Subsequent SPECs are silently ignored.
#[cargo_test]
fn precise_with_multiple_specs() {
    Package::new("itoa", "1.0.0").publish();
    Package::new("itoa", "1.0.18").publish();
    Package::new("ryu", "1.0.0").publish();
    Package::new("ryu", "1.0.20").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2021"

                [dependencies]
                itoa = "1"
                ryu = "1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("generate-lockfile").run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "foo"
version = "0.0.1"
dependencies = [
 "itoa",
 "ryu",
]

[[package]]
name = "itoa"
version = "1.0.18"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "62fcbca7635e9d80f11bbaf7228ecda21ec8a8dda31639ea349d0e8f18cfece5"

[[package]]
name = "ryu"
version = "1.0.20"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6c58775e7766a554ce9276a831ae7bd186a0cefe98e6ca5253adaf81e416a04a"

"##]],
    );

    p.cargo("update -p itoa -p ryu --precise 1.0.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[DOWNGRADING] itoa v1.0.18 -> v1.0.0

"#]])
        .run();

    // First one pinned, second one unchanged.
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "foo"
version = "0.0.1"
dependencies = [
 "itoa",
 "ryu",
]

[[package]]
name = "itoa"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7c663bd72365149245549c8c5f2ea0fd68e7d6bf77e07ff186c251d1ea06eee9"

[[package]]
name = "ryu"
version = "1.0.20"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6c58775e7766a554ce9276a831ae7bd186a0cefe98e6ca5253adaf81e416a04a"

"##]],
    );

    // Reversing the order picks the other one.
    p.cargo("update -p ryu -p itoa --precise 1.0.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] itoa v1.0.0 -> v1.0.18
[DOWNGRADING] ryu v1.0.20 -> v1.0.0

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "foo"
version = "0.0.1"
dependencies = [
 "itoa",
 "ryu",
]

[[package]]
name = "itoa"
version = "1.0.18"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "62fcbca7635e9d80f11bbaf7228ecda21ec8a8dda31639ea349d0e8f18cfece5"

[[package]]
name = "ryu"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "048ad12f2ed919c10236898c0914d92f143f3977c015fde2350b41c29779476f"

"##]],
    );
}

/// This pins down today's behavior.
/// Unsure if it is intended or an overlook or a bug.
///
/// Like [`precise_with_multiple_specs`]
/// but `--precise` only matches one of the two SPECs
#[cargo_test]
fn precise_with_multiple_specs_first_doesnt_match() {
    Package::new("itoa", "1.0.0").publish();
    Package::new("itoa", "1.0.1").publish();
    Package::new("ryu", "2.0.0").publish();
    Package::new("ryu", "2.0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2021"

                [dependencies]
                itoa = "1"
                ryu = "2"
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("generate-lockfile").run();
    let lockfile_before = p.read_lockfile();

    p.cargo("update -p itoa -p ryu --precise 2.0.0")
        .with_status(101)
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[ERROR] no matching package named `itoa` found
location searched: `dummy-registry` index (which is replacing registry `crates-io`)
required by package `foo v0.0.1 ([ROOT]/foo)`

"#]])
        .run();
    // Lockfile unchanged.
    p.assert_file("Cargo.lock", lockfile_before);

    // Reversing the order picks the other one.
    p.cargo("update -p ryu -p itoa --precise 2.0.0")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[DOWNGRADING] ryu v2.0.1 -> v2.0.0

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "foo"
version = "0.0.1"
dependencies = [
 "itoa",
 "ryu",
]

[[package]]
name = "itoa"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5add81e2ddd7af26283315392cde6e57361e43f0546078653d94107cd92df0d8"

[[package]]
name = "ryu"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "abac7d6286c36aa99d7f6691c6802e3d77249866cc4966c8eb49a03945996cf6"

"##]],
    );
}

/// This pins down today's behavior when multiple specs live on different registries
/// Unsure if it is intended or an overlook or a bug.
#[cargo_test]
fn precise_with_multiple_specs_cross_registry() {
    registry::alt_init();
    Package::new("reg", "1.0.0").publish();
    Package::new("reg", "1.0.1").publish();
    Package::new("alt", "1.0.0").alternative(true).publish();
    Package::new("alt", "1.0.1").alternative(true).publish();
    Package::new("reg2", "1.1.0").publish();
    Package::new("reg2", "1.2.0").publish();
    Package::new("alt2", "1.1.0").alternative(true).publish();
    Package::new("alt2", "1.2.0").alternative(true).publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                edition = "2021"

                [dependencies]
                reg = "1"
                alt = { version = "1", registry = "alternative" }
                reg2 = "1"
                alt2 = { version = "1", registry = "alternative" }
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("generate-lockfile").run();

    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "alt"
version = "1.0.1"
source = "registry+[ROOTURL]/alternative-registry"
checksum = "4e902d03b37e49f6758c6f2b7d57c96e458774ba6c2607d480892ebe48b0a293"

[[package]]
name = "alt2"
version = "1.2.0"
source = "registry+[ROOTURL]/alternative-registry"
checksum = "63dab2653af81cc9dd6c4308ed1808f13a219fa3043d8a16f36b4605f8df1293"

[[package]]
name = "foo"
version = "0.0.0"
dependencies = [
 "alt",
 "alt2",
 "reg",
 "reg2",
]

[[package]]
name = "reg"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f2422bba45503c8f60ce4a35b8bb8ed55e8517e5c455883f7128b3363b3ba270"

[[package]]
name = "reg2"
version = "1.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9c18cfe95beecfbe2d462deee1a87483f99d0254edbe80d247178953337ef075"

"##]],
    );

    // Current behavior `--precise` update only what it matches and ignore others.
    p.cargo("update -p reg -p alt -p reg2 -p alt2 --precise 1.0.0")
        .with_stderr_data(str![[r#"
[UPDATING] `alternative` index
[UPDATING] `dummy-registry` index
[DOWNGRADING] alt v1.0.1 (registry `alternative`) -> v1.0.0
[DOWNGRADING] reg v1.0.1 -> v1.0.0

"#]])
        .run();

    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "alt"
version = "1.0.0"
source = "registry+[ROOTURL]/alternative-registry"
checksum = "e93591c223908cfbc49f6026b0b75a6b02d3a0dbd4eb13e48d8f93276373fdea"

[[package]]
name = "alt2"
version = "1.2.0"
source = "registry+[ROOTURL]/alternative-registry"
checksum = "63dab2653af81cc9dd6c4308ed1808f13a219fa3043d8a16f36b4605f8df1293"

[[package]]
name = "foo"
version = "0.0.0"
dependencies = [
 "alt",
 "alt2",
 "reg",
 "reg2",
]

[[package]]
name = "reg"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "c42cf712c9c99776d156b5bedefb8fe76378b89ca550ab4744e7d71e013095f0"

[[package]]
name = "reg2"
version = "1.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9c18cfe95beecfbe2d462deee1a87483f99d0254edbe80d247178953337ef075"

"##]],
    );
}

/// This pins down today's behavior.
/// Unsure if it is intended or an overlook or a bug.
///
/// `[patch]` takes precedence over `--precise`,
/// so `--precise` is a silent no-op.
#[cargo_test]
fn precise_with_patch() {
    Package::new("bar", "1.0.0").publish();
    Package::new("bar", "1.0.1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.0.1"
                edition = "2021"

                [dependencies]
                bar = "1"
            "#,
        )
        .file("src/lib.rs", "")
        .file(
            "bar-patch/Cargo.toml",
            r#"
                [package]
                name = "bar"
                version = "1.0.2"
                edition = "2021"
            "#,
        )
        .file("bar-patch/src/lib.rs", "")
        .build();

    // baseline lockfile
    p.cargo("generate-lockfile").run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "bar"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "a7c6055bfdbbce10824e6ab46111758e93a3b54089a3a14a1f5e9dc4dec1dfcd"

[[package]]
name = "foo"
version = "0.0.1"
dependencies = [
 "bar",
]

"##]],
    );

    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.0.1"
            edition = "2021"

            [dependencies]
            bar = "1"

            [patch.crates-io]
            bar = { path = "bar-patch" }
        "#,
    );

    // patch is applied
    // `--precise` is no-op
    p.cargo("update bar --precise 1.0.0").run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "bar"
version = "1.0.2"

[[package]]
name = "foo"
version = "0.0.1"
dependencies = [
 "bar",
]

"##]],
    );
}

#[cargo_test]
fn report_behind() {
    Package::new("two-ver", "0.1.0").publish();
    Package::new("two-ver", "0.2.0").publish();
    Package::new("pre", "1.0.0-alpha.0").publish();
    Package::new("pre", "1.0.0-alpha.1").publish();
    Package::new("breaking", "0.1.0").publish();
    Package::new("breaking", "0.2.0").publish();
    Package::new("breaking", "0.2.1-alpha.0").publish();
    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"

                [dependencies]
                breaking = "0.1"
                pre = "=1.0.0-alpha.0"
                two-ver = "0.2.0"
                two-ver-one = { version = "0.1.0", package = "two-ver" }
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();
    Package::new("breaking", "0.1.1").publish();

    p.cargo("update --dry-run")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] breaking v0.1.0 -> v0.1.1 (available: v0.2.0)
[NOTE] pass `--verbose` to see 2 unchanged dependencies behind latest
[WARNING] not updating lockfile due to dry run

"#]])
        .run();

    p.cargo("update --dry-run --verbose")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[RUNNING] `git [..] fetch [..]`
From [ROOTURL]/registry
 = [up to date]      HEAD       -> origin/HEAD
[LOCKING] 1 package to highest compatible version
[UPDATING] breaking v0.1.0 -> v0.1.1 (available: v0.2.0)
[UNCHANGED] pre v1.0.0-alpha.0 (available: v1.0.0-alpha.1)
[UNCHANGED] two-ver v0.1.0 (available: v0.2.0)
[NOTE] to see how you depend on a package, run `cargo tree --invert <dep>@<ver>`
[WARNING] not updating lockfile due to dry run

"#]])
        .run();

    p.cargo("update").run();

    p.cargo("update --dry-run")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 3 unchanged dependencies behind latest
[WARNING] not updating lockfile due to dry run

"#]])
        .run();

    p.cargo("update --dry-run --verbose")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[RUNNING] `git [..] fetch [..]`
From [ROOTURL]/registry
 = [up to date]      HEAD       -> origin/HEAD
[LOCKING] 0 packages to highest compatible versions
[UNCHANGED] breaking v0.1.1 (available: v0.2.0)
[UNCHANGED] pre v1.0.0-alpha.0 (available: v1.0.0-alpha.1)
[UNCHANGED] two-ver v0.1.0 (available: v0.2.0)
[NOTE] to see how you depend on a package, run `cargo tree --invert <dep>@<ver>`
[WARNING] not updating lockfile due to dry run

"#]])
        .run();
}

#[cargo_test]
fn update_with_missing_feature() {
    // Attempting to update a package to a version with a missing feature
    // should produce a warning.
    Package::new("bar", "0.1.0").feature("feat1", &[]).publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            bar = {version="0.1", features=["feat1"]}
            "#,
        )
        .file("src/lib.rs", "")
        .build();
    p.cargo("generate-lockfile").run();

    // Publish an update that is missing the feature.
    Package::new("bar", "0.1.1").publish();

    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 1 unchanged dependency behind latest

"#]])
        .run();

    // Publish a fixed version, should not warn.
    Package::new("bar", "0.1.2").feature("feat1", &[]).publish();
    p.cargo("update")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 1 package to highest compatible version
[UPDATING] bar v0.1.0 -> v0.1.2

"#]])
        .run();
}

#[cargo_test]
fn prefixed_v_in_version() {
    Package::new("bar", "1.0.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
        [package]
        name  =  "foo"
        version  =  "0.0.1"
        edition  =  "2015"
        authors  =  []

        [dependencies]
        bar = "1.0.0"
    "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile").run();

    Package::new("bar", "1.0.1").publish();
    p.cargo("update bar --precise v1.0.1")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] the version provided, `v1.0.1` is not a valid SemVer version

[HELP] try changing the version to `1.0.1`

Caused by:
  unexpected character 'v' while parsing major version number

"#]])
        .run();
}

/// Regression test for https://github.com/rust-lang/cargo/issues/5529: Don't change the version
/// of `shared` unnecessarily.
///
/// ```
/// foo
/// ├── shared =0.1.0
/// └── c 1.0.0
///     └── b 1.0.0
///         └── shared >=0.1,<0.3 # Locked to 0.2.0
/// ```
///
/// When `c` gets updated, the version of `shared` that `b` uses should not be updated, to avoid
/// churning the lockfile between different compatible versions.
#[cargo_test]
fn update_preserves_unrelated_dependency_choices() {
    Package::new("shared", "0.1.0").publish();
    Package::new("shared", "0.2.0").publish();
    Package::new("shared", "0.3.0").publish();
    Package::new("b", "1.0.0")
        .dep("shared", ">=0.1, <0.3")
        .publish();
    Package::new("c", "1.0.0").dep("b", "=1.0.0").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                c = "1"
                shared = "=0.1.0"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 4 packages to highest compatible versions
[ADDING] shared v0.1.0 (available: v0.3.0)

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "b"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6815d5ddba1afab27e9a3e223d294b5165ca1c488635d7782d9fa067c9b69ddc"
dependencies = [
 "shared 0.2.0",
]

[[package]]
name = "c"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"
dependencies = [
 "b",
]

[[package]]
name = "foo"
version = "0.1.0"
dependencies = [
 "c",
 "shared 0.1.0",
]

[[package]]
name = "shared"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7229fd816f437ce23e3433bc64e3be727f45cb213facb4eaf6888b8814dfd472"

[[package]]
name = "shared"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "450b41d98bc7d554b97852761912eb0ccc0148d20b1c3a8d8adee1eb8a8c4661"

"##]],
    );

    Package::new("c", "1.0.1").dep("b", "=1.0.0").publish();

    p.cargo("update -p c --precise 1.0.1")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[UPDATING] c v1.0.0 -> v1.0.1
[NOTE] pass `--verbose` to see 1 unchanged dependencies behind latest

"#]])
        .run();

    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "b"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "6815d5ddba1afab27e9a3e223d294b5165ca1c488635d7782d9fa067c9b69ddc"
dependencies = [
 "shared 0.2.0",
]

[[package]]
name = "c"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "[..]"
dependencies = [
 "b",
]

[[package]]
name = "foo"
version = "0.1.0"
dependencies = [
 "c",
 "shared 0.1.0",
]

[[package]]
name = "shared"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "7229fd816f437ce23e3433bc64e3be727f45cb213facb4eaf6888b8814dfd472"

[[package]]
name = "shared"
version = "0.2.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "450b41d98bc7d554b97852761912eb0ccc0148d20b1c3a8d8adee1eb8a8c4661"

"##]],
    );
}

/// Updating a package whose new versions conflict with the preferred version of an unrelated
/// dependency edge.
///
/// ```
/// foo
/// ├── b 1.0.0
/// │   └── shared >=1, <3 # Locked to 1.1.0
/// ├── bar 1.0.0 # The package being updated
/// │   └── shared 1 # Locked to 1.1.0
/// └── d 1.0.0
///     └── shared 2 # Locked to 2.0.0
/// ```
///
/// The new versions of `bar` require `shared 1.5`, so updating `bar` also requires moving `b`'s
/// edge from `shared 1.1.0` to another compatible version (`1.5.0` or `2.0.0`).
#[cargo_test]
fn update_with_conflicting_preferred_dependency() {
    Package::new("shared", "1.1.0").publish();
    Package::new("b", "1.0.0")
        .dep("shared", ">=1, <3")
        .publish();
    Package::new("bar", "1.0.0").dep("shared", "1").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                b = "1"
                bar = "1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 3 packages to highest compatible versions

"#]])
        .run();

    // Later, `shared 2.0.0` is published and `d`, which requires it, is added to the project.
    Package::new("shared", "2.0.0").publish();
    Package::new("d", "1.0.0").dep("shared", "2").publish();
    p.change_file(
        "Cargo.toml",
        r#"
            [package]
            name = "foo"
            version = "0.1.0"
            edition = "2015"

            [dependencies]
            b = "1"
            bar = "1"
            d = "1"
        "#,
    );
    p.cargo("fetch").run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "b"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "949835dc399fa90ab724e71bcbf48e698b52cc0306382d824dabdc6a983499fd"
dependencies = [
 "shared 1.1.0",
]

[[package]]
name = "bar"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2b3a716d182c32149517cd5fc2df788c1b64f63a32586727a4578e263281b71a"
dependencies = [
 "shared 1.1.0",
]

[[package]]
name = "d"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9a6dee46f8e5b467aadbeedcb893996536e8d2aff74c93cc1bf109aecb2c0cd8"
dependencies = [
 "shared 2.0.0",
]

[[package]]
name = "foo"
version = "0.1.0"
dependencies = [
 "b",
 "bar",
 "d",
]

[[package]]
name = "shared"
version = "1.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "30caf82c5fdb1c2f13f50fd6f4bf916d1203e96129dbbaa8f81f51499cc519a1"

[[package]]
name = "shared"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5b7e5a3a91c4925f90efaa88a5a28b5b5883a51145b7382a8b7d6be77d5b2f62"

"##]],
    );

    // Later still, `shared 1.5.0` is published, and new `bar` versions that require it. With more
    // candidates for `bar` (4) than for `b`'s `shared` edge (3), the resolver activates `b`'s edge
    // first.
    Package::new("shared", "1.5.0").publish();
    for patch in 1..=3 {
        Package::new("bar", &format!("1.0.{patch}"))
            .dep("shared", "1.5")
            .publish();
    }

    // FIXME: `bar` is not updated even though a resolution with `bar 1.0.3` exists: The
    // preference for `shared 1.1.0` on `b`'s edge is activated first, and the resolver backtracks
    // on `bar`'s new versions instead of on the preference. `--precise 1.0.3` still works.
    p.cargo("update bar")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 2 unchanged dependencies behind latest

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "b"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "949835dc399fa90ab724e71bcbf48e698b52cc0306382d824dabdc6a983499fd"
dependencies = [
 "shared 1.1.0",
]

[[package]]
name = "bar"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "2b3a716d182c32149517cd5fc2df788c1b64f63a32586727a4578e263281b71a"
dependencies = [
 "shared 1.1.0",
]

[[package]]
name = "d"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "9a6dee46f8e5b467aadbeedcb893996536e8d2aff74c93cc1bf109aecb2c0cd8"
dependencies = [
 "shared 2.0.0",
]

[[package]]
name = "foo"
version = "0.1.0"
dependencies = [
 "b",
 "bar",
 "d",
]

[[package]]
name = "shared"
version = "1.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "30caf82c5fdb1c2f13f50fd6f4bf916d1203e96129dbbaa8f81f51499cc519a1"

[[package]]
name = "shared"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5b7e5a3a91c4925f90efaa88a5a28b5b5883a51145b7382a8b7d6be77d5b2f62"

"##]],
    );
}

/// Updating a package whose new version requires updating its dependency edge too.
///
/// ```
/// foo
/// ├── shared <2.1 # Locked to 2.0.0
/// ├── legacy 1.0.0
/// │   └── shared 1 # Locked to 1.0.0
/// └── tool 1.0.0 # The package being updated
///     └── shared 2 # Locked to 2.0.0
/// ```
///
/// `tool 1.0.1` requires `shared 2.1`, so updating `tool` also requires updating the `foo` edge from
/// `shared 2.0.0` to `shared 1.0.0`.
#[cargo_test]
fn update_requiring_direct_dependency_edge_change() {
    Package::new("shared", "1.0.0").publish();
    Package::new("shared", "2.0.0").publish();
    Package::new("legacy", "1.0.0").dep("shared", "1").publish();
    Package::new("tool", "1.0.0").dep("shared", "2").publish();

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "foo"
                version = "0.1.0"
                edition = "2015"

                [dependencies]
                shared = "<2.1"
                legacy = "1"
                tool = "1"
            "#,
        )
        .file("src/lib.rs", "")
        .build();

    p.cargo("generate-lockfile")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 4 packages to highest compatible versions

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "foo"
version = "0.1.0"
dependencies = [
 "legacy",
 "shared 2.0.0",
 "tool",
]

[[package]]
name = "legacy"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0e3e2497394992bfe17a42907eea29a988843daec188f6c6c379b8bb7c6b9c82"
dependencies = [
 "shared 1.0.0",
]

[[package]]
name = "shared"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f702bf217341d4f4847742feda43be8810cfc4fe79475aa223c425321479e80f"

[[package]]
name = "shared"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5b7e5a3a91c4925f90efaa88a5a28b5b5883a51145b7382a8b7d6be77d5b2f62"

[[package]]
name = "tool"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "11514ff9292d9ee183fbc6d2a6af1a617f0ca9d1819b10e542af15d772459f2e"
dependencies = [
 "shared 2.0.0",
]

"##]],
    );

    // Later, `shared 2.1.0` is published, and a new `tool` version that requires it.
    Package::new("shared", "2.1.0").publish();
    Package::new("tool", "1.0.1").dep("shared", "2.1").publish();

    // TODO: The resolver should update tool here
    p.cargo("update tool")
        .with_stderr_data(str![[r#"
[UPDATING] `dummy-registry` index
[LOCKING] 0 packages to highest compatible versions
[NOTE] pass `--verbose` to see 2 unchanged dependencies behind latest

"#]])
        .run();
    p.assert_file(
        "Cargo.lock",
        str![[r##"
# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "foo"
version = "0.1.0"
dependencies = [
 "legacy",
 "shared 2.0.0",
 "tool",
]

[[package]]
name = "legacy"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0e3e2497394992bfe17a42907eea29a988843daec188f6c6c379b8bb7c6b9c82"
dependencies = [
 "shared 1.0.0",
]

[[package]]
name = "shared"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "f702bf217341d4f4847742feda43be8810cfc4fe79475aa223c425321479e80f"

[[package]]
name = "shared"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "5b7e5a3a91c4925f90efaa88a5a28b5b5883a51145b7382a8b7d6be77d5b2f62"

[[package]]
name = "tool"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "11514ff9292d9ee183fbc6d2a6af1a617f0ca9d1819b10e542af15d772459f2e"
dependencies = [
 "shared 2.0.0",
]

"##]],
    );
}
