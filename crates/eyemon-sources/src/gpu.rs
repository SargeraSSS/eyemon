//! NVIDIA GPU via NVML, without keeping a sleeping dGPU awake.
//!
//! On hybrid laptops the discrete GPU powers down when nobody uses it. Opening
//! NVML counts as using it, so polling naively would keep it awake forever and
//! drain the battery. The policy (PLAN.md, risk R1):
//! - the PCI device is `suspended` → do not touch NVML at all;
//! - it is awake and has clients (a compositor, a game) → keep NVML open and poll;
//! - it is awake with no clients → close NVML and stay away for a while,
//!   so it can fall asleep.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eyemon_core::reading::{GpuReading, GpuStats, Reading, SourceId};
use nvml_wrapper::Nvml;
use nvml_wrapper::bitmasks::device::ThrottleReasons;
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};

use crate::{Source, SourceError};

const PCI_ROOT: &str = "/sys/bus/pci/devices";
const NVIDIA_VENDOR: &str = "0x10de";
/// How long to leave an idle GPU alone before looking again.
pub const IDLE_REST: Duration = Duration::from_secs(20);

pub struct GpuSource {
    device: PathBuf,
    nvml: Option<Nvml>,
    wake: bool,
    interval: Duration,
    rest_until: Option<Instant>,
}

/// Finds the first NVIDIA display controller (class 0x03xxxx).
pub fn find_nvidia(pci_root: &Path) -> Option<PathBuf> {
    let mut devices: Vec<PathBuf> = fs::read_dir(pci_root)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    devices.sort();
    devices.into_iter().find(|d| {
        let read = |f: &str| {
            fs::read_to_string(d.join(f))
                .map(|s| s.trim().to_owned())
                .unwrap_or_default()
        };
        read("vendor") == NVIDIA_VENDOR && read("class").starts_with("0x03")
    })
}

/// `active`, `suspended`, `suspending`, `resuming` or `unsupported`.
fn runtime_status(device: &Path) -> String {
    fs::read_to_string(device.join("power/runtime_status"))
        .map(|s| s.trim().to_owned())
        // No runtime PM: the GPU is always on, polling cannot wake it.
        .unwrap_or_else(|_| "active".to_owned())
}

impl GpuSource {
    /// `wake` ignores the power policy and always polls (config `gpu.wake_dgpu`).
    pub fn new(wake: bool, interval: Duration) -> Result<Self, SourceError> {
        let device = find_nvidia(Path::new(PCI_ROOT))
            .ok_or_else(|| SourceError::Unavailable("no NVIDIA GPU".into()))?;
        Ok(GpuSource {
            device,
            nvml: None,
            wake,
            interval,
            rest_until: None,
        })
    }

    fn stats(nvml: &Nvml) -> Result<GpuStats, nvml_wrapper::error::NvmlError> {
        let dev = nvml.device_by_index(0)?;
        let mem = dev.memory_info()?;
        let processes = dev
            .running_graphics_processes()
            .map(|p| p.len())
            .unwrap_or(0)
            + dev
                .running_compute_processes()
                .map(|p| p.len())
                .unwrap_or(0);
        Ok(GpuStats {
            name: dev.name().unwrap_or_else(|_| "NVIDIA GPU".into()),
            util_pct: dev.utilization_rates()?.gpu as f32,
            vram_used: mem.used,
            vram_total: mem.total,
            temp_c: dev.temperature(TemperatureSensor::Gpu)? as f32,
            power_w: dev.power_usage().map_or(0.0, |mw| mw as f32 / 1000.0),
            power_limit_w: dev.enforced_power_limit().ok().map(|mw| mw as f32 / 1000.0),
            clock_mhz: dev.clock_info(Clock::Graphics).ok(),
            processes: processes as u32,
            throttled: dev.current_throttle_reasons().is_ok_and(|r| {
                r.intersects(
                    ThrottleReasons::HW_SLOWDOWN
                        | ThrottleReasons::SW_THERMAL_SLOWDOWN
                        | ThrottleReasons::HW_THERMAL_SLOWDOWN,
                )
            }),
        })
    }
}

impl Source for GpuSource {
    fn id(&self) -> SourceId {
        SourceId::Gpu
    }

    fn interval(&self) -> Duration {
        self.interval
    }

    fn sample(&mut self) -> Result<Reading, SourceError> {
        if !self.wake {
            if runtime_status(&self.device) != "active" {
                self.nvml = None;
                self.rest_until = None;
                return Ok(Reading::Gpu(GpuReading::Asleep));
            }
            if self.rest_until.is_some_and(|until| Instant::now() < until) {
                return Ok(Reading::Gpu(GpuReading::Idle));
            }
        }
        if self.nvml.is_none() {
            let nvml = Nvml::init().map_err(|e| SourceError::Unavailable(format!("NVML: {e}")))?;
            self.nvml = Some(nvml);
        }
        let nvml = self.nvml.as_ref().expect("initialised above");
        let stats = Self::stats(nvml).map_err(|e| SourceError::Failed(format!("NVML: {e}")))?;
        if !self.wake && stats.processes == 0 {
            tracing::debug!("dGPU has no clients, releasing NVML so it can sleep");
            self.nvml = None;
            self.rest_until = Some(Instant::now() + IDLE_REST);
        }
        Ok(Reading::Gpu(GpuReading::Active(stats)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nvidia_by_vendor_and_class() {
        let root = std::env::temp_dir().join(format!("eyemon-pci-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dev = |name: &str, vendor: &str, class: &str| {
            let d = root.join(name);
            fs::create_dir_all(d.join("power")).unwrap();
            fs::write(d.join("vendor"), format!("{vendor}\n")).unwrap();
            fs::write(d.join("class"), format!("{class}\n")).unwrap();
            d
        };
        dev("0000:00:00.0", "0x1022", "0x060000");
        dev("0000:01:00.1", "0x10de", "0x040300"); // NVIDIA HDMI audio, not the GPU
        let gpu = dev("0000:01:00.0", "0x10de", "0x030000");
        assert_eq!(find_nvidia(&root), Some(gpu.clone()));

        fs::write(gpu.join("power/runtime_status"), "suspended\n").unwrap();
        assert_eq!(runtime_status(&gpu), "suspended");
        let _ = fs::remove_dir_all(&root);
    }
}
