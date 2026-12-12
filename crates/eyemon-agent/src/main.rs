//! `eyemon-agent init` creates a certificate and a token; `eyemon-agent serve`
//! streams metrics to eyemon.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use eyemon_agent::{CERT_FILE, ServeOptions, init, serve};
use eyemon_proto::DEFAULT_PORT;

#[derive(Parser)]
#[command(
    version,
    about = "Streams system metrics to eyemon over gRPC (TLS + token)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a self-signed certificate, its key and a token.
    Init {
        /// Where to put them [default: /etc/eyemon-agent as root,
        /// ~/.config/eyemon-agent otherwise].
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Replace existing files (every client then needs the new ones).
        #[arg(long)]
        force: bool,
        /// How eyemon will reach this machine, for the printed config.
        #[arg(long, default_value = "this-server")]
        host: String,
    },
    /// Serve metrics.
    Serve {
        /// Where cert.pem, key.pem and token are [default: $CREDENTIALS_DIRECTORY
        /// under systemd, then as for init].
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long, default_value_t = format!("0.0.0.0:{DEFAULT_PORT}"))]
        listen: String,
        /// Plain HTTP/2 without TLS, only on a loopback address (behind an SSH tunnel).
        #[arg(long)]
        insecure: bool,
        /// Interval for clients that do not ask for one, in seconds.
        #[arg(long, default_value_t = 2)]
        interval_s: u64,
    },
}

fn is_root() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|s| {
        s.lines()
            .find(|l| l.starts_with("Uid:"))
            .and_then(|l| l.split_whitespace().nth(2))
            == Some("0")
    })
}

fn default_dir() -> PathBuf {
    if is_root() {
        return PathBuf::from("/etc/eyemon-agent");
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    config.join("eyemon-agent")
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .init();
    match Cli::parse().command {
        Command::Init { dir, force, host } => {
            let dir = dir.unwrap_or_else(default_dir);
            let created = init(&dir, force)?;
            let cert = created.dir.join(CERT_FILE);
            println!(
                "Created {}: cert.pem, key.pem, token.\n",
                created.dir.display()
            );
            println!("On the computer that runs eyemon, copy the certificate:\n");
            println!(
                "  mkdir -p ~/.config/eyemon/agents && scp {host}:{} ~/.config/eyemon/agents/{host}.pem\n",
                cert.display()
            );
            println!("and add to ~/.config/eyemon/config.toml:\n");
            println!("  [[agent]]");
            println!("  name = \"{host}\"");
            println!("  url = \"https://{host}:{DEFAULT_PORT}\"");
            println!("  token = \"{}\"", created.token);
            println!("  ca = \"~/.config/eyemon/agents/{host}.pem\"\n");
            println!("The token is secret: whoever has it can read this machine's metrics.");
            Ok(())
        }
        Command::Serve {
            dir,
            listen,
            insecure,
            interval_s,
        } => {
            let dir = dir
                .or_else(|| std::env::var_os("CREDENTIALS_DIRECTORY").map(PathBuf::from))
                .unwrap_or_else(default_dir);
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()?;
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind(&listen)
                    .await
                    .with_context(|| format!("cannot listen on {listen}"))?;
                let opts = ServeOptions {
                    dir,
                    insecure,
                    default_interval: Duration::from_secs(interval_s),
                };
                serve(listener, opts, shutdown()).await
            })
        }
    }
}

/// Ctrl-C or SIGTERM (systemd stop).
async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return std::future::pending().await,
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    tracing::info!("shutting down");
}
