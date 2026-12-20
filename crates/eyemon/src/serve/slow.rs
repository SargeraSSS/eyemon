use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use eyemon_core::config::CheckConfig;
use eyemon_core::model::{Event, EventKind, Level, Severity};
use eyemon_core::state::Snapshot;
use eyemon_sources::battery::{self, Battery};
use eyemon_sources::cert;
use eyemon_sources::services::{Trouble, troubles};
use eyemon_sources::sim::Scenario;
use tokio::sync::{broadcast, watch};

const BATTERY_EVERY: Duration = Duration::from_secs(10);
const SERVICES_EVERY: Duration = Duration::from_secs(60);
const CERTS_EVERY: Duration = Duration::from_secs(12 * 3600);
const CERTS_RETRY: Duration = Duration::from_secs(600);
const FRESH_FOR: Duration = Duration::from_secs(600);

#[derive(Default)]
pub struct Slow {
    pub battery: Option<Battery>,
    pub troubles: Arc<[Trouble]>,
    pub certs: HashMap<String, i64>,
    since: HashMap<String, Option<Instant>>,
}

impl Slow {
    fn set_troubles(&mut self, new: Vec<Trouble>, first: bool, now: Instant) -> Vec<Event> {
        self.since
            .retain(|name, _| new.iter().any(|t| t.name == *name));
        let mut events = Vec::new();
        for t in &new {
            self.since.entry(t.name.clone()).or_insert_with(|| {
                if !first || t.level > Level::Alert {
                    events.push(failure(t));
                }
                (!first).then_some(now)
            });
        }
        if *self.troubles != *new {
            self.troubles = new.into();
        }
        events
    }

    pub fn fresh(&self, now: Instant) -> Option<Level> {
        self.troubles
            .iter()
            .filter(|t| {
                t.level > Level::Alert
                    || self
                        .since
                        .get(&t.name)
                        .copied()
                        .flatten()
                        .is_some_and(|since| now.saturating_duration_since(since) < FRESH_FOR)
            })
            .map(|t| t.level)
            .max()
    }
}

fn failure(t: &Trouble) -> Event {
    let severity = if t.level > Level::Alert {
        Severity::Error
    } else {
        Severity::Warn
    };
    Event {
        kind: EventKind::Target {
            from: Level::Calm,
            to: t.level,
        },
        target: Some(t.name.as_str().into()),
        ..Event::note(
            severity,
            t.name.as_str(),
            format!("{} {}", t.name, t.reason),
        )
    }
}

pub fn lock(slow: &Mutex<Slow>) -> MutexGuard<'_, Slow> {
    slow.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn demo(scenario: Scenario) -> Arc<Mutex<Slow>> {
    let mut slow = Slow {
        battery: Some(Battery {
            pct: Some(84.0),
            charging: false,
            power_w: Some(21.4),
            health_pct: Some(91.0),
        }),
        ..Slow::default()
    };
    if scenario == Scenario::Storm {
        let backup = Trouble {
            name: "backup.service".to_owned(),
            kind: "systemd",
            level: Level::Alert,
            reason: "failed".to_owned(),
        };
        slow.set_troubles(vec![backup], false, Instant::now());
    }
    Arc::new(Mutex::new(slow))
}

pub fn spawn(
    slow: Arc<Mutex<Slow>>,
    checks: &[CheckConfig],
    snapshots: watch::Receiver<Arc<Snapshot>>,
    events: broadcast::Sender<Event>,
) -> Result<()> {
    let mut certs: Vec<(String, String, Instant)> = checks
        .iter()
        .filter(|c| c.url.starts_with("https://"))
        .map(|c| (c.name.clone(), c.url.clone(), Instant::now()))
        .collect();
    lock(&slow).battery = battery::read(Path::new(battery::ROOT));
    std::thread::Builder::new()
        .name("eyemon-slow".into())
        .spawn(move || {
            let mut services_at = None;
            while snapshots.has_changed().is_ok() {
                let procs = snapshots.borrow().procs.clone();
                if !procs.is_empty()
                    && services_at.is_none_or(|at: Instant| at.elapsed() >= SERVICES_EVERY)
                {
                    let new = troubles(&procs);
                    let now = Instant::now();
                    for event in lock(&slow).set_troubles(new, services_at.is_none(), now) {
                        let _ = events.send(event);
                    }
                    services_at = Some(now);
                }
                for (name, url, due) in &mut certs {
                    if Instant::now() < *due {
                        continue;
                    }
                    let days = cert::days_left(url);
                    *due = Instant::now()
                        + if days.is_ok() {
                            CERTS_EVERY
                        } else {
                            CERTS_RETRY
                        };
                    match days {
                        Ok(days) => {
                            lock(&slow).certs.insert(name.clone(), days);
                        }
                        Err(err) => tracing::debug!(%name, %err, "cannot read the certificate"),
                    }
                }
                std::thread::sleep(BATTERY_EVERY);
                let battery = battery::read(Path::new(battery::ROOT));
                lock(&slow).battery = battery;
            }
        })
        .context("cannot start the service watcher")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_troubles_raise_the_level_and_not_for_ever() {
        let trouble = |name: &str, level| Trouble {
            name: name.into(),
            kind: "systemd",
            level,
            reason: "failed".into(),
        };
        let old = trouble("old.service", Level::Alert);
        let new = trouble("new.service", Level::Alert);
        let disk = trouble("SSD", Level::Critical);
        let mut slow = Slow::default();
        let t = Instant::now();
        assert!(slow.set_troubles(vec![old.clone()], true, t).is_empty());
        assert_eq!(slow.fresh(t), None);
        let events = slow.set_troubles(vec![old.clone(), new.clone()], false, t);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].text, "new.service failed");
        assert_eq!(slow.fresh(t), Some(Level::Alert));
        slow.set_troubles(vec![old.clone(), new], false, t + FRESH_FOR / 2);
        assert_eq!(slow.fresh(t + FRESH_FOR), None);
        slow.set_troubles(vec![], false, t);
        slow.set_troubles(vec![old, disk], false, t);
        assert_eq!(slow.fresh(t + FRESH_FOR * 9), Some(Level::Critical));
    }
}
