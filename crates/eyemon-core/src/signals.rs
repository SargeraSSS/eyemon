//! Signals: what every mood widget skin reads. Raw metrics become a handful
//! of neutral channels in `0..1`, plus the overall level and what is behind it.
//! The eye turns them into a pupil and red vessels, the fire into flames and
//! smoke; neither has to know which metric the preset picked.

use std::time::{Duration, Instant};

use crate::model::{Level, MetricId};
use crate::preset::{MapSource, ResolvedMapping};
use crate::state::Snapshot;

/// One mapped channel: its value and whether its metric is nervous
/// (anomalous, or at least in alert).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Channel {
    /// 0..1 of the metric's natural scale.
    pub value: f32,
    pub nervous: bool,
}

/// What the overall level is about, so a skin can point at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// A remote target is the worst thing.
    Targets,
    /// A metric of this machine.
    Metric(MetricId),
}

/// The music while zen mode listens, smoothed (see `zen::Scene`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Music {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    /// 1 on a beat, decays within a third of a second.
    pub kick: f32,
}

/// Everything a skin gets each frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Signals {
    /// `[mapping] load`: CPU by default.
    pub load: Channel,
    /// `[mapping] memory`: RAM by default.
    pub memory: Channel,
    /// `[mapping] flow`: the network by default.
    pub flow: Channel,
    /// `[mapping] jitter`: CPU temperature by default (latency of a service).
    pub jitter: Channel,
    /// `[mapping] heat`: GPU temperature by default.
    pub heat: Channel,
    /// 0..1: the share of remote targets in trouble, or with none, the share
    /// of local metrics that are anomalous or in alert.
    pub errors: f32,
    pub level: Level,
    /// Some local metric is anomalous, even if the level is still calm.
    pub anomaly: bool,
    /// How long the level has been critical or worse; zero otherwise.
    pub critical_for: Duration,
    /// What the level is about, when it is alert or worse.
    pub focus: Option<Focus>,
    /// Zen mode is open: the music, which a skin may follow instead of the metrics.
    pub music: Option<Music>,
}

impl Default for Signals {
    fn default() -> Self {
        Signals {
            load: Channel::default(),
            memory: Channel::default(),
            flow: Channel::default(),
            jitter: Channel::default(),
            heat: Channel::default(),
            errors: 0.0,
            level: Level::Calm,
            anomaly: false,
            critical_for: Duration::ZERO,
            focus: None,
            music: None,
        }
    }
}

impl Signals {
    /// The signals of `snap` under the preset's mapping, at `now`.
    pub fn from_snapshot(snap: &Snapshot, map: &ResolvedMapping, now: Instant) -> Self {
        let channel = |src: MapSource| -> Channel {
            let (value, nervous) = match src {
                MapSource::Metric(m) => (
                    snap.value(m).map_or(0.0, |v| v / m.scale()),
                    snap.status
                        .get(&m)
                        .is_some_and(|s| s.anomalous || s.level >= Level::Alert),
                ),
                MapSource::NetTotal => {
                    let total = snap.value(MetricId::NetRx).unwrap_or(0.0)
                        + snap.value(MetricId::NetTx).unwrap_or(0.0);
                    (
                        (f64::from(total) / snap.net_scale_bps) as f32,
                        [MetricId::NetRx, MetricId::NetTx]
                            .iter()
                            .any(|m| snap.status.get(m).is_some_and(|s| s.anomalous)),
                    )
                }
            };
            Channel {
                value: value.clamp(0.0, 1.0),
                nervous,
            }
        };
        let level = snap.level;
        let critical_for = snap
            .level_since
            .filter(|_| level >= Level::Critical)
            .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        let focus = match (snap.worst, snap.worst_target) {
            _ if level < Level::Alert => None,
            (_, Some(_)) => Some(Focus::Targets),
            (Some(metric), _) => Some(Focus::Metric(metric)),
            _ => None,
        };
        Signals {
            load: channel(map.load),
            memory: channel(map.memory),
            flow: channel(map.flow),
            jitter: channel(map.jitter),
            heat: channel(map.heat),
            errors: errors(snap),
            level,
            anomaly: snap.status.values().any(|s| s.anomalous),
            critical_for,
            focus,
            music: None,
        }
    }
}

/// The share of things in trouble: remote targets if there are any,
/// otherwise the local metrics.
fn errors(snap: &Snapshot) -> f32 {
    let share = |bad: usize, all: usize| {
        if all == 0 {
            0.0
        } else {
            bad as f32 / all as f32
        }
    };
    if snap.targets.is_empty() {
        let bad = snap
            .status
            .values()
            .filter(|s| s.anomalous || s.level >= Level::Alert)
            .count();
        share(bad, snap.status.len())
    } else {
        let bad = snap
            .targets
            .iter()
            .filter(|t| t.level >= Level::Alert)
            .count();
        share(bad, snap.targets.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset::Preset;
    use crate::reading::{Reading, SourceId, SourceMsg, SystemReading};
    use crate::state::StateEngine;
    use crate::target::{CheckResult, Target, TargetUpdate};

    fn engine() -> StateEngine {
        let mut e = StateEngine::new(100, &Preset::default_preset());
        e.register(SourceId::System, Duration::from_secs(1));
        e
    }

    #[test]
    fn calm_machine() {
        let mut e = engine();
        let t = Instant::now();
        e.on_msg(SourceMsg::Sample {
            source: SourceId::System,
            at: t,
            reading: Reading::System(SystemReading {
                cpu_pct: 50.0,
                ram_total: 100,
                ram_used: 25,
                ..SystemReading::default()
            }),
        });
        let map = Preset::default_preset().resolved_mapping().unwrap();
        let s = Signals::from_snapshot(&e.snapshot(t), &map, t);
        assert!((s.load.value - 0.5).abs() < 1e-3);
        assert!((s.memory.value - 0.25).abs() < 1e-3);
        assert_eq!(s.level, Level::Calm);
        assert_eq!(s.errors, 0.0);
        assert_eq!(s.focus, None);
        assert_eq!(s.music, None);
    }

    #[test]
    fn errors_count_failing_targets() {
        let p = Preset::default_preset();
        let mut e = engine();
        let t = Instant::now();
        let sec = Duration::from_secs(5);
        let api = e.add_target(Target::check("api", sec, 1000, &p));
        e.add_target(Target::check("web", sec, 1000, &p));
        for _ in 0..3 {
            e.on_msg(SourceMsg::Target {
                index: api,
                at: t,
                update: TargetUpdate::Check(CheckResult {
                    ok: false,
                    status: Some(502),
                    latency_ms: 30.0,
                    error: Some("HTTP 502".into()),
                }),
            });
        }
        let map = p.resolved_mapping().unwrap();
        let s = Signals::from_snapshot(&e.snapshot(t), &map, t);
        assert_eq!(s.errors, 0.5);
        assert!(s.level >= Level::Alert);
        assert_eq!(s.focus, Some(Focus::Targets));
    }
}
