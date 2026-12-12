//! Live reload of the theme and the presets.
//!
//! Polls cheap fingerprints (paths, sizes, mtimes) once a second instead of
//! using inotify: Omarchy replaces the whole `current/theme` directory when the
//! theme changes, which a directory watch would lose. A change is acted on only
//! after it has been stable for one more poll (the debounce).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use eyemon_core::config::ThemeChoice;
use tokio::sync::mpsc;

use crate::paths::{Paths, ThemeLocation};

pub const POLL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Theme,
    Presets,
}

type Fingerprint = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn stat(path: &Path) -> (PathBuf, u64, Option<SystemTime>) {
    match std::fs::metadata(path) {
        Ok(m) => (path.to_path_buf(), m.len(), m.modified().ok()),
        Err(_) => (path.to_path_buf(), 0, None),
    }
}

/// What the theme depends on: the resolved colors file and Omarchy's
/// generation stamp, which changes on every theme switch.
pub fn theme_fingerprint(paths: &Paths, choice: &ThemeChoice) -> Fingerprint {
    match paths.resolve_theme(choice) {
        ThemeLocation::Omarchy { colors, .. } => {
            let mut fp = vec![stat(&colors)];
            if let Some(root) = colors.parent().and_then(Path::parent) {
                fp.push(stat(&root.join("theme.generation")));
                fp.push(stat(&root.join("theme.name")));
            }
            fp
        }
        ThemeLocation::File(path) => vec![stat(&path)],
        ThemeLocation::Ansi { .. } => Vec::new(),
    }
}

pub fn presets_fingerprint(dir: &Path) -> Fingerprint {
    let mut fp: Fingerprint = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "toml"))
                .map(|p| stat(&p))
                .collect()
        })
        .unwrap_or_default();
    fp.sort();
    fp
}

/// Tracks one fingerprint with a one-poll debounce.
#[derive(Debug)]
pub struct Watch {
    seen: Fingerprint,
    pending: Option<Fingerprint>,
}

impl Watch {
    pub fn new(initial: Fingerprint) -> Self {
        Watch {
            seen: initial,
            pending: None,
        }
    }

    /// Returns true once a change has been stable for one poll.
    pub fn poll(&mut self, now: Fingerprint) -> bool {
        if now == self.seen {
            self.pending = None;
            return false;
        }
        if self.pending.as_ref() == Some(&now) {
            self.seen = now;
            self.pending = None;
            return true;
        }
        self.pending = Some(now);
        false
    }
}

pub fn spawn(paths: Paths, choice: ThemeChoice, tx: mpsc::Sender<Change>) {
    tokio::spawn(async move {
        let mut theme = Watch::new(theme_fingerprint(&paths, &choice));
        let mut presets = Watch::new(presets_fingerprint(&paths.presets_dir));
        let mut tick = tokio::time::interval(POLL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let (t, p) = {
                let paths = paths.clone();
                let choice = choice.clone();
                tokio::task::spawn_blocking(move || {
                    (
                        theme_fingerprint(&paths, &choice),
                        presets_fingerprint(&paths.presets_dir),
                    )
                })
                .await
                .unwrap_or_default()
            };
            for (changed, kind) in [
                (theme.poll(t), Change::Theme),
                (presets.poll(p), Change::Presets),
            ] {
                if changed && tx.send(kind).await.is_err() {
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_fires_once_after_it_settles() {
        let a = vec![(PathBuf::from("a"), 1, None)];
        let b = vec![(PathBuf::from("a"), 2, None)];
        let c = vec![(PathBuf::from("a"), 3, None)];
        let mut w = Watch::new(a.clone());
        assert!(!w.poll(a.clone()));
        assert!(!w.poll(b.clone()), "first sight of a change waits");
        assert!(!w.poll(c.clone()), "still changing");
        assert!(w.poll(c.clone()), "stable for one poll");
        assert!(!w.poll(c));
    }

    #[test]
    fn presets_fingerprint_sees_edits() {
        let dir = tempfile::tempdir().unwrap();
        let before = presets_fingerprint(dir.path());
        std::fs::write(dir.path().join("mine.toml"), "name = \"mine\"").unwrap();
        std::fs::write(dir.path().join("notes.md"), "x").unwrap();
        let after = presets_fingerprint(dir.path());
        assert_ne!(before, after);
        assert_eq!(after.len(), 1);
    }
}
