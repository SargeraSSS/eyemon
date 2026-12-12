//! Temperatures and fans read straight from `/sys/class/hwmon`.
//!
//! Devices are found by their `name` file, never by the `hwmonN` index, which
//! changes between boots.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eyemon_core::reading::{Reading, SensorReading, SourceId};

use crate::{Source, SourceError};

pub const HWMON_ROOT: &str = "/sys/class/hwmon";

/// CPU temperature drivers in order of preference, with the preferred label.
const CPU_SENSORS: [(&str, Option<&str>); 3] = [
    ("k10temp", Some("Tctl")),
    ("zenpower", Some("Tdie")),
    ("coretemp", Some("Package id 0")),
];

pub struct SensorSource {
    root: PathBuf,
    interval: Duration,
}

impl SensorSource {
    pub fn new(root: impl Into<PathBuf>, interval: Duration) -> Result<Self, SourceError> {
        let root = root.into();
        if !root.is_dir() {
            return Err(SourceError::Unavailable(format!(
                "{} not found",
                root.display()
            )));
        }
        Ok(SensorSource { root, interval })
    }
}

#[derive(Debug)]
struct Device {
    name: String,
    dir: PathBuf,
}

fn devices(root: &Path) -> Vec<Device> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<Device> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let dir = e.path();
            let name = fs::read_to_string(dir.join("name")).ok()?.trim().to_owned();
            Some(Device { name, dir })
        })
        .collect();
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    out
}

fn read_num(path: &Path) -> Option<i64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// `(label, millidegrees)` of every `tempN_input` of a device.
fn temps(dev: &Device) -> Vec<(String, i64)> {
    numbered(&dev.dir, "temp")
        .into_iter()
        .filter_map(|n| {
            let value = read_num(&dev.dir.join(format!("temp{n}_input")))?;
            let label = fs::read_to_string(dev.dir.join(format!("temp{n}_label")))
                .map(|s| s.trim().to_owned())
                .unwrap_or_default();
            Some((label, value))
        })
        .collect()
}

/// Indices N for which `{prefix}N_input` exists, sorted.
fn numbered(dir: &Path, prefix: &str) -> Vec<u32> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<u32> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            name.strip_prefix(prefix)?
                .strip_suffix("_input")?
                .parse()
                .ok()
        })
        .collect();
    out.sort_unstable();
    out
}

pub fn read_sensors(root: &Path) -> SensorReading {
    let devs = devices(root);

    let cpu_temp = CPU_SENSORS.iter().find_map(|(driver, label)| {
        let dev = devs.iter().find(|d| d.name == *driver)?;
        let all = temps(dev);
        let pick = label
            .and_then(|l| all.iter().find(|(lab, _)| lab == l))
            .or_else(|| all.first())?;
        Some(pick.1 as f32 / 1000.0)
    });

    let nvme_temp = devs
        .iter()
        .filter(|d| d.name == "nvme")
        .filter_map(|d| {
            let all = temps(d);
            all.iter()
                .find(|(l, _)| l == "Composite")
                .or(all.first())
                .map(|t| t.1)
        })
        .max()
        .map(|m| m as f32 / 1000.0);

    // Fans grouped per device. Some laptops expose the same fans through two
    // drivers, one of which reads 0; drop all-zero devices when another one spins.
    let mut per_device: Vec<Vec<(String, u32)>> = devs
        .iter()
        .map(|d| {
            numbered(&d.dir, "fan")
                .into_iter()
                .filter_map(|n| {
                    let rpm = read_num(&d.dir.join(format!("fan{n}_input")))?;
                    let label = fs::read_to_string(d.dir.join(format!("fan{n}_label")))
                        .map(|s| s.trim().to_owned())
                        .ok()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("{} fan{n}", d.name));
                    Some((label, rpm.max(0) as u32))
                })
                .collect()
        })
        .filter(|fans: &Vec<(String, u32)>| !fans.is_empty())
        .collect();
    if per_device.iter().any(|fans| fans.iter().any(|f| f.1 > 0)) {
        per_device.retain(|fans| fans.iter().any(|f| f.1 > 0));
    }
    let fans = per_device.into_iter().flatten().collect();

    SensorReading {
        cpu_temp,
        nvme_temp,
        fans,
    }
}

impl Source for SensorSource {
    fn id(&self) -> SourceId {
        SourceId::Sensors
    }

    fn interval(&self) -> Duration {
        self.interval
    }

    fn sample(&mut self) -> Result<Reading, SourceError> {
        let reading = read_sensors(&self.root);
        if reading.cpu_temp.is_none() && reading.fans.is_empty() && reading.nvme_temp.is_none() {
            return Err(SourceError::Unavailable(
                "no supported hwmon sensors".into(),
            ));
        }
        Ok(Reading::Sensors(reading))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(root: &Path, idx: u32, name: &str, files: &[(&str, &str)]) {
        let dir = root.join(format!("hwmon{idx}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("name"), format!("{name}\n")).unwrap();
        for (f, v) in files {
            fs::write(dir.join(f), format!("{v}\n")).unwrap();
        }
    }

    /// The layout of the author's Legion laptop.
    fn legion(root: &Path) {
        device(
            root,
            2,
            "nvme",
            &[("temp1_input", "39850"), ("temp1_label", "Composite")],
        );
        device(
            root,
            3,
            "nvme",
            &[("temp1_input", "29850"), ("temp1_label", "Composite")],
        );
        device(
            root,
            4,
            "k10temp",
            &[("temp1_input", "68625"), ("temp1_label", "Tctl")],
        );
        device(
            root,
            5,
            "legion_hwmon",
            &[
                ("temp1_input", "68000"),
                ("fan1_input", "2913"),
                ("fan1_label", "Fan 1"),
                ("fan2_input", "3024"),
                ("fan2_label", "Fan 2"),
            ],
        );
        device(
            root,
            6,
            "yogafan",
            &[("fan1_input", "0"), ("fan2_input", "0")],
        );
    }

    #[test]
    fn reads_the_legion_layout() {
        let dir = tempfile_dir();
        legion(&dir);
        let r = read_sensors(&dir);
        assert_eq!(r.cpu_temp, Some(68.625));
        assert_eq!(r.nvme_temp, Some(39.85));
        assert_eq!(
            r.fans,
            [("Fan 1".to_owned(), 2913), ("Fan 2".to_owned(), 3024)]
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn stopped_fans_are_kept_when_nothing_spins() {
        let dir = tempfile_dir();
        device(&dir, 0, "thinkpad", &[("fan1_input", "0")]);
        let r = read_sensors(&dir);
        assert_eq!(r.fans, [("thinkpad fan1".to_owned(), 0)]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn intel_package_temperature() {
        let dir = tempfile_dir();
        device(
            &dir,
            0,
            "coretemp",
            &[
                ("temp2_input", "51000"),
                ("temp2_label", "Core 0"),
                ("temp1_input", "55000"),
                ("temp1_label", "Package id 0"),
            ],
        );
        assert_eq!(read_sensors(&dir).cpu_temp, Some(55.0));
        let _ = fs::remove_dir_all(dir);
    }

    fn tempfile_dir() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "eyemon-hwmon-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
