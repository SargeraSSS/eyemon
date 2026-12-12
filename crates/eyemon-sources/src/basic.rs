//! The minimal local source from M1: total CPU and RAM.

pub use sysinfo::MINIMUM_CPU_UPDATE_INTERVAL;
use sysinfo::System;

/// One reading of the basic metrics.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Basic {
    /// Total CPU utilisation, 0..100.
    pub cpu_pct: f32,
    /// Memory in use (total minus available, as btop counts it), 0..100.
    pub ram_pct: f32,
}

pub struct BasicSampler {
    sys: System,
}

impl BasicSampler {
    pub fn new() -> Result<Self, sysinfo::Error> {
        let mut sys = System::new()?;
        // CPU usage is a difference between two refreshes: prime the first one.
        sys.refresh_cpu_usage();
        Ok(Self { sys })
    }

    /// Reads current values. Call no more often than
    /// [`sysinfo::MINIMUM_CPU_UPDATE_INTERVAL`], or CPU usage will be noisy.
    pub fn sample(&mut self) -> Basic {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let total = self.sys.total_memory();
        let used = total.saturating_sub(self.sys.available_memory());
        let ram_pct = if total == 0 {
            0.0
        } else {
            used as f32 / total as f32 * 100.0
        };
        Basic {
            cpu_pct: self.sys.global_cpu_usage(),
            ram_pct,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plausible_values() {
        let mut s = BasicSampler::new().unwrap();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        let b = s.sample();
        assert!((0.0..=100.0).contains(&b.cpu_pct), "{b:?}");
        assert!(b.ram_pct > 0.0 && b.ram_pct <= 100.0, "{b:?}");
    }
}
