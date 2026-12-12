//! Remote targets: machines with `node_exporter` (`[[host]]`) and HTTP health
//! checks (`[[check]]`).
//!
//! Each target has its own level. A host runs the same detector as this
//! machine (thresholds from the preset) and is `down` when it cannot be
//! scraped several times in a row. A check is `down` after several failed
//! requests in a row, `alert` when it is slow or fails often.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::detect::{Detector, fmt_value};
use crate::model::{Event, EventKind, Level, MetricId, Severity};
use crate::preset::Preset;
use crate::reading::SystemReading;

/// Failures in a row before a target is `down`.
pub const DOWN_AFTER: u32 = 3;
/// How many recent check results the error rate is computed over.
pub const CHECK_WINDOW: usize = 20;
/// A check that fails this often (percent of the window) is an alert…
pub const ERR_ALERT_PCT: f32 = 20.0;
/// …once the window has at least this many results.
pub const ERR_MIN_SAMPLES: usize = 5;
/// History points kept per target (CPU for hosts, latency for checks).
pub const TARGET_HISTORY: usize = 120;

/// What a remote source reports.
#[derive(Debug, Clone)]
pub enum TargetUpdate {
    Host(Result<HostReading, String>),
    Check(CheckResult),
}

/// One scrape of a host's `node_exporter`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostReading {
    pub system: SystemReading,
    /// `nodename` the host reports about itself.
    pub hostname: Option<String>,
    pub cpu_temp: Option<f32>,
    /// False on the first scrape: CPU, network and disk rates need two.
    pub has_rates: bool,
    /// The busiest processes (from the agent; `node_exporter` has none).
    pub processes: Arc<[crate::reading::ProcInfo]>,
}

/// One HTTP request of a health check.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckResult {
    pub ok: bool,
    /// HTTP status, if an answer came at all.
    pub status: Option<u16>,
    pub latency_ms: f32,
    /// Why it failed (connection refused, timeout, `HTTP 503`).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Host,
    Check { slow_ms: u64 },
}

/// The latest numbers of a check, for the panel.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckView {
    pub status: Option<u16>,
    pub latency_ms: Option<f32>,
    /// Failed requests in the window, percent.
    pub err_pct: f32,
    pub samples: usize,
}

/// Everything the UI shows about a target.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetStatus {
    pub name: Arc<str>,
    pub kind: TargetKind,
    pub level: Level,
    /// One line: why the level is what it is.
    pub reason: String,
    /// When `level` last changed.
    pub since: Option<Instant>,
    /// When the target last answered.
    pub last_ok: Option<Instant>,
    /// No answer yet.
    pub waiting: bool,
    pub host: Option<HostReading>,
    pub check: Option<CheckView>,
    /// CPU % of a host, or latency (ms) of a check.
    pub history: Arc<[f32]>,
    /// The metric behind a host's level.
    pub worst_metric: Option<MetricId>,
}

/// State of one target inside the state engine.
pub struct Target {
    interval: Duration,
    fails: u32,
    detector: Detector,
    window: VecDeque<bool>,
    history: VecDeque<f32>,
    last_msg: Option<Instant>,
    /// Level from reachability alone (`down` or not), for host events.
    reach: Level,
    status: TargetStatus,
}

impl Target {
    pub fn host(name: &str, interval: Duration, preset: &Preset) -> Self {
        Self::new(name, TargetKind::Host, interval, preset)
    }

    pub fn check(name: &str, interval: Duration, slow_ms: u64, preset: &Preset) -> Self {
        Self::new(name, TargetKind::Check { slow_ms }, interval, preset)
    }

    fn new(name: &str, kind: TargetKind, interval: Duration, preset: &Preset) -> Self {
        Target {
            interval,
            fails: 0,
            detector: Detector::new(preset),
            window: VecDeque::new(),
            history: VecDeque::new(),
            last_msg: None,
            reach: Level::Calm,
            status: TargetStatus {
                name: Arc::from(name),
                kind,
                level: Level::Calm,
                reason: "connecting…".to_owned(),
                since: None,
                last_ok: None,
                waiting: true,
                host: None,
                check: None,
                history: Arc::from([]),
                worst_metric: None,
            },
        }
    }

    pub fn name(&self) -> &Arc<str> {
        &self.status.name
    }

    pub fn status(&self) -> TargetStatus {
        let mut s = self.status.clone();
        s.history = self.history.iter().copied().collect();
        s
    }

    pub fn set_preset(&mut self, preset: &Preset) {
        self.detector.set_preset(preset);
        if self.status.kind == TargetKind::Host {
            self.update_host_level(Instant::now());
        }
    }

    fn push_history(&mut self, v: f32) {
        if self.history.len() == TARGET_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(v);
    }

    /// Applies one report; returns the events it causes.
    pub fn on_update(&mut self, update: TargetUpdate, at: Instant) -> Vec<Event> {
        self.last_msg = Some(at);
        match update {
            TargetUpdate::Host(result) => self.on_host(result, at),
            TargetUpdate::Check(result) => self.on_check(result, at),
        }
    }

    fn on_host(&mut self, result: Result<HostReading, String>, at: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        match result {
            Ok(reading) => {
                self.fails = 0;
                self.status.waiting = false;
                self.status.last_ok = Some(at);
                for (metric, value) in host_metrics(&reading) {
                    for mut e in self.detector.on_value(metric, value, at) {
                        e.subject = format!("{}/{}", self.status.name, e.subject);
                        e.target = Some(self.status.name.clone());
                        events.push(e);
                    }
                }
                if reading.has_rates {
                    self.push_history(reading.system.cpu_pct);
                }
                self.status.host = Some(reading);
                if self.reach == Level::Down {
                    events.push(self.target_event(Level::Down, Level::Calm, "answers again"));
                }
                self.reach = Level::Calm;
            }
            Err(error) => {
                self.fails += 1;
                if self.fails >= DOWN_AFTER && self.reach != Level::Down {
                    let from = self.status.level;
                    self.reach = Level::Down;
                    self.status.reason = error.clone();
                    events.push(self.target_event(from, Level::Down, &error));
                } else if self.reach == Level::Down || self.status.waiting {
                    self.status.reason = error;
                }
            }
        }
        self.update_host_level(at);
        events
    }

    fn update_host_level(&mut self, at: Instant) {
        let (level, worst) = if self.reach == Level::Down {
            (Level::Down, None)
        } else {
            self.detector.worst()
        };
        if self.reach != Level::Down && !self.status.waiting {
            self.status.reason = match worst.and_then(|m| self.detector.status(m).map(|s| (m, s))) {
                Some((m, s)) => format!("{} {}", m.label(), fmt_value(m, s.value)),
                None => "all within thresholds".to_owned(),
            };
        }
        self.set_level(level, at);
        self.status.worst_metric = worst;
    }

    fn on_check(&mut self, r: CheckResult, at: Instant) -> Vec<Event> {
        let TargetKind::Check { slow_ms } = self.status.kind else {
            return Vec::new();
        };
        self.status.waiting = false;
        if self.window.len() == CHECK_WINDOW {
            self.window.pop_front();
        }
        self.window.push_back(r.ok);
        let failed = self.window.iter().filter(|ok| !**ok).count();
        let err_pct = failed as f32 / self.window.len() as f32 * 100.0;
        if r.ok {
            self.fails = 0;
            self.status.last_ok = Some(at);
            self.push_history(r.latency_ms);
        } else {
            self.fails += 1;
        }
        self.status.check = Some(CheckView {
            status: r.status,
            latency_ms: r.ok.then_some(r.latency_ms),
            err_pct,
            samples: self.window.len(),
        });

        let (level, reason) = if self.fails >= DOWN_AFTER {
            (
                Level::Down,
                r.error.unwrap_or_else(|| "no answer".to_owned()),
            )
        } else if self.window.len() >= ERR_MIN_SAMPLES && err_pct >= ERR_ALERT_PCT {
            (
                Level::Alert,
                format!("{err_pct:.0}% of the last {} failed", self.window.len()),
            )
        } else if r.ok && r.latency_ms > slow_ms as f32 {
            (Level::Alert, format!("slow: {}", fmt_ms(r.latency_ms)))
        } else if !r.ok {
            // A single failure: keep the level, but say what happened.
            (
                self.status.level,
                r.error.unwrap_or_else(|| "failed".to_owned()),
            )
        } else {
            (
                Level::Calm,
                format!(
                    "{} · {}",
                    r.status.map_or("ok".to_owned(), |s| format!("HTTP {s}")),
                    fmt_ms(r.latency_ms)
                ),
            )
        };
        self.status.reason = reason;
        let from = self.status.level;
        let mut events = Vec::new();
        if level != from {
            let text = if level == Level::Calm {
                format!("back to normal ({})", self.status.reason)
            } else {
                self.status.reason.clone()
            };
            events.push(self.target_event(from, level, &text));
        }
        self.set_level(level, at);
        events
    }

    /// A target whose source stopped reporting at all (a stuck thread) is down too.
    pub fn check_silence(&mut self, now: Instant) -> Vec<Event> {
        let limit = self.interval * 10 + Duration::from_secs(30);
        let silent = self
            .last_msg
            .is_some_and(|t| now.saturating_duration_since(t) > limit);
        if silent && self.status.level != Level::Down {
            let from = self.status.level;
            self.reach = Level::Down;
            self.status.reason = "no reports".to_owned();
            self.set_level(Level::Down, now);
            return vec![self.target_event(from, Level::Down, "no reports")];
        }
        Vec::new()
    }

    fn set_level(&mut self, level: Level, at: Instant) {
        if level != self.status.level {
            self.status.since = Some(at);
        }
        self.status.level = level;
    }

    fn target_event(&self, from: Level, to: Level, text: &str) -> Event {
        let severity = match to {
            Level::Calm => Severity::Info,
            Level::Alert => Severity::Warn,
            Level::Critical | Level::Down => Severity::Error,
        };
        Event {
            at: SystemTime::now(),
            severity,
            subject: self.status.name.to_string(),
            text: format!("{text} → {to}"),
            kind: EventKind::Target { from, to },
            target: Some(self.status.name.clone()),
        }
    }
}

/// The metrics of a host that go through detection. Rates only once they are real.
pub fn host_metrics(r: &HostReading) -> Vec<(MetricId, f32)> {
    let s = &r.system;
    let mut out = vec![
        (MetricId::RamPct, s.ram_pct()),
        (MetricId::SwapPct, s.swap_pct()),
    ];
    if r.has_rates {
        out.extend([
            (MetricId::CpuTotal, s.cpu_pct),
            (MetricId::NetRx, s.net_rx_bps as f32),
            (MetricId::NetTx, s.net_tx_bps as f32),
            (MetricId::DiskRead, s.disk_read_bps as f32),
            (MetricId::DiskWrite, s.disk_write_bps as f32),
        ]);
    }
    if let Some(fullest) = s.disks.iter().map(|d| d.used_pct()).reduce(f32::max) {
        out.push((MetricId::DiskFullest, fullest));
    }
    if let Some(t) = r.cpu_temp {
        out.push((MetricId::CpuTemp, t));
    }
    out
}

/// `120 ms`, `1.4 s`.
pub fn fmt_ms(ms: f32) -> String {
    if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::DiskInfo;

    fn preset() -> Preset {
        Preset::default_preset()
    }

    fn host(cpu: f32, disk_pct: u64) -> TargetUpdate {
        TargetUpdate::Host(Ok(HostReading {
            system: SystemReading {
                cpu_pct: cpu,
                ram_total: 100,
                ram_used: 30,
                disks: vec![DiskInfo {
                    mount: "/".into(),
                    total: 100,
                    used: disk_pct,
                }],
                ..SystemReading::default()
            },
            has_rates: true,
            ..HostReading::default()
        }))
    }

    fn ok(ms: f32) -> TargetUpdate {
        TargetUpdate::Check(CheckResult {
            ok: true,
            status: Some(200),
            latency_ms: ms,
            error: None,
        })
    }

    fn fail() -> TargetUpdate {
        TargetUpdate::Check(CheckResult {
            ok: false,
            status: None,
            latency_ms: 0.0,
            error: Some("connection refused".into()),
        })
    }

    #[test]
    fn host_goes_down_after_failures_in_a_row_and_comes_back() {
        let mut t = Target::host("vps", Duration::from_secs(5), &preset());
        let t0 = Instant::now();
        assert!(t.on_update(host(10.0, 40), t0).is_empty());
        assert_eq!(t.status().level, Level::Calm);
        let err = || TargetUpdate::Host(Err("tunnel closed".into()));
        assert!(t.on_update(err(), t0).is_empty());
        assert!(t.on_update(err(), t0).is_empty());
        let events = t.on_update(err(), t0);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            EventKind::Target {
                from: Level::Calm,
                to: Level::Down
            }
        );
        assert_eq!(events[0].target.as_deref(), Some("vps"));
        let s = t.status();
        assert_eq!(s.level, Level::Down);
        assert_eq!(s.reason, "tunnel closed");
        // Still down: no second event.
        assert!(t.on_update(err(), t0).is_empty());
        let events = t.on_update(host(10.0, 40), t0);
        assert_eq!(events.len(), 1);
        assert_eq!(t.status().level, Level::Calm);
    }

    #[test]
    fn host_thresholds_come_from_the_preset() {
        let mut t = Target::host("vps", Duration::from_secs(5), &preset());
        let t0 = Instant::now();
        let mut events = Vec::new();
        for i in 0..200 {
            events.extend(t.on_update(host(5.0, 97), t0 + Duration::from_secs(i * 5)));
        }
        let s = t.status();
        assert_eq!(s.level, Level::Critical, "{}", s.reason);
        assert_eq!(s.worst_metric, Some(MetricId::DiskFullest));
        assert!(s.reason.starts_with("disk"), "{}", s.reason);
        let level = events
            .iter()
            .find(|e| matches!(e.kind, EventKind::Level { .. }))
            .unwrap();
        assert_eq!(level.subject, "vps/disk_used_pct");
        assert_eq!(level.target.as_deref(), Some("vps"));
    }

    #[test]
    fn check_levels() {
        let mut t = Target::check("api", Duration::from_secs(30), 1000, &preset());
        let t0 = Instant::now();
        t.on_update(ok(120.0), t0);
        let s = t.status();
        assert_eq!(s.level, Level::Calm);
        assert_eq!(s.reason, "HTTP 200 · 120 ms");

        let events = t.on_update(ok(1500.0), t0);
        assert_eq!(t.status().level, Level::Alert);
        assert_eq!(t.status().reason, "slow: 1.5 s");
        assert_eq!(events.len(), 1);

        t.on_update(ok(100.0), t0);
        assert_eq!(t.status().level, Level::Calm);

        // One failure in 5 is 20 %: an alert, but not down.
        t.on_update(ok(100.0), t0);
        t.on_update(fail(), t0);
        assert_eq!(t.status().level, Level::Alert);
        t.on_update(fail(), t0);
        let events = t.on_update(fail(), t0);
        assert_eq!(t.status().level, Level::Down);
        assert_eq!(t.status().reason, "connection refused");
        assert_eq!(
            events[0].kind,
            EventKind::Target {
                from: Level::Alert,
                to: Level::Down
            }
        );
        assert_eq!(t.status().history.len(), 4, "latency only of answers");
    }

    #[test]
    fn a_first_failure_is_not_an_alert() {
        let mut t = Target::check("api", Duration::from_secs(30), 1000, &preset());
        assert!(t.on_update(fail(), Instant::now()).is_empty());
        assert_eq!(t.status().level, Level::Calm);
        assert_eq!(t.status().reason, "connection refused");
    }

    #[test]
    fn a_silent_target_is_down() {
        let mut t = Target::host("vps", Duration::from_secs(5), &preset());
        let t0 = Instant::now();
        t.on_update(host(10.0, 40), t0);
        assert!(t.check_silence(t0 + Duration::from_secs(60)).is_empty());
        let events = t.check_silence(t0 + Duration::from_secs(81));
        assert_eq!(events.len(), 1);
        assert_eq!(t.status().level, Level::Down);
    }

    #[test]
    fn first_scrape_does_not_feed_rates() {
        let r = HostReading {
            has_rates: false,
            ..HostReading::default()
        };
        let metrics: Vec<_> = host_metrics(&r).into_iter().map(|(m, _)| m).collect();
        assert!(!metrics.contains(&MetricId::CpuTotal));
        assert!(metrics.contains(&MetricId::RamPct));
    }
}
