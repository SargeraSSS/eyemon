//! Liveness of sources: a source that stops sending samples becomes stale, then dead.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::reading::SourceId;

/// A source is stale after this many missed intervals…
pub const STALE_AFTER: u32 = 3;
/// …and dead after this many.
pub const DEAD_AFTER: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    /// No sample yet.
    Starting,
    Ok,
    Stale {
        silent_for: Duration,
    },
    Dead {
        silent_for: Duration,
    },
    /// Cannot work on this machine (for example no NVIDIA driver).
    Unavailable {
        reason: String,
    },
    /// The last attempt failed; the runner restarts it with backoff.
    Failing {
        error: String,
    },
}

impl Health {
    pub fn is_ok(&self) -> bool {
        matches!(self, Health::Ok)
    }

    /// Data from the source can still be shown (possibly dimmed).
    pub fn has_data(&self) -> bool {
        matches!(self, Health::Ok | Health::Stale { .. })
    }
}

#[derive(Debug, Clone)]
struct Entry {
    interval: Duration,
    last_seen: Option<Instant>,
    problem: Option<Health>,
}

/// Tracks when every source last delivered a sample.
#[derive(Debug, Clone, Default)]
pub struct HealthTracker {
    entries: BTreeMap<SourceId, Entry>,
}

impl HealthTracker {
    pub fn register(&mut self, source: SourceId, interval: Duration) {
        self.entries.insert(
            source,
            Entry {
                interval,
                last_seen: None,
                problem: None,
            },
        );
    }

    pub fn seen(&mut self, source: SourceId, at: Instant) {
        if let Some(e) = self.entries.get_mut(&source) {
            e.last_seen = Some(at);
            e.problem = None;
        }
    }

    pub fn unavailable(&mut self, source: SourceId, reason: String) {
        if let Some(e) = self.entries.get_mut(&source) {
            e.problem = Some(Health::Unavailable { reason });
        }
    }

    pub fn failed(&mut self, source: SourceId, error: String) {
        if let Some(e) = self.entries.get_mut(&source) {
            e.problem = Some(Health::Failing { error });
        }
    }

    pub fn health(&self, source: SourceId, now: Instant) -> Health {
        let Some(e) = self.entries.get(&source) else {
            return Health::Unavailable {
                reason: "not running".into(),
            };
        };
        if let Some(problem) = &e.problem {
            return problem.clone();
        }
        let Some(last) = e.last_seen else {
            return Health::Starting;
        };
        let silent_for = now.saturating_duration_since(last);
        if silent_for > e.interval * DEAD_AFTER {
            Health::Dead { silent_for }
        } else if silent_for > e.interval * STALE_AFTER {
            Health::Stale { silent_for }
        } else {
            Health::Ok
        }
    }

    pub fn all(&self, now: Instant) -> Vec<(SourceId, Health)> {
        self.entries
            .keys()
            .map(|&s| (s, self.health(s, now)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_source_goes_stale_then_dead() {
        let mut h = HealthTracker::default();
        let t0 = Instant::now();
        let sec = Duration::from_secs(1);
        h.register(SourceId::System, sec);
        assert_eq!(h.health(SourceId::System, t0), Health::Starting);

        h.seen(SourceId::System, t0);
        assert_eq!(h.health(SourceId::System, t0 + sec * 2), Health::Ok);
        assert!(matches!(
            h.health(SourceId::System, t0 + sec * 4),
            Health::Stale { .. }
        ));
        assert!(matches!(
            h.health(SourceId::System, t0 + sec * 11),
            Health::Dead { .. }
        ));

        h.seen(SourceId::System, t0 + sec * 12);
        assert_eq!(h.health(SourceId::System, t0 + sec * 12), Health::Ok);
    }

    #[test]
    fn problems_are_reported_until_the_next_sample() {
        let mut h = HealthTracker::default();
        let t0 = Instant::now();
        h.register(SourceId::Gpu, Duration::from_secs(1));
        h.unavailable(SourceId::Gpu, "no driver".into());
        assert_eq!(
            h.health(SourceId::Gpu, t0),
            Health::Unavailable {
                reason: "no driver".into()
            }
        );
        h.seen(SourceId::Gpu, t0);
        assert_eq!(h.health(SourceId::Gpu, t0), Health::Ok);
        h.failed(SourceId::Gpu, "boom".into());
        assert_eq!(
            h.health(SourceId::Gpu, t0),
            Health::Failing {
                error: "boom".into()
            }
        );
    }
}
