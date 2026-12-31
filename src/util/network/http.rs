//! Configures libcurl's http handles.

use std::borrow::Cow;
use std::path::PathBuf;
use std::str;
use std::time::Duration;

use anyhow::bail;
use curl::easy::Easy2;
use curl::easy::InfoType;
use curl::easy::SslOpt;
use curl::easy::SslVersion;
use tracing::debug;
use tracing::trace;

use crate::CargoResult;
use crate::GlobalContext;
use crate::context::SslVersionConfig;
use crate::context::SslVersionConfigRange;

// Only use a custom transport if any HTTP options are specified,
// such as proxies or custom certificate authorities.
//
// The custom transport, however, is not as well battle-tested.
pub fn needs_custom_http_transport(gctx: &GlobalContext) -> CargoResult<bool> {
    Ok(super::proxy::http_proxy_exists(gctx.http_config()?, gctx)
        || *gctx.http_config()? != Default::default()
        || gctx.get_env_os("HTTP_TIMEOUT").is_some())
}
/// Configure a libcurl http handle with the defaults options for Cargo
pub struct HandleConfiguration {
    proxy: Option<String>,
    cainfo: Option<PathBuf>,
    proxy_cainfo: Option<String>,
    ssl_options: Option<SslOpt>,
    useragent: String,
    ssl_version: Option<SslVersion>,
    ssl_min_max_version: Option<(SslVersion, SslVersion)>,
    pub timeout: HttpTimeout,
    pub verbose: bool,
    pub multiplexing: bool,
}

impl HandleConfiguration {
    pub fn new(gctx: &GlobalContext) -> CargoResult<Self> {
        if let Some(offline_flag) = gctx.offline_flag() {
            bail!(
                "attempting to make an HTTP request, but {offline_flag} was \
                specified"
            )
        }

        let http = gctx.http_config()?;
        let timeout = HttpTimeout::new(gctx)?;
        let useragent = if let Some(user_agent) = http.user_agent.clone() {
            user_agent
        } else {
            format!("cargo/{}", crate::version())
        };
        let multiplexing = http.multiplexing.unwrap_or(true);
        let mut handle = HandleConfiguration {
            proxy: None,
            cainfo: None,
            proxy_cainfo: None,
            ssl_options: None,
            useragent,
            ssl_version: None,
            ssl_min_max_version: None,
            timeout,
            verbose: false,
            multiplexing,
        };
        if let Some(proxy) = super::proxy::http_proxy(http) {
            handle.proxy = Some(proxy);
        }
        if let Some(cainfo) = &http.cainfo {
            let cainfo = cainfo.resolve(gctx.cwd());
            handle.cainfo = Some(cainfo);
        }
        // Use `proxy_cainfo` if explicitly set; otherwise, fall back to `cainfo` as curl does #15376.
        if let Some(proxy_cainfo) = http.proxy_cainfo.as_ref().or(http.cainfo.as_ref()) {
            let proxy_cainfo = proxy_cainfo.resolve(gctx.cwd());
            handle.proxy_cainfo = Some(format!("{}", proxy_cainfo.display()));
        }
        if let Some(check) = http.check_revoke {
            let mut v = SslOpt::new();
            v.no_revoke(!check);
            handle.ssl_options = Some(v);
        }

        fn to_ssl_version(s: &str) -> CargoResult<SslVersion> {
            let version = match s {
                "default" => SslVersion::Default,
                "tlsv1" => SslVersion::Tlsv1,
                "tlsv1.0" => SslVersion::Tlsv10,
                "tlsv1.1" => SslVersion::Tlsv11,
                "tlsv1.2" => SslVersion::Tlsv12,
                "tlsv1.3" => SslVersion::Tlsv13,
                _ => bail!(
                    "Invalid ssl version `{s}`,\
                    choose from 'default', 'tlsv1', 'tlsv1.0', 'tlsv1.1', 'tlsv1.2', 'tlsv1.3'."
                ),
            };
            Ok(version)
        }

        if let Some(ssl_version) = &http.ssl_version {
            match ssl_version {
                SslVersionConfig::Single(s) => {
                    let version = to_ssl_version(s.as_str())?;
                    handle.ssl_version = Some(version);
                }
                SslVersionConfig::Range(SslVersionConfigRange { min, max }) => {
                    let min_version = min
                        .as_ref()
                        .map_or(Ok(SslVersion::Default), |s| to_ssl_version(s))?;
                    let max_version = max
                        .as_ref()
                        .map_or(Ok(SslVersion::Default), |s| to_ssl_version(s))?;
                    handle.ssl_min_max_version = Some((min_version, max_version));
                }
            }
        }

        if let Some(true) = http.debug {
            handle.verbose = true;
        }

        Ok(handle)
    }

    pub fn configure2<T>(&self, handle: &mut Easy2<T>) -> Result<(), curl::Error> {
        if let Some(v) = &self.proxy {
            handle.proxy(&v)?;
        }
        if let Some(v) = &self.cainfo {
            handle.cainfo(&v)?;
        }
        if let Some(v) = &self.proxy_cainfo {
            handle.proxy_cainfo(&v)?;
        }
        if let Some(v) = &self.ssl_options {
            handle.ssl_options(&v)?;
        }
        handle.useragent(&self.useragent)?;
        // Empty string accept encoding expands to the encodings supported by the current libcurl.
        handle.accept_encoding("")?;
        if let Some(v) = &self.ssl_version {
            handle.ssl_version(v.clone())?;
        }
        if let Some((min, max)) = &self.ssl_min_max_version {
            handle.ssl_min_max_version(min.clone(), max.clone())?;
        }
        if self.verbose {
            handle.verbose(true)?;
            tracing::debug!(target: "network", "{:#?}", curl::Version::get());
        }
        Ok(())
    }
}

pub(crate) fn debug(kind: InfoType, data: &[u8]) {
    enum LogLevel {
        Debug,
        Trace,
    }
    use LogLevel::*;
    let (prefix, level) = match kind {
        InfoType::Text => ("*", Debug),
        InfoType::HeaderIn => ("<", Debug),
        InfoType::HeaderOut => (">", Debug),
        InfoType::DataIn => ("{", Trace),
        InfoType::DataOut => ("}", Trace),
        InfoType::SslDataIn | InfoType::SslDataOut => return,
        _ => return,
    };
    match str::from_utf8(data) {
        Ok(s) => {
            for line in s.lines().map(redact_header) {
                match level {
                    Debug => debug!(target: "network", "http-debug: {prefix} {line}"),
                    Trace => trace!(target: "network", "http-debug: {prefix} {line}"),
                }
            }
        }
        Err(_) => {
            let len = data.len();
            match level {
                Debug => {
                    debug!(target: "network", "http-debug: {prefix} ({len} bytes of data)")
                }
                Trace => {
                    trace!(target: "network", "http-debug: {prefix} ({len} bytes of data)")
                }
            }
        }
    }
}

fn redact_header(line: &str) -> Cow<'_, str> {
    const HEADERS: &[&str] = &[
        "Authorization",
        "Proxy-Authorization",
        "Cookie",
        "set-cookie",
    ];

    for field in line.split_inclusive(|c: char| c == '[' || c.is_ascii_whitespace()) {
        if let Some((name, _)) = field.split_once(':')
            && let Some(header) = HEADERS
                .iter()
                .find(|header| name.eq_ignore_ascii_case(header))
            && let Some(prefix) = line.substr_range(name).map(|r| &line[..r.start])
        {
            let closing_bracket = if prefix.ends_with('[') { "]" } else { "" };
            return Cow::Owned(format!("{prefix}{header}: [REDACTED]{closing_bracket}"));
        }
    }
    Cow::Borrowed(line)
}

#[must_use]
#[derive(Clone)]
pub struct HttpTimeout {
    pub dur: Duration,
    pub low_speed_limit: u32,
}

impl HttpTimeout {
    pub fn new(gctx: &GlobalContext) -> CargoResult<HttpTimeout> {
        let http_config = gctx.http_config()?;
        let low_speed_limit = http_config.low_speed_limit.unwrap_or(10);
        let seconds = http_config
            .timeout
            .or_else(|| {
                gctx.get_env("HTTP_TIMEOUT")
                    .ok()
                    .and_then(|s| s.parse().ok())
            })
            .unwrap_or(30);
        Ok(HttpTimeout {
            dur: Duration::new(seconds, 0),
            low_speed_limit,
        })
    }

    pub fn configure2<T>(&self, handle: &mut Easy2<T>) -> Result<(), curl::Error> {
        // The timeout option for libcurl by default times out the entire
        // transfer, but we probably don't want this. Instead we only set
        // timeouts for the connect phase as well as a "low speed" timeout so
        // if we don't receive many bytes in a large-ish period of time then we
        // time out.
        handle.connect_timeout(self.dur)?;
        handle.low_speed_time(self.dur)?;
        handle.low_speed_limit(self.low_speed_limit)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use snapbox::assert_data_eq;
    use snapbox::str;

    #[test]
    fn redact_sensitive_headers() {
        let actual = [
            "Authorization: token",
            "h2h3 [authorization: token]",
            "[HTTP/2] [1] [authorization: token]",
            "[HTTP/3] [0] [authorization: token]",
            "proxy-authorization: secret",
            "h2h3 [proxy-authorization: secret]",
            "[HTTP/2] [1] [proxy-authorization: secret]",
            "[HTTP/3] [0] [proxy-authorization: secret]",
            "cookie: secret",
            "h2h3 [cookie: secret]",
            "[HTTP/2] [1] [cookie: secret]",
            "[HTTP/3] [0] [cookie: secret]",
            "set-cookie: secret",
            "h2h3 [set-cookie: secret]",
            "[HTTP/2] [1] [set-cookie: secret]",
            "[HTTP/3] [0] [set-cookie: secret]",
            "[0-1] Proxy-Authorization: secret",
            "[HTTP/2] [1] header: set-cookie: secret",
            "[HTTP/2] [1] trailer: set-cookie: secret",
            "[x-x] AUTHORIZATION: secret",
            "[0-1] [HTTP/3] [0] header: SeT-CoOkIe: secret",
        ]
        .map(redact_header)
        .join("\n");

        assert_data_eq!(
            actual,
            str![[r#"
Authorization: [REDACTED]
h2h3 [Authorization: [REDACTED]]
[HTTP/2] [1] [Authorization: [REDACTED]]
[HTTP/3] [0] [Authorization: [REDACTED]]
Proxy-Authorization: [REDACTED]
h2h3 [Proxy-Authorization: [REDACTED]]
[HTTP/2] [1] [Proxy-Authorization: [REDACTED]]
[HTTP/3] [0] [Proxy-Authorization: [REDACTED]]
Cookie: [REDACTED]
h2h3 [Cookie: [REDACTED]]
[HTTP/2] [1] [Cookie: [REDACTED]]
[HTTP/3] [0] [Cookie: [REDACTED]]
set-cookie: [REDACTED]
h2h3 [set-cookie: [REDACTED]]
[HTTP/2] [1] [set-cookie: [REDACTED]]
[HTTP/3] [0] [set-cookie: [REDACTED]]
[0-1] Proxy-Authorization: [REDACTED]
[HTTP/2] [1] header: set-cookie: [REDACTED]
[HTTP/2] [1] trailer: set-cookie: [REDACTED]
[x-x] Authorization: [REDACTED]
[0-1] [HTTP/3] [0] header: set-cookie: [REDACTED]
"#]]
        );
    }
}
