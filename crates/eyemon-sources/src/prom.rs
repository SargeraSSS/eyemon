//! The Prometheus text format and what eyemon takes from `node_exporter`.
//!
//! [`parse`] reads the exposition format (comments, labels with escapes,
//! `NaN`/`+Inf`). [`NodeState`] turns two scrapes in a row into a
//! [`SystemReading`]: counters become rates, CPU seconds become percentages.

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

use eyemon_core::reading::{DiskInfo, SystemReading};

/// One line of the exposition: `name{labels} value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub name: String,
    pub labels: Vec<(String, String)>,
    pub value: f64,
}

impl Sample {
    pub fn label(&self, key: &str) -> Option<&str> {
        self.labels
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Parses the text format. Lines that do not parse are skipped: one odd
/// metric from a textfile collector must not hide the rest.
pub fn parse(text: &str) -> Vec<Sample> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<Sample> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let name_end = line.find(|c: char| c == '{' || c.is_whitespace())?;
    let name = &line[..name_end];
    let mut rest = &line[name_end..];
    let mut labels = Vec::new();
    if rest.starts_with('{') {
        let (parsed, after) = parse_labels(&rest[1..])?;
        labels = parsed;
        rest = after;
    }
    // The value, optionally followed by a timestamp.
    let value = rest.split_whitespace().next()?;
    let value = match value {
        "+Inf" | "Inf" => f64::INFINITY,
        "-Inf" => f64::NEG_INFINITY,
        "NaN" => f64::NAN,
        v => v.parse().ok()?,
    };
    Some(Sample {
        name: name.to_owned(),
        labels,
        value,
    })
}

/// Parses `key="value",…}` and returns the labels and the text after `}`.
fn parse_labels(mut s: &str) -> Option<(Vec<(String, String)>, &str)> {
    let mut labels = Vec::new();
    loop {
        s = s.trim_start_matches([' ', ',']);
        if let Some(after) = s.strip_prefix('}') {
            return Some((labels, after));
        }
        let eq = s.find('=')?;
        let key = s[..eq].trim().to_owned();
        s = s[eq + 1..].trim_start().strip_prefix('"')?;
        let mut value = String::new();
        let mut chars = s.char_indices();
        let end = loop {
            let (i, c) = chars.next()?;
            match c {
                '\\' => match chars.next()?.1 {
                    'n' => value.push('\n'),
                    other => value.push(other),
                },
                '"' => break i,
                c => value.push(c),
            }
        };
        labels.push((key, value));
        s = &s[end + 1..];
    }
}

/// Filesystems that are not real storage.
const SKIP_FSTYPES: &[&str] = &[
    "tmpfs",
    "devtmpfs",
    "ramfs",
    "overlay",
    "squashfs",
    "nsfs",
    "autofs",
    "efivarfs",
    "proc",
    "sysfs",
    "cgroup",
    "cgroup2",
    "devpts",
    "mqueue",
    "tracefs",
    "debugfs",
    "securityfs",
];
const SKIP_MOUNTS: &[&str] = &["/run", "/sys", "/proc", "/dev", "/var/lib/docker", "/snap"];
/// Network interfaces that only mirror traffic counted elsewhere.
const SKIP_IFACES: &[&str] = &["lo", "veth", "docker", "br-", "virbr", "cni", "flannel"];
/// Block devices that would count the same IO twice (or are not disks).
const SKIP_DISKS: &[&str] = &["dm-", "md", "loop", "ram", "zram", "sr"];

fn skipped(name: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| name.starts_with(p))
}

/// Counter values of one scrape, and when it was taken.
#[derive(Debug, Clone)]
struct Counters {
    at: Instant,
    values: HashMap<String, f64>,
}

/// Remembers the previous scrape so the next one can be turned into rates.
#[derive(Debug, Default)]
pub struct NodeState {
    prev: Option<Counters>,
}

/// What one scrape gives besides the [`SystemReading`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeExtras {
    /// `nodename` from `node_uname_info`.
    pub hostname: Option<String>,
    /// The hottest hwmon sensor, °C.
    pub cpu_temp: Option<f32>,
    /// Whether rates (CPU, network, disk IO) are real yet: the first scrape has
    /// nothing to compare with.
    pub has_rates: bool,
}

impl NodeState {
    pub fn reading(&mut self, samples: &[Sample], at: Instant) -> (SystemReading, NodeExtras) {
        let mut r = SystemReading::default();
        let mut extras = NodeExtras::default();
        let mut counters = HashMap::new();
        // cpu → (busy, total) seconds
        let mut cpu: BTreeMap<u32, (f64, f64)> = BTreeMap::new();
        let mut freq: Vec<f64> = Vec::new();
        let mut boot = None;
        let mut now = None;
        let mut fs: BTreeMap<String, (String, u64, u64)> = BTreeMap::new(); // device → (mount, size, avail)
        let mut fs_avail: HashMap<String, u64> = HashMap::new(); // mount → avail

        for s in samples {
            if !s.value.is_finite() {
                continue;
            }
            match s.name.as_str() {
                "node_cpu_seconds_total" => {
                    let Some(n) = s.label("cpu").and_then(|c| c.parse().ok()) else {
                        continue;
                    };
                    let e = cpu.entry(n).or_default();
                    e.1 += s.value;
                    if !matches!(s.label("mode"), Some("idle" | "iowait")) {
                        e.0 += s.value;
                    }
                }
                "node_cpu_scaling_frequency_hertz" => freq.push(s.value),
                "node_load1" => r.load[0] = s.value,
                "node_load5" => r.load[1] = s.value,
                "node_load15" => r.load[2] = s.value,
                "node_boot_time_seconds" => boot = Some(s.value),
                "node_time_seconds" => now = Some(s.value),
                "node_memory_MemTotal_bytes" => r.ram_total = s.value as u64,
                "node_memory_MemAvailable_bytes" => r.ram_used = s.value as u64, // fixed below
                "node_memory_SwapTotal_bytes" => r.swap_total = s.value as u64,
                "node_memory_SwapFree_bytes" => r.swap_used = s.value as u64, // fixed below
                "node_filesystem_size_bytes" | "node_filesystem_avail_bytes" => {
                    let (Some(dev), Some(mount), Some(fstype)) =
                        (s.label("device"), s.label("mountpoint"), s.label("fstype"))
                    else {
                        continue;
                    };
                    if SKIP_FSTYPES.contains(&fstype)
                        || fstype.starts_with("fuse")
                        || skipped(mount, SKIP_MOUNTS)
                    {
                        continue;
                    }
                    if s.name == "node_filesystem_avail_bytes" {
                        fs_avail.insert(mount.to_owned(), s.value as u64);
                    } else {
                        // One device can be mounted many times (btrfs
                        // subvolumes, bind mounts): keep the shortest path.
                        let e = fs
                            .entry(dev.to_owned())
                            .or_insert_with(|| (mount.to_owned(), 0, 0));
                        if mount.len() <= e.0.len() {
                            *e = (mount.to_owned(), s.value as u64, 0);
                        }
                    }
                }
                "node_network_receive_bytes_total" | "node_network_transmit_bytes_total" => {
                    let Some(dev) = s.label("device") else {
                        continue;
                    };
                    if !skipped(dev, SKIP_IFACES) {
                        counters.insert(format!("{}/{dev}", s.name), s.value);
                    }
                }
                "node_disk_read_bytes_total" | "node_disk_written_bytes_total" => {
                    let Some(dev) = s.label("device") else {
                        continue;
                    };
                    if !skipped(dev, SKIP_DISKS) {
                        counters.insert(format!("{}/{dev}", s.name), s.value);
                    }
                }
                "node_hwmon_temp_celsius" => {
                    let t = s.value as f32;
                    if t > 0.0 && t < 150.0 {
                        extras.cpu_temp = Some(extras.cpu_temp.map_or(t, |m: f32| m.max(t)));
                    }
                }
                "node_uname_info" => {
                    extras.hostname = s.label("nodename").map(str::to_owned);
                }
                _ => {}
            }
        }

        r.ram_used = r.ram_total.saturating_sub(r.ram_used);
        r.swap_used = r.swap_total.saturating_sub(r.swap_used);
        if let (Some(boot), Some(now)) = (boot, now) {
            r.uptime_s = (now - boot).max(0.0) as u64;
        }
        if !freq.is_empty() {
            r.freq_mhz = (freq.iter().sum::<f64>() / freq.len() as f64 / 1e6) as u32;
        }
        r.disks = fs
            .into_values()
            .filter_map(|(mount, size, _)| {
                let avail = *fs_avail.get(&mount)?;
                (size > 0).then(|| DiskInfo {
                    used: size.saturating_sub(avail),
                    total: size,
                    mount,
                })
            })
            .collect();
        r.disks.sort_by(|a, b| a.mount.cmp(&b.mount));

        for (n, (busy, total)) in &cpu {
            counters.insert(format!("cpu_busy/{n}"), *busy);
            counters.insert(format!("cpu_total/{n}"), *total);
        }

        if let Some(prev) = &self.prev {
            let dt = at.saturating_duration_since(prev.at).as_secs_f64();
            if dt > 0.0 {
                extras.has_rates = true;
                let delta = |key: &str| -> Option<f64> {
                    let (new, old) = (counters.get(key)?, prev.values.get(key)?);
                    // A counter that went down was reset (reboot, new interface).
                    (new >= old).then(|| new - old)
                };
                let (mut busy_all, mut total_all) = (0.0, 0.0);
                for n in cpu.keys() {
                    let (Some(b), Some(t)) = (
                        delta(&format!("cpu_busy/{n}")),
                        delta(&format!("cpu_total/{n}")),
                    ) else {
                        continue;
                    };
                    busy_all += b;
                    total_all += t;
                    r.cores.push(if t > 0.0 {
                        (b / t * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        0.0
                    });
                }
                if total_all > 0.0 {
                    r.cpu_pct = (busy_all / total_all * 100.0).clamp(0.0, 100.0) as f32;
                }
                let mut busiest = (0.0, String::new());
                for key in counters.keys() {
                    let Some((metric, dev)) = key.split_once('/') else {
                        continue;
                    };
                    let Some(d) = delta(key) else { continue };
                    let rate = d / dt;
                    match metric {
                        "node_network_receive_bytes_total" => {
                            r.net_rx_bps += rate;
                            if rate > busiest.0 || busiest.1.is_empty() {
                                busiest = (rate, dev.to_owned());
                            }
                        }
                        "node_network_transmit_bytes_total" => r.net_tx_bps += rate,
                        "node_disk_read_bytes_total" => r.disk_read_bps += rate,
                        "node_disk_written_bytes_total" => r.disk_write_bps += rate,
                        _ => {}
                    }
                }
                r.net_iface = busiest.1;
            }
        }
        if r.cores.is_empty() {
            r.cores = vec![0.0; cpu.len()];
        }
        self.prev = Some(Counters {
            at,
            values: counters,
        });
        (r, extras)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const SCRAPE_1: &str = include_str!("../tests/fixtures/node_exporter_1.txt");
    const SCRAPE_2: &str = include_str!("../tests/fixtures/node_exporter_2.txt");

    #[test]
    fn parses_names_labels_values() {
        let s = parse(
            "# HELP x y\n# TYPE x gauge\n\
             up 1\n\
             node_load1 0.25 1700000000000\n\
             m{a=\"b\",c=\"with \\\"quote\\\" and \\\\ and \\n\"} 2.5e3\n\
             n{} NaN\n\
             broken{a=\"b\" 1\n\
             o{a=\"x,y}\"} +Inf\n",
        );
        assert_eq!(s.len(), 5, "{s:?}");
        assert_eq!(s[0].name, "up");
        assert_eq!(s[1].value, 0.25);
        assert_eq!(s[2].label("a"), Some("b"));
        assert_eq!(s[2].label("c"), Some("with \"quote\" and \\ and \n"));
        assert_eq!(s[2].value, 2500.0);
        assert!(s[3].value.is_nan());
        assert_eq!(s[4].label("a"), Some("x,y}"));
        assert!(s[4].value.is_infinite());
    }

    #[test]
    fn first_scrape_has_gauges_but_no_rates() {
        let mut state = NodeState::default();
        let (r, extras) = state.reading(&parse(SCRAPE_1), Instant::now());
        assert!(!extras.has_rates);
        assert_eq!(extras.hostname.as_deref(), Some("vps-1"));
        assert_eq!(r.ram_total, 4_000_000_000);
        assert_eq!(r.ram_used, 1_000_000_000);
        assert_eq!(r.swap_used, 0);
        assert_eq!(r.load, [0.5, 0.4, 0.3]);
        assert_eq!(r.uptime_s, 86_400);
        assert_eq!(r.cores.len(), 2);
        // `/` and `/boot`; tmpfs, overlay and the second mount of vda1 are skipped.
        let mounts: Vec<_> = r.disks.iter().map(|d| d.mount.as_str()).collect();
        assert_eq!(mounts, ["/", "/boot"]);
        assert_eq!(r.disks[0].used_pct(), 75.0);
        assert_eq!(extras.cpu_temp, Some(48.0));
    }

    #[test]
    fn second_scrape_turns_counters_into_rates() {
        let mut state = NodeState::default();
        let t0 = Instant::now();
        state.reading(&parse(SCRAPE_1), t0);
        let (r, extras) = state.reading(&parse(SCRAPE_2), t0 + Duration::from_secs(5));
        assert!(extras.has_rates);
        // cpu0: 4 of 5 s busy; cpu1: 1 of 5 s busy (iowait counts as idle).
        assert_eq!(r.cores, [80.0, 20.0]);
        assert_eq!(r.cpu_pct, 50.0);
        // eth0 only: lo and docker0 are skipped.
        assert_eq!(r.net_rx_bps, 1_000_000.0);
        assert_eq!(r.net_tx_bps, 200_000.0);
        assert_eq!(r.net_iface, "eth0");
        // vda only: dm-0 would count the same IO twice.
        assert_eq!(r.disk_read_bps, 100_000.0);
        assert_eq!(r.disk_write_bps, 400_000.0);
    }

    #[test]
    fn a_reset_counter_is_not_a_negative_rate() {
        let mut state = NodeState::default();
        let t0 = Instant::now();
        state.reading(&parse(SCRAPE_2), t0);
        let (r, _) = state.reading(&parse(SCRAPE_1), t0 + Duration::from_secs(5));
        assert_eq!(r.net_rx_bps, 0.0);
        assert_eq!(r.cpu_pct, 0.0);
    }
}
