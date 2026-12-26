//! Simulated sources for demos and manual testing (`eyemon --simulate <scenario>`).
//! Each scenario loops forever, so every reaction of the eye can be watched.

use std::str::FromStr;
use std::time::{Duration, Instant};

use std::sync::Arc;

use eyemon_core::reading::{
    DiskInfo, GpuReading, GpuStats, ProcInfo, Reading, SensorReading, SourceId, SystemReading,
};

use crate::{Source, SourceError};

const GIB: u64 = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// Nothing happens.
    Calm,
    /// The CPU heats up to 99 °C under full load, stays there, cools down.
    Overheat,
    /// RAM leaks from 45 % to 96 %, then the process dies.
    Leak,
    /// Network bursts and a hot GPU.
    Storm,
}

impl FromStr for Scenario {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "calm" => Ok(Scenario::Calm),
            "overheat" => Ok(Scenario::Overheat),
            "leak" => Ok(Scenario::Leak),
            "storm" => Ok(Scenario::Storm),
            _ => Err(format!(
                "unknown scenario `{s}` (calm, overheat, leak, storm)"
            )),
        }
    }
}

/// Linear ramp from `a` at `t0` to `b` at `t1`, clamped outside.
fn ramp(t: f32, t0: f32, t1: f32, a: f32, b: f32) -> f32 {
    a + (b - a) * ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
}

/// Values of the scenario at `t` seconds.
#[derive(Debug, Clone, Copy)]
struct Frame {
    cpu: f32,
    cpu_temp: f32,
    ram_pct: f32,
    net_mb: f32,
    gpu_util: f32,
    gpu_temp: f32,
}

impl Scenario {
    fn frame(self, t: f32) -> Frame {
        let wobble = (t * 0.7).sin() * 4.0 + (t * 2.3).sin() * 2.0;
        let mut f = Frame {
            cpu: 15.0 + wobble,
            cpu_temp: 60.0 + wobble * 0.3,
            ram_pct: 45.0,
            net_mb: 1.0 + (t * 0.5).sin().abs(),
            gpu_util: 8.0,
            gpu_temp: 45.0,
        };
        match self {
            Scenario::Calm => {}
            Scenario::Overheat => {
                let t = t % 140.0;
                if (5.0..110.0).contains(&t) {
                    f.cpu = if t < 90.0 { 96.0 + wobble * 0.5 } else { f.cpu };
                }
                f.cpu_temp = if t < 90.0 {
                    ramp(t, 5.0, 20.0, 60.0, 99.0)
                } else {
                    ramp(t, 90.0, 110.0, 99.0, 60.0)
                };
            }
            Scenario::Leak => {
                let t = t % 150.0;
                f.ram_pct = if t < 120.0 {
                    ramp(t, 5.0, 90.0, 45.0, 96.0)
                } else {
                    45.0
                };
            }
            Scenario::Storm => {
                let t = t % 80.0;
                if (10.0..25.0).contains(&t) || (50.0..58.0).contains(&t) {
                    f.net_mb = 85.0 + wobble * 2.0;
                }
                f.gpu_util = if t > 20.0 { 97.0 } else { 30.0 };
                f.gpu_temp = ramp(t, 20.0, 35.0, 55.0, 89.0);
            }
        }
        f
    }
}

/// Remote targets of the demo: a host and a health check.
pub const DEMO_TARGETS: [(&str, bool); 2] = [("web-1", true), ("api", false)];
/// How often demo targets report.
pub const DEMO_TARGET_INTERVAL: Duration = Duration::from_secs(1);
/// The api check answers this slowly when it struggles, ms; its `slow_ms` is 1000.
pub const DEMO_SLOW_MS: u64 = 1000;

/// Feeds [`DEMO_TARGETS`] (engine indexes `first`, `first + 1`). In the storm
/// the api gets slow, then stops answering for half a minute.
pub fn spawn_demo_targets(
    scenario: Scenario,
    first: usize,
    tx: tokio::sync::mpsc::Sender<eyemon_core::reading::SourceMsg>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    use eyemon_core::reading::SourceMsg;
    use eyemon_core::target::{CheckResult, HostReading, TargetUpdate};
    std::thread::Builder::new()
        .name("eyemon-sim-targets".into())
        .spawn(move || {
            let start = Instant::now();
            loop {
                let t = start.elapsed().as_secs_f32();
                let wobble = (t * 0.9).sin() * 5.0;
                let host = HostReading {
                    system: SystemReading {
                        cpu_pct: 22.0 + wobble,
                        cores: vec![22.0 + wobble; 4],
                        load: [0.9, 0.8, 0.7],
                        uptime_s: 41 * 86_400,
                        ram_total: 8 * GIB,
                        ram_used: 4 * GIB + GIB / 2,
                        disks: vec![DiskInfo {
                            mount: "/".into(),
                            total: 160 * GIB,
                            used: 98 * GIB,
                        }],
                        net_rx_bps: 2.4e6 + f64::from(wobble) * 1e5,
                        net_tx_bps: 0.8e6,
                        net_iface: "eth0".into(),
                        ..SystemReading::default()
                    },
                    hostname: Some("web-1".into()),
                    cpu_temp: None,
                    has_rates: true,
                    processes: Arc::from([]),
                };
                let phase = t % 80.0;
                let api = match scenario {
                    Scenario::Storm if (20.0..30.0).contains(&phase) => CheckResult {
                        ok: true,
                        status: Some(200),
                        latency_ms: 1400.0 + wobble * 40.0,
                        error: None,
                    },
                    Scenario::Storm if (30.0..60.0).contains(&phase) => CheckResult {
                        ok: false,
                        status: Some(502),
                        latency_ms: 30.0,
                        error: Some("HTTP 502".into()),
                    },
                    _ => CheckResult {
                        ok: true,
                        status: Some(200),
                        latency_ms: 85.0 + wobble * 3.0,
                        error: None,
                    },
                };
                let msgs = [
                    (first, TargetUpdate::Host(Ok(host))),
                    (first + 1, TargetUpdate::Check(api)),
                ];
                for (index, update) in msgs {
                    let msg = SourceMsg::Target {
                        index,
                        at: Instant::now(),
                        update,
                    };
                    if tx.blocking_send(msg).is_err() {
                        return;
                    }
                }
                std::thread::sleep(DEMO_TARGET_INTERVAL);
            }
        })
}

/// A made-up process list that fits the scenario: who is heating the CPU,
/// who is leaking, so a demo never shows the real machine's processes.
fn processes(scenario: Scenario, f: &Frame) -> Arc<[ProcInfo]> {
    const TOTAL: f32 = (16 * GIB) as f32;
    let busy = (f.cpu - 15.0).max(0.0);
    let (hot, leak, net) = match scenario {
        Scenario::Overheat => (busy * 11.0, 0.0, 0.0),
        Scenario::Leak => (0.0, (f.ram_pct - 45.0).max(0.0), 0.0),
        Scenario::Storm => (0.0, 0.0, f.net_mb.min(40.0)),
        Scenario::Calm => (0.0, 0.0, 0.0),
    };
    let rows: [(u32, &str, f32, f32, &str); 10] = [
        (
            4211,
            "cc1plus",
            hot,
            0.6,
            "cc1plus -O2 -c src/render/scene.cpp",
        ),
        (3890, "node", 1.5, 3.5 + leak, "node server.js --port 3000"),
        (2077, "firefox", 4.0, 6.2, "firefox"),
        (2140, "Hyprland", 2.5, 1.6, "Hyprland"),
        (3011, "rsync", net, 0.1, "rsync -a photos/ backup:photos/"),
        (1820, "pipewire", 0.8, 0.3, "pipewire"),
        (2533, "nvim", 0.5, 0.9, "nvim src/main.rs"),
        (2990, "eyemon", 1.0, 0.2, "eyemon"),
        (1402, "foot", 0.4, 0.3, "foot --server"),
        (
            911,
            "NetworkManager",
            0.1,
            0.1,
            "NetworkManager --no-daemon",
        ),
    ];
    rows.iter()
        .map(|&(pid, name, cpu, mem, cmd)| ProcInfo {
            pid,
            user: "demo".into(),
            cpu_pct: cpu,
            mem_bytes: (mem / 100.0 * TOTAL) as u64,
            mem_pct: mem,
            name: name.into(),
            cmd: cmd.into(),
            ..ProcInfo::default()
        })
        .collect()
}

/// One simulated source; which one is decided by `id`.
pub struct SimSource {
    id: SourceId,
    scenario: Scenario,
    start: Instant,
    interval: Duration,
}

impl SimSource {
    pub fn new(id: SourceId, scenario: Scenario, interval: Duration) -> Self {
        SimSource {
            id,
            scenario,
            start: Instant::now(),
            interval,
        }
    }
}

impl Source for SimSource {
    fn id(&self) -> SourceId {
        self.id
    }

    fn interval(&self) -> Duration {
        self.interval
    }

    fn sample(&mut self) -> Result<Reading, SourceError> {
        let t = self.start.elapsed().as_secs_f32();
        let f = self.scenario.frame(t);
        Ok(match self.id {
            SourceId::System => Reading::System(SystemReading {
                cpu_pct: f.cpu,
                cores: (0..12)
                    .map(|i| (f.cpu + (i as f32 * 1.7).sin() * 6.0).clamp(0.0, 100.0))
                    .collect(),
                freq_mhz: if f.cpu > 50.0 { 4100 } else { 2400 },
                load: [f64::from(f.cpu) / 8.0, 1.0, 0.9],
                uptime_s: 3600 + t as u64,
                ram_total: 16 * GIB,
                ram_used: (f.ram_pct / 100.0 * (16 * GIB) as f32) as u64,
                swap_total: 4 * GIB,
                swap_used: 0,
                net_rx_bps: f64::from(f.net_mb) * 1e6,
                net_tx_bps: f64::from(f.net_mb) * 0.15e6,
                net_iface: "sim0".into(),
                disks: vec![DiskInfo {
                    mount: "/".into(),
                    total: 476 * GIB,
                    used: 112 * GIB,
                }],
                disk_read_bps: 2e6,
                disk_write_bps: 1e6,
            }),
            SourceId::Sensors => Reading::Sensors(SensorReading {
                cpu_temp: Some(f.cpu_temp),
                nvme_temp: Some(40.0),
                fans: vec![
                    ("Fan 1".into(), (2000.0 + (f.cpu_temp - 50.0) * 90.0) as u32),
                    ("Fan 2".into(), (2100.0 + (f.cpu_temp - 50.0) * 90.0) as u32),
                ],
            }),
            SourceId::Gpu => Reading::Gpu(GpuReading::Active(GpuStats {
                name: "Simulated GPU".into(),
                util_pct: f.gpu_util,
                vram_used: 2 * GIB,
                vram_total: 6 * GIB,
                temp_c: f.gpu_temp,
                power_w: 20.0 + f.gpu_util,
                power_limit_w: Some(115.0),
                clock_mhz: Some(1500),
                processes: 3,
                ..GpuStats::default()
            })),
            SourceId::Processes => Reading::Processes(processes(self.scenario, &f)),
            other => {
                return Err(SourceError::Unavailable(format!(
                    "{other} is not simulated"
                )));
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overheat_reaches_critical_temperatures_and_cools() {
        let s = Scenario::Overheat;
        assert!(s.frame(2.0).cpu_temp < 70.0);
        assert!(s.frame(30.0).cpu_temp >= 98.0);
        assert!(s.frame(30.0).cpu > 90.0);
        assert!(s.frame(115.0).cpu_temp < 70.0);
        assert!(s.frame(170.0).cpu_temp >= 98.0, "loops");
    }

    #[test]
    fn leak_fills_memory() {
        assert!(Scenario::Leak.frame(95.0).ram_pct > 95.0);
        assert_eq!(Scenario::Leak.frame(130.0).ram_pct, 45.0);
    }

    #[test]
    fn parses_names() {
        assert_eq!("storm".parse::<Scenario>(), Ok(Scenario::Storm));
        assert!("flood".parse::<Scenario>().is_err());
    }
}
