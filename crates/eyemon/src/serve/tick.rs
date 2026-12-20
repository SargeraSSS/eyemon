use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use eyemon_core::apps::{App, Kind, Ranking, SYSTEM, Window};
use eyemon_core::config::Config;
use eyemon_core::model::Level;
use eyemon_core::preset::ResolvedMapping;
use eyemon_core::reading::ProcInfo;
use eyemon_core::state::Snapshot;
use eyemon_sources::apps::Scanner;
use tokio::sync::watch;

use super::Hub;
use super::keep::Keeper;
use super::slow::{self, Slow};
use super::wire::{Around, Battery, Service, State, build, round};
use crate::hypr;
use crate::paths::Paths;

const EVERY: Duration = Duration::from_secs(1);
const UPTIME_EVERY: Duration = Duration::from_secs(1800);
const CLEAN_EVERY: Duration = Duration::from_secs(24 * 3600);

pub struct Setup {
    pub config: Config,
    pub paths: Paths,
    pub mapping: ResolvedMapping,
    pub keeper: Keeper,
    pub slow: Arc<Mutex<Slow>>,
}

pub fn spawn(
    hub: Arc<Hub>,
    setup: Setup,
    snapshots: watch::Receiver<Arc<Snapshot>>,
) -> Result<JoinHandle<()>> {
    let mut ticker = Ticker {
        hub,
        step: Duration::from_millis(setup.config.sample_interval_ms),
        agents: setup.config.agents.iter().map(|a| a.name.clone()).collect(),
        scanner: Scanner::default(),
        ranking: Ranking::default(),
        procs: Arc::from([]),
        apps: Arc::from([]),
        last: None,
        uptime: Uptime::default(),
        setup,
        cleaned: None,
    };
    std::thread::Builder::new()
        .name("eyemon-tick".into())
        .spawn(move || {
            let mut next = Instant::now();
            while snapshots.has_changed().is_ok() && !ticker.hub.stop.load(Ordering::Relaxed) {
                let snap = snapshots.borrow().clone();
                if snap.system.is_none() {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                ticker.tick(&snap);
                next = (next + EVERY).max(Instant::now());
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
            }
            ticker.finish();
        })
        .context("cannot start the ticker")
}

struct Ticker {
    hub: Arc<Hub>,
    step: Duration,
    agents: Vec<String>,
    scanner: Scanner,
    ranking: Ranking,
    procs: Arc<[ProcInfo]>,
    apps: Arc<[App]>,
    last: Option<Arc<State>>,
    uptime: Uptime,
    setup: Setup,
    cleaned: Option<Instant>,
}

#[derive(Default)]
struct Uptime {
    stored: HashMap<String, f32>,
    read: Option<Instant>,
    seen: HashMap<Arc<str>, (u32, u32)>,
}

impl Uptime {
    fn update(&mut self, snap: &Snapshot, hub: &Hub) {
        for t in snap.targets.iter().filter(|t| !t.waiting) {
            let (up, all) = self.seen.entry(t.name.clone()).or_default();
            *up += u32::from(t.level != Level::Down);
            *all += 1;
        }
        if !snap.targets.is_empty() && self.read.is_none_or(|at| at.elapsed() >= UPTIME_EVERY) {
            self.read = Some(Instant::now());
            match hub.store().uptime() {
                Ok(stored) => self.stored = stored,
                Err(err) => tracing::warn!(%err, "cannot read the uptime"),
            }
        }
    }

    fn of(&self, target: &str) -> Option<f32> {
        self.stored.get(target).copied().or_else(|| {
            let (up, all) = self.seen.get(target)?;
            Some(*up as f32 / *all as f32 * 100.0)
        })
    }
}

impl Ticker {
    fn tick(&mut self, snap: &Snapshot) {
        self.hub.quiet.store(
            self.hub.clients.load(Ordering::Relaxed) == 0,
            Ordering::Relaxed,
        );
        if !Arc::ptr_eq(&self.procs, &snap.procs) {
            self.procs = snap.procs.clone();
            self.scan(snap);
        }
        self.uptime.update(snap, &self.hub);
        let slow = slow::lock(&self.setup.slow);
        let around = Around {
            mapping: &self.setup.mapping,
            apps: &self.apps,
            battery: slow.battery.as_ref().map(Battery::from),
            services: slow.troubles.iter().map(Service::from).collect(),
            fresh_trouble: slow.fresh(Instant::now()),
            agents: &self.agents,
            uptime: &|name| self.uptime.of(name),
            cert_days: &|name| slow.certs.get(name).copied(),
            muted: self.hub.is_muted(),
            step: self.step,
        };
        let state = Arc::new(build(snap, &around, self.last.as_deref()));
        drop(slow);
        self.last = Some(state.clone());
        self.keep(snap, &state);
        self.hub.ring().push(&state, &snap.values);
        self.hub.live.send_replace(Some(state));
    }

    fn keep(&mut self, snap: &Snapshot, state: &State) {
        let mut store = self.hub.store();
        if self.cleaned.is_none_or(|at| at.elapsed() >= CLEAN_EVERY) {
            self.cleaned = Some(Instant::now());
            if !self.hub.demo {
                crate::clean_storage(&self.setup.paths, &self.setup.config, Some(&mut store));
            }
        }
        let ring = self.hub.ring();
        if let Err(err) = self.setup.keeper.record(snap, state, &ring, &mut store) {
            tracing::warn!(%err, "cannot write the history");
        }
    }

    fn finish(&mut self) {
        if let Some(last) = &self.last
            && let Err(err) = self.setup.keeper.finish(last.at, &mut self.hub.store())
        {
            tracing::warn!(%err, "cannot write the history");
        }
    }

    fn scan(&mut self, snap: &Snapshot) {
        let cores = snap.system.as_ref().map_or(1, |s| s.cores.len());
        let mut apps = if self.hub.demo {
            demo_apps(&self.procs, cores)
        } else {
            self.scanner.scan(&self.procs, &windows(), cores)
        };
        self.ranking.sort(&mut apps);
        for app in &mut apps {
            app.cpu_pct = round(app.cpu_pct.min(100.0), 1);
        }
        self.apps = apps.into();
    }
}

fn windows() -> Vec<Window> {
    hypr::socket_dir()
        .and_then(|dir| hypr::query(&dir, "j/clients").ok())
        .and_then(|text| hypr::windows(&text))
        .unwrap_or_default()
}

fn demo_apps(procs: &[ProcInfo], cores: usize) -> Vec<App> {
    const KNOWN: [(&str, &str, &str, Kind); 6] = [
        ("firefox", "Firefox", "firefox", Kind::Browser),
        ("foot", "Terminal", "foot", Kind::Terminal),
        ("nvim", "Neovim", "nvim", Kind::Editor),
        ("node", "Node.js", "nodejs", Kind::Dev),
        (
            "cc1plus",
            "C++ build",
            "applications-development",
            Kind::Dev,
        ),
        ("rsync", "Photo backup", "folder-sync", Kind::App),
    ];
    let mut system = App {
        id: SYSTEM.into(),
        name: "System".into(),
        icon: "".into(),
        kind: Kind::System,
        cpu_pct: 0.0,
        mem_bytes: 0,
        procs: 0,
        closable: false,
        paused: false,
        members: Arc::from([]),
    };
    let mut apps = Vec::new();
    for p in procs {
        let cpu_pct = p.cpu_pct / cores.max(1) as f32;
        match KNOWN.iter().find(|(id, ..)| *id == p.name) {
            Some((id, name, icon, kind)) => apps.push(App {
                id: (*id).into(),
                name: (*name).into(),
                icon: (*icon).into(),
                kind: *kind,
                cpu_pct,
                mem_bytes: p.mem_bytes,
                procs: 1,
                ..system.clone()
            }),
            None => {
                system.cpu_pct += cpu_pct;
                system.mem_bytes += p.mem_bytes;
                system.procs += 1;
            }
        }
    }
    apps.push(system);
    apps
}
