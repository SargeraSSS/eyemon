//! Typed readings produced by sources. The state engine flattens them into
//! metrics for history and detection.

use std::fmt;
use std::sync::Arc;
use std::time::Instant;

/// Which source produced a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceId {
    System,
    Processes,
    Sensors,
    Gpu,
    Zram,
}

impl SourceId {
    pub const ALL: [SourceId; 5] = [
        SourceId::System,
        SourceId::Processes,
        SourceId::Sensors,
        SourceId::Gpu,
        SourceId::Zram,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SourceId::System => "system",
            SourceId::Processes => "processes",
            SourceId::Sensors => "sensors",
            SourceId::Gpu => "gpu",
            SourceId::Zram => "zram",
        }
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A message from a source runner.
#[derive(Debug, Clone)]
pub enum SourceMsg {
    Sample {
        source: SourceId,
        at: Instant,
        reading: Reading,
    },
    /// The source cannot work here (no driver, no sensor). Not an error.
    Unavailable {
        source: SourceId,
        at: Instant,
        reason: String,
    },
    /// The source failed and will be restarted with backoff.
    Failed {
        source: SourceId,
        at: Instant,
        error: String,
    },
    /// A remote target (by its index in the engine) reported.
    Target {
        index: usize,
        at: Instant,
        update: crate::target::TargetUpdate,
    },
}

#[derive(Debug, Clone)]
pub enum Reading {
    System(SystemReading),
    Processes(Arc<[ProcInfo]>),
    Sensors(SensorReading),
    Gpu(GpuReading),
    Zram(ZramReading),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SystemReading {
    /// Total CPU utilisation, 0..100.
    pub cpu_pct: f32,
    /// Per logical core, 0..100.
    pub cores: Vec<f32>,
    /// Average core frequency.
    pub freq_mhz: u32,
    pub load: [f64; 3],
    pub uptime_s: u64,
    pub ram_total: u64,
    /// Total minus available, as btop and free(1) "used" count it.
    pub ram_used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    /// Bytes per second over all non-loopback interfaces.
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    /// The busiest interface, for the panel title.
    pub net_iface: String,
    pub disks: Vec<DiskInfo>,
    pub disk_read_bps: f64,
    pub disk_write_bps: f64,
}

impl SystemReading {
    pub fn ram_pct(&self) -> f32 {
        pct(self.ram_used, self.ram_total)
    }

    pub fn swap_pct(&self) -> f32 {
        pct(self.swap_used, self.swap_total)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskInfo {
    pub mount: String,
    pub total: u64,
    pub used: u64,
}

impl DiskInfo {
    pub fn used_pct(&self) -> f32 {
        pct(self.used, self.total)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcInfo {
    pub pid: u32,
    pub user: String,
    /// Percent of one core, as top shows it (can exceed 100).
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    /// Percent of total RAM.
    pub mem_pct: f32,
    pub name: String,
    pub cmd: String,
    pub parent: u32,
    pub started: u64,
    pub stopped: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SensorReading {
    /// Ryzen `Tctl` (or the first CPU sensor found), °C.
    pub cpu_temp: Option<f32>,
    /// NVMe composite temperature, °C.
    pub nvme_temp: Option<f32>,
    /// Fan label and speed in RPM.
    pub fans: Vec<(String, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GpuReading {
    /// The dGPU is runtime-suspended; we did not touch it.
    Asleep,
    /// Awake but nobody uses it: eyemon stops polling so it can fall asleep.
    Idle,
    Active(GpuStats),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuStats {
    pub name: String,
    pub util_pct: f32,
    pub vram_used: u64,
    pub vram_total: u64,
    pub temp_c: f32,
    pub power_w: f32,
    pub power_limit_w: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub processes: u32,
    pub throttled: bool,
}

impl GpuStats {
    pub fn vram_pct(&self) -> f32 {
        pct(self.vram_used, self.vram_total)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ZramReading {
    /// Uncompressed data stored in zram.
    pub orig_bytes: u64,
    /// Memory actually used by zram.
    pub mem_used: u64,
    /// Swap-in and swap-out rates over all swap devices, bytes per second.
    pub swap_in_bps: f64,
    pub swap_out_bps: f64,
}

impl ZramReading {
    /// Compression ratio (orig / used); 0 when zram is empty.
    pub fn ratio(&self) -> f32 {
        if self.mem_used == 0 {
            0.0
        } else {
            self.orig_bytes as f32 / self.mem_used as f32
        }
    }
}

fn pct(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (used as f64 / total as f64 * 100.0) as f32
    }
}
