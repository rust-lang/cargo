// SPDX-License-Identifier: MIT OR Apache-2.0
//! Environment-only settings for the memory-aware job scheduler.
//!
//! The prototype is configured exclusively through environment variables:
//!
//! * `CARGO_MEM_SCHED` - `on` (default) or `off`.
//! * `CARGO_MEM_RESERVE` - headroom kept free below the hard ceiling.
//! * `CARGO_MEM_MARGIN` - integer percentage added to each job estimate.
//! * `CARGO_MEM_DEFAULT_JOB` - estimate for a unit never measured before.

use std::env;
use std::ffi::OsString;

use anyhow::{Context as _, anyhow, bail};

use crate::util::CargoResult;

/// Environment variable switching the scheduler on or off.
pub const SCHED_ENV: &str = "CARGO_MEM_SCHED";
/// Environment variable for the reserve below the hard ceiling.
pub const RESERVE_ENV: &str = "CARGO_MEM_RESERVE";
/// Environment variable for the percentage margin added to each estimate.
pub const MARGIN_ENV: &str = "CARGO_MEM_MARGIN";
/// Environment variable for the estimate of a never-measured unit.
pub const DEFAULT_JOB_ENV: &str = "CARGO_MEM_DEFAULT_JOB";

/// Default reserve in bytes.
pub const DEFAULT_RESERVE: u64 = 0;
/// Default margin in percent.
pub const DEFAULT_MARGIN: u32 = 10;
/// Default estimate for a never-measured unit: 4 GiB.
pub const DEFAULT_JOB: u64 = 4 * 1024 * 1024 * 1024;

/// Settings for the memory-aware job scheduler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Whether the scheduler is enabled.
    pub enabled: bool,
    /// Headroom kept free below the hard ceiling, in bytes.
    pub reserve: u64,
    /// Percentage added to each estimate, `0..=1000`.
    pub margin: u32,
    /// Estimate for a unit that has never been measured, in bytes.
    pub default_job: u64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            enabled: true,
            reserve: DEFAULT_RESERVE,
            margin: DEFAULT_MARGIN,
            default_job: DEFAULT_JOB,
        }
    }
}

impl Settings {
    /// Reads the settings from the process environment.
    #[expect(
        clippy::disallowed_methods,
        reason = "PERF-124a prototype settings are environment-only by design"
    )]
    pub fn from_env() -> CargoResult<Settings> {
        Settings::from_lookup(|name| decode_env(name, env::var_os(name)))
    }

    fn from_lookup(lookup: impl Fn(&str) -> CargoResult<Option<String>>) -> CargoResult<Settings> {
        let enabled = match lookup(SCHED_ENV)? {
            None => true,
            Some(value) => match value.as_str() {
                "on" => true,
                "off" => false,
                other => {
                    bail!(
                        "cargo-memory: {SCHED_ENV}: invalid value `{other}`; expected `on` or `off`"
                    )
                }
            },
        };
        if !enabled {
            return Ok(Settings {
                enabled: false,
                ..Settings::default()
            });
        }

        let reserve = match lookup(RESERVE_ENV)? {
            None => DEFAULT_RESERVE,
            Some(value) => parse_size(&value)
                .with_context(|| format!("cargo-memory: {RESERVE_ENV}: invalid value `{value}`"))?,
        };

        let margin = match lookup(MARGIN_ENV)? {
            None => DEFAULT_MARGIN,
            Some(value) => {
                if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    bail!(
                        "cargo-memory: {MARGIN_ENV}: invalid value `{value}`; expected an integer percent"
                    );
                }
                let margin: u32 = value.parse().map_err(|_| {
                    anyhow!(
                        "cargo-memory: {MARGIN_ENV}: invalid value `{value}`; expected an integer percent"
                    )
                })?;
                if margin > 1000 {
                    bail!("cargo-memory: {MARGIN_ENV}: invalid value `{value}`; must be 0..=1000");
                }
                margin
            }
        };

        let default_job = match lookup(DEFAULT_JOB_ENV)? {
            None => DEFAULT_JOB,
            Some(value) => parse_size(&value).with_context(|| {
                format!("cargo-memory: {DEFAULT_JOB_ENV}: invalid value `{value}`")
            })?,
        };
        if default_job == 0 {
            bail!("cargo-memory: {DEFAULT_JOB_ENV}: must be at least 1 byte");
        }

        Ok(Settings {
            enabled: true,
            reserve,
            margin,
            default_job,
        })
    }
}

fn decode_env(name: &str, value: Option<OsString>) -> CargoResult<Option<String>> {
    match value {
        None => Ok(None),
        Some(value) => match value.into_string() {
            Ok(value) => Ok(Some(value)),
            Err(_) => bail!("cargo-memory: {name}: value is not valid UTF-8"),
        },
    }
}

/// Parses a size: decimal digits with an optional binary suffix.
///
/// The suffix is one of `K`, `M`, `G` or `T`, optionally followed by `B`, and
/// suffixes are interpreted with base 1024. The suffix is case-insensitive.
/// Invalid input and overflow are errors.
pub fn parse_size(input: &str) -> CargoResult<u64> {
    let split = input
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(input.len());
    let (digits, suffix) = input.split_at(split);
    if digits.is_empty() {
        bail!("`{input}` is not a size");
    }
    let number: u64 = digits
        .parse()
        .map_err(|_| anyhow!("`{input}` is too large"))?;
    let multiplier = match suffix.to_ascii_uppercase().as_str() {
        "" | "B" => 1,
        "K" | "KB" => 1024,
        "M" | "MB" => 1024 * 1024,
        "G" | "GB" => 1024 * 1024 * 1024,
        "T" | "TB" => 1024 * 1024 * 1024 * 1024,
        _ => bail!("`{input}` has an unknown size suffix"),
    };
    number
        .checked_mul(multiplier)
        .ok_or_else(|| anyhow!("`{input}` is too large"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, &str)]) -> CargoResult<Settings> {
        Settings::from_lookup(|name| {
            Ok(pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string()))
        })
    }

    #[test]
    fn defaults_are_on_zero_reserve_ten_percent_and_four_gib() {
        let settings = settings(&[]).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.reserve, 0);
        assert_eq!(settings.margin, 10);
        assert_eq!(settings.default_job, 4 * 1024 * 1024 * 1024);
    }

    #[test]
    fn off_restores_defaults_and_ignores_other_settings() {
        let settings = settings(&[
            (SCHED_ENV, "off"),
            (RESERVE_ENV, "not-a-size"),
            (MARGIN_ENV, "9999"),
        ])
        .unwrap();
        assert!(!settings.enabled);
        assert_eq!(settings.reserve, DEFAULT_RESERVE);
        assert_eq!(settings.margin, DEFAULT_MARGIN);
        assert_eq!(settings.default_job, DEFAULT_JOB);
    }

    #[test]
    fn accepts_valid_settings() {
        let settings = settings(&[
            (SCHED_ENV, "on"),
            (RESERVE_ENV, "2G"),
            (MARGIN_ENV, "25"),
            (DEFAULT_JOB_ENV, "512M"),
        ])
        .unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.reserve, 2 * 1024 * 1024 * 1024);
        assert_eq!(settings.margin, 25);
        assert_eq!(settings.default_job, 512 * 1024 * 1024);
    }

    #[test]
    fn rejects_invalid_switch() {
        let err = settings(&[(SCHED_ENV, "yes")]).unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("cargo-memory: CARGO_MEM_SCHED"),
            "{message}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_env_value_refuses() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let err = decode_env(SCHED_ENV, Some(OsString::from_vec(vec![0xff, 0xfe]))).unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("cargo-memory: CARGO_MEM_SCHED"),
            "{message}"
        );
        assert!(message.contains("not valid UTF-8"), "{message}");
    }

    #[test]
    fn rejects_invalid_margin() {
        for value in ["-1", "+10", "abc", "1001", ""] {
            let err = settings(&[(MARGIN_ENV, value)]).unwrap_err();
            let message = format!("{err:#}");
            assert!(
                message.contains("cargo-memory: CARGO_MEM_MARGIN"),
                "{value}"
            );
        }
        assert_eq!(settings(&[(MARGIN_ENV, "0")]).unwrap().margin, 0);
        assert_eq!(settings(&[(MARGIN_ENV, "1000")]).unwrap().margin, 1000);
    }

    #[test]
    fn rejects_invalid_and_overflowing_reserve() {
        for value in [
            "",
            "1.5G",
            "4X",
            "4GiB",
            "18446744073709551616",
            "18014398509481984K",
        ] {
            let err = settings(&[(RESERVE_ENV, value)]).unwrap_err();
            let message = format!("{err:#}");
            assert!(
                message.contains("cargo-memory: CARGO_MEM_RESERVE"),
                "{value}"
            );
        }
    }

    #[test]
    fn rejects_invalid_default_job() {
        let err = settings(&[(DEFAULT_JOB_ENV, "four")]).unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("cargo-memory: CARGO_MEM_DEFAULT_JOB"),
            "{message}"
        );
    }

    #[test]
    fn rejects_zero_default_job() {
        let err = settings(&[(DEFAULT_JOB_ENV, "0")]).unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("cargo-memory: CARGO_MEM_DEFAULT_JOB"),
            "{message}"
        );
        assert!(message.contains("at least 1 byte"), "{message}");
    }

    #[test]
    fn size_grammar_accepts_decimal_and_binary_suffixes() {
        assert_eq!(parse_size("0").unwrap(), 0);
        assert_eq!(parse_size("512").unwrap(), 512);
        assert_eq!(parse_size("512B").unwrap(), 512);
        assert_eq!(parse_size("4K").unwrap(), 4 * 1024);
        assert_eq!(parse_size("4KB").unwrap(), 4 * 1024);
        assert_eq!(parse_size("4k").unwrap(), 4 * 1024);
        assert_eq!(parse_size("3M").unwrap(), 3 * 1024 * 1024);
        assert_eq!(parse_size("2G").unwrap(), 2 * 1024 * 1024 * 1024);
        assert_eq!(parse_size("1T").unwrap(), 1024u64.pow(4));
    }

    #[test]
    fn size_grammar_rejects_invalid_input() {
        for value in ["", "G", "-1", "1.5G", "4G ", " 4G", "4GiB", "4X", "4G2"] {
            assert!(parse_size(value).is_err(), "{value}");
        }
        assert!(parse_size("18446744073709551616").is_err());
    }
}
