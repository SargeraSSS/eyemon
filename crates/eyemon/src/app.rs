//! The running monitor: terminal setup, the frame loop and input.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use eyemon_core::config::Config;
use eyemon_core::model::Level;
use eyemon_core::mood::{Mood, MoodTarget, Motion};
use eyemon_core::theme::Theme;
use eyemon_sources::basic::{Basic, BasicSampler};
use futures_util::StreamExt;
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

use crate::eye::{EyeShader, ProtoEye};
use crate::paths::Paths;
use crate::tui;

/// Fallback cell aspect (height / width) when the terminal does not report pixels.
const DEFAULT_ASPECT: f32 = 2.0;

/// Options that come from the command line rather than the config file.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunOptions {
    pub fps: Option<u32>,
    pub calm_motion: bool,
    pub half_blocks: bool,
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

/// Everything the UI draws from.
pub struct State {
    pub config: Config,
    pub theme: Theme,
    pub shader: Box<dyn EyeShader>,
    pub mood: Mood,
    pub basic: Basic,
    pub cpu_hist: VecDeque<f32>,
    pub ram_hist: VecDeque<f32>,
    pub level: Level,
    pub eye_mode: EyeMode,
    pub aspect: f32,
    pub half_blocks: bool,
    pub t: f64,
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

    let basic_rx = spawn_basic_sampler(Duration::from_millis(config.sample_interval_ms))?;
    spawn_daily_prune(paths.clone(), config.clone());

    let fps = opts.fps.unwrap_or(30).clamp(1, 120);
    let history = history_len(&config);
    let mut state = State {
        theme,
        shader: Box::new(ProtoEye::new()),
        mood: Mood::new(seed()),
        basic: Basic::default(),
        cpu_hist: VecDeque::with_capacity(history),
        ram_hist: VecDeque::with_capacity(history),
        level: Level::Calm,
        eye_mode: EyeMode::default(),
        aspect: cell_aspect(),
        half_blocks: opts.half_blocks,
        t: 0.0,
        config,
    };
    let motion = Motion {
        calm: opts.calm_motion,
    };

    let mut terminal = ratatui::try_init().context("cannot initialise the terminal")?;
    let _guard = TerminalGuard;
    let mut events = EventStream::new();
    let mut frames = tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(fps)));
    frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut basic_rx = basic_rx;
    let start = Instant::now();
    let mut last = start;

    loop {
        tokio::select! {
            _ = frames.tick() => {
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f32();
                last = now;
                state.t = now.duration_since(start).as_secs_f64();
                let target = MoodTarget::from_basics(state.basic.cpu_pct, state.basic.ram_pct, 0.0, state.level);
                state.mood.step(&target, dt, state.t, motion);
                terminal.draw(|frame| tui::draw(frame, &mut state)).context("cannot draw")?;
            }
            changed = basic_rx.changed() => {
                if changed.is_err() {
                    anyhow::bail!("the metric sampler stopped");
                }
                let basic = *basic_rx.borrow_and_update();
                state.basic = basic;
                push(&mut state.cpu_hist, basic.cpu_pct, history);
                push(&mut state.ram_hist, basic.ram_pct, history);
            }
            event = events.next() => {
                match event {
                    Some(Ok(Event::Key(key))) if key.kind == KeyEventKind::Press => {
                        if handle_key(&mut state, key) == Flow::Quit {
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

#[derive(Debug, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

fn handle_key(state: &mut State, key: KeyEvent) -> Flow {
    match key.code {
        KeyCode::Char('q') => return Flow::Quit,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return Flow::Quit,
        KeyCode::Char('e') => state.eye_mode = state.eye_mode.next(),
        _ => {}
    }
    Flow::Continue
}

/// Samples CPU and RAM on its own thread: sysinfo calls block.
/// The thread ends when the receiver is dropped.
fn spawn_basic_sampler(interval: Duration) -> Result<watch::Receiver<Basic>> {
    let mut sampler = BasicSampler::new().context("cannot read system metrics")?;
    let interval = interval.max(eyemon_sources::basic::MINIMUM_CPU_UPDATE_INTERVAL);
    let (tx, rx) = watch::channel(Basic::default());
    std::thread::Builder::new()
        .name("eyemon-basic".into())
        .spawn(move || {
            loop {
                std::thread::sleep(interval);
                if tx.send(sampler.sample()).is_err() {
                    break;
                }
            }
        })
        .context("cannot start the sampler thread")?;
    Ok(rx)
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

fn push(hist: &mut VecDeque<f32>, value: f32, cap: usize) {
    if hist.len() == cap {
        hist.pop_front();
    }
    hist.push_back(value);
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

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}
