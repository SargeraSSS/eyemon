//! Technical log (tracing) and log retention.
//!
//! Two kinds of log files live in the state dir:
//! - `eyemon.YYYY-MM-DD.log`: the technical log, rotated daily by `tracing-appender`
//!   (dates in UTC, that is how the appender names files);
//! - `events-YYYY-MM-DD.log`: the event journal (written from M3 on).
//!
//! [`prune`] enforces the retention policy for both: files older than
//! `retention_days` go first, then the oldest ones until the total size fits
//! into `max_total_mb`. Age is taken from the modification time, so it does not
//! depend on how a file is named. The newest file of each kind is never
//! deleted, because it is the one being written.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use eyemon_core::config::LogConfig;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

const TECH_PREFIX: &str = "eyemon";
const LOG_SUFFIX: &str = "log";

/// File name prefixes of every log kind managed by [`prune`].
const KINDS: [&str; 2] = ["eyemon.", "events-"];

/// Environment variable that overrides the configured log filter,
/// with the usual `tracing` syntax (for example `eyemon=debug`).
pub const FILTER_ENV: &str = "EYEMON_LOG";

/// Starts the technical log in `dir`. Keep the returned guard alive until exit:
/// dropping it flushes buffered lines.
pub fn init(dir: &Path, config: &LogConfig) -> Result<WorkerGuard> {
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(TECH_PREFIX)
        .filename_suffix(LOG_SUFFIX)
        // One file per day, so this is a second, count-based bound for the age limit.
        .max_log_files(config.retention_days as usize)
        .build(dir)
        .context("cannot open the log file")?;
    let (writer, guard) = tracing_appender::non_blocking(appender);

    let filter = EnvFilter::try_from_env(FILTER_ENV)
        .unwrap_or_else(|_| EnvFilter::new(config.level.as_str()));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .try_init()
        .map_err(|err| anyhow::anyhow!("cannot start logging: {err}"))?;
    Ok(guard)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetentionPolicy {
    pub max_age: Duration,
    pub max_total_bytes: u64,
}

impl From<&LogConfig> for RetentionPolicy {
    fn from(config: &LogConfig) -> Self {
        Self {
            max_age: Duration::from_secs(u64::from(config.retention_days) * 24 * 60 * 60),
            max_total_bytes: u64::from(config.max_total_mb) * 1024 * 1024,
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PruneReport {
    pub deleted: Vec<PathBuf>,
    pub freed_bytes: u64,
    pub kept_bytes: u64,
}

#[derive(Debug)]
struct LogFile {
    path: PathBuf,
    kind: &'static str,
    modified: SystemTime,
    size: u64,
}

/// Applies `policy` to the log files in `dir` as of `now`.
/// A missing directory is not an error: there is nothing to prune.
pub fn prune(dir: &Path, policy: RetentionPolicy, now: SystemTime) -> io::Result<PruneReport> {
    let mut files = match list_log_files(dir) {
        Ok(files) => files,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(PruneReport::default()),
        Err(err) => return Err(err),
    };
    // Oldest first; the name breaks ties so the order is deterministic.
    files.sort_by(|a, b| {
        a.modified
            .cmp(&b.modified)
            .then_with(|| a.path.cmp(&b.path))
    });

    let newest: Vec<&Path> = KINDS
        .iter()
        .filter_map(|kind| files.iter().rev().find(|f| f.kind == *kind))
        .map(|f| f.path.as_path())
        .collect();
    let protected = |f: &LogFile| newest.contains(&f.path.as_path());

    let mut report = PruneReport::default();
    let mut total: u64 = files.iter().map(|f| f.size).sum();
    let mut to_delete = Vec::new();

    for (i, file) in files.iter().enumerate() {
        if protected(file) {
            continue;
        }
        // A file "from the future" (clock change) has age 0 and is kept.
        let age = now.duration_since(file.modified).unwrap_or_default();
        if age > policy.max_age {
            to_delete.push(i);
            total -= file.size;
        }
    }
    for (i, file) in files.iter().enumerate() {
        if total <= policy.max_total_bytes {
            break;
        }
        if protected(file) || to_delete.contains(&i) {
            continue;
        }
        to_delete.push(i);
        total -= file.size;
    }

    for i in to_delete {
        let file = &files[i];
        match fs::remove_file(&file.path) {
            Ok(()) => {
                report.freed_bytes += file.size;
                report.deleted.push(file.path.clone());
            }
            // Someone else removed it already: the goal is reached anyway.
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    report.kept_bytes = total;
    Ok(report)
}

fn list_log_files(dir: &Path) -> io::Result<Vec<LogFile>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(kind) = KINDS.iter().copied().find(|k| name.starts_with(k)) else {
            continue;
        };
        if !name.ends_with(".log") {
            continue;
        }
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        files.push(LogFile {
            path: entry.path(),
            kind,
            modified: meta.modified()?,
            size: meta.len(),
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    /// Creates `name` with `size` bytes, last modified `days_ago` days before `now`.
    fn make(dir: &Path, name: &str, size: usize, days_ago: u64, now: SystemTime) {
        let path = dir.join(name);
        fs::write(&path, vec![b'x'; size]).unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(now - DAY * days_ago as u32).unwrap();
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    fn policy(days: u64, bytes: u64) -> RetentionPolicy {
        RetentionPolicy {
            max_age: DAY * days as u32,
            max_total_bytes: bytes,
        }
    }

    #[test]
    fn deletes_files_older_than_retention() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        // 20 days of both kinds, 0..=19 days old.
        for d in 0..20u64 {
            make(dir.path(), &format!("eyemon.day{d:02}.log"), 10, d, now);
            make(dir.path(), &format!("events-day{d:02}.log"), 10, d, now);
        }
        let report = prune(dir.path(), policy(14, u64::MAX), now).unwrap();

        // Files 15..=19 days old are older than 14 days (14 itself is exactly the limit).
        assert_eq!(report.deleted.len(), 10);
        let left = names(dir.path());
        assert_eq!(left.len(), 30);
        assert!(left.contains(&"eyemon.day14.log".to_owned()));
        assert!(!left.contains(&"eyemon.day15.log".to_owned()));
    }

    #[test]
    fn deletes_oldest_until_total_size_fits() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for d in 0..10u64 {
            make(dir.path(), &format!("events-day{d:02}.log"), 100, d, now);
        }
        let report = prune(dir.path(), policy(30, 450), now).unwrap();

        assert_eq!(report.kept_bytes, 400);
        assert_eq!(report.freed_bytes, 600);
        assert_eq!(
            names(dir.path()),
            [
                "events-day00.log",
                "events-day01.log",
                "events-day02.log",
                "events-day03.log"
            ]
        );
    }

    #[test]
    fn never_deletes_the_newest_file_of_each_kind() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        make(dir.path(), "eyemon.old.log", 100, 40, now);
        make(dir.path(), "events-old.log", 5_000, 40, now);
        let report = prune(dir.path(), policy(14, 10), now).unwrap();

        assert!(report.deleted.is_empty());
        assert_eq!(names(dir.path()).len(), 2);
    }

    #[test]
    fn ignores_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        make(dir.path(), "notes.txt", 10, 100, now);
        make(dir.path(), "eyemon.cfg", 10, 100, now);
        make(dir.path(), "other.log", 10, 100, now);
        make(dir.path(), "events-a.log", 10, 100, now);
        make(dir.path(), "events-b.log", 10, 0, now);

        let report = prune(dir.path(), policy(1, 0), now).unwrap();
        assert_eq!(report.deleted, [dir.path().join("events-a.log")]);
        assert_eq!(
            names(dir.path()),
            ["events-b.log", "eyemon.cfg", "notes.txt", "other.log"]
        );
    }

    #[test]
    fn missing_dir_is_fine() {
        let dir = tempfile::tempdir().unwrap();
        let report = prune(&dir.path().join("nope"), policy(1, 0), SystemTime::now()).unwrap();
        assert_eq!(report, PruneReport::default());
    }

    #[test]
    fn policy_from_config() {
        let config = LogConfig::default();
        let p = RetentionPolicy::from(&config);
        assert_eq!(p.max_age, DAY * 14);
        assert_eq!(p.max_total_bytes, 20 * 1024 * 1024);
    }
}
