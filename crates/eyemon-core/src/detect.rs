//! Detection: an EWMA baseline with z-score anomalies, and absolute thresholds
//! with duration that set the level of a metric (PLAN.md, 5.1–5.3).
//!
//! Levels drive the status color and notifications. Anomalies only feed the
//! event log and the eye.

use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime};

use crate::model::{Event, EventKind, Level, MetricId, Severity};
use crate::preset::{Detect, Preset, ResolvedRule};

/// Exponentially weighted baseline with a half-life in seconds.
///
/// The spread is estimated from differences between consecutive samples
/// (`var ≈ E[(xₜ − xₜ₋₁)²] / 2`), not from deviations from the mean: that measures
/// short-term noise and stays small during a slow trend, so a leak does not
/// widen its own tolerance and "become normal".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ewma {
    pub mean: f32,
    /// Noise variance.
    pub var: f32,
    /// Seconds of data seen; the baseline is trusted after one half-life.
    pub age: f32,
    started: bool,
}

impl Ewma {
    /// Folds in `x`, observed `dt` seconds after the previous sample, which
    /// differed from it by `step` (None for the first sample).
    pub fn update(&mut self, x: f32, step: Option<f32>, dt: f32, half_life: f32) {
        if !self.started {
            self.mean = x;
            self.started = true;
            return;
        }
        let alpha = 1.0 - (-dt.max(0.0) * std::f32::consts::LN_2 / half_life).exp();
        self.mean += alpha * (x - self.mean);
        if let Some(step) = step {
            self.var += alpha * (step * step / 2.0 - self.var);
        }
        self.age += dt.max(0.0);
    }

    pub fn z(&self, x: f32, min_std: f32) -> f32 {
        (x - self.mean) / self.var.sqrt().max(min_std).max(f32::EPSILON)
    }

    /// Starts over from `x`, for example when a lasting change becomes the new normal.
    pub fn reset(&mut self, x: f32) {
        *self = Ewma {
            mean: x,
            started: true,
            ..Ewma::default()
        };
    }
}

/// After an anomaly lasts this many half-lives, its level becomes the new normal.
pub const NEW_NORMAL_AFTER: f32 = 10.0;

/// State of one metric.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricStatus {
    pub value: f32,
    pub level: Level,
    pub z: f32,
    pub anomalous: bool,
    /// When `level` last changed.
    pub since: Instant,
}

#[derive(Debug, Clone)]
struct Tracker {
    ewma: Ewma,
    status: MetricStatus,
    last_at: Option<Instant>,
    last_value: Option<f32>,
    anomalous_since: Option<Instant>,
    /// Since when z is above `z_enter` / below `z_exit`.
    over_since: Option<Instant>,
    under_since: Option<Instant>,
    /// Continuous time above warn / crit, and below the clear bounds.
    above_warn: Option<Instant>,
    above_crit: Option<Instant>,
    below_clear: Option<Instant>,
    below_warn: Option<Instant>,
}

impl Tracker {
    fn new(at: Instant) -> Self {
        Tracker {
            ewma: Ewma::default(),
            status: MetricStatus {
                value: 0.0,
                level: Level::Calm,
                z: 0.0,
                anomalous: false,
                since: at,
            },
            last_at: None,
            last_value: None,
            anomalous_since: None,
            over_since: None,
            under_since: None,
            above_warn: None,
            above_crit: None,
            below_clear: None,
            below_warn: None,
        }
    }
}

/// Runs detection for every metric.
#[derive(Debug, Clone)]
pub struct Detector {
    detect: Detect,
    rules: BTreeMap<MetricId, ResolvedRule>,
    trackers: BTreeMap<MetricId, Tracker>,
}

impl Detector {
    pub fn new(preset: &Preset) -> Self {
        let mut d = Detector {
            detect: Detect::default(),
            rules: BTreeMap::new(),
            trackers: BTreeMap::new(),
        };
        d.set_preset(preset);
        d
    }

    /// Switches parameters. Baselines are kept; levels start over, since they
    /// were reached under other thresholds, and rise again after their hold.
    pub fn set_preset(&mut self, preset: &Preset) {
        self.detect = preset.detect.clone();
        self.rules = preset
            .resolved_rules()
            .into_iter()
            .map(|r| (r.metric, r))
            .collect();
        for t in self.trackers.values_mut() {
            t.status.level = Level::Calm;
            t.above_warn = None;
            t.above_crit = None;
            t.below_clear = None;
            t.below_warn = None;
        }
    }

    /// Feeds one value; returns events for level changes and anomalies.
    pub fn on_value(&mut self, metric: MetricId, value: f32, at: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        if !value.is_finite() {
            return events;
        }
        let detect = self.detect.clone();
        let rule = self.rules.get(&metric).copied();
        let t = self
            .trackers
            .entry(metric)
            .or_insert_with(|| Tracker::new(at));
        let dt = t
            .last_at
            .map_or(0.0, |last| at.saturating_duration_since(last).as_secs_f32());
        t.last_at = Some(at);
        t.status.value = value;

        if let Some(rule) = rule {
            let shown = metric.to_preset_units(value);
            let from = t.status.level;
            let to = next_level(t, &rule, shown, at);
            if to != from {
                t.status.level = to;
                t.status.since = at;
                events.push(level_event(metric, from, to, shown, &rule));
            }
        }

        // z-score; the baseline freezes while the metric is unusual or alarming,
        // otherwise a lasting problem would quickly become "normal".
        let min_std = detect.min_std_frac * metric.scale();
        let warmed = t.ewma.age >= detect.half_life_s;
        t.status.z = if t.ewma.started {
            t.ewma.z(value, min_std)
        } else {
            0.0
        };
        let z = t.status.z;
        let step = t.last_value.map(|prev| value - prev);
        t.last_value = Some(value);
        // Only "more than usual" matters: every metric here is worse when higher.
        // A deviation must last `hold_s` to count, so a compile or a page load
        // (seconds of 100 % CPU) is not news.
        let over = warmed && z > detect.z_enter;
        mark(&mut t.over_since, over, at);
        mark(&mut t.under_since, z < detect.z_exit, at);
        let hold = Duration::from_secs_f32(detect.hold_s);
        let held = |since: Option<Instant>, need: Duration| {
            since.is_some_and(|s| at.saturating_duration_since(s) >= need)
        };
        if !t.status.anomalous && held(t.over_since, hold) {
            t.status.anomalous = true;
            t.anomalous_since = Some(at);
            events.push(Event {
                at: SystemTime::now(),
                severity: Severity::Info,
                subject: metric.key().to_owned(),
                text: format!("unusual: {} (z {z:+.1})", fmt_value(metric, value)),
                kind: EventKind::Anomaly { metric, z },
                target: None,
            });
        } else if t.status.anomalous && held(t.under_since, hold / 2) {
            t.status.anomalous = false;
            t.anomalous_since = None;
            events.push(Event {
                at: SystemTime::now(),
                severity: Severity::Info,
                subject: metric.key().to_owned(),
                text: format!("usual again: {}", fmt_value(metric, value)),
                kind: EventKind::AnomalyEnded { metric },
                target: None,
            });
        } else if t.status.anomalous
            && t.anomalous_since.is_some_and(|since| {
                at.saturating_duration_since(since).as_secs_f32()
                    > NEW_NORMAL_AFTER * detect.half_life_s
            })
        {
            // A lasting change (a new background app, a different workload) is
            // the new normal; staying "unusual" forever would say nothing.
            t.status.anomalous = false;
            t.anomalous_since = None;
            t.ewma.reset(value);
            t.status.z = 0.0;
            events.push(Event {
                at: SystemTime::now(),
                severity: Severity::Info,
                subject: metric.key().to_owned(),
                text: format!("new normal: {}", fmt_value(metric, value)),
                kind: EventKind::AnomalyEnded { metric },
                target: None,
            });
        }
        // The baseline also waits while a deviation is still being held.
        if !t.status.anomalous && !over && t.status.level == Level::Calm {
            t.ewma.update(value, step, dt, detect.half_life_s);
        }
        events
    }

    pub fn status(&self, metric: MetricId) -> Option<&MetricStatus> {
        self.trackers.get(&metric).map(|t| &t.status)
    }

    pub fn statuses(&self) -> BTreeMap<MetricId, MetricStatus> {
        self.trackers
            .iter()
            .map(|(m, t)| (*m, t.status.clone()))
            .collect()
    }

    /// The worst level over all metrics, and the metric that has it
    /// (the most recent one among equals).
    pub fn worst(&self) -> (Level, Option<MetricId>) {
        self.trackers
            .iter()
            .filter(|(_, t)| t.status.level > Level::Calm)
            .max_by(|a, b| {
                a.1.status
                    .level
                    .cmp(&b.1.status.level)
                    .then(a.1.status.since.cmp(&b.1.status.since))
            })
            .map_or((Level::Calm, None), |(m, t)| (t.status.level, Some(*m)))
    }

    /// Drops a metric whose source went away, so its level does not linger.
    pub fn forget(&mut self, metric: MetricId) {
        self.trackers.remove(&metric);
    }
}

/// Remembers since when `cond` holds.
fn mark(slot: &mut Option<Instant>, cond: bool, at: Instant) {
    if cond {
        slot.get_or_insert(at);
    } else {
        *slot = None;
    }
}

/// Moves the level up after `hold` above a threshold, and down after `hold / 2`
/// below the clear bound (critical clears below warn).
fn next_level(t: &mut Tracker, rule: &ResolvedRule, x: f32, at: Instant) -> Level {
    let track = |slot: &mut Option<Instant>, cond: bool| mark(slot, cond, at);
    track(&mut t.above_warn, x >= rule.warn);
    track(&mut t.above_crit, x >= rule.crit);
    track(&mut t.below_clear, x < rule.clear);
    track(&mut t.below_warn, x < rule.warn);

    let held = |slot: Option<Instant>, need: f32| {
        slot.is_some_and(|since| {
            at.saturating_duration_since(since) >= Duration::from_secs_f32(need)
        })
    };
    let up = rule.hold_s;
    let down = rule.hold_s / 2.0;
    let mut level = t.status.level;
    if level < Level::Critical && held(t.above_crit, up) {
        level = Level::Critical;
    } else if level < Level::Alert && held(t.above_warn, up) {
        level = Level::Alert;
    }
    if level == Level::Critical && held(t.below_warn, down) {
        level = Level::Alert;
    }
    if level == Level::Alert && held(t.below_clear, down) {
        level = Level::Calm;
    }
    level
}

fn level_event(metric: MetricId, from: Level, to: Level, shown: f32, rule: &ResolvedRule) -> Event {
    let severity = match to {
        Level::Calm => Severity::Info,
        Level::Alert => Severity::Warn,
        Level::Critical | Level::Down => Severity::Error,
    };
    let unit = unit(metric);
    let text = if to > from {
        let bound = if to == Level::Critical {
            rule.crit
        } else {
            rule.warn
        };
        format!(
            "{shown:.1}{unit} ≥ {bound}{unit} for {}s → {to}",
            rule.hold_s
        )
    } else {
        let bound = if from == Level::Critical {
            rule.warn
        } else {
            rule.clear
        };
        format!(
            "{shown:.1}{unit} < {bound}{unit} for {}s → {to}",
            rule.hold_s / 2.0
        )
    };
    Event {
        at: SystemTime::now(),
        severity,
        subject: metric.key().to_owned(),
        text,
        kind: EventKind::Level { metric, from, to },
        target: None,
    }
}

fn unit(metric: MetricId) -> &'static str {
    match metric {
        MetricId::CpuTemp | MetricId::GpuTemp => "°C",
        MetricId::GpuPower => " W",
        m if m.is_rate() => " MB/s",
        _ => "%",
    }
}

/// A value with its unit, rates converted to MB/s.
pub fn fmt_value(metric: MetricId, value: f32) -> String {
    format!("{:.1}{}", metric.to_preset_units(value), unit(metric))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preset(rules: &str) -> Preset {
        Preset::from_toml_str(&format!(
            "name = \"t\"\n[detect]\nhalf_life_s = 10\nz_enter = 3.0\nz_exit = 1.5\nhold_s = 5\n{rules}"
        ))
        .unwrap()
    }

    const TEMP_RULE: &str = "[[rule]]\nmetric = \"cpu_temp\"\nwarn = 90\ncrit = 98\nhold_s = 20\n";

    /// Feeds `values` one per second; returns all events.
    fn feed(
        d: &mut Detector,
        metric: MetricId,
        t0: Instant,
        start: u64,
        values: &[f32],
    ) -> Vec<Event> {
        values
            .iter()
            .enumerate()
            .flat_map(|(i, v)| d.on_value(metric, *v, t0 + Duration::from_secs(start + i as u64)))
            .collect()
    }

    /// A deterministic pseudo-noise sequence in -1..1.
    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                ((x >> 16) & 0x7fff) as f32 / 16_383.5 - 1.0
            })
            .collect()
    }

    #[test]
    fn ewma_follows_a_step_with_the_half_life() {
        let mut e = Ewma::default();
        e.update(0.0, None, 0.0, 10.0);
        for _ in 0..10 {
            e.update(100.0, Some(0.0), 1.0, 10.0);
        }
        assert!((e.mean - 50.0).abs() < 1.0, "{}", e.mean);
    }

    #[test]
    fn noise_produces_no_anomalies() {
        let mut d = Detector::new(&preset(""));
        let t0 = Instant::now();
        let values: Vec<f32> = noise(3600, 7).iter().map(|n| 40.0 + 3.0 * n).collect();
        let events = feed(&mut d, MetricId::CpuTotal, t0, 0, &values);
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn a_spike_enters_and_leaves_exactly_once() {
        let mut d = Detector::new(&preset(""));
        let t0 = Instant::now();
        let mut values: Vec<f32> = noise(120, 3).iter().map(|n| 20.0 + n).collect();
        values.extend([95.0; 20]);
        values.extend(noise(60, 5).iter().map(|n| 20.0 + n));
        let events = feed(&mut d, MetricId::CpuTotal, t0, 0, &values);
        let kinds: Vec<_> = events
            .iter()
            .map(|e| std::mem::discriminant(&e.kind))
            .collect();
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(matches!(events[0].kind, EventKind::Anomaly { .. }));
        assert!(matches!(events[1].kind, EventKind::AnomalyEnded { .. }));
        assert_ne!(kinds[0], kinds[1]);
    }

    #[test]
    fn a_slow_leak_does_not_become_normal() {
        // Realistic settings: a two-minute half-life.
        let p = Preset::from_toml_str("name = \"t\"\n[detect]\nhalf_life_s = 120\nhold_s = 10")
            .unwrap();
        let mut d = Detector::new(&p);
        let t0 = Instant::now();
        let flat: Vec<f32> = noise(300, 9).iter().map(|n| 50.0 + 0.3 * n).collect();
        feed(&mut d, MetricId::RamPct, t0, 0, &flat);
        // RAM climbs 0.2 %/s (12 %/min) for two minutes.
        let leak: Vec<f32> = (0..120).map(|i| 50.0 + i as f32 * 0.2).collect();
        let events = feed(&mut d, MetricId::RamPct, t0, 300, &leak);
        let s = d.status(MetricId::RamPct).unwrap();
        assert!(s.anomalous, "the leak was absorbed: z = {}", s.z);
        assert_eq!(events.len(), 1, "{events:?}");
    }

    #[test]
    fn warm_up_suppresses_early_anomalies() {
        let mut d = Detector::new(&preset(""));
        let t0 = Instant::now();
        let events = feed(&mut d, MetricId::CpuTotal, t0, 0, &[10.0, 10.0, 90.0, 10.0]);
        assert!(events.is_empty());
    }

    #[test]
    fn short_spike_below_hold_does_not_raise_the_level() {
        let mut d = Detector::new(&preset(TEMP_RULE));
        let t0 = Instant::now();
        let mut v = vec![70.0; 5];
        v.extend([95.0; 15]);
        v.extend([70.0; 5]);
        let events = feed(&mut d, MetricId::CpuTemp, t0, 0, &v);
        assert!(
            events
                .iter()
                .all(|e| !matches!(e.kind, EventKind::Level { .. }))
        );
    }

    #[test]
    fn a_long_spike_raises_and_then_clears() {
        let mut d = Detector::new(&preset(TEMP_RULE));
        let t0 = Instant::now();
        let mut v = vec![95.0; 25];
        v.extend([99.0; 25]);
        v.extend([70.0; 25]);
        let levels: Vec<(Level, Level)> = feed(&mut d, MetricId::CpuTemp, t0, 0, &v)
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::Level { from, to, .. } => Some((from, to)),
                _ => None,
            })
            .collect();
        assert_eq!(
            levels,
            [
                (Level::Calm, Level::Alert),
                (Level::Alert, Level::Critical),
                (Level::Critical, Level::Calm)
            ]
        );
    }

    #[test]
    fn jitter_around_the_bound_does_not_flap() {
        let mut d = Detector::new(&preset(TEMP_RULE));
        let t0 = Instant::now();
        feed(&mut d, MetricId::CpuTemp, t0, 0, &[92.0; 25]);
        assert_eq!(d.status(MetricId::CpuTemp).unwrap().level, Level::Alert);
        // Hovering between clear (85.5) and warn keeps the alert, no events.
        let wobble: Vec<f32> = (0..120)
            .map(|i| if i % 2 == 0 { 89.0 } else { 91.0 })
            .collect();
        let events = feed(&mut d, MetricId::CpuTemp, t0, 25, &wobble);
        assert!(
            events
                .iter()
                .all(|e| !matches!(e.kind, EventKind::Level { .. })),
            "{events:?}"
        );
    }

    #[test]
    fn zero_hold_is_immediate() {
        let mut d = Detector::new(&preset(
            "[[rule]]\nmetric = \"disk_used_pct\"\nwarn = 85\ncrit = 95\nhold_s = 0\n",
        ));
        let t0 = Instant::now();
        let events = feed(&mut d, MetricId::DiskFullest, t0, 0, &[96.0]);
        assert!(matches!(
            events[0].kind,
            EventKind::Level {
                to: Level::Critical,
                ..
            }
        ));
    }

    #[test]
    fn worst_is_the_highest_level() {
        let mut d = Detector::new(&preset(&format!(
            "{TEMP_RULE}[[rule]]\nmetric = \"disk_used_pct\"\nwarn = 85\ncrit = 95\nhold_s = 0\n"
        )));
        let t0 = Instant::now();
        assert_eq!(d.worst(), (Level::Calm, None));
        feed(&mut d, MetricId::DiskFullest, t0, 0, &[90.0]);
        feed(&mut d, MetricId::CpuTemp, t0, 0, &[99.0; 25]);
        assert_eq!(d.worst(), (Level::Critical, Some(MetricId::CpuTemp)));
    }

    #[test]
    fn rates_compare_in_mb_per_second() {
        let mut d = Detector::new(&preset(
            "[[rule]]\nmetric = \"swap_rate_mb_s\"\nwarn = 20\ncrit = 80\nhold_s = 0\n",
        ));
        let events = d.on_value(MetricId::SwapRate, 30e6, Instant::now());
        assert!(matches!(
            events[0].kind,
            EventKind::Level {
                to: Level::Alert,
                ..
            }
        ));
        assert!(events[0].text.contains("MB/s"), "{}", events[0].text);
    }

    #[test]
    fn short_bursts_and_drops_are_not_anomalies() {
        let mut d = Detector::new(&preset(""));
        let t0 = Instant::now();
        let mut values: Vec<f32> = noise(60, 4).iter().map(|n| 20.0 + n).collect();
        // A 3 s build burst, a quiet minute, then a drop to zero.
        values.extend([100.0; 3]);
        values.extend(noise(60, 6).iter().map(|n| 20.0 + n));
        values.extend([0.0; 30]);
        let events = feed(&mut d, MetricId::CpuTotal, t0, 0, &values);
        assert!(events.is_empty(), "{events:?}");
    }

    #[test]
    fn a_new_preset_re_evaluates_levels() {
        let mut d = Detector::new(&preset(TEMP_RULE));
        let t0 = Instant::now();
        feed(&mut d, MetricId::CpuTemp, t0, 0, &[99.0; 25]);
        assert_eq!(d.worst().0, Level::Critical);
        let gaming =
            preset("[[rule]]\nmetric = \"cpu_temp\"\nwarn = 95\ncrit = 100\nhold_s = 20\n");
        d.set_preset(&gaming);
        assert_eq!(d.worst().0, Level::Calm);
        let events = feed(&mut d, MetricId::CpuTemp, t0, 25, &[99.0; 25]);
        assert_eq!(d.worst().0, Level::Alert);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn a_lasting_change_becomes_the_new_normal() {
        let mut d = Detector::new(&preset(""));
        let t0 = Instant::now();
        let base: Vec<f32> = noise(60, 1).iter().map(|n| 10.0 + 0.5 * n).collect();
        feed(&mut d, MetricId::CpuTotal, t0, 0, &base);
        // Jumps to 40 % and stays there for longer than 10 half-lives (100 s).
        let events = feed(&mut d, MetricId::CpuTotal, t0, 60, &[40.0; 150]);
        assert!(matches!(
            events.first().map(|e| e.kind),
            Some(EventKind::Anomaly { .. })
        ));
        assert!(
            events.last().unwrap().text.starts_with("new normal"),
            "{events:?}"
        );
        assert!(!d.status(MetricId::CpuTotal).unwrap().anomalous);
        // And the old level is now the unusual one.
        let events = feed(&mut d, MetricId::CpuTotal, t0, 210, &[40.0; 20]);
        assert!(events.is_empty());
    }
}

#[cfg(test)]
mod properties {
    use super::*;
    use proptest::prelude::*;

    const RULES: &str = "name = \"p\"\n\
        [[rule]]\nmetric = \"cpu_temp\"\nwarn = 90\ncrit = 98\nhold_s = 5\n\
        [[rule]]\nmetric = \"ram_used_pct\"\nwarn = 85\ncrit = 93\nhold_s = 0\n";

    proptest! {
        #[test]
        fn never_produces_non_finite_numbers(values in prop::collection::vec(-1e6f32..1e6, 1..300)) {
            let mut d = Detector::new(&Preset::from_toml_str(RULES).unwrap());
            let t0 = Instant::now();
            for (i, v) in values.iter().enumerate() {
                d.on_value(MetricId::CpuTemp, *v, t0 + Duration::from_millis(500 * i as u64));
                let s = d.status(MetricId::CpuTemp).unwrap();
                prop_assert!(s.z.is_finite());
            }
        }

        #[test]
        fn worst_is_the_max_of_all_levels(
            temps in prop::collection::vec(50f32..110.0, 1..80),
            rams in prop::collection::vec(0f32..100.0, 1..80),
        ) {
            let mut d = Detector::new(&Preset::from_toml_str(RULES).unwrap());
            let t0 = Instant::now();
            for i in 0..temps.len().max(rams.len()) {
                let at = t0 + Duration::from_secs(i as u64);
                if let Some(t) = temps.get(i) { d.on_value(MetricId::CpuTemp, *t, at); }
                if let Some(r) = rams.get(i) { d.on_value(MetricId::RamPct, *r, at); }
                let max = d.statuses().values().map(|s| s.level).max().unwrap_or(Level::Calm);
                prop_assert_eq!(d.worst().0, max);
            }
        }

        #[test]
        fn the_level_never_rises_before_hold(values in prop::collection::vec(0f32..120.0, 1..5)) {
            // Fewer samples than the 5 s hold, one per second: no rise is possible.
            let mut d = Detector::new(&Preset::from_toml_str(RULES).unwrap());
            let t0 = Instant::now();
            for (i, v) in values.iter().enumerate() {
                d.on_value(MetricId::CpuTemp, *v, t0 + Duration::from_secs(i as u64));
            }
            prop_assert_eq!(d.status(MetricId::CpuTemp).unwrap().level, Level::Calm);
        }
    }
}
