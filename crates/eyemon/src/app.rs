//! The running monitor: wiring of sources, the state task, the frame loop and input.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use eyemon_core::config::Config;
use eyemon_core::model::{Event as SysEvent, EventKind, Severity};
use eyemon_core::mood::{Mood, MoodTarget, Motion};
use eyemon_core::preset::{Preset, ResolvedMapping};
use eyemon_core::reading::{SourceId, SourceMsg};
use eyemon_core::state::{Snapshot, StateEngine};
use eyemon_core::theme::Theme;
use eyemon_sources::sim::{Scenario, SimSource};
use eyemon_sources::{Factory, Source, gpu, processes, sensors, system, zram};
use futures_util::StreamExt;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::MissedTickBehavior;

use crate::eye::{EyeShader, ProtoEye};
use crate::paths::Paths;
use crate::tui;

/// Fallback cell aspect (height / width) when the terminal does not report pixels.
const DEFAULT_ASPECT: f32 = 2.0;
/// How often the state engine checks source liveness.
const HEALTH_EVERY: Duration = Duration::from_millis(500);

/// Options that come from the command line rather than the config file.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    pub fps: Option<u32>,
    pub calm_motion: bool,
    pub half_blocks: bool,
    /// Replace real sources with a simulated scenario.
    pub simulate: Option<Scenario>,
}

/// How much room the eye gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EyeMode {
    #[default]
    Normal,
    Full,
    Hidden,
}

impl EyeMode {
    fn next(self) -> Self {
        match self {
            EyeMode::Normal => EyeMode::Full,
            EyeMode::Full => EyeMode::Hidden,
            EyeMode::Hidden => EyeMode::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcSort {
    #[default]
    Cpu,
    Mem,
}

/// Panels that the compact layout shows one at a time (cycled with Tab).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Detail {
    #[default]
    Processes,
    Cpu,
    Gpu,
    Memory,
    Network,
    Events,
}

impl Detail {
    const ORDER: [Detail; 6] = [
        Detail::Processes,
        Detail::Cpu,
        Detail::Gpu,
        Detail::Memory,
        Detail::Network,
        Detail::Events,
    ];

    fn step(self, forward: bool) -> Self {
        let i = Self::ORDER.iter().position(|d| *d == self).unwrap_or(0);
        let n = Self::ORDER.len();
        Self::ORDER[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }]
    }
}

/// UI state that is not metrics.
#[derive(Debug, Clone, Default)]
pub struct Ui {
    pub eye_mode: EyeMode,
    pub sort: ProcSort,
    pub filter: String,
    pub editing_filter: bool,
    pub detail: Detail,
}

/// Everything the UI draws from.
pub struct State {
    pub preset: Preset,
    pub mapping: ResolvedMapping,
    pub theme: Theme,
    pub shader: Box<dyn EyeShader>,
    pub mood: Mood,
    pub snap: Arc<Snapshot>,
    pub ui: Ui,
    pub aspect: f32,
    pub half_blocks: bool,
    pub t: f64,
    /// Host name for the header.
    pub host: String,
    /// Wall clock for the header, updated every frame.
    pub clock: String,
}

/// Restores the terminal however the loop ends.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        ratatui::restore();
    }
}

pub fn run(config: Config, paths: &Paths, opts: RunOptions) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    runtime.block_on(run_async(config, paths, opts))
}

async fn run_async(config: Config, paths: &Paths, opts: RunOptions) -> Result<()> {
    let theme = crate::theme::load(paths, &config.theme);
    tracing::info!(theme = %theme.name, truecolor = theme.rgb.is_some(), "theme loaded");
    let (preset, preset_note) = crate::presets::load(&paths.presets_dir, &config.preset);
    let mapping = preset
        .resolved_mapping()
        .context("invalid preset mapping")?;

    let (events_tx, _) = broadcast::channel::<SysEvent>(64);
    // A simulation must not leave fake incidents in the real journal.
    if opts.simulate.is_none() {
        spawn_journal(paths.state_dir.clone(), events_tx.subscribe())?;
    }
    if let Some(note) = preset_note {
        let _ = events_tx.send(SysEvent::note(Severity::Warn, "eyemon", note));
    }
    let snapshots = spawn_state(&config, &preset, opts.simulate, events_tx.clone())?;
    spawn_daily_prune(paths.clone(), config.clone());

    let fps = opts.fps.unwrap_or(30).clamp(1, 120);
    let half_blocks = opts.half_blocks || preset.eye.half_blocks;
    let mut state = State {
        preset,
        mapping,
        theme,
        shader: Box::new(ProtoEye::new()),
        mood: Mood::new(seed()),
        snap: snapshots.borrow().clone(),
        ui: Ui::default(),
        aspect: cell_aspect(),
        half_blocks,
        t: 0.0,
        host: hostname(),
        clock: String::new(),
    };
    let motion = Motion {
        calm: opts.calm_motion,
    };

    let mut terminal = ratatui::try_init().context("cannot initialise the terminal")?;
    let _guard = TerminalGuard;
    let mut events = EventStream::new();
    let mut frames = tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(fps)));
    frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let start = Instant::now();
    let mut last = start;

    loop {
        tokio::select! {
            _ = frames.tick() => {
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f32();
                last = now;
                state.t = now.duration_since(start).as_secs_f64();
                state.snap = snapshots.borrow().clone();
                state.clock = chrono::Local::now().format("%H:%M:%S").to_string();
                let target = MoodTarget::from_snapshot(&state.snap, &state.mapping, now);
                state.mood.step(&target, dt, state.t, motion);
                terminal.draw(|frame| tui::draw(frame, &mut state)).context("cannot draw")?;
            }
            event = events.next() => {
                match event {
                    Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                        if handle_key(&mut state.ui, key) == Flow::Quit {
                            break;
                        }
                    }
                    Some(Ok(Event::Resize(..))) => state.aspect = cell_aspect(),
                    Some(Ok(_)) => {}
                    Some(Err(err)) => return Err(err).context("cannot read terminal input"),
                    None => break,
                }
            }
        }
    }
    tracing::info!("eyemon stopped");
    Ok(())
}

/// Starts every source and the state task; returns the snapshot stream.
/// New events (level changes, anomalies, source health) go to `events`.
fn spawn_state(
    config: &Config,
    preset: &Preset,
    simulate: Option<Scenario>,
    events: broadcast::Sender<SysEvent>,
) -> Result<watch::Receiver<Arc<Snapshot>>> {
    let base = Duration::from_millis(config.sample_interval_ms);
    let (tx, mut rx) = mpsc::channel::<SourceMsg>(256);
    let wake_dgpu = config.gpu.wake_dgpu;

    let mut factories: Vec<(SourceId, Duration, Factory)> = vec![
        (
            SourceId::System,
            base,
            boxed(move || system::SystemSource::new(base)),
        ),
        (
            SourceId::Processes,
            base * 2,
            boxed(move || processes::ProcessSource::new(base * 2)),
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
            if matches!(id, SourceId::System | SourceId::Sensors | SourceId::Gpu) {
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

    let mut engine = StateEngine::new(history_len(config), preset);
    for (id, interval, factory) in factories {
        engine.register(id, interval);
        eyemon_sources::spawn(id, factory, tx.clone())
            .with_context(|| format!("cannot start the {id} source"))?;
    }
    drop(tx);

    let (snap_tx, snap_rx) = watch::channel(Arc::new(engine.snapshot(Instant::now())));
    let mut notes = events.subscribe();
    tokio::spawn(async move {
        let mut health = tokio::time::interval(HEALTH_EVERY);
        health.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            let new_events = tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else { break };
                    let mut new_events = engine.on_msg(msg);
                    // Coalesce a burst of messages into one snapshot.
                    while let Ok(msg) = rx.try_recv() {
                        new_events.extend(engine.on_msg(msg));
                    }
                    new_events
                }
                _ = health.tick() => engine.check_health(Instant::now()),
                // Notes from elsewhere in the app also belong in the events panel.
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

/// Writes every event to the journal on its own thread (file IO blocks).
fn spawn_journal(dir: std::path::PathBuf, mut rx: broadcast::Receiver<SysEvent>) -> Result<()> {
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

#[derive(Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

fn handle_key(ui: &mut Ui, key: KeyEvent) -> Flow {
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Flow::Quit;
    }
    if ui.editing_filter {
        match key.code {
            KeyCode::Esc => {
                ui.filter.clear();
                ui.editing_filter = false;
            }
            KeyCode::Enter => ui.editing_filter = false,
            KeyCode::Backspace => {
                ui.filter.pop();
            }
            KeyCode::Char(c) => ui.filter.push(c),
            _ => {}
        }
        return Flow::Continue;
    }
    match key.code {
        KeyCode::Char('q') => return Flow::Quit,
        KeyCode::Char('e') => ui.eye_mode = ui.eye_mode.next(),
        KeyCode::Char('s') => {
            ui.sort = match ui.sort {
                ProcSort::Cpu => ProcSort::Mem,
                ProcSort::Mem => ProcSort::Cpu,
            }
        }
        KeyCode::Char('/') => ui.editing_filter = true,
        KeyCode::Esc => ui.filter.clear(),
        KeyCode::Tab => ui.detail = ui.detail.step(true),
        KeyCode::BackTab => ui.detail = ui.detail.step(false),
        _ => {}
    }
    Flow::Continue
}

/// Prunes old logs once a day while the monitor runs (startup pruning happens in main).
fn spawn_daily_prune(paths: Paths, config: Config) {
    tokio::spawn(async move {
        let mut daily = tokio::time::interval(Duration::from_secs(24 * 60 * 60));
        daily.tick().await; // The first tick is immediate; startup already pruned.
        loop {
            daily.tick().await;
            crate::prune_logs(&paths, &config);
        }
    });
}

fn history_len(config: &Config) -> usize {
    let per_minute = 60_000 / config.sample_interval_ms.max(1);
    (u64::from(config.history_minutes) * per_minute) as usize
}

/// Cell height divided by cell width, from the terminal's pixel size if it reports one.
fn cell_aspect() -> f32 {
    match crossterm::terminal::window_size() {
        Ok(ws) if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 => {
            let cell_w = f32::from(ws.width) / f32::from(ws.columns);
            let cell_h = f32::from(ws.height) / f32::from(ws.rows);
            (cell_h / cell_w).clamp(1.0, 3.5)
        }
        _ => DEFAULT_ASPECT,
    }
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "local".to_owned())
}

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn filter_editing() {
        let mut ui = Ui::default();
        handle_key(&mut ui, key(KeyCode::Char('/')));
        for c in "fire".chars() {
            handle_key(&mut ui, key(KeyCode::Char(c)));
        }
        // While editing, `q` is text, not quit.
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('q'))), Flow::Continue);
        handle_key(&mut ui, key(KeyCode::Backspace));
        handle_key(&mut ui, key(KeyCode::Enter));
        assert_eq!(ui.filter, "fire");
        assert!(!ui.editing_filter);
        handle_key(&mut ui, key(KeyCode::Esc));
        assert_eq!(ui.filter, "");
    }

    #[test]
    fn keys_outside_editing() {
        let mut ui = Ui::default();
        handle_key(&mut ui, key(KeyCode::Char('s')));
        assert_eq!(ui.sort, ProcSort::Mem);
        handle_key(&mut ui, key(KeyCode::Tab));
        assert_eq!(ui.detail, Detail::Cpu);
        handle_key(&mut ui, key(KeyCode::BackTab));
        handle_key(&mut ui, key(KeyCode::BackTab));
        assert_eq!(ui.detail, Detail::Events);
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('q'))), Flow::Quit);
    }
}
