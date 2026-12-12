//! The calm eye follows the mouse cursor (Hyprland). The cursor position comes
//! from the IPC; eyemon finds its own window by its ancestors' pids and works
//! out where in that window the eye is drawn.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::hypr::{Client, Monitor, ancestors, query, socket_dir};

/// How often the cursor is read.
const POLL: Duration = Duration::from_millis(50);
/// How often eyemon looks for its window again (it may move).
const WINDOW_EVERY: Duration = Duration::from_secs(1);
/// The eye keeps watching this long after the cursor stops.
pub const LINGER: Duration = Duration::from_secs(3);
/// Smaller moves are jitter.
const MIN_MOVE: f64 = 2.0;
/// The widest gaze, in eye units (the alert gaze goes to about 0.3).
const MAX_X: f32 = 0.32;
const MAX_Y: f32 = 0.14;
/// How much the pupil narrows while the cursor is over the eye.
pub const NOTICED_PUPIL: f32 = 0.75;

/// eyemon's window, in layout pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Width of the monitor it is on: a third of it turns the eye all the way.
    pub monitor_w: f64,
}

/// Where the eye is drawn, in terminal cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeSpot {
    pub cx: f32,
    pub cy: f32,
    /// Eye radius in columns.
    pub radius: f32,
    /// Terminal size in cells.
    pub cols: u16,
    pub rows: u16,
}

/// What the eye should do about the cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub x: f32,
    pub y: f32,
    /// The cursor is right over the eye.
    pub over: bool,
}

#[derive(Debug, Default)]
struct Seen {
    pos: Option<(f64, f64)>,
    moved: Option<Instant>,
    window: Option<Window>,
}

/// Where the eye looks for a cursor at `(dx, dy)` pixels from its center.
pub fn look_at(dx: f64, dy: f64, window: &Window, spot: &EyeSpot) -> Look {
    let reach = (window.monitor_w / 3.0).max(1.0);
    let rx = f64::from(spot.radius) / f64::from(spot.cols.max(1)) * window.w;
    // The eye is about half as tall as it is wide.
    let ry = rx * 0.5;
    let over = rx > 0.0 && (dx / rx).powi(2) + (dy / ry).powi(2) < 1.0;
    Look {
        x: MAX_X * (dx / reach).clamp(-1.0, 1.0) as f32,
        y: MAX_Y * (dy / reach).clamp(-1.0, 1.0) as f32,
        over,
    }
}

/// Follows the cursor in a thread while `active`.
pub struct Tracker {
    seen: Arc<Mutex<Seen>>,
    pub active: Arc<AtomicBool>,
}

impl Tracker {
    /// `None` outside Hyprland.
    pub fn spawn() -> Option<Tracker> {
        let dir = socket_dir()?;
        let seen = Arc::new(Mutex::new(Seen::default()));
        let active = Arc::new(AtomicBool::new(false));
        let (s, a) = (seen.clone(), active.clone());
        std::thread::Builder::new()
            .name("eyemon-cursor".into())
            .spawn(move || run(&dir, &s, &a))
            .ok()?;
        Some(Tracker { seen, active })
    }

    /// The gaze for an eye drawn at `spot`, if the cursor moved lately.
    pub fn look(&self, spot: &EyeSpot, now: Instant) -> Option<Look> {
        let seen = self.seen.lock().ok()?;
        let (window, (x, y)) = (seen.window?, seen.pos?);
        if now.saturating_duration_since(seen.moved?) > LINGER {
            return None;
        }
        let ex = window.x + f64::from(spot.cx) / f64::from(spot.cols.max(1)) * window.w;
        let ey = window.y + f64::from(spot.cy) / f64::from(spot.rows.max(1)) * window.h;
        Some(look_at(x - ex, y - ey, &window, spot))
    }
}

#[derive(Deserialize)]
struct Pos {
    x: f64,
    y: f64,
}

/// eyemon's window if a monitor shows it.
fn find_window(monitors: &str, clients: &str, ours: &[i64]) -> Option<Window> {
    let monitors: Vec<Monitor> = serde_json::from_str(monitors).ok()?;
    let clients: Vec<Client> = serde_json::from_str(clients).ok()?;
    let c = clients.iter().find(|c| ours.contains(&c.pid))?;
    let m = monitors
        .iter()
        .find(|m| m.visible().any(|w| w == c.workspace.id))?;
    Some(Window {
        x: c.at[0],
        y: c.at[1],
        w: c.size[0],
        h: c.size[1],
        monitor_w: m.width / m.scale.max(0.1),
    })
}

fn run(dir: &std::path::Path, seen: &Mutex<Seen>, active: &AtomicBool) {
    let ours = ancestors();
    let mut window_at: Option<Instant> = None;
    loop {
        if !active.load(Ordering::Relaxed) {
            window_at = None;
            std::thread::sleep(POLL * 4);
            continue;
        }
        let now = Instant::now();
        if window_at.is_none_or(|t| now - t >= WINDOW_EVERY) {
            window_at = Some(now);
            let window = query(dir, "j/monitors")
                .and_then(|m| Ok((m, query(dir, "j/clients")?)))
                .ok()
                .and_then(|(m, c)| find_window(&m, &c, &ours));
            if let Ok(mut s) = seen.lock() {
                if (s.window.is_some(), window.is_some()) == (false, true) {
                    tracing::info!(?window, "following the cursor");
                }
                s.window = window;
            }
        }
        let has_window = seen.lock().is_ok_and(|s| s.window.is_some());
        if has_window
            && let Some(pos) = query(dir, "j/cursorpos")
                .ok()
                .and_then(|t| serde_json::from_str::<Pos>(&t).ok())
            && let Ok(mut s) = seen.lock()
        {
            let moved = s
                .pos
                .is_none_or(|(x, y)| (pos.x - x).hypot(pos.y - y) >= MIN_MOVE);
            if moved {
                // The first reading is where the cursor is, not a move.
                if s.pos.is_some() {
                    s.moved = Some(now);
                }
                s.pos = Some((pos.x, pos.y));
            }
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: Window = Window {
        x: 1920.0,
        y: 0.0,
        w: 960.0,
        h: 1080.0,
        monitor_w: 1920.0,
    };
    const SPOT: EyeSpot = EyeSpot {
        cx: 60.0,
        cy: 20.0,
        radius: 30.0,
        cols: 120,
        rows: 40,
    };

    #[test]
    fn the_eye_turns_towards_the_cursor_and_saturates() {
        let l = look_at(100.0, 0.0, &WIN, &SPOT);
        assert!(l.x > 0.0 && l.x < MAX_X && l.y == 0.0, "{l:?}");
        // A third of the monitor or more: all the way.
        assert_eq!(look_at(-640.0, 0.0, &WIN, &SPOT).x, -MAX_X);
        assert_eq!(look_at(-3000.0, 0.0, &WIN, &SPOT).x, -MAX_X);
        assert_eq!(look_at(0.0, 5000.0, &WIN, &SPOT).y, MAX_Y);
        assert!(look_at(0.0, -200.0, &WIN, &SPOT).y < 0.0);
    }

    #[test]
    fn the_eye_notices_a_cursor_over_it() {
        // Radius: 30 of 120 columns of a 960 px window = 240 px wide, 120 tall.
        assert!(look_at(0.0, 0.0, &WIN, &SPOT).over);
        assert!(look_at(200.0, 0.0, &WIN, &SPOT).over);
        assert!(!look_at(250.0, 0.0, &WIN, &SPOT).over);
        assert!(!look_at(0.0, 130.0, &WIN, &SPOT).over);
    }

    #[test]
    fn finds_its_window_only_when_visible() {
        let monitors = r#"[{"id":0,"width":1920,"height":1080,"scale":1.0,"activeWorkspace":{"id":11}},
                          {"id":1,"width":2880,"height":1800,"scale":1.5,"activeWorkspace":{"id":1}}]"#;
        let clients = |ws: i64| {
            format!(
                r#"[{{"pid":10,"workspace":{{"id":11}},"at":[0,0],"size":[10,10]}},
                    {{"pid":42,"workspace":{{"id":{ws}}},"at":[1920,38],"size":[941,1030]}}]"#
            )
        };
        let w = find_window(monitors, &clients(1), &[42, 7]).unwrap();
        assert_eq!((w.x, w.y, w.w, w.h), (1920.0, 38.0, 941.0, 1030.0));
        assert_eq!(w.monitor_w, 1920.0, "logical width of the scaled monitor");
        assert_eq!(
            find_window(monitors, &clients(3), &[42]),
            None,
            "hidden workspace"
        );
        assert_eq!(
            find_window(monitors, &clients(1), &[99]),
            None,
            "not our window"
        );
    }
}
