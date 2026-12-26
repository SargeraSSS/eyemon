//! Fullscreen detection through the Hyprland IPC (M10): while another window
//! is fullscreen on a visible workspace (a game, a video), the eye drops to the
//! eco frame rate so it does not take time from it.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;

/// Events after which the answer may have changed.
const EVENTS: &[&str] = &[
    "fullscreen",
    "activewindow",
    "workspace",
    "focusedmon",
    "openwindow",
    "closewindow",
    "movewindow",
    "monitoradded",
    "monitorremoved",
];

#[derive(Debug, Deserialize)]
pub(crate) struct WorkspaceRef {
    pub id: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Monitor {
    #[serde(default)]
    pub width: f64,
    #[serde(default = "one")]
    pub scale: f64,
    pub active_workspace: WorkspaceRef,
    #[serde(default)]
    pub special_workspace: Option<WorkspaceRef>,
}

fn one() -> f64 {
    1.0
}

impl Monitor {
    /// Workspaces this monitor shows.
    pub fn visible(&self) -> impl Iterator<Item = i64> + '_ {
        std::iter::once(self.active_workspace.id).chain(
            self.special_workspace
                .as_ref()
                .map(|w| w.id)
                .filter(|id| *id != 0),
        )
    }
}

/// Bit of `fullscreen` for real fullscreen; 1 is only maximized.
const FULLSCREEN: i64 = 2;

#[derive(Debug, Deserialize)]
pub(crate) struct Client {
    #[serde(default)]
    pub fullscreen: i64,
    pub workspace: WorkspaceRef,
    #[serde(default)]
    pub pid: i64,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub title: String,
    /// Position and size in layout pixels.
    #[serde(default)]
    pub at: [f64; 2],
    #[serde(default)]
    pub size: [f64; 2],
}

/// The fullscreen window someone is playing in, if any: on a workspace that a
/// monitor shows, and not one of `ours` (the terminal eyemon runs in).
pub fn fullscreen_game(monitors: &str, clients: &str, ours: &[i64]) -> Option<String> {
    let monitors: Vec<Monitor> = serde_json::from_str(monitors).ok()?;
    let clients: Vec<Client> = serde_json::from_str(clients).ok()?;
    let visible: Vec<i64> = monitors.iter().flat_map(Monitor::visible).collect();
    clients
        .into_iter()
        .find(|c| {
            c.fullscreen & FULLSCREEN != 0
                && visible.contains(&c.workspace.id)
                && !ours.contains(&c.pid)
        })
        .map(|c| c.class)
}

pub(crate) fn windows(clients: &str) -> Option<Vec<eyemon_core::apps::Window>> {
    let clients: Vec<Client> = serde_json::from_str(clients).ok()?;
    let windows = clients.into_iter().filter_map(|c| {
        Some(eyemon_core::apps::Window {
            pid: u32::try_from(c.pid).ok()?,
            class: c.class,
            title: c.title,
        })
    });
    Some(windows.collect())
}

/// This process and its ancestors: the terminal eyemon runs in is one of them.
pub(crate) fn ancestors() -> Vec<i64> {
    let mut out = Vec::new();
    let mut pid = std::process::id() as i64;
    while pid > 1 && out.len() < 64 {
        out.push(pid);
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            break;
        };
        // The command may contain spaces and parentheses: ppid follows the last ')'.
        let Some(ppid) = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().nth(1))
            .and_then(|p| p.parse().ok())
        else {
            break;
        };
        pid = ppid;
    }
    out
}

pub(crate) fn socket_dir() -> Option<PathBuf> {
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join("hypr").join(sig))
}

pub(crate) fn query(dir: &std::path::Path, what: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(dir.join(".socket.sock"))?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.write_all(what.as_bytes())?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

/// Watches Hyprland and keeps `game` up to date. Does nothing outside Hyprland.
pub fn spawn(game: Arc<AtomicBool>) {
    let Some(dir) = socket_dir() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("eyemon-hypr".into())
        .spawn(move || {
            let ours = ancestors();
            let check = || {
                let found = query(&dir, "j/monitors")
                    .and_then(|m| Ok((m, query(&dir, "j/clients")?)))
                    .ok()
                    .and_then(|(m, c)| fullscreen_game(&m, &c, &ours));
                let now = found.is_some();
                if game.swap(now, Ordering::Relaxed) != now {
                    tracing::info!(window = ?found, "fullscreen");
                }
            };
            check();
            let Ok(events) = UnixStream::connect(dir.join(".socket2.sock")) else {
                tracing::warn!("cannot follow Hyprland events");
                return;
            };
            for line in BufReader::new(events).lines() {
                let Ok(line) = line else {
                    break;
                };
                let name = line.split(">>").next().unwrap_or("");
                if EVENTS.contains(&name) {
                    check();
                }
            }
            // Hyprland went away: nothing is fullscreen any more.
            game.store(false, Ordering::Relaxed);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITORS: &str = r#"[
        {"name":"eDP-1","activeWorkspace":{"id":1,"name":"1"},"specialWorkspace":{"id":0,"name":""}},
        {"name":"HDMI-A-1","activeWorkspace":{"id":11,"name":"11"},"specialWorkspace":{"id":0,"name":""}}
    ]"#;

    fn clients(fullscreen: i64, workspace: i64, pid: i64) -> String {
        format!(
            r#"[{{"class":"firefox","fullscreen":0,"workspace":{{"id":11}},"pid":10}},
                {{"class":"steam_app_123","fullscreen":{fullscreen},"workspace":{{"id":{workspace}}},"pid":{pid}}}]"#
        )
    }

    #[test]
    fn a_visible_fullscreen_window_is_a_game() {
        assert_eq!(
            fullscreen_game(MONITORS, &clients(2, 11, 42), &[1, 2]).as_deref(),
            Some("steam_app_123")
        );
        // Not fullscreen, or on a hidden workspace.
        assert_eq!(fullscreen_game(MONITORS, &clients(0, 11, 42), &[]), None);
        // Maximized is not fullscreen; both bits together is.
        assert_eq!(fullscreen_game(MONITORS, &clients(1, 11, 42), &[]), None);
        assert!(fullscreen_game(MONITORS, &clients(3, 11, 42), &[]).is_some());
        assert_eq!(fullscreen_game(MONITORS, &clients(2, 5, 42), &[]), None);
        // eyemon's own terminal in fullscreen is not a game.
        assert_eq!(fullscreen_game(MONITORS, &clients(2, 1, 42), &[42]), None);
        // Garbage in, no game.
        assert_eq!(fullscreen_game("nope", "[]", &[]), None);
    }

    #[test]
    fn ancestors_start_with_this_process() {
        let a = ancestors();
        assert_eq!(a[0], std::process::id() as i64);
        assert!(a.len() >= 2, "{a:?}");
    }
}
