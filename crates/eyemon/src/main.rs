mod app;
mod cursor;
mod engine;
mod eye;
mod history;
mod history_report;
mod hypr;
mod journal;
mod logs;
mod notifier;
mod pace;
mod paths;
mod presets;
mod records;
mod reload;
mod serve;
mod skins;
mod theme;
mod tui;
mod zen;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use eyemon_core::config::{Config, LogLevel, ThemeChoice};

use crate::paths::{Paths, ThemeLocation};

/// A terminal system monitor with a living ASCII eye.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Use this config file instead of ~/.config/eyemon/config.toml.
    #[arg(short, long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Preset to start with.
    #[arg(short, long, value_name = "NAME")]
    preset: Option<String>,

    /// Color source: auto, ansi, or a path to an Omarchy colors.toml.
    #[arg(long, value_name = "auto|ansi|PATH")]
    theme: Option<ThemeChoice>,

    /// Frame rate limit (1–120).
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=120))]
    fps: Option<u32>,

    /// No saccades and no idle gaze wandering.
    #[arg(long)]
    calm_motion: bool,

    /// Do not send desktop notifications (toggle at runtime with `n`).
    #[arg(long)]
    no_notify: bool,

    /// Only the eye, for a window behind the desktop (hyprwinwrap); no
    /// notifications or history, the main instance does those.
    #[arg(long)]
    wallpaper: bool,

    /// Start in zen mode: the eye follows the music.
    #[arg(long)]
    zen: bool,

    /// Mood widget skin, whatever the preset says: eye, fire, bonsai.
    #[arg(long, value_name = "NAME")]
    skin: Option<String>,

    /// Remove the saved bonsai and exit; the next run plants a new one.
    #[arg(long)]
    reset_bonsai: bool,

    /// Draw the eye with half blocks: twice the vertical resolution, no ASCII look.
    #[arg(long)]
    half_blocks: bool,

    /// Replace real sources with a simulated scenario: calm, overheat, leak, storm.
    #[arg(long, value_name = "SCENARIO", global = true, hide = true)]
    simulate: Option<eyemon_sources::sim::Scenario>,

    /// Level of the technical log.
    #[arg(long, value_name = "LEVEL")]
    log_level: Option<LogLevel>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show where the config, presets, logs and theme are.
    Paths,
    /// Validate the config and exit.
    CheckConfig,
    #[command(about = "Run without a terminal: serve the state to widgets over a socket")]
    Serve {
        #[arg(
            long,
            value_name = "PATH",
            help = "Socket path, instead of $XDG_RUNTIME_DIR/eyemon.sock"
        )]
        socket: Option<PathBuf>,
    },
    /// What happened around a moment: metrics and events from the history.
    History {
        /// The moment: now, -3h, 03:00, "yesterday 03:00", "2026-12-11 03:00".
        #[arg(long, default_value = "now", allow_hyphen_values = true)]
        at: String,
        /// How much time around it, e.g. 30m, 2h, 1d.
        #[arg(long, default_value = "1h")]
        span: String,
    },
}

/// Where the effective config came from.
#[derive(Debug)]
enum ConfigOrigin {
    File(PathBuf),
    Defaults { missing: PathBuf },
}

fn main() -> ExitCode {
    // HTTPS checks and agents share one TLS crypto provider.
    eyemon_sources::remote::install_crypto();
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("eyemon: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let paths = Paths::discover()?;
    let config_path = cli
        .config
        .clone()
        .unwrap_or_else(|| paths.config_file.clone());
    let explicit = cli.config.is_some();

    if cli.reset_bonsai {
        let file = paths.state_dir.join(skins::BONSAI_FILE);
        if skins::reset_bonsai(&paths.state_dir)
            .with_context(|| format!("cannot remove {}", file.display()))?
        {
            println!(
                "removed {}: the next bonsai starts as a sapling",
                file.display()
            );
        } else {
            println!("no bonsai yet ({} does not exist)", file.display());
        }
        return Ok(ExitCode::SUCCESS);
    }

    match &cli.command {
        Some(Command::Paths) => {
            // `paths` must work even with a broken config, so it never fails on it.
            let loaded = load_config(&config_path, explicit);
            print_paths(&paths, &config_path, &loaded, &cli);
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::CheckConfig) => match load_config(&config_path, explicit) {
            Ok((config, origin)) => {
                let config = apply_overrides(config, &cli);
                match origin {
                    ConfigOrigin::File(p) => println!("config OK: {}", p.display()),
                    ConfigOrigin::Defaults { missing } => {
                        println!("no config at {}, using defaults", missing.display())
                    }
                }
                println!("\n# effective config\n{}", toml_of(&config));
                Ok(ExitCode::SUCCESS)
            }
            Err(err) => {
                eprintln!("config error: {err:#}");
                Ok(ExitCode::FAILURE)
            }
        },
        Some(Command::History { at, span }) => {
            let now = chrono::Local::now();
            let at = history_report::parse_at(at, now)?;
            let span = history_report::parse_span(span)?;
            // The window ends at `at` when that is now, otherwise it is around `at`.
            let (from, to) = if (now - at).num_seconds().abs() < 60 {
                (now - span, now)
            } else {
                (at - span / 2, at + span / 2)
            };
            let file = paths.state_dir.join(history::FILE);
            if !file.exists() {
                println!("no history yet: {} does not exist", file.display());
                return Ok(ExitCode::SUCCESS);
            }
            let store = history::Store::open(&file)?;
            let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
                .map(|s| s.trim().to_owned())
                .unwrap_or_else(|_| "this machine".to_owned());
            print!("{}", history_report::render(&store, from, to, &host)?);
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Serve { socket }) => {
            let (config, _) = load_config(&config_path, explicit)?;
            let config = apply_overrides(config, &cli);
            let socket = socket.clone().map_or_else(serve::default_socket, Ok)?;
            let _log_guard = match cli.simulate {
                Some(_) => None,
                None => Some(logs::init(&paths.state_dir, &config.log)?),
            };
            serve::run(config, &paths, &socket, cli.simulate)?;
            Ok(ExitCode::SUCCESS)
        }
        None => {
            let (config, _) = load_config(&config_path, explicit)?;
            let config = apply_overrides(config, &cli);
            let _log_guard = logs::init(&paths.state_dir, &config.log)?;
            tracing::info!(version = env!("CARGO_PKG_VERSION"), preset = %config.preset, "eyemon started");
            clean_storage(&paths, &config, None);
            let opts = app::RunOptions {
                fps: cli.fps,
                calm_motion: cli.calm_motion,
                no_notify: cli.no_notify,
                half_blocks: cli.half_blocks,
                simulate: cli.simulate,
                wallpaper: cli.wallpaper,
                zen: cli.zen,
                skin: cli.skin.clone(),
            };
            app::run(config, &paths, opts)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn clean_storage(paths: &Paths, config: &Config, store: Option<&mut history::Store>) {
    let cap = u64::from(config.history.max_mb) * 1024 * 1024 / 10 * 9;
    let days = Duration::from_secs(u64::from(config.history.days) * 24 * 60 * 60);
    let mut policy = logs::RetentionPolicy::from(&config.log);
    policy.max_age = policy.max_age.min(days);
    policy.max_total_bytes = policy.max_total_bytes.min(cap / 2);
    let logs = match logs::prune(&paths.state_dir, policy, SystemTime::now()) {
        Ok(report) => {
            if !report.deleted.is_empty() {
                tracing::info!(
                    deleted = report.deleted.len(),
                    freed_bytes = report.freed_bytes,
                    kept_bytes = report.kept_bytes,
                    "pruned old logs"
                );
            }
            report.kept_bytes
        }
        Err(err) => {
            tracing::warn!(%err, "cannot prune old logs");
            0
        }
    };
    if let Some(store) = store {
        let left = cap.saturating_sub(logs);
        if let Err(err) = store.clean(history::unix_now(), config.history.days, left) {
            tracing::warn!(%err, "cannot clean the history");
        }
    }
}

/// Reads and validates the config. A missing default file means defaults;
/// a missing file given with `--config` is an error.
fn load_config(path: &Path, explicit: bool) -> Result<(Config, ConfigOrigin)> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound && !explicit => {
            return Ok((
                Config::default(),
                ConfigOrigin::Defaults {
                    missing: path.to_owned(),
                },
            ));
        }
        Err(err) => return Err(err).with_context(|| format!("cannot read {}", path.display())),
    };
    let config = Config::from_toml_str(&text).with_context(|| format!("in {}", path.display()))?;
    Ok((config, ConfigOrigin::File(path.to_owned())))
}

/// Command line flags win over the config file.
fn apply_overrides(mut config: Config, cli: &Cli) -> Config {
    if let Some(preset) = &cli.preset {
        config.preset = preset.clone();
    }
    if let Some(theme) = &cli.theme {
        config.theme = theme.clone();
    }
    if let Some(level) = cli.log_level {
        config.log.level = level;
    }
    config
}

fn print_paths(
    paths: &Paths,
    config_path: &Path,
    loaded: &Result<(Config, ConfigOrigin)>,
    cli: &Cli,
) {
    let config_note = match loaded {
        Ok((_, ConfigOrigin::File(_))) => "ok".to_owned(),
        Ok((_, ConfigOrigin::Defaults { .. })) => "not found, using defaults".to_owned(),
        Err(_) => "invalid, run `eyemon check-config`".to_owned(),
    };
    let theme_choice = cli.theme.clone().unwrap_or_else(|| match loaded {
        Ok((config, _)) => config.theme.clone(),
        Err(_) => ThemeChoice::Auto,
    });
    let theme = match paths.resolve_theme(&theme_choice) {
        ThemeLocation::Omarchy { colors, name } => format!(
            "{} (Omarchy: {})",
            colors.display(),
            name.as_deref().unwrap_or("unknown")
        ),
        ThemeLocation::File(path) if path.is_file() => format!("{} (file)", path.display()),
        ThemeLocation::File(path) => format!("{} (file, missing)", path.display()),
        ThemeLocation::Ansi { reason } => format!("terminal ANSI colors ({reason})"),
    };

    println!("config   {} ({config_note})", config_path.display());
    println!("presets  {}", paths.presets_dir.display());
    println!("logs     {}", paths.state_dir.display());
    println!("history  {}", paths.state_dir.join(history::FILE).display());
    println!(
        "bonsai   {}",
        paths.state_dir.join(skins::BONSAI_FILE).display()
    );
    println!("theme    {theme}");
}

fn toml_of(config: &Config) -> String {
    toml::to_string(config).unwrap_or_else(|err| format!("# cannot serialize: {err}"))
}
