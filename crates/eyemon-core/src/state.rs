//! The state engine: turns source messages into an immutable [`Snapshot`].
//!
//! It keeps the latest reading of every source, the history of every metric
//! and the liveness of sources. It is pure (time is passed in), so it is tested
//! without threads or a clock.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::detect::{Detector, MetricStatus};
use crate::health::{Health, HealthTracker};
use crate::model::{Event, EventKind, Level, MB, MetricId, Severity};
use crate::preset::Preset;
use crate::reading::{
    GpuReading, ProcInfo, Reading, SensorReading, SourceId, SourceMsg, SystemReading, ZramReading,
};
use crate::target::{Target, TargetStatus};

/// How many events the snapshot carries for the events panel.
pub const RECENT_EVENTS: usize = 50;

/// The network scale never drops below this, so idle noise does not look like a storm.
pub const MIN_NET_SCALE_BPS: f64 = 10.0 * MB as f64;

/// Everything the UI needs for one frame. Cheap to clone (all big parts are `Arc`).
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub seq: u64,
    pub system: Option<SystemReading>,
    pub procs: Arc<[ProcInfo]>,
    pub sensors: Option<SensorReading>,
    pub gpu: Option<GpuReading>,
    pub zram: Option<ZramReading>,
    pub values: BTreeMap<MetricId, f32>,
    pub history: BTreeMap<MetricId, Arc<[f32]>>,
    pub health: Vec<(SourceId, Health)>,
    pub events: Arc<[Event]>,
    pub level: Level,
    /// When `level` last changed.
    pub level_since: Option<Instant>,
    /// The metric responsible for `level`, if it is not calm and comes from this machine.
    pub worst: Option<MetricId>,
    /// The remote target responsible for `level`, if one is worse than this machine.
    pub worst_target: Option<usize>,
    pub targets: Arc<[TargetStatus]>,
    pub status: BTreeMap<MetricId, MetricStatus>,
    /// 95th percentile of the total network rate over the history, bytes/s.
    pub net_scale_bps: f64,
}

impl Snapshot {
    pub fn value(&self, metric: MetricId) -> Option<f32> {
        self.values.get(&metric).copied()
    }

    pub fn history(&self, metric: MetricId) -> &[f32] {
        self.history.get(&metric).map_or(&[], |h| h)
    }

    /// The level of this machine alone, without remote targets.
    pub fn local_level(&self) -> Level {
        self.status
            .values()
            .map(|s| s.level)
            .max()
            .unwrap_or(Level::Calm)
    }

    pub fn level_of(&self, metric: MetricId) -> Level {
        self.status.get(&metric).map_or(Level::Calm, |s| s.level)
    }

    pub fn health(&self, source: SourceId) -> Health {
        self.health
            .iter()
            .find(|(s, _)| *s == source)
            .map_or(Health::Starting, |(_, h)| h.clone())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HealthKind {
    Starting,
    Ok,
    Stale,
    Dead,
    Unavailable,
    Failing,
}

impl From<&Health> for HealthKind {
    fn from(h: &Health) -> Self {
        match h {
            Health::Starting => HealthKind::Starting,
            Health::Ok => HealthKind::Ok,
            Health::Stale { .. } => HealthKind::Stale,
            Health::Dead { .. } => HealthKind::Dead,
            Health::Unavailable { .. } => HealthKind::Unavailable,
            Health::Failing { .. } => HealthKind::Failing,
        }
    }
}

pub struct StateEngine {
    capacity: usize,
    seq: u64,
    health: HealthTracker,
    last_health: BTreeMap<SourceId, HealthKind>,
    system: Option<SystemReading>,
    procs: Arc<[ProcInfo]>,
    sensors: Option<SensorReading>,
    gpu: Option<GpuReading>,
    zram: Option<ZramReading>,
    values: BTreeMap<MetricId, f32>,
    rings: BTreeMap<MetricId, VecDeque<f32>>,
    events: VecDeque<Event>,
    detector: Detector,
    level: Level,
    level_since: Option<Instant>,
    worst: Option<MetricId>,
    worst_target: Option<usize>,
    targets: Vec<Target>,
}

impl StateEngine {
    /// `capacity` is the number of history points kept per metric.
    pub fn new(capacity: usize, preset: &Preset) -> Self {
        StateEngine {
            capacity: capacity.max(2),
            seq: 0,
            health: HealthTracker::default(),
            last_health: BTreeMap::new(),
            system: None,
            procs: Arc::from([]),
            sensors: None,
            gpu: None,
            zram: None,
            values: BTreeMap::new(),
            rings: BTreeMap::new(),
            events: VecDeque::new(),
            detector: Detector::new(preset),
            level: Level::Calm,
            level_since: None,
            worst: None,
            worst_target: None,
            targets: Vec::new(),
        }
    }

    /// Adds a remote target; its messages carry the returned index.
    pub fn add_target(&mut self, target: Target) -> usize {
        self.targets.push(target);
        self.targets.len() - 1
    }

    pub fn register(&mut self, source: SourceId, interval: Duration) {
        self.health.register(source, interval);
        self.last_health.insert(source, HealthKind::Starting);
    }

    /// Applies one message from a source. Returns new events (level changes,
    /// anomalies) so the caller can journal and notify them.
    pub fn on_msg(&mut self, msg: SourceMsg) -> Vec<Event> {
        match msg {
            SourceMsg::Sample {
                source,
                at,
                reading,
            } => {
                self.health.seen(source, at);
                let mut events = Vec::new();
                for (metric, value) in self.apply(reading) {
                    self.values.insert(metric, value);
                    let ring = self.rings.entry(metric).or_default();
                    if ring.len() == self.capacity {
                        ring.pop_front();
                    }
                    ring.push_back(value);
                    events.extend(self.detector.on_value(metric, value, at));
                }
                self.update_level(at);
                for e in &events {
                    self.push_event(e.clone());
                }
                events
            }
            SourceMsg::Unavailable { source, at, reason } => {
                self.health.unavailable(source, reason);
                self.forget(source);
                self.update_level(at);
                Vec::new()
            }
            SourceMsg::Failed { source, error, .. } => {
                self.health.failed(source, error);
                Vec::new()
            }
            SourceMsg::Target { index, at, update } => {
                let Some(target) = self.targets.get_mut(index) else {
                    return Vec::new();
                };
                let events = target.on_update(update, at);
                self.update_level(at);
                for e in &events {
                    self.push_event(e.clone());
                }
                events
            }
        }
    }

    fn update_level(&mut self, at: Instant) {
        let (mut level, mut worst) = self.detector.worst();
        let mut worst_target = None;
        for (i, t) in self.targets.iter().enumerate() {
            let l = t.status().level;
            if l > level {
                (level, worst, worst_target) = (l, None, Some(i));
            }
        }
        if level != self.level {
            self.level_since = Some(at);
        }
        self.level = level;
        self.worst = worst;
        self.worst_target = worst_target;
    }

    /// Switches detection parameters (a new preset); history and levels stay.
    pub fn set_preset(&mut self, preset: &Preset) {
        self.detector.set_preset(preset);
        for t in &mut self.targets {
            t.set_preset(preset);
        }
        self.update_level(Instant::now());
    }

    /// Stores the reading and returns the metric values it carries.
    fn apply(&mut self, reading: Reading) -> Vec<(MetricId, f32)> {
        let mut out = Vec::new();
        match reading {
            Reading::System(s) => {
                out.push((MetricId::CpuTotal, s.cpu_pct));
                out.push((MetricId::RamPct, s.ram_pct()));
                out.push((MetricId::SwapPct, s.swap_pct()));
                out.push((MetricId::NetRx, s.net_rx_bps as f32));
                out.push((MetricId::NetTx, s.net_tx_bps as f32));
                out.push((MetricId::DiskRead, s.disk_read_bps as f32));
                out.push((MetricId::DiskWrite, s.disk_write_bps as f32));
                if let Some(fullest) = s.disks.iter().map(|d| d.used_pct()).reduce(f32::max) {
                    out.push((MetricId::DiskFullest, fullest));
                }
                self.system = Some(s);
            }
            Reading::Processes(procs) => {
                let top = procs.iter().map(|p| p.mem_pct).fold(0.0, f32::max);
                out.push((MetricId::TopProcMem, top));
                self.procs = procs;
            }
            Reading::Sensors(s) => {
                if let Some(t) = s.cpu_temp {
                    out.push((MetricId::CpuTemp, t));
                }
                self.sensors = Some(s);
            }
            Reading::Gpu(g) => {
                if let GpuReading::Active(stats) = &g {
                    out.push((MetricId::GpuUtil, stats.util_pct));
                    out.push((MetricId::GpuTemp, stats.temp_c));
                    out.push((MetricId::GpuPower, stats.power_w));
                    out.push((MetricId::VramPct, stats.vram_pct()));
                }
                self.gpu = Some(g);
            }
            Reading::Zram(z) => {
                out.push((MetricId::SwapRate, (z.swap_in_bps + z.swap_out_bps) as f32));
                self.zram = Some(z);
            }
        }
        out
    }

    /// Drops the data of a source that cannot work, so stale numbers are not shown.
    fn forget(&mut self, source: SourceId) {
        let metrics: &[MetricId] = match source {
            SourceId::Gpu => {
                self.gpu = None;
                &[
                    MetricId::GpuUtil,
                    MetricId::GpuTemp,
                    MetricId::GpuPower,
                    MetricId::VramPct,
                ]
            }
            SourceId::Sensors => {
                self.sensors = None;
                &[MetricId::CpuTemp]
            }
            SourceId::Zram => {
                self.zram = None;
                &[MetricId::SwapRate]
            }
            SourceId::System | SourceId::Processes => &[],
        };
        for m in metrics {
            self.values.remove(m);
            self.detector.forget(*m);
        }
    }

    pub fn push_event(&mut self, event: Event) {
        if self.events.len() == RECENT_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    /// Checks source liveness; returns events for sources whose health changed.
    pub fn check_health(&mut self, now: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        for (source, health) in self.health.all(now) {
            let kind = HealthKind::from(&health);
            let prev = self
                .last_health
                .insert(source, kind)
                .unwrap_or(HealthKind::Starting);
            if prev == kind || (prev == HealthKind::Starting && kind == HealthKind::Ok) {
                continue;
            }
            let (severity, text) = match &health {
                Health::Ok => (Severity::Info, "back to normal".to_owned()),
                Health::Stale { silent_for } => (
                    Severity::Warn,
                    format!("no data for {}s", silent_for.as_secs()),
                ),
                Health::Dead { silent_for } => (
                    Severity::Error,
                    format!("silent for {}s, considered dead", silent_for.as_secs()),
                ),
                Health::Unavailable { reason } => {
                    (Severity::Info, format!("unavailable: {reason}"))
                }
                Health::Failing { error } => (Severity::Warn, format!("failed: {error}")),
                Health::Starting => continue,
            };
            events.push(Event {
                at: SystemTime::now(),
                severity,
                subject: source.label().to_owned(),
                text,
                kind: EventKind::Source,
                target: None,
            });
        }
        for t in &mut self.targets {
            events.extend(t.check_silence(now));
        }
        self.update_level(now);
        for e in &events {
            self.push_event(e.clone());
        }
        events
    }

    pub fn snapshot(&mut self, now: Instant) -> Snapshot {
        self.seq += 1;
        let net_scale_bps = self.net_scale();
        Snapshot {
            seq: self.seq,
            system: self.system.clone(),
            procs: self.procs.clone(),
            sensors: self.sensors.clone(),
            gpu: self.gpu.clone(),
            zram: self.zram,
            values: self.values.clone(),
            history: self
                .rings
                .iter()
                .map(|(m, r)| (*m, r.iter().copied().collect::<Arc<[f32]>>()))
                .collect(),
            health: self.health.all(now),
            events: self.events.iter().cloned().collect(),
            level: self.level,
            level_since: self.level_since,
            worst: self.worst,
            worst_target: self.worst_target,
            targets: self.targets.iter().map(Target::status).collect(),
            status: self.detector.statuses(),
            net_scale_bps,
        }
    }

    fn net_scale(&self) -> f64 {
        let (Some(rx), Some(tx)) = (
            self.rings.get(&MetricId::NetRx),
            self.rings.get(&MetricId::NetTx),
        ) else {
            return MIN_NET_SCALE_BPS;
        };
        let mut totals: Vec<f32> = rx.iter().zip(tx).map(|(a, b)| a + b).collect();
        if totals.is_empty() {
            return MIN_NET_SCALE_BPS;
        }
        let idx = ((totals.len() - 1) as f32 * 0.95).round() as usize;
        let (_, p95, _) = totals.select_nth_unstable_by(idx, f32::total_cmp);
        f64::from(*p95).max(MIN_NET_SCALE_BPS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::GpuStats;

    fn sample(source: SourceId, at: Instant, reading: Reading) -> SourceMsg {
        SourceMsg::Sample {
            source,
            at,
            reading,
        }
    }

    fn system(cpu: f32) -> Reading {
        Reading::System(SystemReading {
            cpu_pct: cpu,
            ram_total: 100,
            ram_used: 40,
            ..SystemReading::default()
        })
    }

    #[test]
    fn a_down_target_is_the_worst_state() {
        use crate::target::TargetUpdate;
        let mut e = StateEngine::new(10, &Preset::default_preset());
        let t = Instant::now();
        let i = e.add_target(Target::host(
            "vps",
            Duration::from_secs(5),
            &Preset::default_preset(),
        ));
        for _ in 0..crate::target::DOWN_AFTER {
            e.on_msg(SourceMsg::Target {
                index: i,
                at: t,
                update: TargetUpdate::Host(Err("refused".into())),
            });
        }
        let s = e.snapshot(t);
        assert_eq!(s.level, Level::Down);
        assert_eq!(s.worst_target, Some(i));
        assert_eq!(s.worst, None);
        assert_eq!(s.targets[0].reason, "refused");
        assert_eq!(s.events.last().unwrap().subject, "vps");
    }

    #[test]
    fn keeps_a_bounded_history() {
        let mut e = StateEngine::new(3, &Preset::default_preset());
        let t = Instant::now();
        e.register(SourceId::System, Duration::from_secs(1));
        for cpu in [10.0, 20.0, 30.0, 40.0] {
            e.on_msg(sample(SourceId::System, t, system(cpu)));
        }
        let s = e.snapshot(t);
        assert_eq!(s.history(MetricId::CpuTotal), [20.0, 30.0, 40.0]);
        assert_eq!(s.value(MetricId::CpuTotal), Some(40.0));
        assert_eq!(s.value(MetricId::RamPct), Some(40.0));
    }

    #[test]
    fn asleep_gpu_has_no_metrics() {
        let mut e = StateEngine::new(10, &Preset::default_preset());
        let t = Instant::now();
        e.register(SourceId::Gpu, Duration::from_secs(1));
        let stats = GpuStats {
            util_pct: 50.0,
            vram_used: 1,
            vram_total: 2,
            ..GpuStats::default()
        };
        e.on_msg(sample(
            SourceId::Gpu,
            t,
            Reading::Gpu(GpuReading::Active(stats)),
        ));
        assert_eq!(e.snapshot(t).value(MetricId::VramPct), Some(50.0));
        e.on_msg(sample(SourceId::Gpu, t, Reading::Gpu(GpuReading::Asleep)));
        assert_eq!(e.snapshot(t).gpu, Some(GpuReading::Asleep));
    }

    #[test]
    fn health_changes_become_events() {
        let mut e = StateEngine::new(10, &Preset::default_preset());
        let t0 = Instant::now();
        let sec = Duration::from_secs(1);
        e.register(SourceId::System, sec);
        e.on_msg(sample(SourceId::System, t0, system(1.0)));
        assert!(e.check_health(t0).is_empty(), "starting → ok is not news");

        let events = e.check_health(t0 + sec * 5);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].severity, Severity::Warn);
        assert!(e.check_health(t0 + sec * 6).is_empty(), "no repeats");

        assert_eq!(e.check_health(t0 + sec * 20)[0].severity, Severity::Error);
        e.on_msg(sample(SourceId::System, t0 + sec * 21, system(1.0)));
        assert_eq!(e.check_health(t0 + sec * 21)[0].text, "back to normal");
        assert_eq!(e.snapshot(t0).events.len(), 3);
    }

    #[test]
    fn unavailable_source_drops_its_values() {
        let mut e = StateEngine::new(10, &Preset::default_preset());
        let t = Instant::now();
        e.register(SourceId::Sensors, Duration::from_secs(1));
        let s = SensorReading {
            cpu_temp: Some(60.0),
            ..SensorReading::default()
        };
        e.on_msg(sample(SourceId::Sensors, t, Reading::Sensors(s)));
        e.on_msg(SourceMsg::Unavailable {
            source: SourceId::Sensors,
            at: t,
            reason: "x".into(),
        });
        let snap = e.snapshot(t);
        assert_eq!(snap.value(MetricId::CpuTemp), None);
        assert!(snap.sensors.is_none());
    }

    #[test]
    fn network_scale_is_a_high_percentile_with_a_floor() {
        let mut e = StateEngine::new(100, &Preset::default_preset());
        let t = Instant::now();
        e.register(SourceId::System, Duration::from_secs(1));
        for i in 0..100 {
            let rx = if i < 96 { 1.0e6 } else { 500.0e6 };
            let r = SystemReading {
                net_rx_bps: rx,
                ..SystemReading::default()
            };
            e.on_msg(sample(SourceId::System, t, Reading::System(r)));
        }
        // 4 % of spikes sit above the 95th percentile, so the scale stays at the floor.
        assert_eq!(e.snapshot(t).net_scale_bps, MIN_NET_SCALE_BPS);
    }

    #[test]
    fn a_hot_cpu_raises_the_overall_level() {
        let mut e = StateEngine::new(100, &Preset::default_preset());
        let t0 = Instant::now();
        e.register(SourceId::Sensors, Duration::from_secs(1));
        let mut events = Vec::new();
        for i in 0..25 {
            let s = SensorReading {
                cpu_temp: Some(99.0),
                ..SensorReading::default()
            };
            events.extend(e.on_msg(sample(
                SourceId::Sensors,
                t0 + Duration::from_secs(i),
                Reading::Sensors(s),
            )));
        }
        let snap = e.snapshot(t0);
        assert_eq!(snap.level, Level::Critical);
        assert_eq!(snap.worst, Some(MetricId::CpuTemp));
        assert_eq!(snap.level_of(MetricId::CpuTemp), Level::Critical);
        assert!(events.iter().any(|e| matches!(
            e.kind,
            EventKind::Level {
                to: Level::Critical,
                ..
            }
        )));
        assert!(snap.events.iter().any(|e| e.subject == "cpu_temp"));

        // The sensor disappears: its level must not linger.
        e.on_msg(SourceMsg::Unavailable {
            source: SourceId::Sensors,
            at: t0,
            reason: "gone".into(),
        });
        assert_eq!(e.snapshot(t0).level, Level::Calm);
    }
}
