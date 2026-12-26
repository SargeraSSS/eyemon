use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use eyemon_core::apps::App;
use eyemon_core::insight;
use eyemon_core::model::{Level, MetricId};
use eyemon_core::preset::ResolvedMapping;
use eyemon_core::reading::{GpuReading, ProcInfo};
use eyemon_core::signals::{Focus, Signals};
use eyemon_core::state::{MIN_NET_SCALE_BPS, Snapshot};
use eyemon_core::target::{TargetKind, TargetStatus};
use eyemon_sources::battery;
use eyemon_sources::services::Trouble;
use serde::Serialize;

const EVENTS: usize = 20;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename = "state")]
pub struct State {
    pub at: i64,
    pub live: bool,
    pub level: Level,
    pub since: i64,
    pub muted: bool,
    pub insight: Arc<Insight>,
    pub cpu: Cpu,
    pub gpu: Gpu,
    pub mem: Mem,
    pub net: Net,
    pub disks: Arc<[Disk]>,
    pub disk_io: DiskIo,
    pub battery: Option<Battery>,
    pub signals: Art,
    pub focus: Option<&'static str>,
    pub status: Arc<BTreeMap<&'static str, Status>>,
    pub apps: Arc<[App]>,
    pub targets: Arc<[Target]>,
    pub services: Arc<[Service]>,
    pub events: Arc<[Event]>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Insight {
    pub level: Level,
    pub headline: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cpu {
    pub pct: Option<f32>,
    pub temp: Option<f32>,
    pub freq_mhz: Option<u32>,
    pub cores: Arc<[u8]>,
    pub load: [f64; 3],
    pub fans: Arc<[Fan]>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fan {
    pub name: String,
    pub rpm: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Gpu {
    pub state: &'static str,
    pub name: Option<Arc<str>>,
    pub pct: Option<f32>,
    pub temp: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mem {
    pub used: Option<u64>,
    pub total: Option<u64>,
    pub pct: Option<f32>,
    pub swap_used: Option<u64>,
    pub swap_total: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Net {
    pub rx: Option<u64>,
    pub tx: Option<u64>,
    pub iface: Option<Arc<str>>,
    pub scale: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Disk {
    pub mount: String,
    pub used: u64,
    pub total: u64,
    pub pct: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiskIo {
    pub read: Option<u64>,
    pub write: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Battery {
    pub pct: Option<f32>,
    pub charging: bool,
    pub power_w: Option<f32>,
    pub health_pct: Option<f32>,
}

impl From<&Trouble> for Service {
    fn from(t: &Trouble) -> Self {
        Service {
            name: t.name.clone(),
            kind: t.kind,
            level: t.level,
            reason: t.reason.clone(),
        }
    }
}

impl From<&battery::Battery> for Battery {
    fn from(b: &battery::Battery) -> Self {
        Battery {
            pct: b.pct.map(one),
            charging: b.charging,
            power_w: b.power_w.map(one),
            health_pct: b.health_pct.map(one),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Art {
    pub load: f32,
    pub memory: f32,
    pub flow: f32,
    pub jitter: f32,
    pub heat: f32,
    pub errors: f32,
    pub gpu: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub level: Level,
    pub anomalous: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Target {
    pub name: Arc<str>,
    pub kind: &'static str,
    pub level: Level,
    pub reason: String,
    pub latency_ms: Option<f32>,
    pub uptime_pct: Option<f32>,
    pub cert_days: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Service {
    pub name: String,
    pub kind: &'static str,
    pub level: Level,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub at: i64,
    pub severity: String,
    pub source: String,
    pub text: String,
}

pub fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn round(v: f32, digits: i32) -> f32 {
    let scale = 10f32.powi(digits);
    (v * scale).round() / scale
}

fn one(v: f32) -> f32 {
    round(v, 1)
}

pub struct Around<'a> {
    pub mapping: &'a ResolvedMapping,
    pub apps: &'a Arc<[App]>,
    pub battery: Option<Battery>,
    pub services: Arc<[Service]>,
    pub fresh_trouble: Option<Level>,
    pub agents: &'a [String],
    pub uptime: &'a dyn Fn(&str) -> Option<f32>,
    pub cert_days: &'a dyn Fn(&str) -> Option<i64>,
    pub muted: bool,
    pub step: std::time::Duration,
}

fn keep<T: PartialEq + Clone>(old: Option<&Arc<[T]>>, new: Vec<T>) -> Arc<[T]> {
    match old {
        Some(old) if **old == *new => old.clone(),
        _ => new.into(),
    }
}

fn keep_name(old: Option<&Arc<str>>, new: &str) -> Arc<str> {
    match old {
        Some(old) if **old == *new => old.clone(),
        _ => new.into(),
    }
}

pub fn build(snap: &Snapshot, around: &Around<'_>, last: Option<&State>) -> State {
    let now = Instant::now();
    let at = unix_ms(SystemTime::now());
    let sys = snap.system.as_ref();
    let signals = Signals::from_snapshot(snap, around.mapping, now);
    let level = snap.level.max(around.fresh_trouble.unwrap_or_default());
    let focus = match signals.focus {
        Some(Focus::Targets) => Some("targets"),
        Some(Focus::Metric(m)) => Some(place(m)),
        None => around.fresh_trouble.map(|_| "services"),
    };
    let insight = insight(snap, around, level, now);
    let status: BTreeMap<_, _> = snap
        .status
        .iter()
        .map(|(m, s)| {
            let status = Status {
                level: s.level,
                anomalous: s.anomalous,
            };
            (m.key(), status)
        })
        .collect();
    let gpu = gpu(snap, last);
    State {
        at,
        live: true,
        level,
        since: last.filter(|l| l.level == level).map_or(at, |l| l.since),
        muted: around.muted,
        insight: match last {
            Some(l) if *l.insight == insight => l.insight.clone(),
            _ => Arc::new(insight),
        },
        cpu: Cpu {
            pct: sys.map(|s| one(s.cpu_pct)),
            temp: snap.sensors.as_ref().and_then(|s| s.cpu_temp).map(one),
            freq_mhz: sys.map(|s| s.freq_mhz).filter(|f| *f > 0),
            cores: sys.map_or_else(Default::default, |s| {
                s.cores
                    .iter()
                    .map(|c| c.round().clamp(0.0, 100.0) as u8)
                    .collect()
            }),
            load: sys.map_or([0.0; 3], |s| s.load),
            fans: keep(
                last.map(|l| &l.cpu.fans),
                snap.sensors.as_ref().map_or_else(Vec::new, |s| {
                    let fans = s.fans.iter();
                    fans.map(|(name, rpm)| Fan {
                        name: name.clone(),
                        rpm: *rpm,
                    })
                    .collect()
                }),
            ),
        },
        mem: Mem {
            used: sys.map(|s| s.ram_used),
            total: sys.map(|s| s.ram_total),
            pct: sys.map(|s| one(s.ram_pct())),
            swap_used: sys.map(|s| s.swap_used),
            swap_total: sys.map(|s| s.swap_total),
        },
        net: Net {
            rx: sys.map(|s| s.net_rx_bps as u64),
            tx: sys.map(|s| s.net_tx_bps as u64),
            iface: sys
                .filter(|s| !s.net_iface.is_empty())
                .map(|s| keep_name(last.and_then(|l| l.net.iface.as_ref()), &s.net_iface)),
            scale: snap.net_scale_bps.max(MIN_NET_SCALE_BPS) as u64,
        },
        disks: keep(
            last.map(|l| &l.disks),
            sys.map_or_else(Vec::new, |s| {
                let disks = s.disks.iter();
                disks
                    .map(|d| Disk {
                        mount: d.mount.clone(),
                        used: d.used,
                        total: d.total,
                        pct: one(d.used_pct()),
                    })
                    .collect()
            }),
        ),
        disk_io: DiskIo {
            read: sys.map(|s| s.disk_read_bps as u64),
            write: sys.map(|s| s.disk_write_bps as u64),
        },
        battery: around.battery.clone(),
        signals: Art {
            load: round(signals.load.value, 3),
            memory: round(signals.memory.value, 3),
            flow: round(signals.flow.value, 3),
            jitter: round(signals.jitter.value, 3),
            heat: round(signals.heat.value, 3),
            errors: round(signals.errors, 3),
            gpu: gpu
                .pct
                .filter(|_| gpu.state == "active")
                .map(|p| round((p / 100.0).clamp(0.0, 1.0), 3)),
        },
        gpu,
        focus,
        status: match last {
            Some(l) if *l.status == status => l.status.clone(),
            _ => Arc::new(status),
        },
        apps: around.apps.clone(),
        targets: keep(
            last.map(|l| &l.targets),
            snap.targets.iter().map(|t| target(t, around)).collect(),
        ),
        services: around.services.clone(),
        events: keep(
            last.map(|l| &l.events),
            snap.events
                .iter()
                .rev()
                .take(EVENTS)
                .map(|e| Event {
                    at: unix_ms(e.at),
                    severity: e.severity.label().to_lowercase(),
                    source: e.subject.clone(),
                    text: e.text.clone(),
                })
                .collect(),
        ),
    }
}

fn place(metric: MetricId) -> &'static str {
    match metric {
        MetricId::CpuTotal | MetricId::CpuTemp => "cpu",
        MetricId::GpuUtil | MetricId::GpuTemp | MetricId::GpuPower | MetricId::VramPct => "gpu",
        MetricId::RamPct | MetricId::SwapPct | MetricId::SwapRate | MetricId::TopProcMem => "mem",
        MetricId::NetRx | MetricId::NetTx => "net",
        MetricId::DiskRead | MetricId::DiskWrite | MetricId::DiskFullest => "disk",
    }
}

fn gpu(snap: &Snapshot, last: Option<&State>) -> Gpu {
    match &snap.gpu {
        None => Gpu {
            state: "missing",
            ..Gpu::default()
        },
        Some(GpuReading::Asleep) => Gpu {
            state: "asleep",
            ..Gpu::default()
        },
        Some(GpuReading::Idle) => Gpu {
            state: "idle",
            ..Gpu::default()
        },
        Some(GpuReading::Active(s)) => Gpu {
            state: if s.processes == 0 { "idle" } else { "active" },
            name: Some(keep_name(last.and_then(|l| l.gpu.name.as_ref()), &s.name)),
            pct: Some(one(s.util_pct)),
            temp: Some(one(s.temp_c)),
            vram_used: Some(s.vram_used),
            vram_total: Some(s.vram_total),
            power_w: Some(one(s.power_w)),
            power_limit_w: s.power_limit_w.map(one),
        },
    }
}

fn target(t: &TargetStatus, around: &Around<'_>) -> Target {
    let (kind, latency_ms) = match t.kind {
        TargetKind::Check { .. } => (
            "check",
            t.check.as_ref().and_then(|c| c.latency_ms).map(f32::round),
        ),
        TargetKind::Host if around.agents.iter().any(|a| **a == *t.name) => ("agent", None),
        TargetKind::Host => ("host", None),
    };
    Target {
        name: t.name.clone(),
        kind,
        level: t.level,
        reason: if t.level == Level::Calm && !t.waiting {
            String::new()
        } else {
            t.reason.clone()
        },
        latency_ms,
        uptime_pct: (around.uptime)(&t.name).map(|p| round(p, 2)),
        cert_days: (around.cert_days)(&t.name),
    }
}

fn insight(snap: &Snapshot, around: &Around<'_>, level: Level, now: Instant) -> Insight {
    let (cores, ram) = snap
        .system
        .as_ref()
        .map_or((1, 1), |s| (s.cores.len().max(1), s.ram_total.max(1)));
    let calm = snap.level == Level::Calm;
    let named = Snapshot {
        procs: around
            .apps
            .iter()
            .filter(|a| a.closable || !calm)
            .map(|a| ProcInfo {
                name: a.name.to_string(),
                cpu_pct: a.cpu_pct * cores as f32,
                mem_bytes: a.mem_bytes,
                mem_pct: (a.mem_bytes as f64 / ram as f64 * 100.0) as f32,
                ..ProcInfo::default()
            })
            .collect(),
        ..snap.clone()
    };
    let read = insight::read(&named, now, around.step);
    if read.level == Level::Calm
        && let [first, rest @ ..] = &*around.services
    {
        let others: Vec<&str> = rest.iter().map(|s| s.name.as_str()).collect();
        return Insight {
            level: level.max(first.level),
            headline: format!("{} {}", first.name, first.reason),
            detail: if others.is_empty() {
                format!("{} service", first.kind)
            } else {
                format!("also {}", others.join(", "))
            },
        };
    }
    Insight {
        level: read.level,
        headline: read.headline,
        detail: read.detail,
    }
}
