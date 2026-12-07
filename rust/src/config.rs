use std::env;
use std::time::Duration;

use thiserror::Error;

pub const DEFAULT_RTMP_ADDR: &str = ":1935";
pub const DEFAULT_HTTP_ADDR: &str = ":8080";
pub const DEFAULT_RTMP_READ_TIMEOUT: Duration = Duration::from_secs(5);
pub const DEFAULT_GRACE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub rtmp_addr: String,
    pub http_addr: String,
    pub read_timeout: Duration,
    pub grace_timeout: Duration,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("invalid {key} {value:?}: {reason}")]
    InvalidDuration {
        key: String,
        value: String,
        reason: String,
    },
    #[error("{key} must be positive, got {value:?}")]
    NotPositive { key: String, value: String },
}

impl Config {
    pub fn load() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| env::var(key).ok())
    }

    /// Testable loader: `lookup` returns `None` for unset variables.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let rtmp_addr = lookup("RTMP_ADDR")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_RTMP_ADDR.to_string());
        let http_addr = lookup("HTTP_ADDR")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| DEFAULT_HTTP_ADDR.to_string());

        let read_timeout =
            positive_duration(&lookup, "RTMP_READ_TIMEOUT", DEFAULT_RTMP_READ_TIMEOUT)?;
        let grace_timeout = positive_duration(&lookup, "GRACE_TIMEOUT", DEFAULT_GRACE_TIMEOUT)?;

        Ok(Self {
            rtmp_addr,
            http_addr,
            read_timeout,
            grace_timeout,
        })
    }
}

/// Go's `net.Listen("tcp", ":1935")` listens on every interface. Rust's
/// `ToSocketAddrs` requires an explicit host, so an empty host is expanded to
/// `0.0.0.0` while keeping the configured port.
pub fn bind_addr(addr: &str) -> String {
    if let Some(port) = addr.strip_prefix(':') {
        format!("0.0.0.0:{port}")
    } else {
        addr.to_string()
    }
}

fn positive_duration<F>(lookup: &F, key: &str, default: Duration) -> Result<Duration, ConfigError>
where
    F: Fn(&str) -> Option<String>,
{
    let Some(value) = lookup(key).filter(|v| !v.is_empty()) else {
        return Ok(default);
    };

    let duration =
        humantime::parse_duration(&value).map_err(|err| ConfigError::InvalidDuration {
            key: key.to_string(),
            value: value.clone(),
            reason: err.to_string(),
        })?;

    if duration.is_zero() {
        return Err(ConfigError::NotPositive {
            key: key.to_string(),
            value,
        });
    }

    Ok(duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn uses_defaults() {
        let cfg = Config::from_lookup(lookup(&[])).unwrap();
        assert_eq!(cfg.rtmp_addr, ":1935");
        assert_eq!(cfg.http_addr, ":8080");
        assert_eq!(cfg.read_timeout, Duration::from_secs(5));
        assert_eq!(cfg.grace_timeout, Duration::from_secs(30));
    }

    #[test]
    fn parses_overrides() {
        let cfg = Config::from_lookup(lookup(&[
            ("RTMP_ADDR", "127.0.0.1:1936"),
            ("HTTP_ADDR", "127.0.0.1:8081"),
            ("RTMP_READ_TIMEOUT", "1500ms"),
            ("GRACE_TIMEOUT", "1m"),
        ]))
        .unwrap();

        assert_eq!(cfg.rtmp_addr, "127.0.0.1:1936");
        assert_eq!(cfg.http_addr, "127.0.0.1:8081");
        assert_eq!(cfg.read_timeout, Duration::from_millis(1500));
        assert_eq!(cfg.grace_timeout, Duration::from_secs(60));
    }

    #[test]
    fn rejects_invalid_duration() {
        let err = Config::from_lookup(lookup(&[("RTMP_READ_TIMEOUT", "soon")])).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidDuration { .. }));
    }

    #[test]
    fn expands_wildcard_addresses() {
        assert_eq!(bind_addr(":1935"), "0.0.0.0:1935");
        assert_eq!(bind_addr("127.0.0.1:1936"), "127.0.0.1:1936");
        assert_eq!(bind_addr("[::1]:8080"), "[::1]:8080");
    }

    #[test]
    fn rejects_zero_duration() {
        let err = Config::from_lookup(lookup(&[("GRACE_TIMEOUT", "0s")])).unwrap_err();
        assert!(matches!(err, ConfigError::NotPositive { .. }));
    }
}
