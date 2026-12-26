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
    pub history: HistoryConfig,
    pub zen: ZenConfig,
    pub eye: EyeConfig,
    /// Remote machines with `node_exporter` (`[[host]]`).
    #[serde(rename = "host", skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<HostConfig>,
    /// HTTP health checks (`[[check]]`).
    #[serde(rename = "check", skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CheckConfig>,
    /// Machines with `eyemon-agent` (`[[agent]]`).
    #[serde(rename = "agent", skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentConfig>,
}

/// A machine running `eyemon-agent`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    pub name: String,
    /// `https://host:7300`; `http://` only through a tunnel to `--insecure`.
    pub url: String,
    /// The token `eyemon-agent init` printed.
    pub token: String,
    /// The agent's `cert.pem`, copied from it (`~` is your home).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca: Option<String>,
    #[serde(default = "default_agent_interval")]
    pub interval_s: u64,
    /// How many of its busiest processes the agent sends.
    #[serde(default = "default_agent_processes")]
    pub processes: u32,
}

fn default_agent_interval() -> u64 {
    2
}
fn default_agent_processes() -> u32 {
    5
}

/// Long-term history in SQLite: one point per metric per minute, and every event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryConfig {
    pub enabled: bool,
    /// Older data is deleted.
    pub days: u32,
    pub max_mb: u32,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            days: 30,
            max_mb: 100,
        }
    }
}

/// The eye, whatever the preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EyeConfig {
    /// On Hyprland, the calm eye looks at the mouse cursor while it moves.
    pub follow_cursor: bool,
}

impl Default for EyeConfig {
    fn default() -> Self {
        Self {
            follow_cursor: true,
        }
    }
}

/// Zen mode (`z`): a sleepy eye that follows the music.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ZenConfig {
    /// Listen to what the system plays (PipeWire monitor) while zen is open.
    pub audio: bool,
}

impl Default for ZenConfig {
    fn default() -> Self {
        Self { audio: true }
    }
}

/// A remote machine scraped from its `node_exporter`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostConfig {
    /// Shown in the targets panel and in events.
    pub name: String,
    /// Host from `~/.ssh/config` (or `user@host`). eyemon opens
    /// `ssh -N -L` to it and scrapes `node_exporter` through the tunnel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
    /// Port of `node_exporter` on the remote side of the tunnel.
    #[serde(default = "default_node_port")]
    pub remote_port: u16,
    /// Scrape this URL directly instead (no tunnel), e.g. on a LAN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default = "default_host_interval")]
    pub interval_s: u64,
}

/// An HTTP health check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckConfig {
    pub name: String,
    pub url: String,
    #[serde(default = "default_check_interval")]
    pub interval_s: u64,
    #[serde(default = "default_check_timeout")]
    pub timeout_s: u64,
    /// Slower answers count as a problem (alert).
    #[serde(default = "default_slow_ms")]
    pub slow_ms: u64,
}

fn default_node_port() -> u16 {
    9100
}
fn default_host_interval() -> u64 {
    5
}
fn default_check_interval() -> u64 {
    30
}
fn default_check_timeout() -> u64 {
    5
}
fn default_slow_ms() -> u64 {
    1000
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
            history: HistoryConfig::default(),
            zen: ZenConfig::default(),
            eye: EyeConfig::default(),
            hosts: Vec::new(),
            checks: Vec::new(),
            agents: Vec::new(),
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
        check(
            (1..=3650).contains(&self.history.days),
            "history.days",
            "must be between 1 and 3650",
        )?;
        check(
            (10..=100_000).contains(&self.history.max_mb),
            "history.max_mb",
            "must be between 10 and 100000",
        )?;
        let mut names = std::collections::HashSet::new();
        for h in &self.hosts {
            check(!h.name.trim().is_empty(), "host.name", "must not be empty")?;
            check(
                names.insert(h.name.as_str()),
                "host.name",
                &format!("`{}` is used twice", h.name),
            )?;
            check(
                h.ssh.is_some() != h.url.is_some(),
                "host",
                &format!("`{}` needs exactly one of `ssh` or `url`", h.name),
            )?;
            check(
                (1..=3600).contains(&h.interval_s),
                "host.interval_s",
                "must be between 1 and 3600",
            )?;
        }
        for c in &self.checks {
            check(!c.name.trim().is_empty(), "check.name", "must not be empty")?;
            check(
                names.insert(c.name.as_str()),
                "check.name",
                &format!("`{}` is used twice", c.name),
            )?;
            check(
                c.url.starts_with("http://") || c.url.starts_with("https://"),
                "check.url",
                &format!("`{}` must start with http:// or https://", c.url),
            )?;
            check(
                (1..=3600).contains(&c.interval_s),
                "check.interval_s",
                "must be between 1 and 3600",
            )?;
            check(
                (1..=60).contains(&c.timeout_s),
                "check.timeout_s",
                "must be between 1 and 60",
            )?;
        }
        for a in &self.agents {
            check(!a.name.trim().is_empty(), "agent.name", "must not be empty")?;
            check(
                names.insert(a.name.as_str()),
                "agent.name",
                &format!("`{}` is used twice", a.name),
            )?;
            check(
                a.url.starts_with("http://") || a.url.starts_with("https://"),
                "agent.url",
                &format!(
                    "`{}` must start with https:// (or http:// through a tunnel)",
                    a.url
                ),
            )?;
            check(
                !a.url.starts_with("https://") || a.ca.is_some(),
                "agent.ca",
                &format!(
                    "`{}` uses https and needs `ca`, the agent's cert.pem",
                    a.name
                ),
            )?;
            check(
                a.token.trim().len() >= 16,
                "agent.token",
                &format!("the token of `{}` is too short", a.name),
            )?;
            check(
                (1..=3600).contains(&a.interval_s),
                "agent.interval_s",
                "must be between 1 and 3600",
            )?;
            check(a.processes <= 50, "agent.processes", "must be at most 50")?;
        }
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
    fn hosts_and_checks() {
        let c = Config::from_toml_str(
            r#"
            [[host]]
            name = "vps"
            ssh = "vps"

            [[host]]
            name = "nas"
            url = "http://10.0.0.5:9100/metrics"
            interval_s = 10

            [[check]]
            name = "api"
            url = "https://example.com/health"
            "#,
        )
        .unwrap();
        assert_eq!(c.hosts.len(), 2);
        assert_eq!(c.hosts[0].remote_port, 9100);
        assert_eq!(c.hosts[0].interval_s, 5);
        assert_eq!(
            c.hosts[1].url.as_deref(),
            Some("http://10.0.0.5:9100/metrics")
        );
        assert_eq!(c.checks[0].interval_s, 30);
        assert_eq!(c.checks[0].slow_ms, 1000);
    }

    #[test]
    fn bad_targets_are_rejected() {
        for (text, key) in [
            ("[[host]]\nname = \"a\"\n", "host"),
            (
                "[[host]]\nname = \"a\"\nssh = \"a\"\nurl = \"http://a\"\n",
                "host",
            ),
            (
                "[[host]]\nname = \"a\"\nssh = \"a\"\n[[check]]\nname = \"a\"\nurl = \"http://a\"\n",
                "check.name",
            ),
            ("[[check]]\nname = \"a\"\nurl = \"ftp://a\"\n", "check.url"),
            (
                "[[agent]]\nname = \"a\"\nurl = \"https://a:7300\"\ntoken = \"0123456789abcdef\"\n",
                "agent.ca",
            ),
            (
                "[[agent]]\nname = \"a\"\nurl = \"http://127.0.0.1:7300\"\ntoken = \"short\"\n",
                "agent.token",
            ),
        ] {
            match Config::from_toml_str(text) {
                Err(ConfigError::Invalid { key: k, .. }) => assert_eq!(k, key, "{text}"),
                other => panic!("{text}: {other:?}"),
            }
        }
    }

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
