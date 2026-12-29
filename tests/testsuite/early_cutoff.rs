//! Tests for `-Z early-cutoff`.

use crate::prelude::*;
use cargo_test_support::{Execs, Project, ProjectBuilder, basic_manifest, project, str};

fn cutoff(p: &Project, command: &str) -> Execs {
    let mut cmd = p.cargo(command);
    cmd.args(&["-Z", "early-cutoff"])
        .masquerade_as_nightly_cargo(&["early-cutoff"]);
    cmd
}

// Match the entire output so an extra rebuild also fails the test.
fn expect_units(mut cmd: Execs, action: &str, packages: &[&str]) {
    let mut expected = String::new();
    for name in packages {
        expected.push_str(&format!("[{action}] {name} v0.1.0 ([ROOT]/foo/{name})\n"));
    }
    expected.push_str(
        "[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s\n",
    );
    cmd.with_stderr_data(expected).run();
}

fn workspace(members: &[&str]) -> ProjectBuilder {
    project().file(
        "Cargo.toml",
        &format!("[workspace]\nmembers = {members:?}\nresolver = '2'\n"),
    )
}

fn dependent(name: &str, dep: &str) -> String {
    format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2021"

[dependencies]
{dep} = {{ path = "../{dep}" }}
"#
    )
}

const A: &str = "pub fn val() -> i32 { 1 }";
const B: &str = "pub fn call_a() -> i32 { a::val() }";

fn chain(root: &str) -> ProjectBuilder {
    // Cargo includes path dependencies as workspace members.
    workspace(&[root])
        .file("a/Cargo.toml", &basic_manifest("a", "0.1.0"))
        .file("a/src/lib.rs", A)
        .file("b/Cargo.toml", &dependent("b", "a"))
        .file("b/src/lib.rs", B)
}

fn abc_workspace() -> Project {
    chain("c")
        .file("c/Cargo.toml", &dependent("c", "b"))
        .file(
            "c/src/main.rs",
            r#"fn main() { println!("{}", b::call_a()); }"#,
        )
        .build()
}

#[cargo_test]
fn check_skips_downstream_when_rmeta_unchanged() {
    let p = abc_workspace();
    let check =
        |packages: &[&str]| expect_units(cutoff(&p, "check --workspace"), "CHECKING", packages);
    check(&["a", "b", "c"]);

    // Change the mtime while keeping the metadata identical.
    p.change_file("a/src/lib.rs", A);

    check(&["a"]);
    check(&[]);
}

#[cargo_test]
fn build_skips_intermediate_lib_but_relinks_bin() {
    let p = abc_workspace();
    let build =
        |packages: &[&str]| expect_units(cutoff(&p, "build --workspace"), "COMPILING", packages);
    build(&["a", "b", "c"]);

    // Only the binary needs the new rlib.
    p.change_file("a/src/lib.rs", A);

    build(&["a", "c"]);
    build(&[]);

    // The binary must execute the new code.
    p.change_file("a/src/lib.rs", "pub fn val() -> i32 { 2 }\n");

    cutoff(&p, "run -p c").with_stdout_data("2\n").run();
}

#[cargo_test]
fn signature_change_rebuilds_downstream_and_catches_errors() {
    let p = chain("b").build();

    cutoff(&p, "check --workspace").run();

    // Breaking public signature changes `.rmeta`, so `b` must rebuild and fail.
    p.change_file("a/src/lib.rs", "pub fn val(x: i32) -> i32 { x }\n");

    cutoff(&p, "check --workspace")
        .with_status(101)
        .with_stderr_data(str![[r#"
[CHECKING] a v0.1.0 ([ROOT]/foo/a)
[CHECKING] b v0.1.0 ([ROOT]/foo/b)
error[E0061]: this function takes 1 argument but 0 arguments were supplied
...
[ERROR] could not compile `b` (lib) due to 1 previous error

"#]])
        .run();
}

#[cargo_test]
fn local_edit_rebuilds_even_when_dependency_metadata_is_unchanged() {
    let p = chain("b").build();
    cutoff(&p, "check --workspace").run();

    p.change_file("a/src/lib.rs", A);
    p.change_file("b/src/lib.rs", "pub fn call_a() -> i32 { a::val() + 1 }");
    expect_units(cutoff(&p, "check --workspace"), "CHECKING", &["a", "b"]);
}

#[cargo_test]
fn disabled_without_flag() {
    let p = chain("b").build();

    p.cargo("check --workspace").run();
    p.change_file("a/src/lib.rs", A);

    // Without `-Z early-cutoff`, `b` must still be rechecked.
    expect_units(p.cargo("check --workspace"), "CHECKING", &["a", "b"]);
}

#[cargo_test]
fn test_target_still_relinks_and_noop_rebuilds_zero() {
    let p = chain("b")
        .file(
            "b/src/lib.rs",
            r#"
                pub fn call_a() -> i32 { a::val() }
                #[test]
                fn it_works() { assert_eq!(call_a(), 1); }
            "#,
        )
        .build();

    cutoff(&p, "test --no-run -p b").run();

    // The test binary must relink even with identical metadata.
    p.change_file("a/src/lib.rs", A);

    cutoff(&p, "test --no-run -p b")
        .with_stderr_data(str![[r#"
[COMPILING] a v0.1.0 ([ROOT]/foo/a)
[COMPILING] b v0.1.0 ([ROOT]/foo/b)
[FINISHED] `test` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/lib.rs (target/debug/build/b/[HASH]/out/b-[HASH][EXE])

"#]])
        .run();

    cutoff(&p, "test --no-run -p b")
        .with_stderr_data(str![[r#"
[FINISHED] `test` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s
[EXECUTABLE] unittests src/lib.rs (target/debug/build/b/[HASH]/out/b-[HASH][EXE])

"#]])
        .run();
}

#[cargo_test]
fn nightly_gate() {
    let p = project().file("src/lib.rs", "").build();

    p.cargo("check -Z early-cutoff")
        .with_status(101)
        .with_stderr_data(str![[r#"
[ERROR] the `-Z` flag is only accepted on the nightly channel of Cargo, but this is the `stable` channel
See https://doc.rust-lang.org/book/appendix-07-nightly-rust.html for more information about Rust release channels.

"#]])
        .run();
}

#[cargo_test]
fn cross_invocation_signature_change_does_not_cutoff() {
    let p = chain("b").build();

    cutoff(&p, "check --workspace").run();

    // Break `a`'s public signature and rebuild ONLY `a` in a separate invocation.
    // Keep the nightly channel consistent so `dev` debuginfo does not flip between runs.
    p.change_file("a/src/lib.rs", "pub fn val(x: i32) -> i32 { x }\n");
    p.cargo("check -p a")
        .masquerade_as_nightly_cargo(&["early-cutoff"])
        .run();

    // On the next workspace check, `a` is already Fresh with a newer mtime than `b`.
    // Early cutoff must fail closed and rebuild `b` (catching E0061) instead of skipping it.
    cutoff(&p, "check --workspace")
        .with_status(101)
        .with_stderr_data(str![[r#"
[CHECKING] b v0.1.0 ([ROOT]/foo/b)
error[E0061]: this function takes 1 argument but 0 arguments were supplied
...
[ERROR] could not compile `b` (lib) due to 1 previous error

"#]])
        .run();
}

#[cargo_test]
fn cross_invocation_sig_change_then_stale_same_rmeta_does_not_cutoff() {
    let p = chain("b").build();

    cutoff(&p, "check --workspace").run();

    // Break `a`'s public signature and rebuild ONLY `a`, moving `a`'s timestamp past `b`'s.
    const BROKEN_A: &str = "pub fn val(x: i32) -> i32 { x }\n";
    p.change_file("a/src/lib.rs", BROKEN_A);
    cutoff(&p, "check -p a").run();

    // Touch `a` again so `a` is stale in the next build while producing the exact same `.rmeta`
    // as the previous `check -p a` invocation.
    p.change_file("a/src/lib.rs", BROKEN_A);

    // Even though `a` rebuilds with unchanged `.rmeta` relative to `check -p a`,
    // `a` was already newer than `b` before this build, so `b` must rebuild and fail with E0061.
    cutoff(&p, "check --workspace")
        .with_status(101)
        .with_stderr_data(str![[r#"
[CHECKING] a v0.1.0 ([ROOT]/foo/a)
[CHECKING] b v0.1.0 ([ROOT]/foo/b)
error[E0061]: this function takes 1 argument but 0 arguments were supplied
...
[ERROR] could not compile `b` (lib) due to 1 previous error

"#]])
        .run();
}

#[cargo_test]
fn truncated_fingerprint_fails_closed() {
    let p = chain("b").build();

    cutoff(&p, "check --workspace").run();

    // Simulate a previous interrupted/failed build that truncated `b`'s fingerprint file.
    let pattern = p.build_dir().join("debug/build/b/*/fingerprint/lib-b");
    let fp = p.glob(pattern).next().unwrap().unwrap();
    std::fs::write(fp, b"").unwrap();

    // The empty fingerprint forces a rebuild even with identical metadata.
    p.change_file("a/src/lib.rs", A);

    expect_units(cutoff(&p, "check --workspace"), "CHECKING", &["a", "b"]);
}

#[cargo_test]
fn build_script_rerun_fails_closed() {
    let p = project()
        .file("Cargo.toml", &basic_manifest("a", "0.1.0"))
        .file(
            "build.rs",
            r#"
                fn main() {
                    println!("cargo::rerun-if-changed=input.txt");
                    println!("cargo::rustc-check-cfg=cfg(fail_check)");
                    if std::fs::read_to_string("input.txt").unwrap().trim() == "fail" {
                        println!("cargo::rustc-cfg=fail_check");
                    }
                }
            "#,
        )
        .file("input.txt", "ok\n")
        .file(
            "src/lib.rs",
            r#"
                #[cfg(fail_check)]
                compile_error!("build script triggered");
                pub fn val() -> i32 { 1 }
            "#,
        )
        .build();

    cutoff(&p, "check").run();

    // Changing `input.txt` reruns `build.rs`; `a` (lib) must not be cut off.
    p.change_file("input.txt", "fail\n");

    cutoff(&p, "check")
        .with_status(101)
        .with_stderr_data(str![[r#"
[COMPILING] a v0.1.0 ([ROOT]/foo)
[ERROR] build script triggered
...
[ERROR] could not compile `a` (lib) due to 1 previous error

"#]])
        .run();
}

#[cargo_test]
fn proc_macro_rebuild_fails_closed() {
    const MACRO: &str = r#"
        extern crate proc_macro;
        use proc_macro::TokenStream;
        #[proc_macro]
        pub fn answer(_: TokenStream) -> TokenStream {
            "1".parse().unwrap()
        }
    "#;
    let p = workspace(&["user"])
        .file(
            "pm/Cargo.toml",
            r#"
            [package]
            name = "pm"
            version = "0.1.0"
            edition = "2021"
            [lib]
            proc-macro = true
        "#,
        )
        .file("pm/src/lib.rs", MACRO)
        .file("user/Cargo.toml", &dependent("user", "pm"))
        .file("user/src/lib.rs", "pub fn val() -> i32 { pm::answer!() }")
        .build();

    cutoff(&p, "check --workspace").run();

    // Rebuilding the proc-macro must always recheck downstream `user`.
    p.change_file("pm/src/lib.rs", MACRO);

    cutoff(&p, "check --workspace")
        .with_stderr_data(str![[r#"
[COMPILING] pm v0.1.0 ([ROOT]/foo/pm)
[CHECKING] user v0.1.0 ([ROOT]/foo/user)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]])
        .run();
}

#[cargo_test]
fn dylib_and_cdylib_still_relink() {
    let p = workspace(&["d", "cd"])
        .file("a/Cargo.toml", &basic_manifest("a", "0.1.0"))
        .file("a/src/lib.rs", A)
        .file(
            "d/Cargo.toml",
            &(dependent("d", "a") + "[lib]\ncrate-type = ['dylib']"),
        )
        .file("d/src/lib.rs", B)
        .file(
            "cd/Cargo.toml",
            &(dependent("cd", "a") + "[lib]\ncrate-type = ['cdylib']"),
        )
        .file(
            "cd/src/lib.rs",
            r#"#[no_mangle] pub extern "C" fn call_a() -> i32 { a::val() }"#,
        )
        .build();

    cutoff(&p, "build --workspace").run();

    // Both library types need upstream objects.
    p.change_file("a/src/lib.rs", A);

    cutoff(&p, "build --workspace")
        .with_stderr_data(
            str![[r#"
[COMPILING] a v0.1.0 ([ROOT]/foo/a)
[COMPILING] d v0.1.0 ([ROOT]/foo/d)
[COMPILING] cd v0.1.0 ([ROOT]/foo/cd)
[FINISHED] `dev` profile [unoptimized + [..] debuginfo] target(s) in [ELAPSED]s

"#]]
            .unordered(),
        )
        .run();
}
