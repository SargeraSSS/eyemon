//! The running monitor: wiring of sources, the state task, the frame loop and input.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use eyemon_core::config::Config;
use eyemon_core::model::{Event as SysEvent, EventKind, MetricId, Severity};
use eyemon_core::preset::{Preset, ResolvedMapping};
use eyemon_core::reading::{SourceId, SourceMsg};
use eyemon_core::signals::Signals;
use eyemon_core::state::{Snapshot, StateEngine};
use eyemon_core::target::Target;
use eyemon_core::theme::Theme;
use eyemon_sources::sim::{self, Scenario, SimSource};
use eyemon_sources::{Factory, Source, gpu, processes, remote, sensors, system, zram};
use futures_util::StreamExt;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::MissedTickBehavior;

use crate::pace::Pace;
use crate::paths::Paths;
use crate::reload::Change;
use crate::skins::{MoodWidget, SkinEnv};
use crate::tui;

/// Fallback cell aspect (height / width) when the terminal does not report pixels.
const DEFAULT_ASPECT: f32 = 2.0;
/// How often the state engine checks source liveness.
const HEALTH_EVERY: Duration = Duration::from_millis(500);

/// Options that come from the command line rather than the config file.
#[derive(Debug, Clone, Default)]
pub struct RunOptions {
    pub fps: Option<u32>,
    pub calm_motion: bool,
    pub half_blocks: bool,
    pub no_notify: bool,
    /// Replace real sources with a simulated scenario.
    pub simulate: Option<Scenario>,
    /// Only the eye, for a window behind the desktop; no notifications or
    /// history (the main instance does those).
    pub wallpaper: bool,
    /// Start in zen mode.
    pub zen: bool,
    /// `--skin`: this skin whatever the preset says.
    pub skin: Option<String>,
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
    Targets,
}

impl Detail {
    const ORDER: [Detail; 7] = [
        Detail::Processes,
        Detail::Cpu,
        Detail::Gpu,
        Detail::Memory,
        Detail::Network,
        Detail::Events,
        Detail::Targets,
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
    pub help: bool,
    /// The history screen (`h`), when open.
    pub history: Option<HistoryView>,
    /// Zen mode (`z`).
    pub zen: bool,
}

/// Window sizes of the history screen, in seconds (`+`/`-`).
pub const HISTORY_SPANS: [i64; 5] = [3600, 6 * 3600, 24 * 3600, 3 * 86_400, 7 * 86_400];

/// What the history screen shows.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryView {
    /// End of the window, unix seconds; `None` follows now.
    pub end: Option<i64>,
    /// Index into [`HISTORY_SPANS`].
    pub span: usize,
    /// Which machine: 0 is this one, then remote targets in name order.
    pub target: usize,
    /// Loaded on the next frame when `None`.
    pub data: Option<Arc<HistoryData>>,
    /// When `data` was loaded (unix seconds), 0 to reload: a window that
    /// follows now is reloaded every minute.
    pub loaded_at: i64,
}

impl HistoryView {
    pub fn span_s(&self) -> i64 {
        HISTORY_SPANS[self.span]
    }

    /// `[from, to)` in unix seconds.
    pub fn window(&self, now: i64) -> (i64, i64) {
        let to = self.end.unwrap_or(now);
        (to - self.span_s(), to)
    }

    /// Seconds per stored bucket: about 240 buckets per window.
    pub fn step(&self) -> i64 {
        ((self.span_s() / 240 + 59) / 60).max(1) * 60
    }

    /// Reads the window from the database when it is not loaded or stale.
    /// Returns whether anything changed.
    pub fn refresh(&mut self, file: Option<&std::path::Path>, now: i64) -> bool {
        let stale = self.loaded_at == 0 || (self.end.is_none() && now - self.loaded_at >= 60);
        if self.data.is_some() && !stale {
            return false;
        }
        let (from, to) = self.window(now);
        let data = match file {
            None => HistoryData {
                error: Some("history is off (history.enabled = false, or a simulation)".into()),
                ..HistoryData::default()
            },
            Some(f) if !f.exists() => HistoryData {
                error: Some("nothing recorded yet".into()),
                ..HistoryData::default()
            },
            Some(f) => crate::history::Store::open(f)
                .and_then(|s| Ok((s.points_every(from, to, self.step())?, s.events(from, to)?)))
                .map_or_else(
                    |e| HistoryData {
                        error: Some(format!("{e:#}")),
                        ..HistoryData::default()
                    },
                    |(points, events)| {
                        let mut targets: Vec<String> =
                            points.iter().map(|p| p.target.clone()).collect();
                        targets.push(crate::history::LOCAL.to_owned());
                        targets.sort();
                        targets.dedup();
                        HistoryData {
                            points,
                            events,
                            targets,
                            error: None,
                        }
                    },
                ),
        };
        // Keep the chosen machine even when this window has nothing from it.
        let chosen = self
            .data
            .as_ref()
            .and_then(|d| d.targets.get(self.target).cloned());
        let mut data = data;
        if let Some(name) = chosen
            && data.error.is_none()
        {
            if !data.targets.contains(&name) {
                data.targets.push(name.clone());
                data.targets.sort();
            }
            self.target = data.targets.iter().position(|t| *t == name).unwrap_or(0);
        }
        self.target %= data.targets.len().max(1);
        self.data = Some(Arc::new(data));
        self.loaded_at = now;
        true
    }
}

/// The rows of one window.
#[derive(Debug, Default, PartialEq)]
pub struct HistoryData {
    pub points: Vec<crate::history::Point>,
    pub events: Vec<crate::history::StoredEvent>,
    /// Machines with data in the window; `""` is this one.
    pub targets: Vec<String>,
    pub error: Option<String>,
}

/// Everything the UI draws from.
pub struct State {
    pub preset: Preset,
    pub mapping: ResolvedMapping,
    /// Presets reachable with keys 1–9.
    pub presets: Vec<Preset>,
    pub notify: Arc<AtomicBool>,
    /// The eye runs at the reduced frame rate.
    pub eco: bool,
    /// Another window is fullscreen, e.g. a game (Hyprland).
    pub game: bool,
    /// Only the eye: no header, footer or panels.
    pub wallpaper: bool,
    /// Follows the mouse cursor (Hyprland, `eye.follow_cursor`).
    pub cursor: Option<crate::cursor::Tracker>,
    /// Where the last frame drew the eye; `None` when it was not drawn.
    pub eye_spot: Option<crate::cursor::EyeSpot>,
    /// Bumped on every change that is not in the snapshot (keys, reloads,
    /// resizes): with the eye hidden, frames are drawn only when something changed.
    pub generation: u64,
    /// Where files live, for the help screen.
    pub files: Vec<(&'static str, String)>,
    /// The history database, if history is on.
    pub history_file: Option<std::path::PathBuf>,
    pub zen: crate::zen::Scene,
    /// Listening while zen is open (`zen.audio`).
    pub zen_audio: bool,
    pub audio: Option<eyemon_sources::audio::Capture>,
    pub theme: Theme,
    /// The mood widget: the active skin.
    pub widget: Box<dyn MoodWidget>,
    /// What new skins are made with (`w`, a preset with another skin).
    pub skin_env: SkinEnv,
    /// `--skin`: presets do not change the skin.
    pub skin_forced: bool,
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
    let (theme, theme_note) = crate::theme::load(paths, &config.theme);
    tracing::info!(theme = %theme.name, truecolor = theme.rgb.is_some(), "theme loaded");
    let (preset, preset_note) = crate::presets::load(&paths.presets_dir, &config.preset);
    let mapping = preset
        .resolved_mapping()
        .context("invalid preset mapping")?;
    // A demo must not show the real machine.
    let host = if opts.simulate.is_some() {
        "demo".to_owned()
    } else {
        hostname()
    };

    let (events_tx, _) = broadcast::channel::<SysEvent>(64);
    // A simulation must not leave fake incidents in the real journal, and a
    // wallpaper would write every event a second time next to the main eyemon.
    if opts.simulate.is_none() && !opts.wallpaper {
        spawn_journal(paths.state_dir.clone(), events_tx.subscribe())?;
    }
    let notify_on = Arc::new(AtomicBool::new(
        config.notifications && !opts.no_notify && !opts.wallpaper,
    ));
    let (notify_tx, notify_rx) = watch::channel(preset.notify.clone());
    crate::notifier::spawn(
        events_tx.subscribe(),
        notify_rx,
        notify_on.clone(),
        host.clone(),
    )
    .context("cannot start the notifier")?;

    let (preset_tx, preset_rx) = watch::channel(preset.clone());
    let eco_flag = Arc::new(AtomicBool::new(false));
    let game_flag = Arc::new(AtomicBool::new(false));
    crate::hypr::spawn(game_flag.clone());
    // Subscribed before the sources start, so no early event is missed.
    let history_events = events_tx.subscribe();
    let snapshots = spawn_state(
        &config,
        preset_rx,
        opts.simulate,
        eco_flag.clone(),
        events_tx.clone(),
    )?;
    spawn_daily_prune(paths.clone(), config.clone());
    // A simulation must not end up in the history either.
    let (recorder, history_error) =
        if config.history.enabled && opts.simulate.is_none() && !opts.wallpaper {
            match crate::history::spawn(
                &paths.state_dir.join(crate::history::FILE),
                config.history.days,
                snapshots.clone(),
                history_events,
            ) {
                Ok(r) => (Some(r), None),
                Err(e) => (None, Some(e)),
            }
        } else {
            (None, None)
        };
    let (reload_tx, mut reloads) = mpsc::channel(4);
    crate::reload::spawn(paths.clone(), config.theme.clone(), reload_tx);
    let note = |severity, text: String| {
        let _ = events_tx.send(SysEvent::note(severity, "eyemon", text));
    };
    if let Some(e) = history_error {
        note(Severity::Warn, format!("history is off: {e:#}"));
    }
    let skin_env = SkinEnv {
        seed: seed(),
        calm_motion: opts.calm_motion,
        shader: preset.eye.shader.clone(),
        // A demo has its own made-up state, and a wallpaper leaves the
        // state to the main instance.
        state_dir: (opts.simulate.is_none() && !opts.wallpaper).then(|| paths.state_dir.clone()),
        demo: opts.simulate.is_some(),
    };
    let skin_name = opts
        .skin
        .clone()
        .unwrap_or_else(|| preset.widget.skin.clone());
    let (widget, skin_notes) = crate::skins::skin(&skin_name, &skin_env);
    for text in [preset_note, theme_note]
        .into_iter()
        .flatten()
        .chain(skin_notes)
        .chain(preset.notes())
    {
        note(Severity::Warn, text);
    }
    let (presets, errors) = crate::presets::all(&paths.presets_dir);
    for e in errors {
        note(Severity::Warn, format!("invalid preset {e}"));
    }

    let frames_cfg = preset.frames();
    let mut pace = Pace::new(
        opts.fps.unwrap_or(frames_cfg.fps_max).clamp(1, 120),
        frames_cfg.fps_eco,
        frames_cfg.eco_cpu_pct,
    );
    let half_blocks = opts.half_blocks || frames_cfg.half_blocks;
    let mut state = State {
        preset,
        mapping,
        presets: presets.into_iter().map(|(p, _)| p).collect(),
        notify: notify_on,
        eco: false,
        game: false,
        generation: 0,
        files: vec![
            ("config", home_relative(&paths.config_file)),
            ("presets", home_relative(&paths.presets_dir)),
            ("logs", home_relative(&paths.state_dir)),
        ],
        history_file: (config.history.enabled && opts.simulate.is_none() && !opts.wallpaper)
            .then(|| paths.state_dir.join(crate::history::FILE)),
        zen: crate::zen::Scene::default(),
        zen_audio: config.zen.audio,
        audio: None,
        theme,
        widget,
        skin_env,
        skin_forced: opts.skin.is_some(),
        snap: snapshots.borrow().clone(),
        ui: Ui {
            eye_mode: if opts.wallpaper {
                EyeMode::Full
            } else {
                EyeMode::default()
            },
            zen: opts.zen,
            ..Ui::default()
        },
        wallpaper: opts.wallpaper,
        cursor: if config.eye.follow_cursor {
            crate::cursor::Tracker::spawn()
        } else {
            None
        },
        eye_spot: None,
        aspect: cell_aspect(),
        half_blocks,
        t: 0.0,
        host,
        clock: String::new(),
    };
    let mut terminal = ratatui::try_init().context("cannot initialise the terminal")?;
    let _guard = TerminalGuard;
    let mut input = EventStream::new();
    let mut frames = frame_interval(pace.fps());
    let start = Instant::now();
    let mut last = start;
    let mut drawn: Option<(u64, String, u64)> = None;

    loop {
        tokio::select! {
            _ = frames.tick() => {
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f32();
                last = now;
                state.t = now.duration_since(start).as_secs_f64();
                state.snap = snapshots.borrow().clone();
                state.clock = chrono::Local::now().format("%H:%M:%S").to_string();
                let cpu = state.snap.value(MetricId::CpuTotal).unwrap_or(0.0);
                let busy = pace.update(cpu, now);
                let game = pace.set_game(game_flag.load(Ordering::Relaxed));
                state.game = pace.game();
                if opts.fps.is_none() && (busy || game) {
                    frames = frame_interval(pace.fps());
                    state.eco = pace.eco();
                    eco_flag.store(state.eco, Ordering::Relaxed);
                    state.generation += 1;
                    tracing::info!(fps = pace.fps(), "frame rate changed");
                }
                if let Some(view) = &mut state.ui.history
                    && view.refresh(state.history_file.as_deref(), crate::history::unix_now())
                {
                    state.generation += 1;
                }
                let mut signals = Signals::from_snapshot(&state.snap, &state.mapping, now);
                // The cursor is read only while the widget is on screen and
                // nothing is fullscreen; the eye never lets it win over an alert.
                let follows = state.widget.follows_cursor();
                let look = state.cursor.as_ref().and_then(|c| {
                    let shown = state.ui.eye_mode != EyeMode::Hidden
                        || state.ui.zen
                        || state.wallpaper;
                    c.active.store(follows && shown && !state.game, Ordering::Relaxed);
                    c.look(state.eye_spot.as_ref()?, now)
                });
                if state.ui.zen {
                    // Listen only while zen is open.
                    if state.zen_audio && state.audio.is_none() {
                        // A simulation plays its own beat instead of listening.
                        state.audio = Some(if opts.simulate.is_some() {
                            eyemon_sources::audio::Capture::demo()
                        } else {
                            eyemon_sources::audio::Capture::start()
                        });
                    }
                    let frame = state.audio.as_ref().map(|a| a.frames.borrow().clone());
                    state.zen.update(frame.as_ref(), state.t, dt);
                    if !state.zen_audio {
                        state.zen.silent_reason = Some("zen.audio = false".into());
                    }
                    signals.music = Some(state.zen.music());
                } else {
                    state.audio = None;
                }
                if follows {
                    state.widget.look(look);
                }
                state.widget.update(&signals, dt);
                // With the eye hidden, nothing moves between snapshots and clock ticks.
                let key = (state.snap.seq, state.clock.clone(), state.generation);
                if state.ui.eye_mode != EyeMode::Hidden
                    || state.ui.zen
                    || drawn.as_ref() != Some(&key)
                {
                    terminal.draw(|frame| tui::draw(frame, &mut state)).context("cannot draw")?;
                    drawn = Some(key);
                }
            }
            change = reloads.recv() => match change {
                Some(Change::Theme) => {
                    let (theme, problem) = crate::theme::load(paths, &config.theme);
                    state.theme = theme;
                    match problem {
                        Some(text) => note(Severity::Warn, text),
                        None => note(Severity::Info, format!("theme → {}", state.theme.name)),
                    }
                    state.generation += 1;
                }
                Some(Change::Presets) => {
                    let (presets, errors) = crate::presets::all(&paths.presets_dir);
                    for e in errors {
                        note(Severity::Warn, format!("invalid preset {e}"));
                    }
                    state.presets = presets.into_iter().map(|(p, _)| p).collect();
                    // The active preset may have been edited.
                    let current = state.presets.iter().find(|p| p.name == state.preset.name).cloned();
                    if let Some(p) = current.filter(|p| *p != state.preset) {
                        for text in apply_preset(&mut state, p, &preset_tx, &notify_tx, &mut pace, opts.fps.is_none()) {
                            note(Severity::Warn, text);
                        }
                        frames = frame_interval(pace.fps());
                        note(Severity::Info, format!("preset {} reloaded", state.preset.name));
                    }
                }
                None => {}
            },
            event = input.next() => {
                match event {
                    Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                        state.generation += 1;
                        match handle_key(&mut state.ui, key) {
                            Flow::Quit => break,
                            Flow::Continue => {}
                            Flow::Preset(n) => {
                                let next = state.presets.iter().find(|p| p.key == Some(n)).cloned();
                                match next {
                                    Some(p) if p.name == state.preset.name => {}
                                    Some(p) => {
                                        for text in apply_preset(&mut state, p, &preset_tx, &notify_tx, &mut pace, opts.fps.is_none()) {
                                            note(Severity::Warn, text);
                                        }
                                        frames = frame_interval(pace.fps());
                                        note(Severity::Info, format!("preset → {}", state.preset.name));
                                    }
                                    None => note(Severity::Info, format!("no preset on key {n}")),
                                }
                            }
                            Flow::NextSkin => {
                                let name = crate::skins::next(state.widget.name());
                                for text in set_skin(&mut state, name) {
                                    note(Severity::Warn, text);
                                }
                                note(Severity::Info, format!("skin → {name}"));
                            }
                            Flow::ToggleNotify => {
                                let on = !state.notify.fetch_xor(true, Ordering::Relaxed);
                                state.generation += 1;
                                note(Severity::Info, format!("notifications {}", if on { "on" } else { "off" }));
                            }
                        }
                    }
                    Some(Ok(Event::Resize(..))) => {
                        state.aspect = cell_aspect();
                        state.generation += 1;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => return Err(err).context("cannot read terminal input"),
                    None => break,
                }
            }
        }
    }
    state.widget.save();
    if let Some(r) = recorder {
        r.finish();
    }
    tracing::info!("eyemon stopped");
    Ok(())
}

fn frame_interval(fps: u32) -> tokio::time::Interval {
    let mut frames = tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(fps.max(1))));
    frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
    frames
}

/// Makes `preset` active everywhere: detection, notifications, the widget
/// and pacing. Returns notes about it, e.g. an unknown skin.
fn apply_preset(
    state: &mut State,
    preset: Preset,
    detection: &watch::Sender<Preset>,
    notify: &watch::Sender<eyemon_core::preset::Notify>,
    pace: &mut Pace,
    adaptive: bool,
) -> Vec<String> {
    let Ok(mapping) = preset.resolved_mapping() else {
        return Vec::new();
    };
    let mut notes = preset.notes();
    // A skin chosen with `w` lasts until the next preset; `--skin` for good.
    let new_shader = preset.eye.shader != state.skin_env.shader;
    state.skin_env.shader = preset.eye.shader.clone();
    let current = state.widget.name();
    if !state.skin_forced && (preset.widget.skin != current || (new_shader && current == "eye")) {
        notes.extend(set_skin(state, &preset.widget.skin));
    }
    state.mapping = mapping;
    let _ = detection.send(preset.clone());
    let _ = notify.send(preset.notify.clone());
    if adaptive {
        let f = preset.frames();
        *pace = Pace::new(f.fps_max, f.fps_eco, f.eco_cpu_pct);
        state.eco = false;
    }
    state.preset = preset;
    state.generation += 1;
    notes
}

/// Replaces the widget with a fresh skin `name`; returns its notes.
fn set_skin(state: &mut State, name: &str) -> Vec<String> {
    // The old skin keeps what it has to keep before it goes.
    state.widget.save();
    let (widget, notes) = crate::skins::skin(name, &state.skin_env);
    state.widget = widget;
    state.eye_spot = None;
    state.generation += 1;
    notes
}

/// Starts every source and the state task; returns the snapshot stream.
/// New events (level changes, anomalies, source health) go to `events`.
fn spawn_state(
    config: &Config,
    mut preset: watch::Receiver<Preset>,
    simulate: Option<Scenario>,
    eco: Arc<AtomicBool>,
    events: broadcast::Sender<SysEvent>,
) -> Result<watch::Receiver<Arc<Snapshot>>> {
    let base = Duration::from_millis(config.sample_interval_ms);
    let (tx, mut rx) = mpsc::channel::<SourceMsg>(256);
    let wake_dgpu = config.gpu.wake_dgpu;

    // Subscribe first, so notes sent from here on reach the events panel.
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
            // A demo never connects anywhere: its targets are made up too.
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
                    // Coalesce a burst of messages into one snapshot.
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
    /// Switch to the preset on this key (1–9).
    Preset(u8),
    ToggleNotify,
    /// The next skin (`w`).
    NextSkin,
}

fn handle_key(ui: &mut Ui, key: KeyEvent) -> Flow {
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Flow::Quit;
    }
    if ui.help {
        // Any key closes the help; `q` still quits.
        ui.help = false;
        return if key.code == KeyCode::Char('q') {
            Flow::Quit
        } else {
            Flow::Continue
        };
    }
    if ui.zen {
        match key.code {
            KeyCode::Char('q') => return Flow::Quit,
            KeyCode::Char('z') | KeyCode::Esc => ui.zen = false,
            KeyCode::Char('n') => return Flow::ToggleNotify,
            KeyCode::Char('w') => return Flow::NextSkin,
            KeyCode::Char('?') | KeyCode::F(1) => ui.help = true,
            _ => {}
        }
        return Flow::Continue;
    }
    if let Some(view) = &mut ui.history {
        let now = crate::history::unix_now();
        let step = view.span_s() / 2;
        match key.code {
            KeyCode::Char('q') => return Flow::Quit,
            KeyCode::Esc | KeyCode::Char('h') => {
                ui.history = None;
                return Flow::Continue;
            }
            KeyCode::Left => view.end = Some(view.end.unwrap_or(now) - step),
            KeyCode::Right => {
                let end = view.end.unwrap_or(now) + step;
                // Back within a minute of now is live again: `now` moved on
                // since the earlier key press.
                view.end = (end + 60 < now).then_some(end);
            }
            KeyCode::End => view.end = None,
            KeyCode::Char('+') | KeyCode::Char('=') => view.span = view.span.saturating_sub(1),
            KeyCode::Char('-') => view.span = (view.span + 1).min(HISTORY_SPANS.len() - 1),
            KeyCode::Tab => view.target += 1,
            KeyCode::BackTab => {
                let n = view.data.as_ref().map_or(1, |d| d.targets.len().max(1));
                view.target = (view.target + n - 1) % n;
            }
            _ => return Flow::Continue,
        }
        // Reloaded on the next frame; the old data still names the chosen machine.
        view.loaded_at = 0;
        return Flow::Continue;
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
        KeyCode::Char('w') => return Flow::NextSkin,
        KeyCode::Char('s') => {
            ui.sort = match ui.sort {
                ProcSort::Cpu => ProcSort::Mem,
                ProcSort::Mem => ProcSort::Cpu,
            }
        }
        KeyCode::Char('/') => ui.editing_filter = true,
        KeyCode::Char('n') => return Flow::ToggleNotify,
        KeyCode::Char('?') | KeyCode::F(1) => ui.help = true,
        KeyCode::Char('z') => ui.zen = true,
        KeyCode::Char('h') => {
            ui.history = Some(HistoryView {
                end: None,
                span: 2,
                target: 0,
                data: None,
                loaded_at: 0,
            })
        }
        KeyCode::Char(c @ '1'..='9') => return Flow::Preset(c as u8 - b'0'),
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

/// `/home/me/x` → `~/x`, for display.
fn home_relative(path: &std::path::Path) -> String {
    match std::env::var_os("HOME").map(std::path::PathBuf::from) {
        Some(home) => match path.strip_prefix(&home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        },
        None => path.display().to_string(),
    }
}

/// `~/x` → `$HOME/x`.
fn expand_home(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => std::path::PathBuf::from(home).join(rest),
        _ => std::path::PathBuf::from(path),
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
    fn zen_keys() {
        let mut ui = Ui::default();
        handle_key(&mut ui, key(KeyCode::Char('z')));
        assert!(ui.zen);
        // Dashboard keys do nothing in zen; n and q still work.
        handle_key(&mut ui, key(KeyCode::Char('e')));
        handle_key(&mut ui, key(KeyCode::Char('h')));
        assert_eq!(ui.eye_mode, EyeMode::default());
        assert!(ui.history.is_none());
        assert_eq!(
            handle_key(&mut ui, key(KeyCode::Char('n'))),
            Flow::ToggleNotify
        );
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('w'))), Flow::NextSkin);
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('q'))), Flow::Quit);
        handle_key(&mut ui, key(KeyCode::Esc));
        assert!(!ui.zen);
    }

    #[test]
    fn history_right_returns_to_live_after_a_pause() {
        let mut ui = Ui::default();
        handle_key(&mut ui, key(KeyCode::Char('h')));
        let now = crate::history::unix_now();
        let v = ui.history.as_mut().unwrap();
        // As if ← had been pressed 5 s ago.
        v.end = Some(now - 5 - v.span_s() / 2);
        handle_key(&mut ui, key(KeyCode::Right));
        assert_eq!(ui.history.as_ref().unwrap().end, None);
    }

    #[test]
    fn history_keys() {
        let mut ui = Ui::default();
        handle_key(&mut ui, key(KeyCode::Char('h')));
        let v = ui.history.as_ref().unwrap();
        assert_eq!((v.end, v.span_s()), (None, 24 * 3600));
        // Back half a window, then forward again returns to "now".
        handle_key(&mut ui, key(KeyCode::Left));
        assert!(ui.history.as_ref().unwrap().end.is_some());
        handle_key(&mut ui, key(KeyCode::Right));
        assert_eq!(ui.history.as_ref().unwrap().end, None);
        handle_key(&mut ui, key(KeyCode::Char('-')));
        assert_eq!(ui.history.as_ref().unwrap().span_s(), 3 * 86_400);
        for _ in 0..9 {
            handle_key(&mut ui, key(KeyCode::Char('+')));
        }
        assert_eq!(ui.history.as_ref().unwrap().span_s(), 3600);
        // `e` does nothing here; `q` still quits; esc closes.
        handle_key(&mut ui, key(KeyCode::Char('e')));
        assert_eq!(ui.eye_mode, EyeMode::default());
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('q'))), Flow::Quit);
        handle_key(&mut ui, key(KeyCode::Esc));
        assert!(ui.history.is_none());
    }

    #[test]
    fn history_buckets() {
        let mut v = HistoryView {
            end: None,
            span: 0,
            target: 0,
            data: None,
            loaded_at: 0,
        };
        assert_eq!(v.step(), 60);
        v.span = 2;
        assert_eq!(v.step(), 360);
        v.span = 4;
        assert_eq!(v.step(), 2520);
        // Without a database it explains why, instead of failing.
        assert!(v.refresh(None, 1000));
        assert!(v.data.as_ref().unwrap().error.is_some());
        assert!(!v.refresh(None, 1010));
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
        assert_eq!(ui.detail, Detail::Targets);
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('w'))), Flow::NextSkin);
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('q'))), Flow::Quit);
    }

    #[test]
    fn help_opens_and_any_key_closes_it() {
        let mut ui = Ui::default();
        handle_key(&mut ui, key(KeyCode::Char('?')));
        assert!(ui.help);
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('s'))), Flow::Continue);
        assert!(!ui.help);
        assert_eq!(ui.sort, ProcSort::Cpu, "the closing key does nothing else");
        handle_key(&mut ui, key(KeyCode::Char('?')));
        assert_eq!(handle_key(&mut ui, key(KeyCode::Char('q'))), Flow::Quit);
    }
}
