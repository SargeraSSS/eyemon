use std::fs;
use std::path::Path;

pub const ROOT: &str = "/sys/class/power_supply";

#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    pub pct: Option<f32>,
    pub charging: bool,
    pub power_w: Option<f32>,
    pub health_pct: Option<f32>,
}

pub fn read(root: &Path) -> Option<Battery> {
    let mut dirs: Vec<_> = fs::read_dir(root)
        .ok()?
        .filter_map(|d| Some(d.ok()?.path()))
        .collect();
    dirs.sort();
    let dir = dirs.into_iter().find(|d| {
        let is = |file: &str, value: &str| {
            fs::read_to_string(d.join(file)).is_ok_and(|t| t.trim() == value)
        };
        is("type", "Battery") && !is("scope", "Device") && !is("present", "0")
    })?;
    let text = |file: &str| {
        fs::read_to_string(dir.join(file))
            .ok()
            .map(|t| t.trim().to_owned())
    };
    let number = |file: &str| text(file)?.parse::<f32>().ok();
    let full = |kind: &str| {
        let design = number(&format!("{kind}_full_design")).filter(|d| *d > 0.0)?;
        Some((number(&format!("{kind}_full"))? / design * 100.0).min(100.0))
    };
    let power = number("power_now")
        .or_else(|| Some(number("current_now")? * number("voltage_now")? / 1e6))
        .map(|uw| uw.abs() / 1e6);
    Some(Battery {
        pct: number("capacity"),
        charging: text("status").is_some_and(|s| s == "Charging"),
        power_w: power,
        health_pct: full("energy").or_else(|| full("charge")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn supply(root: &Path, name: &str, files: &[(&str, &str)]) {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        for (file, value) in files {
            fs::write(dir.join(file), format!("{value}\n")).unwrap();
        }
    }

    #[test]
    fn a_laptop_a_desktop_and_a_mouse() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(read(root), None);
        supply(root, "ADP0", &[("type", "Mains")]);
        supply(root, "hid-1", &[("type", "Battery"), ("scope", "Device")]);
        assert_eq!(read(root), None);
        supply(
            root,
            "BAT0",
            &[
                ("type", "Battery"),
                ("capacity", "87"),
                ("status", "Charging"),
                ("current_now", "2000000"),
                ("voltage_now", "15000000"),
                ("charge_full", "45"),
                ("charge_full_design", "50"),
            ],
        );
        assert_eq!(
            read(root),
            Some(Battery {
                pct: Some(87.0),
                charging: true,
                power_w: Some(30.0),
                health_pct: Some(90.0),
            })
        );
    }
}
