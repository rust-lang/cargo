//! Tests for the `cargo login` command.

use std::fs;
use std::path::PathBuf;

use cargo_test_support::paths;
use cargo_test_support::registry::{self, RegistryBuilder};
use cargo_test_support::str;
use cargo_test_support::t;

use crate::prelude::*;
use crate::utils::cargo_process;

const TOKEN: &str = "test-token";
const TOKEN2: &str = "test-token2";
const ORIGINAL_TOKEN: &str = "api-token";

fn credentials_toml() -> PathBuf {
    paths::home().join(".cargo/credentials.toml")
}

fn setup_new_credentials() {
    setup_new_credentials_at(credentials_toml());
}

fn setup_new_credentials_at(config: PathBuf) {
    t!(fs::create_dir_all(config.parent().unwrap()));
    t!(fs::write(
        &config,
        format!(r#"token = "{token}""#, token = ORIGINAL_TOKEN)
    ));
}

/// Asserts whether or not the token is set to the given value for the given registry.
pub fn check_token(expected_token: Option<&str>, registry: Option<&str>) {
    let credentials = credentials_toml();
    assert!(credentials.is_file());

    let contents = fs::read_to_string(&credentials).unwrap();
    let toml: toml::Table = contents.parse().unwrap();

    let actual_token = match registry {
        // A registry has been provided, so check that the token exists in a
        // table for the registry.
        Some(registry) => toml
            .get("registries")
            .and_then(|registries_table| registries_table.get(registry))
            .and_then(|registry_table| match registry_table.get("token") {
                Some(&toml::Value::String(ref token)) => Some(token.as_str().to_string()),
                _ => None,
            }),
        // There is no registry provided, so check the global token instead.
        None => toml
            .get("registry")
            .and_then(|registry_table| registry_table.get("token"))
            .and_then(|v| match v {
                toml::Value::String(token) => Some(token.as_str().to_string()),
                _ => None,
            }),
    };

    match (actual_token, expected_token) {
        (None, None) => {}
        (Some(actual), Some(expected)) => assert_eq!(actual, expected),
        (None, Some(expected)) => {
            panic!("expected `{registry:?}` to be `{expected}`, but was not set")
        }
        (Some(actual), None) => {
            panic!("expected `{registry:?}` to be unset, but was set to `{actual}`")
        }
    }
}

#[cargo_test]
fn registry_credentials() {
    let _alternative = RegistryBuilder::new().alternative().build();
    let _alternative2 = RegistryBuilder::new()
        .alternative_named("alternative2")
        .build();

    setup_new_credentials();

    let reg = "alternative";

    cargo_process("login --registry")
        .arg(reg)
        .with_stdin(TOKEN)
        .run();

    // Ensure that we have not updated the default token
    check_token(Some(ORIGINAL_TOKEN), None);

    // Also ensure that we get the new token for the registry
    check_token(Some(TOKEN), Some(reg));

    let reg2 = "alternative2";
    cargo_process("login --registry")
        .arg(reg2)
        .with_stdin(TOKEN2)
        .run();

    // Ensure not overwriting 1st alternate registry token with
    // 2nd alternate registry token (see rust-lang/cargo#7701).
    check_token(Some(ORIGINAL_TOKEN), None);
    check_token(Some(TOKEN), Some(reg));
    check_token(Some(TOKEN2), Some(reg2));
}

#[cargo_test]
fn empty_login_token() {
    let registry = RegistryBuilder::new()
        .no_configure_registry()
        .no_configure_token()
        .build();
    setup_new_credentials();

    cargo_process("login")
        .replace_crates_io(registry.index_url())
        .with_stdin("\t\n")
        .with_stderr_data(str![[r#"
[UPDATING] crates.io index
[WARNING] `cargo:token` is being used implicitly for registry `crates-io` because no credential provider is configured.
It stores tokens in the `$CARGO_HOME/credentials.toml` file without encryption.
See https://doc.rust-lang.org/1.102.0/cargo/reference/registry-authentication.html#recommended-configuration
please paste the token found on [ROOTURL]/api/me below
[ERROR] credential provider `cargo:token` failed action `login`

Caused by:
  please provide a non-empty token

"#]])
        .with_status(101)
        .run();

    cargo_process("login")
        .replace_crates_io(registry.index_url())
        .with_stdin("")
        .with_stderr_data(str![[r#"
[WARNING] `cargo:token` is being used implicitly for registry `crates-io` because no credential provider is configured.
It stores tokens in the `$CARGO_HOME/credentials.toml` file without encryption.
See https://doc.rust-lang.org/1.102.0/cargo/reference/registry-authentication.html#recommended-configuration
please paste the token found on [ROOTURL]/api/me below
[ERROR] credential provider `cargo:token` failed action `login`

Caused by:
  please provide a non-empty token

"#]])
        .with_status(101)
        .run();

    cargo_process("login")
        .replace_crates_io(registry.index_url())
        .arg("")
        .with_stdin("")
        .with_stderr_data(str![[r#"
[WARNING] `cargo login <token>` is deprecated in favor of reading `<token>` from stdin
[WARNING] `cargo:token` is being used implicitly for registry `crates-io` because no credential provider is configured.
It stores tokens in the `$CARGO_HOME/credentials.toml` file without encryption.
See https://doc.rust-lang.org/1.102.0/cargo/reference/registry-authentication.html#recommended-configuration
[ERROR] credential provider `cargo:token` failed action `login`

Caused by:
  please provide a non-empty token

"#]])
        .with_status(101)
        .run();
}

#[cargo_test]
fn invalid_login_token() {
    let registry = RegistryBuilder::new()
        .no_configure_registry()
        .no_configure_token()
        .build();
    setup_new_credentials();

    fn check(registry: &registry::TestRegistry, stdin: &str, stderr: impl IntoData, status: i32) {
        cargo_process("login")
            .replace_crates_io(registry.index_url())
            .with_stdin(stdin)
            .with_stderr_data(stderr)
            .with_status(status)
            .run();
    }

    let invalid = |stdin: &str| {
        check(
            &registry,
            stdin,
            str![[r#"
[WARNING] `cargo:token` is being used implicitly for registry `crates-io` because no credential provider is configured.
It stores tokens in the `$CARGO_HOME/credentials.toml` file without encryption.
See https://doc.rust-lang.org/1.102.0/cargo/reference/registry-authentication.html#recommended-configuration
[ERROR] credential provider `cargo:token` failed action `login`

Caused by:
  token contains invalid characters.
  Only printable ISO-8859-1 characters are allowed as it is sent in a HTTPS header.

"#]],
            101,
        )
    };
    let valid = |stdin: &str| {
        check(
            &registry,
            stdin,
            str![[r#"
[WARNING] `cargo:token` is being used implicitly for registry `crates-io` because no credential provider is configured.
It stores tokens in the `$CARGO_HOME/credentials.toml` file without encryption.
See https://doc.rust-lang.org/1.102.0/cargo/reference/registry-authentication.html#recommended-configuration
[LOGIN] token for `crates-io` saved

"#]],
            0,
        )
    };

    // Update config.json so that the rest of the tests don't need to care
    // whether or not `Updating` is printed.
    check(
        &registry,
        "test",
        str![[r#"
[UPDATING] crates.io index
[WARNING] `cargo:token` is being used implicitly for registry `crates-io` because no credential provider is configured.
It stores tokens in the `$CARGO_HOME/credentials.toml` file without encryption.
See https://doc.rust-lang.org/1.102.0/cargo/reference/registry-authentication.html#recommended-configuration
[LOGIN] token for `crates-io` saved

"#]],
        0,
    );

    invalid("😄");
    invalid("\u{0016}");
    invalid("\u{0000}");
    invalid("你好");
    valid("foo\tbar");
    valid("foo bar");
    valid(
        r##"!"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\]^_`abcdefghijklmnopqrstuvwxyz{|}~"##,
    );
}

#[cargo_test]
fn login_with_no_cargo_dir() {
    // Create a config in the root directory because `login` requires the
    // index to be updated, and we don't want to hit crates.io.
    let registry = registry::init();
    fs::rename(paths::home().join(".cargo"), paths::root().join(".cargo")).unwrap();
    paths::home().rm_rf();
    cargo_process("login foo -v")
        .replace_crates_io(registry.index_url())
        .run();
    let credentials = fs::read_to_string(credentials_toml()).unwrap();
    assert_eq!(credentials, "[registry]\ntoken = \"foo\"\n");
}

#[cargo_test]
fn login_with_differently_sized_token() {
    // Verify that the configuration file gets properly truncated.
    let registry = registry::init();
    let credentials = credentials_toml();
    fs::remove_file(&credentials).unwrap();
    cargo_process("login lmaolmaolmao -v")
        .replace_crates_io(registry.index_url())
        .run();
    cargo_process("login lmao -v")
        .replace_crates_io(registry.index_url())
        .run();
    cargo_process("login lmaolmaolmao -v")
        .replace_crates_io(registry.index_url())
        .run();
    let credentials = fs::read_to_string(&credentials).unwrap();
    assert_eq!(credentials, "[registry]\ntoken = \"lmaolmaolmao\"\n");
}

#[cargo_test]
fn login_with_token_on_stdin() {
    let registry = registry::init();
    let credentials = credentials_toml();
    fs::remove_file(&credentials).unwrap();
    cargo_process("login lmao -v")
        .replace_crates_io(registry.index_url())
        .run();
    cargo_process("login")
        .replace_crates_io(registry.index_url())
        .with_stdin("some token")
        .run();
    let credentials = fs::read_to_string(&credentials).unwrap();
    assert_eq!(credentials, "[registry]\ntoken = \"some token\"\n");
}

#[cargo_test]
fn default_registry_configured() {
    // When registry.default is set, login should use that one when
    // --registry is not used.
    let _alternative = RegistryBuilder::new().alternative().build();
    let cargo_home = paths::home().join(".cargo");
    cargo_util::paths::append(
        &cargo_home.join("config.toml"),
        br#"
            [registry]
            default = "alternative"
        "#,
    )
    .unwrap();

    cargo_process("login")
        .with_stdin("a-new-token")
        .with_stderr_data(str![[r#"
[UPDATING] `alternative` index
[LOGIN] token for `alternative` saved

"#]])
        .run();

    check_token(None, None);
    check_token(Some("a-new-token"), Some("alternative"));
}
