use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use eyemon_core::apps::Kind;
use eyemon_core::model::{Event, Level};
use eyemon_core::reading::GpuReading;
use eyemon_core::state::Snapshot;
use tokio::sync::broadcast;

use super::ring::Ring;
use super::wire::State;
use crate::history::{Minute, Store, values};
use crate::records::Session;

const BEFORE_MS: [i64; 3] = [60_000, 30_000, 10_000];
const CALM_FOR_MS: i64 = 60_000;
const SHORTEST_SESSION_MS: i64 = 120_000;
const SESSION_GAP_MS: i64 = 30_000;
const FLUSH_MS: i64 = 60_000;

pub struct Keeper {
    minute: Minute,
    events: broadcast::Receiver<Event>,
    incident: Option<Open>,
    games: HashMap<Arc<str>, Game>,
    load: HashMap<String, f64>,
    flushed: i64,
}

struct Open {
    id: i64,
    worst: Level,
    calm_since: Option<i64>,
}

struct Game {
    session: Session,
    power_sum: f64,
    power_n: u32,
}

impl Keeper {
    pub fn new(events: broadcast::Receiver<Event>) -> Self {
        Keeper {
            minute: Minute::default(),
            events,
            incident: None,
            games: HashMap::new(),
            load: HashMap::new(),
            flushed: 0,
        }
    }

    pub fn record(
        &mut self,
        snap: &Snapshot,
        state: &State,
        ring: &Ring,
        store: &mut Store,
    ) -> Result<()> {
        let points = self.minute.add(state.at / 1000, values(snap));
        if !points.is_empty() {
            store.write_points(&points)?;
        }
        self.write_events(store)?;
        self.watch_level(state, ring, store)?;
        self.watch_games(snap, state);
        for app in state.apps.iter().filter(|a| a.kind != Kind::System) {
            *self.load.entry(app.name.to_string()).or_default() += f64::from(app.cpu_pct);
        }
        if state.at - self.flushed >= FLUSH_MS {
            self.flushed = state.at;
            self.flush(state.at, store)?;
        }
        Ok(())
    }

    pub fn finish(&mut self, at: i64, store: &mut Store) -> Result<()> {
        store.write_points(&self.minute.finish())?;
        self.write_events(store)?;
        if let Some(open) = self.incident.take() {
            store.close_incident(open.id, open.calm_since.unwrap_or(at))?;
        }
        self.flush(at, store)
    }

    fn write_events(&mut self, store: &mut Store) -> Result<()> {
        let mut new = Vec::new();
        loop {
            match self.events.try_recv() {
                Ok(event) => new.push(event),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
        if !new.is_empty() {
            store.write_events(&new)?;
        }
        Ok(())
    }

    fn watch_level(&mut self, state: &State, ring: &Ring, store: &Store) -> Result<()> {
        let trouble = state.level >= Level::Alert;
        let save = |id: i64, s: &State| -> Result<()> {
            let past = State {
                live: false,
                ..s.clone()
            };
            store.add_incident_state(id, s.at, &serde_json::to_string(&past)?)
        };
        let words = &state.insight;
        let Some(open) = &mut self.incident else {
            if trouble {
                let id =
                    store.open_incident(state.at, state.level, &words.headline, &words.detail)?;
                self.incident = Some(Open {
                    id,
                    worst: state.level,
                    calm_since: None,
                });
                for before in BEFORE_MS {
                    if let Some(s) = ring.at(state.at - before) {
                        save(id, &s)?;
                    }
                }
                save(id, state)?;
            }
            return Ok(());
        };
        if trouble {
            open.calm_since = None;
            if state.level > open.worst {
                open.worst = state.level;
                store.worsen_incident(open.id, state.level, &words.headline, &words.detail)?;
                save(open.id, state)?;
            }
            return Ok(());
        }
        let since = *open.calm_since.get_or_insert(state.at);
        if since == state.at {
            save(open.id, state)?;
        }
        if state.at - since >= CALM_FOR_MS {
            save(open.id, state)?;
            store.close_incident(open.id, since)?;
            self.incident = None;
        }
        Ok(())
    }

    fn watch_games(&mut self, snap: &Snapshot, state: &State) {
        let gpu = match &snap.gpu {
            Some(GpuReading::Active(gpu)) => Some(gpu),
            _ => None,
        };
        for app in state.apps.iter().filter(|a| a.kind == Kind::Game) {
            let game = self.games.entry(app.id.clone()).or_insert_with(|| Game {
                session: Session {
                    id: None,
                    app: app.name.to_string(),
                    from: state.at,
                    to: state.at,
                    cpu_temp_max: None,
                    gpu_temp_max: None,
                    vram_max: None,
                    power_avg_w: None,
                    throttled_s: 0,
                },
                power_sum: 0.0,
                power_n: 0,
            });
            let s = &mut game.session;
            s.to = state.at;
            s.cpu_temp_max = higher(s.cpu_temp_max, state.cpu.temp);
            if let Some(gpu) = gpu {
                s.gpu_temp_max = higher(s.gpu_temp_max, Some(gpu.temp_c));
                s.vram_max = s.vram_max.max(Some(gpu.vram_used));
                s.throttled_s += u32::from(gpu.throttled);
                game.power_sum += f64::from(gpu.power_w);
                game.power_n += 1;
                s.power_avg_w =
                    Some((game.power_sum / f64::from(game.power_n) * 10.0).round() as f32 / 10.0);
            }
        }
    }

    fn flush(&mut self, at: i64, store: &mut Store) -> Result<()> {
        store.add_app_load(at / 1000, &self.load)?;
        self.load.clear();
        for game in self.games.values_mut() {
            if game.session.to - game.session.from >= SHORTEST_SESSION_MS {
                store.save_session(&mut game.session)?;
            }
        }
        self.games.retain(|_, g| at - g.session.to < SESSION_GAP_MS);
        Ok(())
    }
}

fn higher(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::wire::{Around, build};
    use eyemon_core::apps::App;
    use eyemon_core::model::MetricId;
    use eyemon_core::preset::Preset;
    use eyemon_core::reading::GpuStats;

    struct Run {
        keeper: Keeper,
        store: Store,
        ring: Ring,
        template: State,
        at: i64,
    }

    impl Run {
        fn new() -> Self {
            let template = build(
                &Snapshot::default(),
                &Around {
                    mapping: &Preset::default_preset().resolved_mapping().unwrap(),
                    apps: &Arc::from([]),
                    battery: None,
                    services: Arc::from([]),
                    fresh_trouble: None,
                    agents: &[],
                    uptime: &|_| None,
                    cert_days: &|_| None,
                    muted: false,
                    step: std::time::Duration::from_secs(1),
                },
                None,
            );
            Run {
                keeper: Keeper::new(broadcast::channel(1).1),
                store: Store::in_memory().unwrap(),
                ring: Ring::default(),
                template,
                at: 1_000_000_000,
            }
        }

        fn seconds(&mut self, n: i64, level: Level, snap: &Snapshot, apps: &Arc<[App]>) {
            for _ in 0..n {
                let state = State {
                    at: self.at,
                    level,
                    apps: apps.clone(),
                    ..self.template.clone()
                };
                self.keeper
                    .record(snap, &state, &self.ring, &mut self.store)
                    .unwrap();
                self.ring.push(&state, &snap.values);
                self.at += 1000;
            }
        }
    }

    #[test]
    fn an_incident_lasts_until_it_stays_calm() {
        let mut run = Run::new();
        let (snap, none) = (Snapshot::default(), Arc::from([]));
        let start = run.at;
        run.seconds(100, Level::Calm, &snap, &none);
        run.seconds(20, Level::Alert, &snap, &none);
        run.seconds(30, Level::Calm, &snap, &none);
        run.seconds(20, Level::Critical, &snap, &none);
        run.seconds(59, Level::Calm, &snap, &none);
        assert_eq!(run.store.incidents().unwrap()[0].until, None);
        run.seconds(10, Level::Calm, &snap, &none);
        let list = run.store.incidents().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].at, start + 100_000);
        assert_eq!(list[0].until, Some(start + 170_000));
        assert_eq!(list[0].level, "critical");
        let (_, states) = run.store.incident(list[0].id).unwrap().unwrap();
        let seconds: Vec<i64> = states
            .iter()
            .map(|s| (s["at"].as_i64().unwrap() - start) / 1000)
            .collect();
        assert_eq!(seconds, [40, 70, 90, 100, 120, 150, 170, 230]);
        assert!(states.iter().all(|s| s["live"] == false));
    }

    #[test]
    fn seconds_and_minutes_are_both_bytes_per_second() {
        let mut run = Run::new();
        let mut snap = Snapshot::default();
        snap.values.insert(MetricId::NetRx, 5e6);
        let start = run.at;
        run.seconds(120, Level::Calm, &snap, &Arc::from([]));
        let key = MetricId::NetRx.key();
        let minutes = run.store.series("", key, 0, run.at / 1000, 60).unwrap();
        assert!(!minutes.is_empty() && minutes.iter().all(|m| (m.1, m.2) == (5e6, 5e6)));
        let seconds = run.ring.metric(MetricId::NetRx, start, run.at);
        assert!(seconds.len() == 120 && seconds.iter().all(|s| s.1 == 5e6));
    }

    #[test]
    fn a_game_becomes_a_session_and_a_short_one_does_not() {
        let mut run = Run::new();
        let game = |id: &str| App {
            id: id.into(),
            name: id.into(),
            icon: "".into(),
            kind: Kind::Game,
            cpu_pct: 50.0,
            mem_bytes: 0,
            procs: 1,
            closable: true,
            paused: false,
            members: Arc::from([]),
        };
        let gpu = |temp_c, throttled| Snapshot {
            gpu: Some(GpuReading::Active(GpuStats {
                temp_c,
                throttled,
                power_w: temp_c,
                vram_used: 5,
                ..GpuStats::default()
            })),
            ..Snapshot::default()
        };
        let start = run.at;
        let (long, none) = (Arc::from([game("long")]), Arc::from([]));
        run.seconds(100, Level::Calm, &gpu(60.0, false), &long);
        run.seconds(100, Level::Calm, &gpu(80.0, true), &long);
        run.seconds(100, Level::Calm, &gpu(50.0, false), &none);
        run.seconds(
            60,
            Level::Calm,
            &gpu(50.0, false),
            &Arc::from([game("short")]),
        );
        run.seconds(200, Level::Calm, &gpu(50.0, false), &none);
        let sessions = run.store.sessions().unwrap();
        assert_eq!(sessions.len(), 1, "{sessions:?}");
        let s = &sessions[0];
        assert_eq!(
            (s.app.as_str(), s.from, s.to),
            ("long", start, start + 199_000)
        );
        assert_eq!((s.gpu_temp_max, s.power_avg_w), (Some(80.0), Some(70.0)));
        assert_eq!(
            (s.throttled_s, s.vram_max, s.cpu_temp_max),
            (100, Some(5), None)
        );
        let week = run.store.week(run.at / 1000).unwrap();
        assert_eq!(week.busiest_app.as_deref(), Some("long"));
    }
}
