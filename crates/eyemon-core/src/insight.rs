use std::time::{Duration, Instant};

use crate::detect::fmt_value;
use crate::health::Health;
use crate::model::{Level, MetricId};
use crate::reading::{ProcInfo, SourceId};
use crate::state::Snapshot;

const TREND: Duration = Duration::from_secs(60);
const HORIZON: Duration = Duration::from_secs(20 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Insight {
    pub level: Level,
    pub headline: String,
    pub detail: String,
}

pub fn read(snap: &Snapshot, now: Instant, step: Duration) -> Insight {
    let lasting = snap
        .level_since
        .map(|s| now.saturating_duration_since(s))
        .filter(|d| d.as_secs() >= 5);
    let forecast = ram_forecast(snap, step);

    if let Some(t) = snap.worst_target.and_then(|i| snap.targets.get(i)) {
        let state = match t.level {
            Level::Down => "is down",
            Level::Critical => "is in critical state",
            _ => "is struggling",
        };
        return Insight {
            level: snap.level,
            headline: format!("{} {state}", t.name),
            detail: join([Some(t.reason.clone()), lasting.map(for_time)]),
        };
    }
    if let Some((headline, detail)) = missing(snap) {
        return Insight {
            level: snap.level.max(Level::Alert),
            headline,
            detail,
        };
    }
    if let Some(metric) = snap.worst {
        let value = snap.value(metric).unwrap_or(0.0);
        return Insight {
            level: snap.level,
            headline: format!("{} at {}", name(metric), fmt_value(metric, value)),
            detail: join([
                culprit(snap, metric),
                forecast.filter(|_| metric == MetricId::RamPct),
                also(snap, metric),
                lasting.map(for_time),
            ]),
        };
    }
    if let Some(text) = forecast {
        return Insight {
            level: Level::Alert,
            headline: text,
            detail: join([culprit(snap, MetricId::RamPct), None]),
        };
    }
    let odd = snap
        .status
        .iter()
        .filter(|(_, s)| s.anomalous)
        .max_by(|a, b| a.1.z.abs().total_cmp(&b.1.z.abs()));
    if let Some((metric, s)) = odd {
        let way = if s.z >= 0.0 { "higher" } else { "lower" };
        return Insight {
            level: Level::Calm,
            headline: format!("{} is {way} than usual", name(*metric)),
            detail: join([
                Some(fmt_value(*metric, s.value)),
                culprit(snap, *metric),
                Some("within limits".to_owned()),
            ]),
        };
    }
    Insight {
        level: Level::Calm,
        headline: "All calm".to_owned(),
        detail: join([
            busiest(snap, |p| p.cpu_pct)
                .filter(|p| p.cpu_pct >= 1.0)
                .map(|p| {
                    let cores = snap.system.as_ref().map_or(1, |s| s.cores.len().max(1));
                    format!("Busiest: {} {:.0}%", p.name, p.cpu_pct / cores as f32)
                }),
            lasting
                .filter(|d| d.as_secs() >= 60)
                .map(|d| format!("quiet for {}", span(d))),
        ]),
    }
}

fn missing(snap: &Snapshot) -> Option<(String, String)> {
    let (_, health) = snap.health.iter().find(|(s, _)| *s == SourceId::System)?;
    match health {
        Health::Dead { silent_for } => Some((
            "no fresh numbers".to_owned(),
            format!("the system has not been read for {}", span(*silent_for)),
        )),
        Health::Failing { error } => Some(("cannot read the system".to_owned(), error.clone())),
        Health::Unavailable { reason } => {
            Some(("cannot read the system".to_owned(), reason.clone()))
        }
        Health::Starting | Health::Ok | Health::Stale { .. } => None,
    }
}

fn also(snap: &Snapshot, worst: MetricId) -> Option<String> {
    let mut others: Vec<(Level, MetricId)> = snap
        .status
        .iter()
        .filter(|(m, s)| **m != worst && s.level >= Level::Alert)
        .map(|(m, s)| (s.level, *m))
        .collect();
    others.sort_by_key(|(level, _)| std::cmp::Reverse(*level));
    let names: Vec<&str> = others.iter().take(2).map(|(_, m)| m.label()).collect();
    (!names.is_empty()).then(|| {
        let more = match others.len() - names.len() {
            0 => String::new(),
            n => format!(" and {n} more"),
        };
        format!("also {}{more}", names.join(", "))
    })
}

fn name(metric: MetricId) -> &'static str {
    match metric {
        MetricId::CpuTemp => "CPU",
        MetricId::GpuTemp => "GPU",
        MetricId::SwapPct => "Swap",
        MetricId::SwapRate => "Swapping",
        MetricId::NetRx => "Download",
        MetricId::NetTx => "Upload",
        MetricId::DiskRead => "Disk reading",
        MetricId::DiskWrite => "Disk writing",
        MetricId::DiskFullest => "Disk",
        MetricId::TopProcMem => "One process",
        m => m.label(),
    }
}

fn busiest(snap: &Snapshot, by: impl Fn(&ProcInfo) -> f32) -> Option<&ProcInfo> {
    snap.procs.iter().max_by(|a, b| by(a).total_cmp(&by(b)))
}

fn culprit(snap: &Snapshot, metric: MetricId) -> Option<String> {
    match metric {
        MetricId::CpuTotal | MetricId::CpuTemp => busiest(snap, |p| p.cpu_pct)
            .filter(|p| p.cpu_pct >= 10.0)
            .map(|p| {
                if p.cpu_pct >= 150.0 {
                    format!("{} keeps {:.1} cores busy", p.name, p.cpu_pct / 100.0)
                } else {
                    format!("{} uses {:.0}% of a core", p.name, p.cpu_pct)
                }
            }),
        MetricId::RamPct | MetricId::SwapPct | MetricId::SwapRate | MetricId::TopProcMem => {
            busiest(snap, |p| p.mem_pct)
                .filter(|p| p.mem_pct >= 3.0)
                .map(|p| format!("{} holds {:.1} GB", p.name, p.mem_bytes as f64 / 1e9))
        }
        MetricId::DiskFullest => snap
            .system
            .as_ref()?
            .disks
            .iter()
            .max_by(|a, b| a.used_pct().total_cmp(&b.used_pct()))
            .map(|d| {
                let left = d.total.saturating_sub(d.used) as f64;
                if left < 1e9 {
                    format!("{:.0} MB left on {}", left / 1e6, d.mount)
                } else {
                    format!("{:.0} GB left on {}", left / 1e9, d.mount)
                }
            }),
        _ => None,
    }
}

fn ram_forecast(snap: &Snapshot, step: Duration) -> Option<String> {
    let step_s = step.as_secs_f32().max(0.001);
    let n = (TREND.as_secs_f32() / step_s) as usize;
    let history = snap.history(MetricId::RamPct);
    let recent = history.get(history.len().checked_sub(n.max(10))?..)?;
    let (slope, fit) = trend(recent)?;
    let per_s = slope / step_s;
    if per_s * 60.0 < 1.0 || fit < 0.9 {
        return None;
    }
    let eta = Duration::from_secs_f32(((100.0 - recent.last()?) / per_s).max(0.0));
    (eta <= HORIZON).then(|| format!("RAM is full in ~{}", span(eta)))
}

fn trend(values: &[f32]) -> Option<(f32, f32)> {
    let n = values.len() as f32;
    if values.len() < 2 {
        return None;
    }
    let (mx, my) = ((n - 1.0) / 2.0, values.iter().sum::<f32>() / n);
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (i, v) in values.iter().enumerate() {
        let (dx, dy) = (i as f32 - mx, v - my);
        sxy += dx * dy;
        sxx += dx * dx;
        syy += dy * dy;
    }
    (syy > 0.0).then_some((sxy / sxx, sxy * sxy / (sxx * syy)))
}

fn for_time(d: Duration) -> String {
    format!("for {}", span(d))
}

fn span(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..=89 => format!("{s} s"),
        s @ 90..=5399 => format!("{} min", (s + 30) / 60),
        s => format!("{} h", (s + 1800) / 3600),
    }
}

fn join<const N: usize>(parts: [Option<String>; N]) -> String {
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading::SystemReading;
    use std::sync::Arc;

    const STEP: Duration = Duration::from_secs(1);

    fn proc(name: &str, cpu: f32, mem_pct: f32) -> ProcInfo {
        ProcInfo {
            pid: 1,
            user: "u".into(),
            cpu_pct: cpu,
            mem_bytes: (mem_pct / 100.0 * 16.0 * (1u64 << 30) as f32) as u64,
            mem_pct,
            name: name.into(),
            cmd: name.into(),
            ..ProcInfo::default()
        }
    }

    fn snap() -> Snapshot {
        Snapshot {
            procs: Arc::from(vec![proc("cc1plus", 920.0, 2.0), proc("node", 5.0, 40.0)]),
            ..Snapshot::default()
        }
    }

    fn with_ram(values: impl Iterator<Item = f32>) -> Snapshot {
        let mut s = snap();
        s.history
            .insert(MetricId::RamPct, values.collect::<Vec<_>>().into());
        s
    }

    #[test]
    fn a_hot_cpu_names_the_process_behind_it() {
        let now = Instant::now();
        let mut s = snap();
        s.level = Level::Critical;
        s.worst = Some(MetricId::CpuTemp);
        s.values.insert(MetricId::CpuTemp, 99.0);
        s.level_since = Some(now);
        let i = read(&s, now + Duration::from_secs(40), STEP);
        assert_eq!(i.headline, "CPU at 99.0°C");
        assert_eq!(i.detail, "cc1plus keeps 9.2 cores busy · for 40 s");
        assert_eq!(i.level, Level::Critical);
    }

    fn status(level: Level) -> crate::detect::MetricStatus {
        crate::detect::MetricStatus {
            value: 0.0,
            level,
            z: 0.0,
            anomalous: false,
            since: Instant::now(),
        }
    }

    #[test]
    fn other_troubles_are_named_worst_first() {
        let mut s = snap();
        s.level = Level::Critical;
        s.worst = Some(MetricId::DiskFullest);
        s.values.insert(MetricId::DiskFullest, 97.0);
        for (m, l) in [
            (MetricId::DiskFullest, Level::Critical),
            (MetricId::CpuTemp, Level::Alert),
            (MetricId::RamPct, Level::Calm),
            (MetricId::GpuTemp, Level::Critical),
        ] {
            s.status.insert(m, status(l));
        }
        let now = Instant::now();
        assert_eq!(read(&s, now, STEP).detail, "also GPU temp, CPU temp");
        s.status.insert(MetricId::SwapRate, status(Level::Alert));
        assert_eq!(
            read(&s, now, STEP).detail,
            "also GPU temp, CPU temp and 1 more"
        );
    }

    #[test]
    fn a_silent_source_is_not_calm() {
        let mut s = snap();
        s.worst = Some(MetricId::CpuTemp);
        s.values.insert(MetricId::CpuTemp, 99.0);
        let silent_for = Duration::from_secs(35);
        s.health = vec![(SourceId::System, Health::Dead { silent_for })];
        let i = read(&s, Instant::now(), STEP);
        assert_eq!(i.headline, "no fresh numbers");
        assert_eq!(i.detail, "the system has not been read for 35 s");
        assert_eq!(i.level, Level::Alert);
        let reason = "no driver".to_owned();
        s.worst = None;
        s.health = vec![(SourceId::Gpu, Health::Unavailable { reason })];
        assert_eq!(read(&s, Instant::now(), STEP).headline, "All calm");
    }

    #[test]
    fn a_target_in_trouble_comes_before_this_machine() {
        use crate::target::{Target, TargetUpdate};
        let preset = crate::preset::Preset::default_preset();
        let mut t = Target::host("vps", Duration::from_secs(5), &preset);
        let now = Instant::now();
        for _ in 0..3 {
            t.on_update(TargetUpdate::Host(Err("ssh: no route to host".into())), now);
        }
        let mut s = snap();
        s.targets = vec![t.status()].into();
        s.worst_target = Some(0);
        s.level = Level::Down;
        s.level_since = Some(now);
        let i = read(&s, now + Duration::from_secs(180), STEP);
        assert_eq!(i.headline, "vps is down");
        assert_eq!(i.detail, "ssh: no route to host · for 3 min");
    }

    #[test]
    fn a_small_disk_counts_what_is_left_in_megabytes() {
        let left_on = |total, used| {
            let mut s = snap();
            s.system = Some(SystemReading {
                disks: vec![crate::reading::DiskInfo {
                    mount: "/boot".into(),
                    total,
                    used,
                }],
                ..SystemReading::default()
            });
            culprit(&s, MetricId::DiskFullest).unwrap()
        };
        assert_eq!(
            left_on(2_143_000_000, 1_734_000_000),
            "409 MB left on /boot"
        );
        assert_eq!(
            left_on(50_000_000_000, 45_000_000_000),
            "5 GB left on /boot"
        );
    }

    #[test]
    fn a_steady_leak_is_forecast() {
        let s = with_ram((0..60).map(|i| 50.0 + 0.1 * i as f32));
        let i = read(&s, Instant::now(), STEP);
        assert_eq!(i.headline, "RAM is full in ~7 min");
        assert_eq!(i.detail, "node holds 6.9 GB");
    }

    #[test]
    fn noise_flat_or_falling_memory_is_not_a_leak() {
        let flat = with_ram((0..60).map(|_| 50.0));
        let noise = with_ram((0..60).map(|i| 50.0 + (i % 7) as f32));
        let falling = with_ram((0..60).map(|i| 80.0 - 0.1 * i as f32));
        let short = with_ram((0..20).map(|i| 50.0 + i as f32));
        for s in [flat, noise, falling, short] {
            assert_eq!(read(&s, Instant::now(), STEP).headline, "All calm");
        }
    }

    #[test]
    fn calm_says_who_is_busiest() {
        let i = read(&snap(), Instant::now(), STEP);
        assert_eq!(i.detail, "Busiest: cc1plus 920%");
        let mut s = snap();
        s.system = Some(SystemReading {
            cores: vec![0.0; 10],
            ..SystemReading::default()
        });
        let share = read(&s, Instant::now(), STEP);
        assert_eq!(share.detail, "Busiest: cc1plus 92%");
        let empty = read(&Snapshot::default(), Instant::now(), STEP);
        assert_eq!(
            (empty.headline.as_str(), empty.detail.as_str()),
            ("All calm", "")
        );
    }
}
