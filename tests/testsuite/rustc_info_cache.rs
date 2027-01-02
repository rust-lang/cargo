//! Tests for the cache file for the rustc version info.

use std::env;

use cargo_test_support::basic_bin_manifest;
use cargo_test_support::{basic_manifest, project};

use crate::prelude::*;

const MISS: &str = "[..] rustc info cache miss[..]";
const HIT: &str = "[..]rustc info cache hit[..]";
const UPDATE: &str = "[..]updated rustc info cache[..]";

#[cargo_test]
fn rustc_info_cache() {
    let p = project()
        .file("src/main.rs", r#"fn main() { println!("hello"); }"#)
        .build();

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .with_stderr_contains("[..]failed to read rustc info cache[..]")
        .with_stderr_contains(MISS)
        .with_stderr_does_not_contain(HIT)
        .with_stderr_contains(UPDATE)
        .run();

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .with_stderr_contains("[..]reusing existing rustc info cache[..]")
        .with_stderr_contains(HIT)
        .with_stderr_does_not_contain(MISS)
        .with_stderr_does_not_contain(UPDATE)
        .run();

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("CARGO_CACHE_RUSTC_INFO", "0")
        .with_stderr_contains("[..]rustc info cache disabled[..]")
        .with_stderr_does_not_contain(UPDATE)
        .run();

    let other_rustc = {
        let p = project()
            .at("compiler")
            .file("Cargo.toml", &basic_manifest("compiler", "0.1.0"))
            .file(
                "src/main.rs",
                r#"
                    use std::process::Command;
                    use std::env;

                    fn main() {
                        let mut cmd = Command::new("rustc");
                        for arg in env::args_os().skip(1) {
                            cmd.arg(arg);
                        }
                        std::process::exit(cmd.status().unwrap().code().unwrap());
                    }
                "#,
            )
            .build();
        p.cargo("build").run();

        p.root()
            .join("target/debug/compiler")
            .with_extension(env::consts::EXE_EXTENSION)
    };

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC", other_rustc.display().to_string())
        .with_stderr_contains("[..]different compiler, creating new rustc info cache[..]")
        .with_stderr_contains(MISS)
        .with_stderr_does_not_contain(HIT)
        .with_stderr_contains(UPDATE)
        .run();

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC", other_rustc.display().to_string())
        .with_stderr_contains("[..]reusing existing rustc info cache[..]")
        .with_stderr_contains(HIT)
        .with_stderr_does_not_contain(MISS)
        .with_stderr_does_not_contain(UPDATE)
        .run();

    other_rustc.move_into_the_future();

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC", other_rustc.display().to_string())
        .with_stderr_contains("[..]different compiler, creating new rustc info cache[..]")
        .with_stderr_contains(MISS)
        .with_stderr_does_not_contain(HIT)
        .with_stderr_contains(UPDATE)
        .run();

    p.cargo("build")
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC", other_rustc.display().to_string())
        .with_stderr_contains("[..]reusing existing rustc info cache[..]")
        .with_stderr_contains(HIT)
        .with_stderr_does_not_contain(MISS)
        .with_stderr_does_not_contain(UPDATE)
        .run();
}

#[cargo_test]
fn rustc_info_cache_with_wrappers() {
    let wrapper_project = project()
        .at("wrapper")
        .file("Cargo.toml", &basic_bin_manifest("wrapper"))
        .file("src/main.rs", r#"fn main() { }"#)
        .build();
    let wrapper = wrapper_project.bin("wrapper");

    let p = project()
        .file(
            "Cargo.toml",
            r#"
                [package]
                name = "test"
                version = "0.0.0"
                authors = []
                [workspace]
            "#,
        )
        .file("src/main.rs", r#"fn main() { println!("hello"); }"#)
        .build();

    for &wrapper_env in ["RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"].iter() {
        p.cargo("clean").with_status(0).run();
        wrapper_project.change_file(
            "src/main.rs",
            r#"
            fn main() {
                let mut args = std::env::args_os();
                let _me = args.next().unwrap();
                let rustc = args.next().unwrap();
                let status = std::process::Command::new(rustc).args(args).status().unwrap();
                std::process::exit(if status.success() { 0 } else { 1 })
            }
            "#,
        );
        wrapper_project.cargo("build").with_status(0).run();

        p.cargo("build")
            .env("CARGO_LOG", "cargo::util::rustc=debug")
            .env(wrapper_env, &wrapper)
            .with_stderr_contains("[..]failed to read rustc info cache[..]")
            .with_stderr_contains(MISS)
            .with_stderr_contains(UPDATE)
            .with_stderr_does_not_contain(HIT)
            .with_status(0)
            .run();
        p.cargo("build")
            .env("CARGO_LOG", "cargo::util::rustc=debug")
            .env(wrapper_env, &wrapper)
            .with_stderr_contains("[..]reusing existing rustc info cache[..]")
            .with_stderr_contains(HIT)
            .with_stderr_does_not_contain(UPDATE)
            .with_stderr_does_not_contain(MISS)
            .with_status(0)
            .run();

        wrapper_project.change_file("src/main.rs", r#"fn main() { panic!() }"#);
        wrapper_project.cargo("build").with_status(0).run();

        p.cargo("build")
            .env("CARGO_LOG", "cargo::util::rustc=debug")
            .env(wrapper_env, &wrapper)
            .with_stderr_contains("[..]different compiler, creating new rustc info cache[..]")
            .with_stderr_contains(MISS)
            .with_stderr_contains(UPDATE)
            .with_stderr_does_not_contain(HIT)
            .with_status(101)
            .run();
        p.cargo("build")
            .env("CARGO_LOG", "cargo::util::rustc=debug")
            .env(wrapper_env, &wrapper)
            .with_stderr_contains("[..]reusing existing rustc info cache[..]")
            .with_stderr_contains(HIT)
            .with_stderr_does_not_contain(UPDATE)
            .with_stderr_does_not_contain(MISS)
            .with_status(101)
            .run();
    }
}

#[cargo_test]
fn rustc_info_cache_target_spec_json() {
    let spec_output = std::process::Command::new("rustc")
        .arg("--print=target-spec-json")
        .arg("-Zunstable-options")
        .env("RUSTC_BOOTSTRAP", "1")
        .output()
        .expect("failed to query host target-spec-json");
    assert!(
        spec_output.status.success(),
        "rustc --print=target-spec-json failed: {}",
        String::from_utf8_lossy(&spec_output.stderr)
    );
    let target_spec_json = String::from_utf8(spec_output.stdout).unwrap();

    let p = project()
        .file("src/lib.rs", "")
        .file("custom-target.json", &target_spec_json)
        // `cargo tree` does not create `target/` on its own, so create it so
        // `.rustc_info.json` can be persisted.
        .file("target/.keep", "")
        .build();

    // 1. First run: cache miss for --print=target-spec-json.
    p.cargo("tree -Zbuild-std=core -Zjson-target-spec --target custom-target.json")
        .masquerade_as_nightly_cargo(&["build-std", "json-target-spec"])
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC_BOOTSTRAP", "1")
        .with_stderr_contains("[..]running [..]--print=target-spec-json[..]")
        .with_stderr_contains(MISS)
        .with_stderr_contains(UPDATE)
        .run();

    // 2. Second identical run: cache hit, no --print=target-spec-json invocation.
    p.cargo("tree -Zbuild-std=core -Zjson-target-spec --target custom-target.json")
        .masquerade_as_nightly_cargo(&["build-std", "json-target-spec"])
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC_BOOTSTRAP", "1")
        .with_stderr_contains("[..]reusing existing rustc info cache[..]")
        .with_stderr_contains(HIT)
        .with_stderr_does_not_contain("--print=target-spec-json")
        .with_stderr_does_not_contain(MISS)
        .with_stderr_does_not_contain(UPDATE)
        .run();

    // 3. Toggling RUSTC_BOOTSTRAP invalidates the target-spec-json cache entry.
    p.cargo("tree -Zbuild-std=core -Zjson-target-spec --target custom-target.json")
        .masquerade_as_nightly_cargo(&["build-std", "json-target-spec"])
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC_BOOTSTRAP", "0")
        .with_stderr_contains("[..]running [..]--print=target-spec-json[..]")
        .with_stderr_contains(MISS)
        .with_stderr_contains(UPDATE)
        .run();

    // 4. Repeating with RUSTC_BOOTSTRAP=0 hits the cache.
    p.cargo("tree -Zbuild-std=core -Zjson-target-spec --target custom-target.json")
        .masquerade_as_nightly_cargo(&["build-std", "json-target-spec"])
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC_BOOTSTRAP", "0")
        .with_stderr_contains(HIT)
        .with_stderr_does_not_contain("--print=target-spec-json")
        .with_stderr_does_not_contain(MISS)
        .with_stderr_does_not_contain(UPDATE)
        .run();

    // 5. Editing the custom target spec JSON file invalidates the cache entry.
    p.change_file("custom-target.json", &format!("{target_spec_json}\n"));
    p.cargo("tree -Zbuild-std=core -Zjson-target-spec --target custom-target.json")
        .masquerade_as_nightly_cargo(&["build-std", "json-target-spec"])
        .env("CARGO_LOG", "cargo::util::rustc=debug")
        .env("RUSTC_BOOTSTRAP", "1")
        .with_stderr_contains("[..]running [..]--print=target-spec-json[..]")
        .with_stderr_contains(MISS)
        .with_stderr_contains(UPDATE)
        .run();
}
