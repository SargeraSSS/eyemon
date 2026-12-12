//! CPU, memory, network and disks via sysinfo.

use std::time::{Duration, Instant};

use eyemon_core::reading::{DiskInfo, Reading, SourceId, SystemReading};
use sysinfo::{Disks, Networks, System};

use crate::{Source, SourceError};

/// File systems that are not real storage.
const VIRTUAL_FS: [&str; 10] = [
    "tmpfs",
    "devtmpfs",
    "overlay",
    "squashfs",
    "proc",
    "sysfs",
    "efivarfs",
    "ramfs",
    "fuse.portal",
    "nsfs",
];

pub struct SystemSource {
    sys: System,
    networks: Networks,
    disks: Disks,
    interval: Duration,
    last: Instant,
}

impl SystemSource {
    pub fn new(interval: Duration) -> Result<Self, SourceError> {
        let fail = |e: sysinfo::Error| SourceError::Failed(e.to_string());
        let mut sys = System::new().map_err(fail)?;
        sys.refresh_cpu_all();
        Ok(SystemSource {
            sys,
            networks: Networks::new_with_refreshed_list().map_err(fail)?,
            disks: Disks::new_with_refreshed_list().map_err(fail)?,
            interval: interval.max(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL),
            last: Instant::now(),
        })
    }

    /// Real partitions and IO bytes since the previous call.
    fn disks(&mut self) -> (Vec<DiskInfo>, u64, u64) {
        self.disks.refresh(true);
        let (mut read, mut written) = (0, 0);
        let mut devices: Vec<String> = Vec::new();
        let mut infos = Vec::new();
        for disk in self.disks.iter() {
            let fs = disk.file_system().to_string_lossy();
            if VIRTUAL_FS.contains(&fs.as_ref()) || disk.total_space() == 0 {
                continue;
            }
            // A btrfs volume shows up once per subvolume mount: count its IO once.
            let device = disk.name().to_string_lossy().into_owned();
            if !devices.contains(&device) {
                let usage = disk.usage();
                read += usage.read_bytes;
                written += usage.written_bytes;
                devices.push(device);
            }
            infos.push(DiskInfo {
                mount: disk.mount_point().to_string_lossy().into_owned(),
                total: disk.total_space(),
                used: disk.total_space().saturating_sub(disk.available_space()),
            });
        }
        (dedup_volumes(infos), read, written)
    }
}

/// Keeps one mount per volume (same size and usage), preferring the shortest path,
/// so a btrfs disk with `/`, `/home`, `/var/log`… is listed once.
fn dedup_volumes(mut infos: Vec<DiskInfo>) -> Vec<DiskInfo> {
    infos.sort_by(|a, b| {
        a.mount
            .len()
            .cmp(&b.mount.len())
            .then_with(|| a.mount.cmp(&b.mount))
    });
    let mut out: Vec<DiskInfo> = Vec::new();
    for info in infos {
        if !out
            .iter()
            .any(|o| o.total == info.total && o.used.abs_diff(info.used) < 64 * 1024 * 1024)
        {
            out.push(info);
        }
    }
    out
}

impl Source for SystemSource {
    fn id(&self) -> SourceId {
        SourceId::System
    }

    fn interval(&self) -> Duration {
        self.interval
    }

    fn sample(&mut self) -> Result<Reading, SourceError> {
        let now = Instant::now();
        let secs = now.duration_since(self.last).as_secs_f64().max(0.001);
        self.last = now;

        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        self.networks.refresh(true);

        let cores: Vec<f32> = self.sys.cpus().iter().map(|c| c.usage()).collect();
        let freq_mhz = if cores.is_empty() {
            0
        } else {
            let sum: u64 = self.sys.cpus().iter().map(|c| c.frequency()).sum();
            (sum / cores.len() as u64) as u32
        };

        let mut rx = 0u64;
        let mut tx = 0u64;
        let mut busiest = (0u64, String::new());
        for (name, data) in &self.networks {
            if name == "lo" {
                continue;
            }
            let (r, t) = (data.received(), data.transmitted());
            rx += r;
            tx += t;
            if r + t >= busiest.0 {
                busiest = (r + t, name.to_string_lossy().into_owned());
            }
        }

        let (disks, read, written) = self.disks();
        Ok(self.reading(
            cores, freq_mhz, rx, tx, busiest.1, disks, read, written, secs,
        ))
    }
}

impl SystemSource {
    #[allow(clippy::too_many_arguments)]
    fn reading(
        &self,
        cores: Vec<f32>,
        freq_mhz: u32,
        rx: u64,
        tx: u64,
        iface: String,
        disks: Vec<DiskInfo>,
        read: u64,
        written: u64,
        secs: f64,
    ) -> Reading {
        let load = System::load_average()
            .map(|l| [l.one, l.five, l.fifteen])
            .unwrap_or_default();
        let total = self.sys.total_memory();
        Reading::System(SystemReading {
            cpu_pct: self.sys.global_cpu_usage(),
            cores,
            freq_mhz,
            load,
            uptime_s: System::uptime().unwrap_or(0),
            ram_total: total,
            ram_used: total.saturating_sub(self.sys.available_memory()),
            swap_total: self.sys.total_swap(),
            swap_used: self.sys.used_swap(),
            net_rx_bps: rx as f64 / secs,
            net_tx_bps: tx as f64 / secs,
            net_iface: iface,
            disks,
            disk_read_bps: read as f64 / secs,
            disk_write_bps: written as f64 / secs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedups_subvolumes() {
        let gb = 1_000_000_000;
        let d = |m: &str, total, used| DiskInfo {
            mount: m.into(),
            total,
            used,
        };
        let out = dedup_volumes(vec![
            d("/home", 500 * gb, 200 * gb),
            d("/", 500 * gb, 200 * gb),
            d("/var/log", 500 * gb, 200 * gb),
            d("/data", 1000 * gb, 10 * gb),
        ]);
        let mounts: Vec<&str> = out.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/data"]);
    }

    #[test]
    fn samples_this_machine() {
        let mut s = SystemSource::new(Duration::from_millis(200)).unwrap();
        std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        let Reading::System(r) = s.sample().unwrap() else {
            panic!("wrong reading")
        };
        assert!(!r.cores.is_empty());
        assert!(r.ram_total > 0 && r.ram_used > 0);
        assert!(!r.disks.is_empty(), "no real disks found");
        assert!(r.disks.iter().all(|d| d.total > 0));
    }
}
