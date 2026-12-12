//! zram compression and swap activity from `/sys/block/zram*` and `/proc/vmstat`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eyemon_core::reading::{Reading, SourceId, ZramReading};

use crate::{Source, SourceError};

/// Kernel page size used by `pswpin` / `pswpout`; 4 KiB on x86-64.
const PAGE: f64 = 4096.0;

pub struct ZramSource {
    sys_block: PathBuf,
    vmstat: PathBuf,
    interval: Duration,
    last: Option<(Instant, u64, u64)>,
}

impl ZramSource {
    pub fn new(interval: Duration) -> Self {
        Self::with_paths("/sys/block", "/proc/vmstat", interval)
    }

    pub fn with_paths(
        sys_block: impl Into<PathBuf>,
        vmstat: impl Into<PathBuf>,
        interval: Duration,
    ) -> Self {
        ZramSource {
            sys_block: sys_block.into(),
            vmstat: vmstat.into(),
            interval,
            last: None,
        }
    }
}

/// Sums `orig_data_size` and `mem_used_total` over all zram devices.
fn zram_totals(sys_block: &Path) -> Option<(u64, u64)> {
    let entries = fs::read_dir(sys_block).ok()?;
    let mut found = false;
    let (mut orig, mut used) = (0, 0);
    for e in entries.filter_map(Result::ok) {
        if !e.file_name().to_string_lossy().starts_with("zram") {
            continue;
        }
        let Ok(text) = fs::read_to_string(e.path().join("mm_stat")) else {
            continue;
        };
        let f: Vec<u64> = text
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        // mm_stat: orig_data_size compr_data_size mem_used_total …
        if f.len() >= 3 {
            orig += f[0];
            used += f[2];
            found = true;
        }
    }
    found.then_some((orig, used))
}

fn swap_pages(vmstat: &Path) -> Option<(u64, u64)> {
    let text = fs::read_to_string(vmstat).ok()?;
    let get = |key: &str| {
        text.lines().find_map(|l| {
            l.strip_prefix(key)?
                .strip_prefix(' ')?
                .trim()
                .parse::<u64>()
                .ok()
        })
    };
    Some((get("pswpin")?, get("pswpout")?))
}

impl Source for ZramSource {
    fn id(&self) -> SourceId {
        SourceId::Zram
    }

    fn interval(&self) -> Duration {
        self.interval
    }

    fn sample(&mut self) -> Result<Reading, SourceError> {
        let (orig_bytes, mem_used) = zram_totals(&self.sys_block).unwrap_or((0, 0));
        let (pin, pout) = swap_pages(&self.vmstat).ok_or_else(|| {
            SourceError::Unavailable(format!("cannot read {}", self.vmstat.display()))
        })?;
        let now = Instant::now();
        let (swap_in_bps, swap_out_bps) = match self.last {
            Some((t, lin, lout)) => {
                let secs = now.duration_since(t).as_secs_f64().max(0.001);
                (
                    pin.saturating_sub(lin) as f64 * PAGE / secs,
                    pout.saturating_sub(lout) as f64 * PAGE / secs,
                )
            }
            None => (0.0, 0.0),
        };
        self.last = Some((now, pin, pout));
        Ok(Reading::Zram(ZramReading {
            orig_bytes,
            mem_used,
            swap_in_bps,
            swap_out_bps,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_zram_and_swap_rates() {
        let dir = std::env::temp_dir().join(format!("eyemon-zram-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("block/zram0")).unwrap();
        fs::create_dir_all(dir.join("block/nvme0n1")).unwrap();
        fs::write(
            dir.join("block/zram0/mm_stat"),
            "4000 1000 2000 0 2000 0 0 0 0\n",
        )
        .unwrap();
        let vmstat = dir.join("vmstat");
        fs::write(&vmstat, "pgpgin 1\npswpin 10\npswpout 20\n").unwrap();

        let mut s = ZramSource::with_paths(dir.join("block"), &vmstat, Duration::from_secs(1));
        let Reading::Zram(first) = s.sample().unwrap() else {
            panic!()
        };
        assert_eq!((first.orig_bytes, first.mem_used), (4000, 2000));
        assert_eq!(first.ratio(), 2.0);
        assert_eq!(first.swap_in_bps, 0.0);

        fs::write(&vmstat, "pswpin 110\npswpout 20\n").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let Reading::Zram(second) = s.sample().unwrap() else {
            panic!()
        };
        assert!(second.swap_in_bps > 0.0);
        assert_eq!(second.swap_out_bps, 0.0);
        let _ = fs::remove_dir_all(&dir);
    }
}
