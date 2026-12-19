use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use eyemon_core::config::Config;
use eyemon_core::model::{Event as SysEvent, EventKind, Severity};
use eyemon_core::preset::Preset;
use eyemon_core::reading::{SourceId, SourceMsg};
use eyemon_core::state::{Snapshot, StateEngine};
use eyemon_core::target::Target;
use eyemon_sources::sim::{self, Scenario, SimSource};
use eyemon_sources::{Factory, Source, gpu, processes, remote, sensors, system, zram};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::MissedTickBehavior;

use crate::paths::Paths;

const HEALTH_EVERY: Duration = Duration::from_millis(500);

pub fn spawn_state(
    config: &Config,
    mut preset: watch::Receiver<Preset>,
    simulate: Option<Scenario>,
    eco: Arc<AtomicBool>,
    events: broadcast::Sender<SysEvent>,
) -> Result<watch::Receiver<Arc<Snapshot>>> {
    let base = Duration::from_millis(config.sample_interval_ms);
    let (tx, mut rx) = mpsc::channel::<SourceMsg>(256);
    let wake_dgpu = config.gpu.wake_dgpu;
    let mut notes = events.subscribe();
    let mut factories: Vec<(SourceId, Duration, Factory)> = vec![
        (
            SourceId::System,
            base,
            boxed(move || system::SystemSource::new(base)),
        ),
        (
            SourceId::Processes,
            base * 2,
            boxed(move || {
                processes::ProcessSource::new(base * 2).map(|s| s.slow_down_when(eco.clone()))
            }),
        ),
        (
            SourceId::Sensors,
            base,
            boxed(move || sensors::SensorSource::new(sensors::HWMON_ROOT, base)),
        ),
        (
            SourceId::Gpu,
            base,
            boxed(move || gpu::GpuSource::new(wake_dgpu, base)),
        ),
        (
            SourceId::Zram,
            base * 2,
            boxed(move || Ok(zram::ZramSource::new(base * 2))),
        ),
    ];
    if let Some(scenario) = simulate {
        for (id, interval, factory) in &mut factories {
            if matches!(
                id,
                SourceId::System | SourceId::Sensors | SourceId::Gpu | SourceId::Processes
            ) {
                let (id, interval) = (*id, *interval);
                *factory = boxed(move || Ok(SimSource::new(id, scenario, interval)));
            }
        }
        let _ = events.send(SysEvent::note(
            Severity::Info,
            "eyemon",
            format!("simulating {scenario:?}"),
        ));
    }

    let mut engine = StateEngine::new(history_len(config), &preset.borrow_and_update());
    for (id, interval, factory) in factories {
        engine.register(id, interval);
        eyemon_sources::spawn(id, factory, tx.clone())
            .with_context(|| format!("cannot start the {id} source"))?;
    }
    {
        let p = preset.borrow().clone();
        if let Some(scenario) = simulate {
            let mut first = None;
            for (name, is_host) in sim::DEMO_TARGETS {
                let target = if is_host {
                    Target::host(name, sim::DEMO_TARGET_INTERVAL, &p)
                } else {
                    Target::check(name, sim::DEMO_TARGET_INTERVAL, sim::DEMO_SLOW_MS, &p)
                };
                first.get_or_insert(engine.add_target(target));
            }
            if let Some(first) = first {
                sim::spawn_demo_targets(scenario, first, tx.clone())
                    .context("cannot start the demo targets")?;
            }
        } else {
            for h in &config.hosts {
                let interval = Duration::from_secs(h.interval_s);
                let i = engine.add_target(Target::host(&h.name, interval, &p));
                remote::spawn_host(i, h.clone(), tx.clone())
                    .with_context(|| format!("cannot start host {}", h.name))?;
            }
            for a in &config.agents {
                let interval = Duration::from_secs(a.interval_s);
                let i = engine.add_target(Target::host(&a.name, interval, &p));
                let ca = match &a.ca {
                    None => Ok(None),
                    Some(path) => {
                        let path = expand_home(path);
                        std::fs::read_to_string(&path)
                            .map(Some)
                            .map_err(|e| format!("cannot read {}: {e}", path.display()))
                    }
                };
                eyemon_sources::agent::spawn_agent(i, a.clone(), ca, tx.clone());
            }
            for c in &config.checks {
                let interval = Duration::from_secs(c.interval_s);
                let i = engine.add_target(Target::check(&c.name, interval, c.slow_ms, &p));
                remote::spawn_check(i, c.clone(), tx.clone())
                    .with_context(|| format!("cannot start check {}", c.name))?;
            }
        }
    }
    drop(tx);

    let (snap_tx, snap_rx) = watch::channel(Arc::new(engine.snapshot(Instant::now())));
    tokio::spawn(async move {
        let mut health = tokio::time::interval(HEALTH_EVERY);
        health.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let new_events = tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    let mut new_events = engine.on_msg(msg);
                    while let Ok(msg) = rx.try_recv() {
                        new_events.extend(engine.on_msg(msg));
                    }
                    new_events
                }
                _ = health.tick() => engine.check_health(Instant::now()),
                Ok(()) = preset.changed() => {
                    engine.set_preset(&preset.borrow_and_update());
                    Vec::new()
                }
                note = notes.recv() => {
                    if let Ok(note) = note
                        && note.kind == EventKind::Note
                    {
                        engine.push_event(note);
                    }
                    Vec::new()
                }
            };
            for event in new_events {
                let _ = events.send(event);
            }
            if snap_tx
                .send(Arc::new(engine.snapshot(Instant::now())))
                .is_err()
            {
                break;
            }
        }
    });
    Ok(snap_rx)
}
pub fn spawn_journal(dir: std::path::PathBuf, mut rx: broadcast::Receiver<SysEvent>) -> Result<()> {
    std::thread::Builder::new()
        .name("eyemon-journal".into())
        .spawn(move || {
            let mut journal = crate::journal::Journal::new(dir);
            loop {
                match rx.blocking_recv() {
                    Ok(event) => {
                        if let Err(err) = journal.write(&event) {
                            tracing::warn!(%err, "cannot write the event journal");
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        let note = SysEvent::note(
                            Severity::Warn,
                            "eyemon",
                            format!("journal skipped {n} events"),
                        );
                        let _ = journal.write(&note);
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        })
        .context("cannot start the journal thread")?;
    Ok(())
}

fn boxed<S, F>(mut make: F) -> Factory
where
    S: Source + 'static,
    F: FnMut() -> Result<S, eyemon_sources::SourceError> + Send + 'static,
{
    Box::new(move || make().map(|s| Box::new(s) as Box<dyn Source>))
}
pub fn spawn_daily_prune(paths: Paths, config: Config) {
    tokio::spawn(async move {
        let mut daily = tokio::time::interval(Duration::from_secs(24 * 60 * 60));
        daily.tick().await;
        loop {
            daily.tick().await;
            let file = paths.state_dir.join(crate::history::FILE);
            let mut store = file
                .exists()
                .then(|| crate::history::Store::open(&file).ok())
                .flatten();
            crate::clean_storage(&paths, &config, store.as_mut());
        }
    });
}

fn history_len(config: &Config) -> usize {
    let per_minute = 60_000 / config.sample_interval_ms.max(1);
    (u64::from(config.history_minutes) * per_minute) as usize
}
fn expand_home(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => std::path::PathBuf::from(home).join(rest),
        _ => std::path::PathBuf::from(path),
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "local".to_owned())
}
