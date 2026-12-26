//! Long-term history in SQLite (M8): one point per metric per minute (mean
//! and max) for this machine and every remote target, and every event.
//! Enough to answer "what happened yesterday at 3 a.m.".

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use eyemon_core::model::{Event, Level};
use eyemon_core::state::Snapshot;
use eyemon_core::target::{TargetKind, host_metrics};
use rusqlite::{Connection, params};
use tokio::sync::{broadcast, watch};

pub const FILE: &str = "history.sqlite";
/// `target` of this machine's rows.
pub const LOCAL: &str = "";
/// Extra metrics of remote targets (besides the usual metric keys).
pub const UP: &str = "up";
pub const LATENCY_MS: &str = "latency_ms";

/// One stored minute of one metric.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// Unix seconds at the start of the minute.
    pub minute: i64,
    pub target: String,
    pub metric: String,
    pub avg: f64,
    pub max: f64,
}

/// One stored event.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredEvent {
    pub at_ms: i64,
    pub severity: String,
    pub target: String,
    pub subject: String,
    pub text: String,
}

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn =
            Connection::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_size_limit = 1048576;
             -- Time first: every read is a time range, and no second index
             -- is needed (about 1 MB a day for this machine).
             CREATE TABLE IF NOT EXISTS samples (
                 minute INTEGER NOT NULL,
                 target TEXT NOT NULL,
                 metric TEXT NOT NULL,
                 avg REAL NOT NULL,
                 max REAL NOT NULL,
                 PRIMARY KEY (minute, target, metric)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS events (
                 at_ms INTEGER NOT NULL,
                 severity TEXT NOT NULL,
                 target TEXT NOT NULL,
                 subject TEXT NOT NULL,
                 text TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS events_at ON events (at_ms);",
        )
        .and_then(|()| conn.execute_batch(crate::records::SCHEMA))
        .context("cannot set up the history database")?;
        Ok(Store { conn })
    }

    pub fn write_points(&mut self, points: &[Point]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                // A minute written twice (a restart within it, a clock step,
                // two instances) is merged, so its peak is never lost.
                "INSERT INTO samples (minute, target, metric, avg, max)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (minute, target, metric) DO UPDATE SET
                     avg = (avg + excluded.avg) / 2,
                     max = MAX(max, excluded.max)",
            )?;
            for p in points {
                stmt.execute(params![p.minute, p.target, p.metric, p.avg, p.max])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn write_events(&mut self, events: &[Event]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO events (at_ms, severity, target, subject, text)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for e in events {
                stmt.execute(params![
                    unix_ms(e.at),
                    e.severity.label(),
                    e.target.as_deref().unwrap_or(LOCAL),
                    e.subject,
                    e.text
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Deletes everything older than `before` (unix seconds); returns the rows removed.
    pub fn prune(&mut self, before: i64) -> Result<usize> {
        let n = self
            .conn
            .execute("DELETE FROM samples WHERE minute < ?1", [before])?
            + self
                .conn
                .execute("DELETE FROM events WHERE at_ms < ?1", [before * 1000])?;
        Ok(n + self.prune_records(before)?)
    }

    /// Points in `[from, to)` (unix seconds), ordered by target, metric, time.
    pub fn points(&self, from: i64, to: i64) -> Result<Vec<Point>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT minute, target, metric, avg, max FROM samples
             WHERE minute >= ?1 AND minute < ?2
             ORDER BY target, metric, minute",
        )?;
        let rows = stmt.query_map([from, to], |r| {
            Ok(Point {
                minute: r.get(0)?,
                target: r.get(1)?,
                metric: r.get(2)?,
                avg: r.get(3)?,
                max: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Like [`Store::points`], merged into `step`-second buckets (mean of the
    /// means, max of the maxes), so a week stays a few thousand rows.
    pub fn points_every(&self, from: i64, to: i64, step: i64) -> Result<Vec<Point>> {
        let step = step.max(60);
        let mut stmt = self.conn.prepare_cached(
            "SELECT (minute / ?3) * ?3 AS b, target, metric, AVG(avg), MAX(max) FROM samples
             WHERE minute >= ?1 AND minute < ?2
             GROUP BY target, metric, b
             ORDER BY target, metric, b",
        )?;
        let rows = stmt.query_map([from, to, step], |r| {
            Ok(Point {
                minute: r.get(0)?,
                target: r.get(1)?,
                metric: r.get(2)?,
                avg: r.get(3)?,
                max: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Events in `[from, to)` (unix seconds), oldest first.
    pub fn events(&self, from: i64, to: i64) -> Result<Vec<StoredEvent>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT at_ms, severity, target, subject, text FROM events
             WHERE at_ms >= ?1 AND at_ms < ?2 ORDER BY at_ms",
        )?;
        let rows = stmt.query_map([from * 1000, to * 1000], |r| {
            Ok(StoredEvent {
                at_ms: r.get(0)?,
                severity: r.get(1)?,
                target: r.get(2)?,
                subject: r.get(3)?,
                text: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The oldest minute stored, if any.
    pub fn first_minute(&self) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row("SELECT MIN(minute) FROM samples", [], |r| r.get(0))?)
    }
}

/// The worst (max) value per column when `[from, to)` is split into `n`
/// columns; `None` where nothing was recorded. A point covers `step` seconds
/// and every column it overlaps.
pub fn columns(points: &[&Point], from: i64, to: i64, step: i64, n: usize) -> Vec<Option<f32>> {
    let mut cols = vec![None; n];
    if n == 0 || to <= from {
        return cols;
    }
    let span = to - from;
    let col = |t: i64| ((t - from) * n as i64 / span).clamp(0, n as i64 - 1) as usize;
    for p in points {
        if p.minute + step <= from || p.minute >= to {
            continue;
        }
        let (a, b) = (col(p.minute), col(p.minute + step - 1));
        for c in &mut cols[a..=b.max(a)] {
            let v = p.max as f32;
            *c = Some(c.map_or(v, |old: f32| old.max(v)));
        }
    }
    cols
}

/// Sparkline of [`columns`], blank where there is no data.
pub fn chart(cols: &[Option<f32>], max: f32) -> String {
    let filled: Vec<f32> = cols.iter().map(|c| c.unwrap_or(0.0)).collect();
    crate::tui::widgets::sparkline(&filled, cols.len(), max)
        .chars()
        .zip(cols)
        .map(|(ch, c)| if c.is_some() { ch } else { ' ' })
        .collect()
}

fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn unix_now() -> i64 {
    unix_ms(SystemTime::now()) / 1000
}

/// Every value a snapshot carries: `(target, metric, value)`.
pub fn values(snap: &Snapshot) -> Vec<(String, String, f64)> {
    let mut out: Vec<(String, String, f64)> = snap
        .values
        .iter()
        .map(|(m, v)| (LOCAL.to_owned(), m.key().to_owned(), f64::from(*v)))
        .collect();
    for t in snap.targets.iter() {
        if t.waiting {
            continue;
        }
        let name = t.name.to_string();
        let up = t.level != Level::Down;
        out.push((name.clone(), UP.to_owned(), if up { 1.0 } else { 0.0 }));
        if !up {
            continue; // the last numbers are stale
        }
        match t.kind {
            TargetKind::Host => {
                if let Some(h) = &t.host {
                    for (m, v) in host_metrics(h) {
                        out.push((name.clone(), m.key().to_owned(), f64::from(v)));
                    }
                }
            }
            TargetKind::Check { .. } => {
                if let Some(ms) = t.check.as_ref().and_then(|c| c.latency_ms) {
                    out.push((name.clone(), LATENCY_MS.to_owned(), f64::from(ms)));
                }
            }
        }
    }
    out
}

/// Sums of the current minute.
#[derive(Debug, Default)]
pub struct Minute {
    start: i64,
    acc: HashMap<(String, String), (f64, u32, f64)>,
}

impl Minute {
    /// Adds values seen at `now` (unix seconds). When a new minute starts,
    /// returns the points of the finished one.
    pub fn add(&mut self, now: i64, values: Vec<(String, String, f64)>) -> Vec<Point> {
        let minute = now - now.rem_euclid(60);
        let done = if minute != self.start {
            let done = self.finish();
            self.start = minute;
            done
        } else {
            Vec::new()
        };
        for (target, metric, v) in values {
            if !v.is_finite() {
                continue;
            }
            let e = self.acc.entry((target, metric)).or_insert((0.0, 0, v));
            e.0 += v;
            e.1 += 1;
            e.2 = e.2.max(v);
        }
        done
    }

    /// The points of the minute so far.
    pub fn finish(&mut self) -> Vec<Point> {
        let start = self.start;
        self.acc
            .drain()
            .map(|((target, metric), (sum, n, max))| Point {
                minute: start,
                target,
                metric,
                avg: sum / f64::from(n.max(1)),
                max,
            })
            .collect()
    }
}

/// The running history writer; [`Recorder::finish`] keeps the last, partial minute.
pub struct Recorder {
    stop: std::sync::mpsc::Sender<()>,
    handle: std::thread::JoinHandle<()>,
}

impl Recorder {
    /// Writes what is pending and waits for the writer (briefly).
    pub fn finish(self) {
        let _ = self.stop.send(());
        let _ = self.handle.join();
    }
}

/// Records snapshots and events until [`Recorder::finish`] or the app exits.
pub fn spawn(
    path: &Path,
    days: u32,
    snaps: watch::Receiver<Arc<Snapshot>>,
    mut events: broadcast::Receiver<Event>,
) -> Result<Recorder> {
    let mut store = Store::open(path)?;
    let keep = i64::from(days) * 86_400;
    let removed = store.prune(unix_now() - keep)?;
    tracing::info!(path = %path.display(), removed, "history opened");
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let handle = std::thread::Builder::new()
        .name("eyemon-history".into())
        .spawn(move || {
            let mut minute = Minute::default();
            let mut last_prune = unix_now();
            loop {
                let last = !matches!(
                    stopped.recv_timeout(Duration::from_secs(1)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) || snaps.has_changed().is_err();
                let now = unix_now();
                let snap = snaps.borrow().clone();
                let mut done = minute.add(now, values(&snap));
                if last {
                    done.extend(minute.finish());
                }
                if !done.is_empty()
                    && let Err(e) = store.write_points(&done)
                {
                    tracing::warn!(error = %e, "cannot write history");
                }
                let mut new_events = Vec::new();
                loop {
                    match events.try_recv() {
                        Ok(e) => new_events.push(e),
                        Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
                if !new_events.is_empty()
                    && let Err(e) = store.write_events(&new_events)
                {
                    tracing::warn!(error = %e, "cannot write events to history");
                }
                if last {
                    break;
                }
                if now - last_prune >= 3600 {
                    last_prune = now;
                    if let Err(e) = store.prune(now - keep) {
                        tracing::warn!(error = %e, "cannot prune history");
                    }
                }
            }
        })
        .context("cannot start the history writer")?;
    Ok(Recorder { stop, handle })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::model::Severity;

    fn v(target: &str, metric: &str, x: f64) -> (String, String, f64) {
        (target.into(), metric.into(), x)
    }

    #[test]
    fn minutes_average_and_max() {
        let mut m = Minute::default();
        assert!(m.add(120, vec![v("", "cpu_total", 10.0)]).is_empty());
        m.add(121, vec![v("", "cpu_total", 30.0), v("vps", "up", 1.0)]);
        m.add(179, vec![v("", "cpu_total", 20.0)]);
        let mut done = m.add(180, vec![v("", "cpu_total", 99.0)]);
        done.sort_by(|a, b| a.target.cmp(&b.target));
        assert_eq!(done.len(), 2);
        assert_eq!(done[0].minute, 120);
        assert_eq!(done[0].avg, 20.0);
        assert_eq!(done[0].max, 30.0);
        assert_eq!(done[1].target, "vps");
        let rest = m.finish();
        assert_eq!(rest[0].minute, 180);
        assert_eq!(rest[0].avg, 99.0);
    }

    #[test]
    fn store_round_trip_and_prune() {
        let mut s = Store::in_memory().unwrap();
        let p = |minute, metric: &str, avg| Point {
            minute,
            target: String::new(),
            metric: metric.into(),
            avg,
            max: avg,
        };
        s.write_points(&[p(60, "cpu_total", 5.0), p(120, "cpu_total", 7.0)])
            .unwrap();
        // The same minute again is merged: mean of both, the larger max.
        s.write_points(&[p(120, "cpu_total", 9.0)]).unwrap();
        let mut e = Event::note(Severity::Warn, "cpu_temp", "hot");
        e.at = UNIX_EPOCH + Duration::from_secs(130);
        e.target = Some("vps".into());
        s.write_events(&[e]).unwrap();

        let points = s.points(0, 1000).unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!((points[1].avg, points[1].max), (8.0, 9.0));
        // A later, calmer write of the same minute keeps the peak.
        s.write_points(&[p(120, "cpu_total", 2.0)]).unwrap();
        assert_eq!(s.points(0, 1000).unwrap()[1].max, 9.0);
        let events = s.events(100, 200).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].target, "vps");
        assert_eq!(events[0].severity, "WARN");
        assert_eq!(s.first_minute().unwrap(), Some(60));

        let merged = s.points_every(0, 1000, 120).unwrap();
        assert_eq!(
            merged.len(),
            2,
            "60 and 120 fall in different 2-minute buckets"
        );
        let merged = s.points_every(0, 1000, 600).unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].avg, 5.0);
        assert_eq!(merged[0].max, 9.0);
        let cols = columns(&merged.iter().collect::<Vec<_>>(), 0, 1200, 600, 4);
        assert_eq!(cols, vec![Some(9.0), Some(9.0), None, None]);

        assert_eq!(s.prune(100).unwrap(), 1);
        assert_eq!(s.points(0, 1000).unwrap().len(), 1);
        assert_eq!(s.prune(200).unwrap(), 2);
    }
}
