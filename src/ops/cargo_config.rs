//! Implementation of `cargo config` subcommand.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use anyhow::{Error, bail, format_err};
use serde_json::json;

use crate::context::{ConfigKey, ConfigValue as CV, Definition, GlobalContext, Scope};
use crate::util::errors::CargoResult;
use crate::{drop_eprintln, drop_println};

pub enum ConfigFormat {
    Toml,
    Json,
    JsonValue,
}

impl ConfigFormat {
    /// For clap.
    pub const POSSIBLE_VALUES: [&'static str; 3] = ["toml", "json", "json-value"];
}

impl FromStr for ConfigFormat {
    type Err = Error;
    fn from_str(s: &str) -> CargoResult<Self> {
        match s {
            "toml" => Ok(ConfigFormat::Toml),
            "json" => Ok(ConfigFormat::Json),
            "json-value" => Ok(ConfigFormat::JsonValue),
            f => bail!("unknown config format `{}`", f),
        }
    }
}

impl fmt::Display for ConfigFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            ConfigFormat::Toml => write!(f, "toml"),
            ConfigFormat::Json => write!(f, "json"),
            ConfigFormat::JsonValue => write!(f, "json-value"),
        }
    }
}

#[derive(Clone, Copy)]
pub enum ConfigScope {
    User,
    Local,
}

impl ConfigScope {
    /// For clap.
    pub const POSSIBLE_VALUES: [&'static str; 2] = ["user", "local"];

    fn into_scope(self) -> Scope {
        match self {
            ConfigScope::User => Scope::User,
            ConfigScope::Local => Scope::Local,
        }
    }
}

impl FromStr for ConfigScope {
    type Err = Error;
    fn from_str(s: &str) -> CargoResult<Self> {
        match s {
            "user" => Ok(ConfigScope::User),
            "local" => Ok(ConfigScope::Local),
            s => bail!("unknown config scope `{}`", s),
        }
    }
}

impl fmt::Display for ConfigScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            ConfigScope::User => write!(f, "user"),
            ConfigScope::Local => write!(f, "local"),
        }
    }
}

/// Options for `cargo config get`.
pub struct GetOptions<'a> {
    pub key: Option<&'a str>,
    pub format: ConfigFormat,
    pub show_origin: bool,
    pub merged: bool,
}

/// Options for `cargo config list`.
pub struct ListOptions {
    pub scope: Option<ConfigScope>,
}

pub fn get(gctx: &GlobalContext, opts: &GetOptions<'_>) -> CargoResult<()> {
    if opts.show_origin && !matches!(opts.format, ConfigFormat::Toml) {
        bail!(
            "the `{}` format does not support --show-origin, try the `toml` format instead",
            opts.format
        );
    }
    let key = match opts.key {
        Some(key) => key.parse()?,
        None => ConfigKey::new(),
    };
    if opts.merged {
        let cv = gctx
            .get_cv_with_env(&key)?
            .ok_or_else(|| format_err!("config value `{}` is not set", key))?;
        match opts.format {
            ConfigFormat::Toml => print_toml(gctx, opts.show_origin, &key, &cv),
            ConfigFormat::Json => print_json(gctx, &key, &cv, true),
            ConfigFormat::JsonValue => print_json(gctx, &key, &cv, false),
        }
        if let Some(env) = maybe_env(gctx, &key, &cv) {
            match opts.format {
                ConfigFormat::Toml => print_toml_env(gctx, &env),
                ConfigFormat::Json | ConfigFormat::JsonValue => print_json_env(gctx, &env),
            }
        }
    } else {
        match &opts.format {
            ConfigFormat::Toml => print_toml_unmerged(
                gctx,
                &key,
                UnmergedOptions {
                    show_origin: opts.show_origin,
                    show_scope: false,
                    skip_empty: false,
                    scope: None,
                },
            )?,
            format => bail!(
                "the `{}` format does not support --merged=no, try the `toml` format instead",
                format
            ),
        }
    }
    Ok(())
}

/// Prints unmerged configuration values for `cargo config list`.
pub fn list(gctx: &GlobalContext, opts: &ListOptions) -> CargoResult<()> {
    print_toml_unmerged(
        gctx,
        &ConfigKey::new(),
        UnmergedOptions {
            show_origin: true,
            // Omit the scope label when `--scope` already fixes it.
            show_scope: opts.scope.is_none(),
            skip_empty: true,
            scope: opts.scope.map(ConfigScope::into_scope),
        },
    )
}

/// Checks for environment variables that might be used.
fn maybe_env<'gctx>(
    gctx: &'gctx GlobalContext,
    key: &ConfigKey,
    cv: &CV,
) -> Option<Vec<(&'gctx str, &'gctx str)>> {
    // Only fetching a table is unable to load env values. Leaf entries should
    // work properly.
    match cv {
        CV::Table(_map, _def) => {}
        _ => return None,
    }
    let mut env: Vec<_> = gctx
        .env()
        .filter(|(env_key, _val)| env_key.starts_with(&format!("{}_", key.as_env_key())))
        .collect();
    env.sort_by_key(|x| x.0);
    if env.is_empty() { None } else { Some(env) }
}

fn print_toml(gctx: &GlobalContext, show_origin: bool, key: &ConfigKey, cv: &CV) {
    let origin = |def: &Definition| -> String {
        if !show_origin {
            return "".to_string();
        }
        format!(" # {}", def)
    };

    fn cv_to_toml(cv: &CV) -> toml_edit::Value {
        match cv {
            CV::String(s, _) => toml_edit::Value::from(s.as_str()),
            CV::Integer(i, _) => toml_edit::Value::from(*i),
            CV::Boolean(b, _) => toml_edit::Value::from(*b),
            CV::List(l, _) => toml_edit::Value::from_iter(l.iter().map(cv_to_toml)),
            CV::Table(t, _) => toml_edit::Value::from_iter({
                let mut t: Vec<_> = t.iter().collect();
                t.sort_by_key(|t| t.0);
                t.into_iter().map(|(k, v)| (k, cv_to_toml(v)))
            }),
        }
    }

    match cv {
        CV::Boolean(val, def) => drop_println!(gctx, "{} = {}{}", key, val, origin(def)),
        CV::Integer(val, def) => drop_println!(gctx, "{} = {}{}", key, val, origin(def)),
        CV::String(val, def) => drop_println!(
            gctx,
            "{} = {}{}",
            key,
            toml_edit::Value::from(val),
            origin(def)
        ),
        CV::List(vals, _def) => {
            if show_origin {
                drop_println!(gctx, "{} = [", key);
                for cv in vals {
                    let val = cv_to_toml(cv);
                    let def = cv.definition();
                    drop_println!(gctx, "    {val}, # {def}");
                }
                drop_println!(gctx, "]");
            } else {
                let vals: toml_edit::Array = vals.iter().map(cv_to_toml).collect();
                drop_println!(gctx, "{} = {}", key, vals);
            }
        }
        CV::Table(table, _def) => {
            let mut key_vals: Vec<_> = table.iter().collect();
            key_vals.sort_by(|a, b| a.0.cmp(b.0));
            for (table_key, val) in key_vals {
                let mut subkey = key.clone();
                // push or push_sensitive shouldn't matter here, since this is
                // not dealing with environment variables.
                subkey.push(table_key);
                print_toml(gctx, show_origin, &subkey, val);
            }
        }
    }
}

fn print_toml_env(gctx: &GlobalContext, env: &[(&str, &str)]) {
    drop_println!(
        gctx,
        "# The following environment variables may affect the loaded values."
    );
    for (env_key, env_value) in env {
        let val = shell_escape::escape(Cow::Borrowed(env_value));
        drop_println!(gctx, "# {}={}", env_key, val);
    }
}

fn print_json_env(gctx: &GlobalContext, env: &[(&str, &str)]) {
    drop_eprintln!(
        gctx,
        "note: The following environment variables may affect the loaded values."
    );
    for (env_key, env_value) in env {
        let val = shell_escape::escape(Cow::Borrowed(env_value));
        drop_eprintln!(gctx, "{}={}", env_key, val);
    }
}

fn print_json(gctx: &GlobalContext, key: &ConfigKey, cv: &CV, include_key: bool) {
    let json_value = if key.is_root() || !include_key {
        cv_to_json(cv)
    } else {
        let mut parts: Vec<_> = key.parts().collect();
        let last_part = parts.pop().unwrap();
        let mut root_table = json!({});
        // Create a JSON object with nested keys up to the value being displayed.
        let mut table = &mut root_table;
        for part in parts {
            table[part] = json!({});
            table = table.get_mut(part).unwrap();
        }
        table[last_part] = cv_to_json(cv);
        root_table
    };
    drop_println!(gctx, "{}", serde_json::to_string(&json_value).unwrap());

    // Helper for recursively converting a CV to JSON.
    fn cv_to_json(cv: &CV) -> serde_json::Value {
        match cv {
            CV::Boolean(val, _def) => json!(val),
            CV::Integer(val, _def) => json!(val),
            CV::String(val, _def) => json!(val),
            CV::List(vals, _def) => {
                let jvals: Vec<_> = vals.iter().map(cv_to_json).collect();
                json!(jvals)
            }
            CV::Table(map, _def) => {
                let mut table = json!({});
                for (key, val) in map {
                    table[key] = cv_to_json(val);
                }
                table
            }
        }
    }
}

struct UnmergedOptions {
    show_origin: bool,
    show_scope: bool,
    skip_empty: bool,
    scope: Option<Scope>,
}

fn print_toml_unmerged(
    gctx: &GlobalContext,
    key: &ConfigKey,
    opts: UnmergedOptions,
) -> CargoResult<()> {
    fn has_printable_value(cv: &CV) -> bool {
        match cv {
            CV::Table(table, _) => table.values().any(has_printable_value),
            CV::Boolean(..) | CV::Integer(..) | CV::String(..) | CV::List(..) => true,
        }
    }

    let print_table = |def: &Definition, cv: &CV| {
        if opts.skip_empty && !has_printable_value(cv) {
            return;
        }
        let prefix = if opts.show_scope {
            match def.scope() {
                Scope::User => "user: ",
                Scope::Local => "local: ",
                Scope::Cli | Scope::Environment | Scope::BuiltIn => "",
            }
        } else {
            ""
        };
        drop_println!(gctx, "# {prefix}{def}");
        print_toml(gctx, opts.show_origin, &ConfigKey::new(), cv);
        drop_println!(gctx, "");
    };
    // This removes entries from the given CV so that all that remains is the
    // given key. Returns false if no entries were found.
    fn trim_cv(mut cv: &mut CV, key: &ConfigKey) -> CargoResult<bool> {
        for (i, part) in key.parts().enumerate() {
            match cv {
                CV::Table(map, _def) => {
                    map.retain(|key, _value| key == part);
                    match map.get_mut(part) {
                        Some(val) => cv = val,
                        None => return Ok(false),
                    }
                }
                _ => {
                    let mut key_so_far = ConfigKey::new();
                    for part in key.parts().take(i) {
                        key_so_far.push(part);
                    }
                    bail!(
                        "expected table for configuration key `{}`, \
                         but found {} in {}",
                        key_so_far,
                        cv.desc(),
                        cv.definition()
                    )
                }
            }
        }
        Ok(match cv {
            CV::Table(map, _def) => !map.is_empty(),
            _ => true,
        })
    }

    let matches_scope = |scope: Scope| opts.scope.is_none_or(|filter| filter == scope);

    if matches_scope(Scope::Cli) {
        let mut cli_args = gctx.cli_args_to_config()?.into_value();
        if trim_cv(&mut cli_args, key)? {
            print_table(&Definition::cli(None), &cli_args);
        }
    }

    // This slurps up some extra env vars that aren't technically part of the
    // "config" (or are special-cased). I'm personally fine with just keeping
    // them here, though it might be confusing. The vars I'm aware of:
    //
    // * CARGO
    // * CARGO_HOME
    // * CARGO_NAME
    // * CARGO_EMAIL
    // * CARGO_INCREMENTAL
    // * CARGO_TARGET_DIR
    // * CARGO_CACHE_RUSTC_INFO
    //
    // All of these except CARGO, CARGO_HOME, and CARGO_CACHE_RUSTC_INFO are
    // actually part of the config, but they are special-cased in the code.
    //
    // TODO: It might be a good idea to teach the Config loader to support
    // environment variable aliases so that these special cases are less
    // special, and will just naturally get loaded as part of the config.
    if matches_scope(Scope::Environment) {
        let mut env: Vec<_> = gctx
            .env()
            .filter(|(env_key, _val)| env_key.starts_with(key.as_env_key()))
            .collect();
        if !env.is_empty() {
            env.sort_by_key(|x| x.0);
            drop_println!(gctx, "# Environment variables");
            for (key, value) in env {
                // Displaying this in "shell" syntax instead of TOML, since that
                // somehow makes more sense to me.
                let val = shell_escape::escape(Cow::Borrowed(value));
                drop_println!(gctx, "# {}={}", key, val);
            }
            drop_println!(gctx, "");
        }
    }

    let unmerged = gctx.config_loader().load_layers(gctx.cwd())?;
    for config in unmerged.into_iter().rev() {
        if !matches_scope(config.definition().scope()) {
            continue;
        }
        let mut cv = config.into_value();
        if trim_cv(&mut cv, key)? {
            print_table(cv.definition(), &cv);
        }
    }
    Ok(())
}
