//! eyemon-agent: measures a machine with eyemon's own sources and streams the
//! results to eyemon over gRPC, with TLS and a token.
//!
//! The agent measures only while someone is subscribed, so an idle agent
//! costs next to nothing.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use eyemon_core::reading::{ProcInfo, Reading, SystemReading};
use eyemon_proto::pb::agent_server::{Agent, AgentServer};
use eyemon_proto::pb::{Report, SubscribeRequest};
use eyemon_proto::{AUTH_HEADER, TLS_NAME};
use eyemon_sources::Source;
use eyemon_sources::{processes, sensors, system};
use tokio::sync::{mpsc, watch};
use tokio_stream::Stream;
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::transport::{Identity, Server, ServerTlsConfig};
use tonic::{Request, Response, Status};

pub const CERT_FILE: &str = "cert.pem";
pub const KEY_FILE: &str = "key.pem";
pub const TOKEN_FILE: &str = "token";
/// Shortest interval a client may ask for.
pub const MIN_INTERVAL: Duration = Duration::from_secs(1);
/// At most this many clients at once.
pub const MAX_CLIENTS: usize = 8;
/// At most this many processes per report.
pub const MAX_TOP: usize = 50;

/// What `init` created.
pub struct Created {
    pub dir: PathBuf,
    pub token: String,
}

/// Creates a self-signed certificate, its key and a token in `dir`.
/// Refuses to overwrite unless `force`: clients would stop trusting the agent.
pub fn init(dir: &Path, force: bool) -> Result<Created> {
    let cert_path = dir.join(CERT_FILE);
    if cert_path.exists() && !force {
        bail!(
            "{} already exists; pass --force to replace it (every client then needs the new cert.pem and token)",
            cert_path.display()
        );
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let key = rcgen::generate_simple_self_signed(vec![TLS_NAME.to_owned()])
        .context("cannot generate a certificate")?;
    let token = random_token()?;
    write(&cert_path, key.cert.pem().as_bytes(), 0o644)?;
    write(
        &dir.join(KEY_FILE),
        key.signing_key.serialize_pem().as_bytes(),
        0o600,
    )?;
    write(
        &dir.join(TOKEN_FILE),
        format!("{token}\n").as_bytes(),
        0o600,
    )?;
    Ok(Created {
        dir: dir.to_owned(),
        token,
    })
}

fn write(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    f.write_all(bytes)?;
    Ok(())
}

/// 32 random bytes as hex.
fn random_token() -> Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context("cannot read /dev/urandom")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// How the agent serves.
pub struct ServeOptions {
    /// Where cert.pem, key.pem and token are.
    pub dir: PathBuf,
    /// Serve plain HTTP/2 (only allowed on a loopback address).
    pub insecure: bool,
    /// Interval for clients that do not ask for one.
    pub default_interval: Duration,
}

/// One measurement, shared by every client.
#[derive(Debug, Clone)]
pub struct Measure {
    pub system: SystemReading,
    pub cpu_temp: Option<f32>,
    pub processes: Arc<[ProcInfo]>,
}

/// The sources the agent reads: system, processes and, if present, sensors.
struct Sources {
    system: Box<dyn Source>,
    processes: Box<dyn Source>,
    sensors: Option<Box<dyn Source>>,
}

/// Measures every `interval` while `clients` is above zero.
fn spawn_sampler(
    interval: Duration,
    clients: Arc<AtomicUsize>,
    tx: watch::Sender<Option<Arc<Measure>>>,
) -> Result<()> {
    std::thread::Builder::new()
        .name("eyemon-agent-sampler".into())
        .spawn(move || {
            let mut sources: Option<Sources> = None;
            loop {
                if clients.load(Ordering::Relaxed) == 0 {
                    // Nobody watches: drop the sources and their memory too.
                    sources = None;
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let started = std::time::Instant::now();
                if sources.is_none() {
                    let sys = system::SystemSource::new(interval);
                    let procs = processes::ProcessSource::new(interval);
                    match (sys, procs) {
                        (Ok(s), Ok(p)) => {
                            let sens = sensors::SensorSource::new(sensors::HWMON_ROOT, interval)
                                .ok()
                                .map(|s| Box::new(s) as Box<dyn Source>);
                            sources = Some(Sources {
                                system: Box::new(s),
                                processes: Box::new(p),
                                sensors: sens,
                            });
                        }
                        (Err(e), _) | (_, Err(e)) => {
                            tracing::error!(error = %e, "cannot start measuring");
                            std::thread::sleep(Duration::from_secs(5));
                            continue;
                        }
                    }
                }
                let Some(Sources {
                    system: sys,
                    processes: procs,
                    sensors: sens,
                }) = sources.as_mut()
                else {
                    continue;
                };
                let system = match sys.sample() {
                    Ok(Reading::System(s)) => s,
                    other => {
                        tracing::warn!(?other, "system sample failed");
                        std::thread::sleep(interval);
                        continue;
                    }
                };
                let processes = match procs.sample() {
                    Ok(Reading::Processes(p)) => p,
                    _ => Arc::from([]),
                };
                let cpu_temp = match sens.as_mut().map(|s| s.sample()) {
                    Some(Ok(Reading::Sensors(s))) => s.cpu_temp,
                    _ => None,
                };
                tx.send_replace(Some(Arc::new(Measure {
                    system,
                    cpu_temp,
                    processes,
                })));
                std::thread::sleep(interval.saturating_sub(started.elapsed()));
            }
        })
        .context("cannot start the sampler")?;
    Ok(())
}

/// Counts a client while it is connected.
struct ClientGuard(Arc<AtomicUsize>);

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Service {
    latest: watch::Receiver<Option<Arc<Measure>>>,
    clients: Arc<AtomicUsize>,
    hostname: String,
    default_interval: Duration,
    /// Becomes true on shutdown: streams end, so the server can stop.
    stopping: watch::Receiver<bool>,
}

type ReportStream = Pin<Box<dyn Stream<Item = Result<Report, Status>> + Send>>;

#[tonic::async_trait]
impl Agent for Service {
    type SubscribeStream = ReportStream;

    async fn subscribe(
        &self,
        req: Request<SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let req = req.into_inner();
        if self.clients.fetch_add(1, Ordering::Relaxed) >= MAX_CLIENTS {
            self.clients.fetch_sub(1, Ordering::Relaxed);
            return Err(Status::resource_exhausted("too many clients"));
        }
        let guard = ClientGuard(self.clients.clone());
        let interval = match req.interval_ms {
            0 => self.default_interval,
            ms => Duration::from_millis(u64::from(ms)).max(MIN_INTERVAL),
        };
        let top = (req.top_processes as usize).min(MAX_TOP);
        let mut latest = self.latest.clone();
        let mut stopping = self.stopping.clone();
        let hostname = self.hostname.clone();
        let (tx, rx) = mpsc::channel(4);
        tokio::spawn(async move {
            let _guard = guard;
            let mut tick = tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    _ = stopping.wait_for(|s| *s) => break,
                }
                // The first measurement comes a moment after the first client.
                let measure = loop {
                    if let Some(m) = latest.borrow_and_update().clone() {
                        break m;
                    }
                    if latest.changed().await.is_err() {
                        return;
                    }
                };
                let mut procs: Vec<ProcInfo> = measure.processes.to_vec();
                procs.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct));
                procs.truncate(top);
                let report = eyemon_proto::report(
                    &measure.system,
                    measure.cpu_temp,
                    &procs,
                    &hostname,
                    unix_ms(),
                );
                if tx.send(Ok(report)).await.is_err() {
                    break; // the client hung up
                }
            }
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(rx))))
    }
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Compares in constant time, so the token cannot be guessed byte by byte.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// Serves on `listener` until `shutdown` resolves.
pub async fn serve(
    listener: tokio::net::TcpListener,
    opts: ServeOptions,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    eyemon_proto::install_crypto();
    let addr: SocketAddr = listener.local_addr()?;
    if opts.insecure && !addr.ip().is_loopback() {
        bail!("--insecure is only allowed on a loopback address (use it behind an SSH tunnel)");
    }
    let token = std::fs::read_to_string(opts.dir.join(TOKEN_FILE))
        .with_context(|| format!("cannot read the token in {}", opts.dir.display()))?
        .trim()
        .to_owned();
    if token.len() < 16 {
        bail!("the token in {} is too short", opts.dir.display());
    }
    let expected = format!("Bearer {token}");

    let clients = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = watch::channel(None);
    spawn_sampler(opts.default_interval.max(MIN_INTERVAL), clients.clone(), tx)?;
    // Streams never end on their own; on shutdown they are told to, or the
    // graceful stop would wait for them forever.
    let (stop_tx, stop_rx) = watch::channel(false);
    let shutdown = async move {
        shutdown.await;
        let _ = stop_tx.send(true);
    };
    let service = Service {
        stopping: stop_rx,
        latest: rx,
        clients,
        hostname: hostname(),
        default_interval: opts.default_interval.max(MIN_INTERVAL),
    };
    let check = move |req: Request<()>| {
        let given = req
            .metadata()
            .get(AUTH_HEADER)
            .map(|v| v.as_bytes())
            .unwrap_or_default();
        if same(given, expected.as_bytes()) {
            Ok(req)
        } else {
            tracing::warn!(peer = ?req.remote_addr(), "rejected a client with a wrong token");
            Err(Status::unauthenticated("wrong token"))
        }
    };

    let mut server = Server::builder();
    if !opts.insecure {
        let cert = std::fs::read(opts.dir.join(CERT_FILE))
            .with_context(|| format!("cannot read {CERT_FILE} in {}", opts.dir.display()))?;
        let key = std::fs::read(opts.dir.join(KEY_FILE))
            .with_context(|| format!("cannot read {KEY_FILE} in {}", opts.dir.display()))?;
        server = server
            .tls_config(ServerTlsConfig::new().identity(Identity::from_pem(cert, key)))
            .context("bad certificate or key")?;
    }
    tracing::info!(%addr, tls = !opts.insecure, "eyemon-agent listening");
    server
        .add_service(AgentServer::with_interceptor(service, check))
        .serve_with_incoming_shutdown(TcpListenerStream::new(listener), shutdown)
        .await
        .context("server failed")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_proto::client::{connect, status_reason};

    #[test]
    fn init_writes_private_files_and_refuses_to_overwrite() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let created = init(dir.path(), false).unwrap();
        assert_eq!(created.token.len(), 64);
        let mode = |f: &str| {
            std::fs::metadata(dir.path().join(f))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(KEY_FILE), 0o600);
        assert_eq!(mode(TOKEN_FILE), 0o600);
        assert_eq!(mode(CERT_FILE), 0o644);
        assert!(init(dir.path(), false).is_err());
        let again = init(dir.path(), true).unwrap();
        assert_ne!(again.token, created.token);
    }

    #[test]
    fn constant_time_compare() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }

    async fn start(dir: &Path, insecure: bool) -> (String, tokio::sync::oneshot::Sender<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let opts = ServeOptions {
            dir: dir.to_owned(),
            insecure,
            default_interval: Duration::from_secs(1),
        };
        tokio::spawn(serve(listener, opts, async {
            let _ = stopped.await;
        }));
        let scheme = if insecure { "http" } else { "https" };
        (format!("{scheme}://127.0.0.1:{port}"), stop)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn streams_reports_over_tls_with_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let created = init(dir.path(), false).unwrap();
        let ca = std::fs::read_to_string(dir.path().join(CERT_FILE)).unwrap();
        let (url, _stop) = start(dir.path(), false).await;

        let mut client = connect(&url, Some(&ca), &created.token).await.unwrap();
        let mut stream = client
            .subscribe(SubscribeRequest {
                interval_ms: 1000,
                top_processes: 5,
            })
            .await
            .unwrap()
            .into_inner();
        let first = tokio::time::timeout(Duration::from_secs(10), stream.message())
            .await
            .expect("a report within 10 s")
            .unwrap()
            .unwrap();
        assert!(first.ram_total > 0);
        assert!(!first.cores.is_empty());
        assert!(first.processes.len() <= 5);
        assert_eq!(first.agent_version, env!("CARGO_PKG_VERSION"));
        let second = tokio::time::timeout(Duration::from_secs(5), stream.message())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(second.unix_ms > first.unix_ms);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rejects_a_wrong_token_and_an_unknown_certificate() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path(), false).unwrap();
        let ca = std::fs::read_to_string(dir.path().join(CERT_FILE)).unwrap();
        let (url, _stop) = start(dir.path(), false).await;

        let mut client = connect(&url, Some(&ca), "0123456789abcdef0123")
            .await
            .unwrap();
        let err = client
            .subscribe(SubscribeRequest::default())
            .await
            .unwrap_err();
        assert_eq!(status_reason(&err), "the agent rejected the token");

        // A certificate of another agent is not trusted.
        let other = tempfile::tempdir().unwrap();
        init(other.path(), false).unwrap();
        let wrong_ca = std::fs::read_to_string(other.path().join(CERT_FILE)).unwrap();
        let result = connect(&url, Some(&wrong_ca), "x".repeat(20).as_str()).await;
        let reason = match result {
            Err(e) => e,
            Ok(mut c) => {
                status_reason(&c.subscribe(SubscribeRequest::default()).await.unwrap_err())
            }
        };
        assert!(
            reason.contains("TLS") || reason.contains("certificate"),
            "{reason}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stops_promptly_with_a_client_connected() {
        let dir = tempfile::tempdir().unwrap();
        let created = init(dir.path(), false).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let opts = ServeOptions {
            dir: dir.path().to_owned(),
            insecure: true,
            default_interval: Duration::from_secs(1),
        };
        let server = tokio::spawn(serve(listener, opts, async {
            let _ = stopped.await;
        }));
        let mut client = connect(&url, None, &created.token).await.unwrap();
        let mut stream = client
            .subscribe(SubscribeRequest::default())
            .await
            .unwrap()
            .into_inner();
        stream.message().await.unwrap().unwrap();
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("the server stops within 5 s")
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn insecure_only_on_loopback() {
        let dir = tempfile::tempdir().unwrap();
        init(dir.path(), false).unwrap();
        let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
        let opts = ServeOptions {
            dir: dir.path().to_owned(),
            insecure: true,
            default_interval: Duration::from_secs(1),
        };
        let err = serve(listener, opts, async {}).await.unwrap_err();
        assert!(err.to_string().contains("loopback"), "{err}");
    }
}
