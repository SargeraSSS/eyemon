//! Remote sources (M6): `node_exporter` hosts, through an SSH tunnel or
//! directly, and HTTP health checks. Each target runs on its own thread and
//! reports [`SourceMsg::Target`] messages; the state engine decides levels.

use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eyemon_core::config::{CheckConfig, HostConfig};
use eyemon_core::reading::SourceMsg;
use eyemon_core::target::{CheckResult, HostReading, TargetUpdate};
use tokio::sync::mpsc;

use crate::prom::{NodeState, parse};

/// How long a new tunnel may take to start forwarding.
const TUNNEL_READY_TIMEOUT: Duration = Duration::from_secs(15);
/// A scrape of `node_exporter` must answer within this time.
const SCRAPE_TIMEOUT: Duration = Duration::from_secs(4);
/// `node_exporter` output is a few hundred KB at most.
const MAX_BODY: u64 = 8 << 20;

/// `ssh -N -L` to a host, kept alive and restarted when it exits.
pub struct Tunnel {
    program: String,
    host: String,
    remote_port: u16,
    local_port: u16,
    child: Option<Child>,
}

impl Tunnel {
    pub fn new(host: &str, remote_port: u16) -> Self {
        Self::with_program("ssh", host, remote_port)
    }

    /// Uses another program instead of `ssh` (tests).
    pub fn with_program(program: &str, host: &str, remote_port: u16) -> Self {
        Tunnel {
            program: program.to_owned(),
            host: host.to_owned(),
            remote_port,
            local_port: 0,
            child: None,
        }
    }

    /// Makes sure the tunnel runs and returns the local URL of `/metrics`.
    /// When ssh has exited, returns what it said on stderr.
    pub fn ensure(&mut self) -> Result<String, String> {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(None) => return Ok(self.url()),
                Ok(Some(status)) => {
                    let why =
                        stderr_tail(child).unwrap_or_else(|| format!("ssh exited ({status})"));
                    self.child = None;
                    return Err(why);
                }
                Err(e) => {
                    self.child = None;
                    return Err(format!("ssh: {e}"));
                }
            }
        }
        self.local_port = free_port().map_err(|e| format!("no free local port: {e}"))?;
        let forward = format!(
            "127.0.0.1:{}:127.0.0.1:{}",
            self.local_port, self.remote_port
        );
        let child = Command::new(&self.program)
            .args([
                "-N",
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=2",
                "-L",
                &forward,
                &self.host,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.program))?;
        tracing::info!(host = %self.host, local_port = self.local_port, "ssh tunnel started");
        self.child = Some(child);

        // Wait until the local end accepts connections, or ssh gives up.
        let started = Instant::now();
        while started.elapsed() < TUNNEL_READY_TIMEOUT {
            if let Some(child) = &mut self.child
                && let Ok(Some(status)) = child.try_wait()
            {
                let why = stderr_tail(child).unwrap_or_else(|| format!("ssh exited ({status})"));
                self.child = None;
                return Err(why);
            }
            if TcpStream::connect(("127.0.0.1", self.local_port)).is_ok() {
                return Ok(self.url());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("ssh tunnel is still connecting".to_owned())
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/metrics", self.local_port)
    }

    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// The last meaningful line ssh printed, e.g. "Permission denied (publickey)".
fn stderr_tail(child: &mut Child) -> Option<String> {
    let mut text = String::new();
    child.stderr.as_mut()?.read_to_string(&mut text).ok()?;
    text.lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .map(|l| {
            if l.starts_with("ssh:") {
                l.to_owned()
            } else {
                format!("ssh: {l}")
            }
        })
}

/// Makes aws-lc the process-wide TLS crypto provider (ureq and tonic share it).
pub fn install_crypto() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn agent(timeout: Duration) -> ureq::Agent {
    install_crypto();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .user_agent(concat!("eyemon/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// A short, human reason for a failed request.
fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => "timeout".to_owned(),
        ureq::Error::HostNotFound => "host not found".to_owned(),
        ureq::Error::ConnectionFailed => "connection failed".to_owned(),
        ureq::Error::Io(io) => match io.kind() {
            std::io::ErrorKind::ConnectionRefused => "connection refused".to_owned(),
            std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::UnexpectedEof => {
                "connection closed".to_owned()
            }
            _ => io.to_string(),
        },
        other => other.to_string(),
    }
}

/// One scrape of `/metrics`.
pub fn scrape(
    agent: &ureq::Agent,
    url: &str,
    state: &mut NodeState,
) -> Result<HostReading, String> {
    let mut resp = agent.get(url).call().map_err(|e| describe(&e))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("node_exporter answered HTTP {status}"));
    }
    let text = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_string()
        .map_err(|e| describe(&e))?;
    let samples = parse(&text);
    if !samples.iter().any(|s| s.name.starts_with("node_")) {
        return Err("no node_exporter metrics at this URL".to_owned());
    }
    let (system, extras) = state.reading(&samples, Instant::now());
    Ok(HostReading {
        system,
        hostname: extras.hostname,
        cpu_temp: extras.cpu_temp,
        has_rates: extras.has_rates,
        processes: std::sync::Arc::from([]),
    })
}

/// One health check request.
pub fn check(agent: &ureq::Agent, url: &str) -> CheckResult {
    let started = Instant::now();
    let result = agent.get(url).call();
    let latency_ms = started.elapsed().as_secs_f32() * 1000.0;
    match result {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let ok = (200..400).contains(&status);
            CheckResult {
                ok,
                status: Some(status),
                latency_ms,
                error: (!ok).then(|| format!("HTTP {status}")),
            }
        }
        Err(e) => CheckResult {
            ok: false,
            status: None,
            latency_ms,
            error: Some(describe(&e)),
        },
    }
}

/// Scrapes a host until the receiver of `tx` is dropped.
pub fn spawn_host(
    index: usize,
    cfg: HostConfig,
    tx: mpsc::Sender<SourceMsg>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(format!("eyemon-host-{}", cfg.name))
        .spawn(move || {
            let agent = agent(SCRAPE_TIMEOUT);
            let mut tunnel = cfg.ssh.as_deref().map(|h| Tunnel::new(h, cfg.remote_port));
            let mut state = NodeState::default();
            let interval = Duration::from_secs(cfg.interval_s);
            loop {
                let started = Instant::now();
                let url = match (&mut tunnel, &cfg.url) {
                    (Some(t), _) => t.ensure(),
                    (None, Some(url)) => Ok(url.clone()),
                    (None, None) => Err("neither ssh nor url is set".to_owned()),
                };
                let mut result = url.and_then(|u| scrape(&agent, &u, &mut state));
                if let (Err(e), Some(_)) = (&mut result, &tunnel)
                    && (e == "connection closed" || e == "connection refused")
                {
                    // The tunnel is up but nothing listens on the remote side.
                    *e = format!(
                        "node_exporter is not answering on port {} of {}",
                        cfg.remote_port,
                        cfg.ssh.as_deref().unwrap_or("?")
                    );
                }
                if let Err(e) = &result {
                    tracing::debug!(host = %cfg.name, error = %e, "scrape failed");
                }
                let msg = SourceMsg::Target {
                    index,
                    at: Instant::now(),
                    update: TargetUpdate::Host(result),
                };
                if tx.blocking_send(msg).is_err() {
                    break;
                }
                std::thread::sleep(interval.saturating_sub(started.elapsed()));
            }
        })
}

/// Runs a health check until the receiver of `tx` is dropped.
pub fn spawn_check(
    index: usize,
    cfg: CheckConfig,
    tx: mpsc::Sender<SourceMsg>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(format!("eyemon-check-{}", cfg.name))
        .spawn(move || {
            let agent = agent(Duration::from_secs(cfg.timeout_s));
            let interval = Duration::from_secs(cfg.interval_s);
            loop {
                let started = Instant::now();
                let result = check(&agent, &cfg.url);
                let msg = SourceMsg::Target {
                    index,
                    at: Instant::now(),
                    update: TargetUpdate::Check(result),
                };
                if tx.blocking_send(msg).is_err() {
                    break;
                }
                std::thread::sleep(interval.saturating_sub(started.elapsed()));
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A tiny HTTP server that answers every request with `status` and `body`.
    fn serve(status: u16, body: &'static str) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }

    const FIXTURE: &str = include_str!("../tests/fixtures/node_exporter_1.txt");

    #[test]
    fn scrapes_node_exporter_over_http() {
        let port = serve(200, FIXTURE);
        let mut state = NodeState::default();
        let r = scrape(
            &agent(SCRAPE_TIMEOUT),
            &format!("http://127.0.0.1:{port}/metrics"),
            &mut state,
        )
        .unwrap();
        assert_eq!(r.hostname.as_deref(), Some("vps-1"));
        assert_eq!(r.system.ram_used, 1_000_000_000);
    }

    #[test]
    fn scrape_errors_are_short() {
        let port = serve(200, "hello");
        let mut state = NodeState::default();
        let a = agent(SCRAPE_TIMEOUT);
        let url = format!("http://127.0.0.1:{port}/");
        assert_eq!(
            scrape(&a, &url, &mut state).unwrap_err(),
            "no node_exporter metrics at this URL"
        );
        let closed = free_port().unwrap();
        assert_eq!(
            scrape(&a, &format!("http://127.0.0.1:{closed}/"), &mut state).unwrap_err(),
            "connection refused"
        );
    }

    #[test]
    fn checks_report_status_and_latency() {
        let a = agent(Duration::from_secs(2));
        let ok = check(&a, &format!("http://127.0.0.1:{}/", serve(204, "")));
        assert!(ok.ok);
        assert_eq!(ok.status, Some(204));
        assert!(ok.latency_ms >= 0.0);
        let bad = check(&a, &format!("http://127.0.0.1:{}/", serve(503, "down")));
        assert!(!bad.ok);
        assert_eq!(bad.error.as_deref(), Some("HTTP 503"));
    }

    /// A fake `ssh` that forwards nothing but listens on the requested local
    /// port, the way a working tunnel looks from our side.
    fn fake_ssh(dir: &std::path::Path, script: &str) -> String {
        let path = dir.join("fake-ssh");
        std::fs::write(&path, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    }

    #[test]
    fn tunnel_starts_reports_and_restarts() {
        let dir = tempfile::tempdir().unwrap();
        // Parses `-L 127.0.0.1:LOCAL:…` and listens on LOCAL with python.
        let ok = fake_ssh(
            dir.path(),
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = -L ] && fwd=$2; shift; done\n\
             port=$(echo \"$fwd\" | cut -d: -f2)\n\
             exec python3 -c \"import socket,time;s=socket.socket();s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1);s.bind(('127.0.0.1',$port));s.listen();time.sleep(30)\"\n",
        );
        let mut t = Tunnel::with_program(&ok, "vps", 9100);
        let url = t.ensure().unwrap();
        assert_eq!(url, format!("http://127.0.0.1:{}/metrics", t.local_port()));
        assert_eq!(t.ensure().unwrap(), url, "a running tunnel is reused");
        drop(t); // kills the child

        let denied = fake_ssh(
            dir.path(),
            "#!/bin/sh\necho 'Warning: Permanently added x' >&2\necho 'user@vps: Permission denied (publickey).' >&2\nexit 255\n",
        );
        let mut t = Tunnel::with_program(&denied, "vps", 9100);
        assert_eq!(
            t.ensure().unwrap_err(),
            "ssh: user@vps: Permission denied (publickey)."
        );
        // Tries again on the next call.
        assert!(t.ensure().is_err());
    }
}
