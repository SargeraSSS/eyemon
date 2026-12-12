//! Desktop notifications for rising levels, with a cooldown per metric.
//! Only absolute thresholds notify; anomalies never do (PLAN.md, D11).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eyemon_core::model::{Event, EventKind, Level, MetricId};
use eyemon_core::preset::Notify;
use tokio::sync::{broadcast, watch};

/// Decides which events become notifications.
#[derive(Debug, Default)]
pub struct Gate {
    last: HashMap<MetricId, (Instant, Level)>,
}

impl Gate {
    /// A level change is notified when it reaches `min_level`, and not again for
    /// the same metric within the cooldown, unless it got worse.
    pub fn admit(
        &mut self,
        event: &Event,
        cfg: &Notify,
        now: Instant,
    ) -> Option<(MetricId, Level)> {
        let EventKind::Level { metric, from, to } = event.kind else {
            return None;
        };
        if !cfg.enabled || to <= from || to < cfg.min_level.level() || to == Level::Down {
            return None;
        }
        let cooldown = Duration::from_secs(cfg.cooldown_s);
        if let Some((at, level)) = self.last.get(&metric)
            && now.saturating_duration_since(*at) < cooldown
            && to <= *level
        {
            return None;
        }
        self.last.insert(metric, (now, to));
        Some((metric, to))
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
                if let Some((metric, level)) = gate.admit(&event, &cfg, Instant::now()) {
                    send(&host, metric, level, &event.text);
                }
            }
        })?;
    Ok(())
}

fn send(host: &str, metric: MetricId, level: Level, text: &str) {
    let urgency = if level >= Level::Critical {
        notify_rust::Urgency::Critical
    } else {
        notify_rust::Urgency::Normal
    };
    let result = notify_rust::Notification::new()
        .appname("eyemon")
        .summary(&format!("{host}: {} {level}", metric.label()))
        .body(text)
        .icon("utilities-system-monitor")
        .urgency(urgency)
        .show();
    match result {
        Ok(_) => tracing::info!(metric = metric.key(), %level, "notification sent"),
        Err(err) => tracing::warn!(%err, "cannot send a desktop notification"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::model::Severity;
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
