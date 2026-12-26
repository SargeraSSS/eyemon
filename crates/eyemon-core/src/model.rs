//! Shared data model.

use std::fmt;

use serde::Serialize;

/// Health level of a metric, a target or the whole system. Ordered from best to worst.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    #[default]
    Calm,
    Alert,
    Critical,
    Down,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Calm, Level::Alert, Level::Critical, Level::Down];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::Calm => "calm",
            Level::Alert => "alert",
            Level::Critical => "critical",
            Level::Down => "down",
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A metric that has a history (sparklines) and, from M3 on, detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MetricId {
    CpuTotal,
    CpuTemp,
    RamPct,
    SwapPct,
    /// Swap in + out, bytes per second.
    SwapRate,
    NetRx,
    NetTx,
    DiskRead,
    DiskWrite,
    GpuUtil,
    GpuTemp,
    GpuPower,
    VramPct,
    /// The fullest real partition, percent.
    DiskFullest,
    /// The largest process by RAM, percent of total.
    TopProcMem,
}

impl MetricId {
    pub const ALL: [MetricId; 15] = [
        MetricId::CpuTotal,
        MetricId::CpuTemp,
        MetricId::RamPct,
        MetricId::SwapPct,
        MetricId::SwapRate,
        MetricId::NetRx,
        MetricId::NetTx,
        MetricId::DiskRead,
        MetricId::DiskWrite,
        MetricId::GpuUtil,
        MetricId::GpuTemp,
        MetricId::GpuPower,
        MetricId::VramPct,
        MetricId::DiskFullest,
        MetricId::TopProcMem,
    ];

    /// Name used in presets and logs.
    pub fn key(self) -> &'static str {
        match self {
            MetricId::CpuTotal => "cpu_total",
            MetricId::CpuTemp => "cpu_temp",
            MetricId::RamPct => "ram_used_pct",
            MetricId::SwapPct => "swap_used_pct",
            MetricId::SwapRate => "swap_rate_mb_s",
            MetricId::NetRx => "net_rx_mb_s",
            MetricId::NetTx => "net_tx_mb_s",
            MetricId::DiskRead => "disk_read_mb_s",
            MetricId::DiskWrite => "disk_write_mb_s",
            MetricId::GpuUtil => "gpu_util",
            MetricId::GpuTemp => "gpu_temp",
            MetricId::GpuPower => "gpu_power_w",
            MetricId::VramPct => "gpu_vram_used_pct",
            MetricId::DiskFullest => "disk_used_pct",
            MetricId::TopProcMem => "top_proc_rss_pct",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == key)
    }

    /// Short label for panels and events.
    pub fn label(self) -> &'static str {
        match self {
            MetricId::CpuTotal => "CPU",
            MetricId::CpuTemp => "CPU temp",
            MetricId::RamPct => "RAM",
            MetricId::SwapPct => "swap",
            MetricId::SwapRate => "swapping",
            MetricId::NetRx => "net in",
            MetricId::NetTx => "net out",
            MetricId::DiskRead => "disk read",
            MetricId::DiskWrite => "disk write",
            MetricId::GpuUtil => "GPU",
            MetricId::GpuTemp => "GPU temp",
            MetricId::GpuPower => "GPU power",
            MetricId::VramPct => "VRAM",
            MetricId::DiskFullest => "disk",
            MetricId::TopProcMem => "process RAM",
        }
    }

    /// A natural full scale, used for the σ floor in detection and for sparklines.
    /// Rates are in MB/s in presets but stored in bytes per second here.
    pub fn scale(self) -> f32 {
        match self {
            MetricId::CpuTotal
            | MetricId::RamPct
            | MetricId::SwapPct
            | MetricId::GpuUtil
            | MetricId::VramPct
            | MetricId::DiskFullest
            | MetricId::TopProcMem => 100.0,
            MetricId::CpuTemp | MetricId::GpuTemp => 100.0,
            MetricId::GpuPower => 130.0,
            MetricId::SwapRate => 100.0 * MB,
            MetricId::NetRx | MetricId::NetTx => 100.0 * MB,
            MetricId::DiskRead | MetricId::DiskWrite => 500.0 * MB,
        }
    }

    /// Value as shown in presets: rates in MB/s, everything else unchanged.
    pub fn to_preset_units(self, value: f32) -> f32 {
        if self.is_rate() { value / MB } else { value }
    }

    pub fn is_rate(self) -> bool {
        matches!(
            self,
            MetricId::SwapRate
                | MetricId::NetRx
                | MetricId::NetTx
                | MetricId::DiskRead
                | MetricId::DiskWrite
        )
    }
}

/// One megabyte (10^6 bytes), as MB/s is shown.
pub const MB: f32 = 1_000_000.0;

/// Severity of a log line in the event journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warn,
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Info => "INFO",
            Severity::Warn => "WARN",
            Severity::Error => "ERROR",
        }
    }
}

/// Something worth telling the user about.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: std::time::SystemTime,
    pub severity: Severity,
    /// Who it is about: a metric, a source or `eyemon` itself.
    pub subject: String,
    pub text: String,
    pub kind: EventKind,
    /// The remote target (`[[host]]` or `[[check]]`) it is about; `None` for this machine.
    pub target: Option<std::sync::Arc<str>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventKind {
    /// A metric changed its level.
    Level {
        metric: MetricId,
        from: Level,
        to: Level,
    },
    /// A metric left its usual range (z-score).
    Anomaly {
        metric: MetricId,
        z: f32,
    },
    AnomalyEnded {
        metric: MetricId,
    },
    /// A remote target went down, came back, or (for checks) changed its level.
    Target {
        from: Level,
        to: Level,
    },
    /// A source changed its health.
    Source,
    /// Anything else (preset switched, theme reloaded, …).
    Note,
}

impl Event {
    pub fn note(severity: Severity, subject: impl Into<String>, text: impl Into<String>) -> Self {
        Event {
            at: std::time::SystemTime::now(),
            severity,
            subject: subject.into(),
            text: text.into(),
            kind: EventKind::Note,
            target: None,
        }
    }
}
