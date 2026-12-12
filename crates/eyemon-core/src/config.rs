//! Main configuration (`config.toml`).
//!
//! Every field has a default, so an empty or missing file is a valid config.
//! Unknown keys are rejected to catch typos early.

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Errors produced while loading the config.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file is not valid TOML or does not match the schema.
    /// The message from `toml` already contains the line and column.
    #[error(transparent)]
    Parse(#[from] toml::de::Error),
    /// The file parsed, but a value is out of range.
    #[error("invalid value for `{key}`: {reason}")]
    Invalid { key: &'static str, reason: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Preset to start with.
    pub preset: String,
    /// Where colors come from.
    pub theme: ThemeChoice,
    /// How often local sources are sampled.
    pub sample_interval_ms: u64,
    /// How much history is kept in memory for sparklines.
    pub history_minutes: u32,
    /// Desktop notifications. `false` starts muted; `n` still toggles them.
    pub notifications: bool,
    pub log: LogConfig,
    pub gpu: GpuConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            preset: "balanced".to_owned(),
            theme: ThemeChoice::Auto,
            sample_interval_ms: 1000,
            history_minutes: 15,
            notifications: true,
            log: LogConfig::default(),
            gpu: GpuConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogConfig {
    /// Log files older than this many days are deleted.
    pub retention_days: u32,
    /// Upper bound for the total size of all log files.
    pub max_total_mb: u32,
    /// Level of the technical (tracing) log.
    pub level: LogLevel,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            retention_days: 14,
            max_total_mb: 20,
            level: LogLevel::Info,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GpuConfig {
    /// Query NVML even when the discrete GPU is runtime-suspended.
    /// Off by default: polling would keep the dGPU awake and drain the battery.
    pub wake_dgpu: bool,
}

/// Source of the color palette.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum ThemeChoice {
    /// Omarchy theme if present, otherwise the terminal's 16 ANSI colors.
    #[default]
    Auto,
    /// Always the terminal's 16 ANSI colors.
    Ansi,
    /// A specific `colors.toml` in the Omarchy format.
    File(PathBuf),
}

impl From<String> for ThemeChoice {
    fn from(s: String) -> Self {
        match s.as_str() {
            "auto" => Self::Auto,
            "ansi" => Self::Ansi,
            _ => Self::File(PathBuf::from(s)),
        }
    }
}

impl From<ThemeChoice> for String {
    fn from(t: ThemeChoice) -> Self {
        t.to_string()
    }
}

impl FromStr for ThemeChoice {
    type Err = std::convert::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::from(s.to_owned()))
    }
}

impl fmt::Display for ThemeChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Ansi => f.write_str("ansi"),
            Self::File(p) => write!(f, "{}", p.display()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub const ALL: [LogLevel; 5] = [
        Self::Trace,
        Self::Debug,
        Self::Info,
        Self::Warn,
        Self::Error,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LogLevel {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|l| l.as_str().eq_ignore_ascii_case(s))
            .ok_or_else(|| {
                format!("unknown log level `{s}` (expected trace, debug, info, warn or error)")
            })
    }
}

impl Config {
    /// Parses and validates a config from TOML text.
    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        let config: Config = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    /// Checks value ranges that the type system cannot express.
    pub fn validate(&self) -> Result<(), ConfigError> {
        fn check(ok: bool, key: &'static str, reason: &str) -> Result<(), ConfigError> {
            if ok {
                Ok(())
            } else {
                Err(ConfigError::Invalid {
                    key,
                    reason: reason.to_owned(),
                })
            }
        }
        check(
            !self.preset.trim().is_empty(),
            "preset",
            "must not be empty",
        )?;
        check(
            (100..=60_000).contains(&self.sample_interval_ms),
            "sample_interval_ms",
            "must be between 100 and 60000",
        )?;
        check(
            (1..=120).contains(&self.history_minutes),
            "history_minutes",
            "must be between 1 and 120",
        )?;
        check(
            self.log.retention_days >= 1,
            "log.retention_days",
            "must be at least 1",
        )?;
        check(
            self.log.max_total_mb >= 1,
            "log.max_total_mb",
            "must be at least 1",
        )?;
        Ok(())
    }

    /// The config with all defaults, as TOML, for `eyemon check-config` and docs.
    pub fn default_toml() -> String {
        toml::to_string(&Config::default()).expect("default config always serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        assert_eq!(Config::from_toml_str("").unwrap(), Config::default());
    }

    #[test]
    fn full_example_parses() {
        let text = r#"
            preset = "gaming"
            theme = "/tmp/colors.toml"
            sample_interval_ms = 500
            history_minutes = 30

            [log]
            retention_days = 7
            max_total_mb = 5
            level = "debug"

            [gpu]
            wake_dgpu = true
        "#;
        let c = Config::from_toml_str(text).unwrap();
        assert_eq!(c.preset, "gaming");
        assert_eq!(c.theme, ThemeChoice::File("/tmp/colors.toml".into()));
        assert_eq!(c.sample_interval_ms, 500);
        assert_eq!(c.log.level, LogLevel::Debug);
        assert!(c.gpu.wake_dgpu);
    }

    #[test]
    fn partial_section_keeps_other_defaults() {
        let c = Config::from_toml_str("[log]\nretention_days = 3\n").unwrap();
        assert_eq!(c.log.retention_days, 3);
        assert_eq!(c.log.max_total_mb, 20);
        assert_eq!(c.history_minutes, 15);
    }

    #[test]
    fn theme_keywords() {
        assert_eq!(
            Config::from_toml_str("theme = \"ansi\"").unwrap().theme,
            ThemeChoice::Ansi
        );
        assert_eq!(
            Config::from_toml_str("theme = \"auto\"").unwrap().theme,
            ThemeChoice::Auto
        );
    }

    #[test]
    fn unknown_key_is_an_error() {
        let err = Config::from_toml_str("presett = \"x\"").unwrap_err();
        assert!(err.to_string().contains("presett"), "{err}");
    }

    #[test]
    fn syntax_error_mentions_the_line() {
        let err = Config::from_toml_str("preset = \"a\"\nhistory_minutes = = 3\n").unwrap_err();
        assert!(matches!(err, ConfigError::Parse(_)));
        assert!(err.to_string().contains("line 2"), "{err}");
    }

    #[test]
    fn out_of_range_values_are_rejected() {
        let err = Config::from_toml_str("sample_interval_ms = 10").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                key: "sample_interval_ms",
                ..
            }
        ));
        let err = Config::from_toml_str("[log]\nretention_days = 0").unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                key: "log.retention_days",
                ..
            }
        ));
    }

    #[test]
    fn default_toml_round_trips() {
        let text = Config::default_toml();
        assert_eq!(Config::from_toml_str(&text).unwrap(), Config::default());
    }

    #[test]
    fn log_level_from_str() {
        assert_eq!("WARN".parse::<LogLevel>().unwrap(), LogLevel::Warn);
        assert!("loud".parse::<LogLevel>().is_err());
    }
}
