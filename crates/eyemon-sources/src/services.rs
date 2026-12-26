use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use eyemon_core::model::Level;
use eyemon_core::reading::ProcInfo;
use serde_json::Value;

const DOCKER: &str = "/var/run/docker.sock";
const MAX_ANSWER: u64 = 16 << 20;
const PASSING_UNITS: [&str; 3] = ["app-", "dbus-:", "run-"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub name: String,
    pub kind: &'static str,
    pub level: Level,
    pub reason: String,
}

pub fn troubles(procs: &[ProcInfo]) -> Vec<Trouble> {
    let runs = |name: &str| procs.iter().any(|p| p.name == name);
    let mut out = Vec::new();
    if runs("systemd") {
        for scope in ["--system", "--user"] {
            let units = ask(
                "systemctl",
                &[scope, "list-units", "--state=failed", "--output=json"],
            );
            out.extend(units.iter().flat_map(failed_units));
        }
    }
    if runs("dockerd") {
        out.extend(docker(Path::new(DOCKER)).iter().flat_map(containers));
    }
    if runs("udisksd") {
        let drives = ask(
            "busctl",
            &[
                "--system",
                "--json=short",
                "call",
                "org.freedesktop.UDisks2",
                "/org/freedesktop/UDisks2",
                "org.freedesktop.DBus.ObjectManager",
                "GetManagedObjects",
            ],
        );
        out.extend(drives.iter().flat_map(failing_drives));
    }
    out
}

fn ask(program: &str, args: &[&str]) -> Option<Value> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    serde_json::from_slice(&output.stdout).ok()
}

fn failed_units(units: &Value) -> Vec<Trouble> {
    let units = units.as_array().into_iter().flatten();
    units
        .filter_map(|u| u["unit"].as_str())
        .filter(|name| !PASSING_UNITS.iter().any(|p| name.starts_with(p)))
        .map(|name| Trouble {
            name: name.to_owned(),
            kind: "systemd",
            level: Level::Alert,
            reason: "failed".to_owned(),
        })
        .collect()
}

fn docker(socket: &Path) -> Option<Value> {
    let mut stream = UnixStream::connect(socket).ok()?;
    let timeout = Some(Duration::from_secs(5));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;
    stream
        .write_all(b"GET /containers/json HTTP/1.0\r\nHost: docker\r\n\r\n")
        .ok()?;
    let mut answer = String::new();
    stream.take(MAX_ANSWER).read_to_string(&mut answer).ok()?;
    serde_json::from_str(answer.split_once("\r\n\r\n")?.1).ok()
}

fn containers(list: &Value) -> Vec<Trouble> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|c| {
        let status = c["Status"].as_str()?;
        let reason = if status.contains("(unhealthy)") {
            "unhealthy"
        } else if status.starts_with("Restarting") {
            "keeps restarting"
        } else {
            return None;
        };
        Some(Trouble {
            name: c["Names"][0].as_str()?.trim_start_matches('/').to_owned(),
            kind: "docker",
            level: Level::Alert,
            reason: reason.to_owned(),
        })
    })
    .collect()
}

fn failing_drives(objects: &Value) -> Vec<Trouble> {
    let objects = objects["data"][0].as_object().into_iter().flatten();
    objects
        .filter(|(_, o)| {
            let nvme = &o["org.freedesktop.UDisks2.NVMe.Controller"]["SmartCriticalWarning"];
            let ata = &o["org.freedesktop.UDisks2.Drive.Ata"]["SmartFailing"];
            nvme["data"].as_array().is_some_and(|w| !w.is_empty()) || ata["data"] == true
        })
        .map(|(path, o)| {
            let model = o["org.freedesktop.UDisks2.Drive"]["Model"]["data"].as_str();
            Trouble {
                name: model.unwrap_or(path).to_owned(),
                kind: "disk",
                level: Level::Critical,
                reason: "is failing: back up your data".to_owned(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(troubles: &[Trouble]) -> Vec<&str> {
        troubles.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn failed_units_without_the_passing_ones() {
        let units = json!([
            {"unit": "backup.service", "active": "failed"},
            {"unit": "app-Hyprland-foot-1.scope", "active": "failed"},
            {"unit": "run-u12.service", "active": "failed"},
        ]);
        assert_eq!(names(&failed_units(&units)), ["backup.service"]);
        assert!(failed_units(&json!({"error": 1})).is_empty());
    }

    #[test]
    fn unhealthy_containers() {
        let list = json!([
            {"Names": ["/web"], "Status": "Up 3 hours (healthy)"},
            {"Names": ["/db"], "Status": "Up 3 hours (unhealthy)"},
            {"Names": ["/job"], "Status": "Restarting (1) 5 seconds ago"},
            {"Names": [], "Status": "Up (unhealthy)"},
        ]);
        assert_eq!(names(&containers(&list)), ["db", "job"]);

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("d.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let body = list.to_string();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut request = [0; 512];
            let n = s.read(&mut request).unwrap();
            assert!(request[..n].starts_with(b"GET /containers/json "));
            write!(s, "HTTP/1.0 200 OK\r\nX: y\r\n\r\n{body}").unwrap();
        });
        assert_eq!(docker(&socket), Some(list));
        server.join().unwrap();
        assert_eq!(docker(&dir.path().join("none")), None);
    }

    #[test]
    fn drives_that_warn() {
        let nvme = |warning: Value| {
            json!({
                "org.freedesktop.UDisks2.NVMe.Controller":
                    {"SmartCriticalWarning": {"type": "as", "data": warning}},
                "org.freedesktop.UDisks2.Drive": {"Model": {"type": "s", "data": "SSD"}},
            })
        };
        let ata = |failing: bool| {
            json!({"org.freedesktop.UDisks2.Drive.Ata":
                {"SmartFailing": {"type": "b", "data": failing}}})
        };
        let answer = json!({"type": "a", "data": [{
            "/a": nvme(json!([])), "/b": nvme(json!(["spare"])), "/c": ata(false), "/d": ata(true),
        }]});
        assert_eq!(names(&failing_drives(&answer)), ["SSD", "/d"]);
    }
}
