use std::collections::HashMap;

use anyhow::Result;
use eyemon_core::model::Level;
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use serde_json::Value;

use crate::history::{LOCAL, Store, UP};

pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS incidents (
        id INTEGER PRIMARY KEY,
        at_ms INTEGER NOT NULL,
        until_ms INTEGER,
        level TEXT NOT NULL,
        headline TEXT NOT NULL,
        detail TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS incidents_at ON incidents (at_ms);
    CREATE TABLE IF NOT EXISTS incident_states (
        incident INTEGER NOT NULL,
        at_ms INTEGER NOT NULL,
        state TEXT NOT NULL,
        PRIMARY KEY (incident, at_ms)
    ) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS sessions (
        id INTEGER PRIMARY KEY,
        app TEXT NOT NULL,
        from_ms INTEGER NOT NULL,
        to_ms INTEGER NOT NULL,
        cpu_temp_max REAL,
        gpu_temp_max REAL,
        vram_max INTEGER,
        power_avg_w REAL,
        throttled_s INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS sessions_from ON sessions (from_ms);
    CREATE TABLE IF NOT EXISTS app_load (
        hour INTEGER NOT NULL,
        app TEXT NOT NULL,
        cpu REAL NOT NULL,
        PRIMARY KEY (hour, app)
    ) WITHOUT ROWID;";

const LISTED: u32 = 100;
const HOUR_S: i64 = 3600;
const DAY_S: i64 = 24 * HOUR_S;
const USUAL_DAYS: i64 = 14;
const USUAL_MINUTES: usize = 12 * 60;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Incident {
    pub id: i64,
    pub at: i64,
    pub until: Option<i64>,
    pub level: String,
    pub headline: String,
    pub detail: String,
}

impl Incident {
    const COLUMNS: &str = "id, at_ms, until_ms, level, headline, detail";

    fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Incident {
            id: r.get(0)?,
            at: r.get(1)?,
            until: r.get(2)?,
            level: r.get(3)?,
            headline: r.get(4)?,
            detail: r.get(5)?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Session {
    #[serde(skip)]
    pub id: Option<i64>,
    pub app: String,
    pub from: i64,
    pub to: i64,
    pub cpu_temp_max: Option<f32>,
    pub gpu_temp_max: Option<f32>,
    pub vram_max: Option<u64>,
    pub power_avg_w: Option<f32>,
    pub throttled_s: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Week {
    pub incidents: i64,
    pub calm_pct: Option<f64>,
    pub busiest_app: Option<String>,
    pub cpu_temp_max: Option<f64>,
    pub ram_max_pct: Option<f64>,
    pub uptime_pct: Option<f64>,
}

impl Store {
    pub fn open_incident(
        &self,
        at: i64,
        level: Level,
        headline: &str,
        detail: &str,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO incidents (at_ms, level, headline, detail) VALUES (?1, ?2, ?3, ?4)",
            params![at, level.label(), headline, detail],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn worsen_incident(
        &self,
        id: i64,
        level: Level,
        headline: &str,
        detail: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE incidents SET level = ?2, headline = ?3, detail = ?4 WHERE id = ?1",
            params![id, level.label(), headline, detail],
        )?;
        Ok(())
    }

    pub fn close_incident(&self, id: i64, until: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE incidents SET until_ms = ?2 WHERE id = ?1",
            [id, until],
        )?;
        Ok(())
    }

    pub fn close_left_open(&self) -> Result<()> {
        self.conn.execute(
            "UPDATE incidents SET until_ms = COALESCE(
                 (SELECT MAX(at_ms) FROM incident_states WHERE incident = id), at_ms)
             WHERE until_ms IS NULL",
            [],
        )?;
        Ok(())
    }

    pub fn add_incident_state(&self, id: i64, at: i64, state: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO incident_states (incident, at_ms, state) VALUES (?1, ?2, ?3)",
            params![id, at, state],
        )?;
        Ok(())
    }

    pub fn incidents(&self) -> Result<Vec<Incident>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {} FROM incidents ORDER BY at_ms DESC LIMIT {LISTED}",
            Incident::COLUMNS
        ))?;
        let rows = stmt.query_map([], Incident::from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn incident(&self, id: i64) -> Result<Option<(Incident, Vec<Value>)>> {
        let found = self
            .conn
            .query_row(
                &format!("SELECT {} FROM incidents WHERE id = ?1", Incident::COLUMNS),
                [id],
                Incident::from_row,
            )
            .optional()?;
        let Some(incident) = found else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT state FROM incident_states WHERE incident = ?1 ORDER BY at_ms",
        )?;
        let states = stmt
            .query_map([id], |r| r.get::<_, String>(0))?
            .filter_map(|text| serde_json::from_str(&text.ok()?).ok())
            .collect();
        Ok(Some((incident, states)))
    }

    pub fn save_session(&self, s: &mut Session) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sessions VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                s.id,
                s.app,
                s.from,
                s.to,
                s.cpu_temp_max,
                s.gpu_temp_max,
                s.vram_max.map(|v| v as i64),
                s.power_avg_w,
                s.throttled_s
            ],
        )?;
        s.id = Some(self.conn.last_insert_rowid());
        Ok(())
    }

    pub fn sessions(&self) -> Result<Vec<Session>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT id, app, from_ms, to_ms, cpu_temp_max, gpu_temp_max, vram_max, power_avg_w,
                 throttled_s
             FROM sessions ORDER BY from_ms DESC LIMIT {LISTED}"
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok(Session {
                id: r.get(0)?,
                app: r.get(1)?,
                from: r.get(2)?,
                to: r.get(3)?,
                cpu_temp_max: r.get(4)?,
                gpu_temp_max: r.get(5)?,
                vram_max: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                power_avg_w: r.get(7)?,
                throttled_s: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_app_load(&mut self, now_s: i64, load: &HashMap<String, f64>) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO app_load (hour, app, cpu) VALUES (?1, ?2, ?3)
                 ON CONFLICT (hour, app) DO UPDATE SET cpu = cpu + excluded.cpu",
            )?;
            for (app, cpu) in load.iter().filter(|(_, cpu)| **cpu >= 1.0) {
                stmt.execute(params![now_s - now_s.rem_euclid(HOUR_S), app, cpu])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn series(
        &self,
        target: &str,
        metric: &str,
        from_s: i64,
        to_s: i64,
        step_s: i64,
    ) -> Result<Vec<(i64, f64, f64)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT minute / ?5 * ?5 AS b, AVG(avg), MAX(max) FROM samples
             WHERE minute >= ?3 AND minute < ?4 AND target = ?1 AND metric = ?2
             GROUP BY b ORDER BY b",
        )?;
        let rows = stmt.query_map(params![target, metric, from_s, to_s, step_s.max(60)], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn usual(&self, metric: &str, now_s: i64) -> Result<Option<[f64; 2]>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT avg FROM samples WHERE minute >= ?1 AND target = ?2 AND metric = ?3
             ORDER BY avg",
        )?;
        let from = now_s - USUAL_DAYS * DAY_S;
        let values: Vec<f64> = stmt
            .query_map(params![from, LOCAL, metric], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let at = |share: f64| values[((values.len() - 1) as f64 * share).round() as usize];
        Ok((values.len() >= USUAL_MINUTES).then(|| [at(0.1), at(0.9)]))
    }

    pub fn uptime(&self) -> Result<HashMap<String, f32>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT target, AVG(avg) * 100 FROM samples WHERE metric = ?1 GROUP BY target",
        )?;
        let rows = stmt.query_map([UP], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn week(&self, now_s: i64) -> Result<Week> {
        let from = now_s - 7 * DAY_S;
        let peak = |metric: &str| -> rusqlite::Result<Option<f64>> {
            self.conn.query_row(
                "SELECT MAX(max) FROM samples
                 WHERE minute >= ?1 AND target = ?2 AND metric = ?3",
                params![from, LOCAL, metric],
                |r| r.get(0),
            )
        };
        let recorded_min: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT minute) FROM samples
             WHERE minute >= ?1 AND target = ?2 AND metric = 'cpu_total'",
            params![from, LOCAL],
            |r| r.get(0),
        )?;
        let (incidents, trouble_ms): (i64, i64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(COALESCE(until_ms, ?2) - MAX(at_ms, ?1)), 0)
             FROM incidents WHERE COALESCE(until_ms, ?2) >= ?1",
            [from * 1000, now_s * 1000],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let busiest_app = self
            .conn
            .query_row(
                "SELECT app FROM app_load WHERE hour >= ?1
                 GROUP BY app ORDER BY SUM(cpu) DESC LIMIT 1",
                [from],
                |r| r.get(0),
            )
            .optional()?;
        let uptime_pct = self.conn.query_row(
            "SELECT AVG(avg) * 100 FROM samples WHERE minute >= ?1 AND metric = ?2",
            params![from, UP],
            |r| r.get(0),
        )?;
        Ok(Week {
            incidents,
            calm_pct: (recorded_min > 0).then(|| {
                (100.0 - trouble_ms as f64 / (recorded_min * 60_000) as f64 * 100.0)
                    .clamp(0.0, 100.0)
            }),
            busiest_app,
            cpu_temp_max: peak("cpu_temp")?,
            ram_max_pct: peak("ram_used_pct")?,
            uptime_pct,
        })
    }

    pub fn prune_records(&self, before_s: i64) -> Result<usize> {
        let before_ms = before_s * 1000;
        let mut n = self
            .conn
            .execute("DELETE FROM incidents WHERE at_ms < ?1", [before_ms])?;
        n += self.conn.execute(
            "DELETE FROM incident_states WHERE incident NOT IN (SELECT id FROM incidents)",
            [],
        )?;
        n += self
            .conn
            .execute("DELETE FROM sessions WHERE from_ms < ?1", [before_ms])?;
        n += self
            .conn
            .execute("DELETE FROM app_load WHERE hour < ?1", [before_s])?;
        Ok(n)
    }

    fn used_bytes(&self) -> Result<(u64, u64)> {
        let get = |name: &str| {
            self.conn
                .pragma_query_value(None, name, |r| r.get::<_, i64>(0))
        };
        let page = get("page_size")?;
        let free = get("freelist_count")? * page;
        Ok(((get("page_count")? * page - free) as u64, free as u64))
    }

    fn oldest(&self) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MIN(t) FROM (
                 SELECT MIN(minute) AS t FROM samples
                 UNION ALL SELECT MIN(at_ms) / 1000 FROM events
                 UNION ALL SELECT MIN(at_ms) / 1000 FROM incidents
                 UNION ALL SELECT MIN(from_ms) / 1000 FROM sessions
                 UNION ALL SELECT MIN(hour) FROM app_load)",
            [],
            |r| r.get(0),
        )?)
    }

    pub fn clean(&mut self, now_s: i64, days: u32, max_bytes: u64) -> Result<()> {
        self.prune(now_s - i64::from(days) * DAY_S)?;
        while self.used_bytes()?.0 > max_bytes
            && let Some(oldest) = self.oldest()?.filter(|t| *t < now_s)
        {
            let part = ((now_s - oldest) / 20).max(60);
            self.prune((oldest + part + 1).min(now_s))?;
        }
        let (used, free) = self.used_bytes()?;
        if free > 1 << 20 && free * 10 > used {
            self.conn.execute_batch("VACUUM")?;
        }
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Point;

    fn point(minute: i64, target: &str, metric: &str, avg: f64) -> Point {
        Point {
            minute,
            target: target.into(),
            metric: metric.into(),
            avg,
            max: avg + 1.0,
        }
    }

    #[test]
    fn incidents_keep_their_states_and_are_closed_after_a_crash() {
        let s = Store::in_memory().unwrap();
        let a = s.open_incident(1000, Level::Alert, "CPU", "x").unwrap();
        s.worsen_incident(a, Level::Critical, "CPU at 99", "y")
            .unwrap();
        s.add_incident_state(a, 900, r#"{"at":900}"#).unwrap();
        s.add_incident_state(a, 5000, r#"{"at":5000}"#).unwrap();
        s.close_left_open().unwrap();
        let b = s.open_incident(9000, Level::Alert, "RAM", "z").unwrap();
        s.close_incident(b, 9500).unwrap();

        let list = s.incidents().unwrap();
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), [b, a]);
        let (one, states) = s.incident(a).unwrap().unwrap();
        assert_eq!((one.until, one.level.as_str()), (Some(5000), "critical"));
        assert_eq!(states[0]["at"], 900);
        assert_eq!(states.len(), 2);
        assert!(s.incident(77).unwrap().is_none());

        s.prune_records(2).unwrap();
        assert!(s.incident(a).unwrap().is_none());
        let left: i64 = s
            .conn
            .query_row("SELECT COUNT(*) FROM incident_states", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_session_is_saved_again_in_place() {
        let s = Store::in_memory().unwrap();
        let mut game = Session {
            id: None,
            app: "Valheim".into(),
            from: 1,
            to: 2,
            cpu_temp_max: Some(80.0),
            gpu_temp_max: None,
            vram_max: Some(1 << 33),
            power_avg_w: None,
            throttled_s: 0,
        };
        s.save_session(&mut game).unwrap();
        game.to = 9;
        s.save_session(&mut game).unwrap();
        assert_eq!(s.sessions().unwrap(), [game]);
    }

    #[test]
    fn a_week_in_numbers() {
        let mut s = Store::in_memory().unwrap();
        let now = 100 * DAY_S;
        let empty = s.week(now).unwrap();
        assert_eq!((empty.incidents, empty.calm_pct), (0, None));
        let mut points: Vec<Point> = (1..=100)
            .map(|i| point(now - i * 60, "", "cpu_total", 5.0))
            .collect();
        points.push(point(now - 60, "", "cpu_temp", 90.0));
        points.push(point(now - 8 * DAY_S, "", "cpu_temp", 99.0));
        points.push(point(now - 60, "vps", "up", 1.0));
        points.push(point(now - 120, "vps", "up", 0.5));
        s.write_points(&points).unwrap();
        let id = s
            .open_incident((now - 600) * 1000, Level::Alert, "a", "")
            .unwrap();
        s.close_incident(id, (now - 300) * 1000).unwrap();
        let load = |a, b| HashMap::from([("Firefox".to_owned(), a), ("Game".to_owned(), b)]);
        s.add_app_load(now - 9000, &load(5.0, 2.0)).unwrap();
        s.add_app_load(now - 60, &load(5.0, 20.0)).unwrap();
        let week = s.week(now).unwrap();
        assert_eq!(week.incidents, 1);
        assert_eq!(week.calm_pct, Some(95.0));
        assert_eq!(week.busiest_app.as_deref(), Some("Game"));
        assert_eq!(week.cpu_temp_max, Some(91.0));
        assert_eq!(week.uptime_pct, Some(75.0));
        assert_eq!(s.uptime().unwrap()["vps"], 75.0);
    }

    #[test]
    fn the_usual_band_needs_half_a_day() {
        let mut s = Store::in_memory().unwrap();
        let minutes = |n: i64| -> Vec<Point> {
            (0..n)
                .map(|i| point(i * 60, "", "cpu_total", (i % 100) as f64))
                .collect()
        };
        s.write_points(&minutes(600)).unwrap();
        assert_eq!(s.usual("cpu_total", 0).unwrap(), None);
        s.write_points(&minutes(1000)).unwrap();
        assert_eq!(s.usual("cpu_total", 0).unwrap(), Some([10.0, 89.0]));
    }

    #[test]
    fn cleaning_gives_the_disk_space_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("h.sqlite");
        let mut s = Store::open(&file).unwrap();
        let now = 40 * DAY_S;
        for day in 0..40 {
            let points: Vec<Point> = (0..1440)
                .map(|m| point(day * DAY_S + m * 60, "", "cpu_total", 1.0))
                .collect();
            s.write_points(&points).unwrap();
            let id = s
                .open_incident(day * DAY_S * 1000, Level::Alert, "x", "")
                .unwrap();
            s.add_incident_state(id, 1, &"y".repeat(100_000)).unwrap();
        }
        let size = || {
            let files = std::fs::read_dir(dir.path()).unwrap();
            files
                .map(|f| f.unwrap().metadata().unwrap().len())
                .sum::<u64>()
        };
        s.clean(now, 30, 100 << 20).unwrap();
        assert!(s.first_minute().unwrap().unwrap() >= 10 * DAY_S);
        assert_eq!(s.incidents().unwrap().len(), 30);
        let by_age = size();
        s.clean(now, 30, 2 << 20).unwrap();
        assert!(size() < 2_200_000 && size() < by_age, "{}", size());
        let left = s.incidents().unwrap();
        assert_eq!(left[0].at, 39 * DAY_S * 1000);
        assert!(left.len() > 5, "{}", left.len());
        s.clean(now, 30, 0).unwrap();
        assert!(s.incidents().unwrap().is_empty());
    }
}
