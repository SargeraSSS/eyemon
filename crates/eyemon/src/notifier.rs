//! Desktop notifications for rising levels, with a cooldown per subject
//! (a metric here, a metric of a remote host, or a remote target).
//! Only absolute thresholds and unreachable targets notify; anomalies never do
//! (PLAN.md, D11).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eyemon_core::model::{Event, EventKind, Level};
use eyemon_core::preset::Notify;
use tokio::sync::{broadcast, watch};

/// Decides which events become notifications.
#[derive(Debug, Default)]
pub struct Gate {
    last: HashMap<String, (Instant, Level)>,
}

/// What a notification says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The machine or target, e.g. `vps`; `None` for this machine.
    pub target: Option<String>,
    /// What got worse: a metric label, or empty for a whole target.
    pub what: String,
    pub level: Level,
}

impl Gate {
    /// A level change is notified when it reaches `min_level`, and not again for
    /// the same subject within the cooldown, unless it got worse. A target
    /// that goes down always reaches `min_level`.
    pub fn admit(&mut self, event: &Event, cfg: &Notify, now: Instant) -> Option<Note> {
        let (what, from, to) = match event.kind {
            EventKind::Level { metric, from, to } => (metric.label().to_owned(), from, to),
            EventKind::Target { from, to } => (String::new(), from, to),
            _ => return None,
        };
        if !cfg.enabled || to <= from || to < cfg.min_level.level() {
            return None;
        }
        let cooldown = Duration::from_secs(cfg.cooldown_s);
        if let Some((at, level)) = self.last.get(&event.subject)
            && now.saturating_duration_since(*at) < cooldown
            && to <= *level
        {
            return None;
        }
        self.last.insert(event.subject.clone(), (now, to));
        Some(Note {
            target: event.target.as_deref().map(str::to_owned),
            what,
            level: to,
        })
    }
}

/// Runs the notifier on its own thread (D-Bus calls block).
/// `enabled` is the runtime switch (`n` key, `--no-notify`).
pub fn spawn(
    mut events: broadcast::Receiver<Event>,
    config: watch::Receiver<Notify>,
    enabled: Arc<AtomicBool>,
    host: String,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("eyemon-notify".into())
        .spawn(move || {
            let mut gate = Gate::default();
            loop {
                let event = match events.blocking_recv() {
                    Ok(e) => e,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                if !enabled.load(Ordering::Relaxed) {
                    continue;
                }
                let cfg = config.borrow().clone();
                if let Some(note) = gate.admit(&event, &cfg, Instant::now()) {
                    send(&host, &note, &event.text);
                }
            }
        })?;
    Ok(())
}

/// `iglial: CPU temp critical`, `vps: disk alert`, `api down`.
pub fn summary(host: &str, note: &Note) -> String {
    let who = note.target.as_deref().unwrap_or(host);
    if note.what.is_empty() {
        format!("{who} {}", note.level)
    } else {
        format!("{who}: {} {}", note.what, note.level)
    }
}

fn send(host: &str, note: &Note, text: &str) {
    let level = note.level;
    let urgency = if level >= Level::Critical {
        notify_rust::Urgency::Critical
    } else {
        notify_rust::Urgency::Normal
    };
    let result = notify_rust::Notification::new()
        .appname("eyemon")
        .summary(&summary(host, note))
        .body(text)
        .icon("utilities-system-monitor")
        .urgency(urgency)
        .show();
    match result {
        Ok(_) => tracing::info!(summary = %summary(host, note), "notification sent"),
        Err(err) => tracing::warn!(%err, "cannot send a desktop notification"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::model::{MetricId, Severity};
    use eyemon_core::preset::NotifyLevel;
    use std::time::SystemTime;

    fn level(metric: MetricId, from: Level, to: Level) -> Event {
        Event {
            at: SystemTime::now(),
            severity: Severity::Error,
            subject: metric.key().into(),
            text: String::new(),
            kind: EventKind::Level { metric, from, to },
            target: None,
        }
    }

    fn cfg() -> Notify {
        Notify {
            enabled: true,
            min_level: NotifyLevel::Critical,
            cooldown_s: 600,
        }
    }

    #[test]
    fn only_rising_critical_levels_by_default() {
        let mut g = Gate::default();
        let t = Instant::now();
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Calm, Level::Alert),
                &cfg(),
                t
            )
            .is_none()
        );
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Critical, Level::Alert),
                &cfg(),
                t
            )
            .is_none()
        );
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Alert, Level::Critical),
                &cfg(),
                t
            )
            .is_some()
        );
        let anomaly = Event {
            kind: EventKind::Anomaly {
                metric: MetricId::CpuTotal,
                z: 9.0,
            },
            ..level(MetricId::CpuTotal, Level::Calm, Level::Calm)
        };
        assert!(g.admit(&anomaly, &cfg(), t).is_none());
    }

    #[test]
    fn cooldown_per_metric_unless_it_gets_worse() {
        let mut g = Gate::default();
        let t = Instant::now();
        let alert = Notify {
            min_level: NotifyLevel::Alert,
            ..cfg()
        };
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Calm, Level::Alert),
                &alert,
                t
            )
            .is_some()
        );
        // Flapping back up within the cooldown stays quiet...
        let soon = t + Duration::from_secs(60);
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Calm, Level::Alert),
                &alert,
                soon
            )
            .is_none()
        );
        // ...but another metric, or a worse level, still notifies.
        assert!(
            g.admit(
                &level(MetricId::RamPct, Level::Calm, Level::Alert),
                &alert,
                soon
            )
            .is_some()
        );
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Alert, Level::Critical),
                &alert,
                soon
            )
            .is_some()
        );
        let later = t + Duration::from_secs(700);
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Calm, Level::Critical),
                &alert,
                later
            )
            .is_some()
        );
    }

    #[test]
    fn remote_subjects_have_their_own_cooldown_and_down_notifies() {
        let mut g = Gate::default();
        let t = Instant::now();
        let local = level(MetricId::DiskFullest, Level::Alert, Level::Critical);
        assert!(g.admit(&local, &cfg(), t).is_some());
        let remote = Event {
            subject: "vps/disk_used_pct".into(),
            target: Some("vps".into()),
            ..local.clone()
        };
        let note = g.admit(&remote, &cfg(), t).unwrap();
        assert_eq!(summary("iglial", &note), "vps: disk critical");

        let down = Event {
            subject: "api".into(),
            target: Some("api".into()),
            kind: EventKind::Target {
                from: Level::Calm,
                to: Level::Down,
            },
            ..local
        };
        let note = g.admit(&down, &cfg(), t).unwrap();
        assert_eq!(summary("iglial", &note), "api down");
        let back = Event {
            kind: EventKind::Target {
                from: Level::Down,
                to: Level::Calm,
            },
            ..down
        };
        assert!(g.admit(&back, &cfg(), t).is_none());
    }

    #[test]
    fn disabled_in_the_preset() {
        let mut g = Gate::default();
        let off = Notify {
            enabled: false,
            ..cfg()
        };
        assert!(
            g.admit(
                &level(MetricId::CpuTemp, Level::Alert, Level::Critical),
                &off,
                Instant::now()
            )
            .is_none()
        );
    }
}
