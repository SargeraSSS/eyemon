mod client;
mod keep;
mod open;
mod past;
mod ring;
mod slow;
mod tick;
mod wire;

use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use std::time::{Instant, SystemTime};

use anyhow::{Context, Result, bail};
use eyemon_core::config::Config;
use eyemon_core::model::{Event as SysEvent, MetricId, Severity};
use eyemon_core::preset::{Notify, NotifyLevel};
use eyemon_sources::sim::Scenario;
use serde_json::{Value, json};
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{broadcast, watch};

use crate::engine::{hostname, spawn_journal, spawn_state};
use crate::history::{self, Store};
use crate::notifier;
use crate::paths::Paths;
use ring::Ring;
use wire::{State, unix_ms};

const VERSION: u32 = 1;
const MUTE_MINUTES: f64 = 60.0;
const HISTORY_MINUTES: u32 = 5;
const MAX_MUTE_MINUTES: f64 = 7.0 * 24.0 * 60.0;

type Usual = HashMap<MetricId, (Instant, Option<[f64; 2]>)>;

pub struct Hub {
    live: watch::Sender<Option<Arc<State>>>,
    clients: AtomicUsize,
    quiet: Arc<AtomicBool>,
    ring: Mutex<Ring>,
    store: Mutex<Store>,
    usual: Mutex<Usual>,
    stop: AtomicBool,
    muted_until: AtomicI64,
    demo: bool,
    hello: Value,
}

impl Hub {
    fn new(host: &str, demo: bool, store: Store) -> Self {
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        Hub {
            live: watch::Sender::new(None),
            clients: AtomicUsize::new(0),
            quiet: Arc::new(AtomicBool::new(true)),
            ring: Mutex::default(),
            store: Mutex::new(store),
            usual: Mutex::default(),
            stop: AtomicBool::new(false),
            muted_until: AtomicI64::new(0),
            demo,
            hello: json!({
                "type": "hello",
                "version": VERSION,
                "host": host,
                "distro": distro(&os),
            }),
        }
    }

    fn ring(&self) -> MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn usual(&self) -> MutexGuard<'_, Usual> {
        self.usual.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn mute(&self, minutes: f64) {
        let minutes = minutes.clamp(0.0, MAX_MUTE_MINUTES);
        let until = unix_ms(SystemTime::now()) + (minutes * 60_000.0) as i64;
        self.muted_until.store(until, Ordering::Relaxed);
    }

    fn is_muted(&self) -> bool {
        self.muted_until.load(Ordering::Relaxed) > unix_ms(SystemTime::now())
    }
}

pub fn default_socket() -> Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .context("XDG_RUNTIME_DIR is not set: use --socket PATH")?;
    Ok(PathBuf::from(dir).join("eyemon.sock"))
}

pub fn is_running(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

pub fn run(
    mut config: Config,
    paths: &Paths,
    socket: &Path,
    simulate: Option<Scenario>,
) -> Result<()> {
    config.history_minutes = config.history_minutes.min(HISTORY_MINUTES);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    let result = runtime.block_on(serve(config, paths, socket, simulate));
    runtime.shutdown_background();
    result
}

async fn serve(
    config: Config,
    paths: &Paths,
    socket: &Path,
    simulate: Option<Scenario>,
) -> Result<()> {
    let listener = bind(socket)?;
    let owner = std::fs::metadata(socket)?.uid();
    let (preset, note) = crate::presets::load(&paths.presets_dir, &config.preset);
    let mapping = preset
        .resolved_mapping()
        .context("invalid preset mapping")?;
    let host = if simulate.is_some() {
        "demo".to_owned()
    } else {
        hostname()
    };
    let demo = simulate.is_some();
    let slow = match simulate {
        Some(scenario) => slow::demo(scenario),
        None => Arc::default(),
    };
    let (events, _) = broadcast::channel::<SysEvent>(64);
    let (store, trouble) = open_store(&config, paths, demo)?;
    if !demo {
        spawn_journal(paths.state_dir.clone(), events.subscribe())?;
    }
    let hub = Arc::new(Hub::new(&host, demo, store));
    let keeper = keep::Keeper::new(events.subscribe());
    if !demo && config.notifications {
        let critical = Notify {
            min_level: NotifyLevel::Critical,
            ..preset.notify.clone()
        };
        let (allowed, pressed) = (hub.clone(), hub.clone());
        crate::notifier::spawn(
            events.subscribe(),
            watch::channel(critical).1,
            move || !allowed.is_muted(),
            host.clone(),
            Some(Arc::new(move |action| match action {
                notifier::OPEN => open::window(),
                notifier::MUTE => pressed.mute(MUTE_MINUTES),
                _ => {}
            })),
        )
        .context("cannot start the notifier")?;
    }
    let (_preset_tx, preset_rx) = watch::channel(preset);
    let snapshots = spawn_state(
        &config,
        preset_rx,
        simulate,
        hub.quiet.clone(),
        events.clone(),
    )?;
    for note in [note, trouble].into_iter().flatten() {
        let _ = events.send(SysEvent::note(Severity::Warn, "eyemon", note));
    }
    if !demo {
        slow::spawn(
            slow.clone(),
            &config.checks,
            snapshots.clone(),
            events.clone(),
        )?;
    }
    let setup = tick::Setup {
        config,
        paths: paths.clone(),
        mapping,
        keeper,
        slow,
    };
    let ticker = tick::spawn(hub.clone(), setup, snapshots)?;
    tracing::info!(socket = %socket.display(), "serving");

    let mut term = signal(SignalKind::terminate())?;
    loop {
        tokio::select! {
            stream = listener.accept() => match stream {
                Ok((stream, _)) if stream.peer_cred().is_ok_and(|c| c.uid() == owner) => {
                    tokio::spawn(client::serve(stream, hub.clone()));
                }
                Ok(_) => tracing::warn!("refused a client of another user"),
                Err(err) => {
                    tracing::warn!(%err, "cannot accept a client");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            },
            _ = term.recv() => break,
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    let _ = std::fs::remove_file(socket);
    hub.stop.store(true, Ordering::Relaxed);
    let _ = tokio::task::spawn_blocking(|| ticker.join()).await;
    tracing::info!("stopped");
    Ok(())
}

fn open_store(config: &Config, paths: &Paths, demo: bool) -> Result<(Store, Option<String>)> {
    if demo || !config.history.enabled {
        return Ok((Store::in_memory()?, None));
    }
    match Store::open(&paths.state_dir.join(history::FILE)) {
        Ok(store) => {
            store.close_left_open()?;
            Ok((store, None))
        }
        Err(err) => Ok((
            Store::in_memory()?,
            Some(format!("history is kept in memory only: {err:#}")),
        )),
    }
}

fn bind(socket: &Path) -> Result<UnixListener> {
    if is_running(socket) {
        bail!(
            "another eyemon serve is already running on {}",
            socket.display()
        );
    }
    match std::fs::symlink_metadata(socket) {
        Ok(meta) if meta.file_type().is_socket() => std::fs::remove_file(socket)
            .with_context(|| format!("cannot replace {}", socket.display()))?,
        Ok(_) => bail!("{} exists and is not a socket", socket.display()),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err).with_context(|| format!("cannot read {}", socket.display())),
    }
    let listener = UnixListener::bind(socket)
        .with_context(|| format!("cannot listen on {}", socket.display()))?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

fn distro(os_release: &str) -> Value {
    let get = |key: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim_matches(['"', '\'']).to_owned())
    };
    let id = get("ID").unwrap_or_else(|| "linux".to_owned());
    let like: Vec<String> = get("ID_LIKE")
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    json!({"id": id, "like": like, "name": get("NAME").unwrap_or_else(|| "Linux".to_owned())})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
    use tokio::net::UnixStream;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    struct Peer {
        lines: Lines<BufReader<OwnedReadHalf>>,
        writer: OwnedWriteHalf,
    }

    impl Peer {
        async fn connect(socket: &Path) -> Self {
            for _ in 0..500 {
                if let Ok(stream) = UnixStream::connect(socket).await {
                    let (reader, writer) = stream.into_split();
                    let lines = BufReader::new(reader).lines();
                    return Peer { lines, writer };
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("nobody listens on {}", socket.display());
        }

        async fn next(&mut self) -> Option<Value> {
            let line = tokio::time::timeout(Duration::from_secs(10), self.lines.next_line())
                .await
                .expect("an answer in time")
                .unwrap_or_default()?;
            Some(serde_json::from_str(&line).unwrap())
        }

        async fn next_of(&mut self, kind: &str) -> Value {
            loop {
                let message = self.next().await.expect("still connected");
                if message["type"] == kind {
                    return message;
                }
            }
        }

        async fn send(&mut self, line: &str) {
            self.writer
                .write_all(format!("{line}\n").as_bytes())
                .await
                .unwrap();
        }
    }

    async fn demo(scenario: Scenario) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let path = socket.clone();
        tokio::spawn(async move {
            let paths = Paths::discover().unwrap();
            serve(Config::default(), &paths, &path, Some(scenario))
                .await
                .unwrap();
        });
        (dir, socket)
    }

    fn same_shape(path: &str, sample: &Value, got: &Value) {
        match (sample, got) {
            (Value::Object(want), Value::Object(have)) if path == ".status" => {
                assert!(!have.is_empty());
                for value in have.values() {
                    same_shape(".status.*", want.values().next().unwrap(), value);
                }
            }
            (Value::Object(want), Value::Object(have)) => {
                let keys = |o: &serde_json::Map<String, Value>| {
                    let mut keys: Vec<String> = o.keys().cloned().collect();
                    keys.sort();
                    keys
                };
                assert_eq!(keys(want), keys(have), "keys of {path}");
                for (key, value) in have {
                    same_shape(&format!("{path}.{key}"), &want[key], value);
                }
            }
            (Value::Array(want), Value::Array(have)) => {
                for value in have {
                    same_shape(&format!("{path}[]"), &want[0], value);
                }
            }
            (Value::Object(_) | Value::Array(_) | Value::Bool(_), Value::Null)
                if path != ".battery" =>
            {
                panic!("{path} is null")
            }
            (_, Value::Null) | (Value::Null, Value::Number(_)) => {}
            _ => assert_eq!(
                std::mem::discriminant(sample),
                std::mem::discriminant(got),
                "{path}: {sample} and {got}"
            ),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_state_has_the_shape_of_the_sample() {
        let sample: Value =
            serde_json::from_str(include_str!("../../../../ui/sample.json")).unwrap();
        for scenario in [Scenario::Calm, Scenario::Storm] {
            let (_dir, socket) = demo(scenario).await;
            let mut peer = Peer::connect(&socket).await;
            let hello = peer.next().await.unwrap();
            assert_eq!(
                (&hello["type"], &hello["version"]),
                (&json!("hello"), &json!(1))
            );
            assert_eq!(hello["host"], "demo");
            assert!(hello["distro"]["like"].is_array());
            let first = peer.next().await.unwrap();
            same_shape("", &sample, &first);
            let second = peer.next().await.unwrap();
            same_shape("", &sample, &second);
            let gap = second["at"].as_i64().unwrap() - first["at"].as_i64().unwrap();
            assert!((800..1500).contains(&gap), "{gap} ms");
            let apps = second["apps"].as_array().unwrap();
            assert_eq!(apps.last().unwrap()["id"], "system");
            assert!(apps.iter().all(|a| a["closable"] == false));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn bad_input_gets_an_error_and_others_go_on() {
        let (_dir, socket) = demo(Scenario::Calm).await;
        let mut bad = Peer::connect(&socket).await;
        let mut good = Peer::connect(&socket).await;
        for (line, req) in [
            ("nonsense", Value::Null),
            ("[1,2]", Value::Null),
            (r#"{"req":7,"cmd":"explode"}"#, json!(7)),
            (r#"{"req":{"a":1}}"#, Value::Null),
            ("\u{0}\u{1}", Value::Null),
        ] {
            bad.send(line).await;
            let reply = bad.next_of("reply").await;
            assert_eq!(
                (&reply["ok"], &reply["req"]),
                (&json!(false), &req),
                "{line}"
            );
            assert!(!reply["error"].as_str().unwrap().is_empty());
        }
        bad.send(&"x".repeat(100_000)).await;
        assert_eq!(bad.next_of("reply").await["ok"], false);
        while bad.next().await.is_some() {}
        good.next_of("state").await;
        good.next_of("state").await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_simulation_refuses_signals_and_rewinds() {
        let (_dir, socket) = demo(Scenario::Calm).await;
        let mut peer = Peer::connect(&socket).await;
        let first = peer.next_of("state").await;
        for cmd in ["close", "kill", "pause", "resume", "nice"] {
            for app in ["firefox", "system", "nobody"] {
                peer.send(&json!({"req": 1, "cmd": cmd, "app": app}).to_string())
                    .await;
                assert_eq!(peer.next_of("reply").await["ok"], false, "{cmd} {app}");
            }
        }
        peer.send(r#"{"req":2,"cmd":"mute","minutes":60}"#).await;
        assert_eq!(peer.next_of("reply").await["ok"], true);
        peer.next_of("state").await;
        assert_eq!(peer.next_of("state").await["muted"], true);

        let at = first["at"].as_i64().unwrap();
        for (seek, expected) in [(at as f64 + 0.5, at), (0.0, at)] {
            peer.send(&json!({"req": 3, "cmd": "seek", "at": seek}).to_string())
                .await;
            assert_eq!(peer.next_of("reply").await["ok"], true);
            for _ in 0..2 {
                let past = peer.next().await.unwrap();
                assert_eq!(
                    (&past["at"], &past["live"]),
                    (&json!(expected), &json!(false))
                );
                assert_eq!(past["cpu"], first["cpu"]);
                assert_eq!(past["apps"], first["apps"]);
            }
        }
        peer.send(r#"{"req":4,"cmd":"seek","at":null}"#).await;
        peer.next_of("reply").await;
        let now = peer.next().await.unwrap();
        assert_eq!(now["live"], true);
        assert!(now["at"].as_i64().unwrap() > at);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn questions_get_answers_of_their_own_type() {
        let (_dir, socket) = demo(Scenario::Calm).await;
        let mut peer = Peer::connect(&socket).await;
        let first = peer.next_of("state").await["at"].as_i64().unwrap();
        peer.next_of("state").await;
        let history = json!({
            "req": 5, "cmd": "history", "metric": "cpu_total",
            "from": first, "to": first + 3_600_000, "points": 60
        });
        peer.send(&history.to_string()).await;
        let answer = peer.next_of("history").await;
        assert_eq!((&answer["req"], &answer["band"]), (&json!(5), &Value::Null));
        assert_eq!(answer["metric"], "cpu_total");
        let point = answer["points"][0].as_array().unwrap();
        assert_eq!((point.len(), &point[0]), (3, &json!(first)));

        peer.send(&history.to_string().replace("cpu_total", "cpu_cores"))
            .await;
        let answer = peer.next_of("history").await;
        assert_eq!(answer["points"][0][1].as_array().unwrap().len(), 12);
        peer.send(&history.to_string().replace("cpu_total", "target:api"))
            .await;
        let answer = peer.next_of("history").await;
        assert!(answer["points"][0][1].as_f64().unwrap() > 50.0);

        for (cmd, key) in [
            ("incidents", "items"),
            ("sessions", "items"),
            ("week", "incidents"),
        ] {
            peer.send(&json!({"req": 6, "cmd": cmd}).to_string()).await;
            let answer = peer.next_of(cmd).await;
            assert_eq!(answer["req"], 6);
            assert!(answer.get(key).is_some(), "{answer}");
        }
        peer.send(r#"{"req":7,"cmd":"incident","id":99}"#).await;
        assert_eq!(peer.next_of("reply").await["ok"], false);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn close_reaches_the_app_that_was_shown() {
        use eyemon_core::apps::{Catalog, Entry, Member, group};
        use eyemon_sources::terminate::Stat;
        use std::os::unix::process::ExitStatusExt;

        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        while Stat::read(child.id()).is_none_or(|s| s.name != "sleep") {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let entry = "[Desktop Entry]\nName=Sleep\nExec=sleep\n";
        let catalog = Catalog::new(vec![Entry::parse("sleep", entry).unwrap()]);
        let member = Member {
            pid: child.id(),
            start: Stat::read(child.id()).unwrap().start,
            name: "sleep",
            cmd: "sleep 60",
            cgroup: "/app-sleep-1.scope",
            mine: true,
            ..Member::default()
        };

        let hub = Arc::new(Hub::new("test", false, Store::in_memory().unwrap()));
        let preset = eyemon_core::preset::Preset::default_preset();
        let state = wire::build(
            &eyemon_core::state::Snapshot::default(),
            &wire::Around {
                mapping: &preset.resolved_mapping().unwrap(),
                apps: &group(&[member], &[], &catalog, 1).into(),
                battery: None,
                services: Arc::from([]),
                fresh_trouble: None,
                agents: &[],
                uptime: &|_| None,
                cert_days: &|_| None,
                muted: false,
                step: Duration::from_secs(1),
            },
            None,
        );
        hub.ring().push(&state, &Default::default());
        hub.live.send_replace(Some(Arc::new(state)));
        let (ours, theirs) = UnixStream::pair().unwrap();
        tokio::spawn(client::serve(theirs, hub));
        let (reader, writer) = ours.into_split();
        let lines = BufReader::new(reader).lines();
        let mut peer = Peer { lines, writer };
        peer.next_of("state").await;

        peer.send(r#"{"cmd":"seek","at":0}"#).await;
        assert_eq!(peer.next_of("state").await["live"], false);
        peer.send(r#"{"req":1,"cmd":"close","app":"sleep"}"#).await;
        let reply = peer.next_of("reply").await;
        assert!(
            reply["error"].as_str().unwrap().contains("the past"),
            "{reply}"
        );
        assert!(child.try_wait().unwrap().is_none());

        peer.send(r#"{"cmd":"seek","at":null}"#).await;
        peer.next_of("state").await;
        peer.send(r#"{"req":2,"cmd":"close","app":"sleep"}"#).await;
        assert_eq!(
            peer.next_of("reply").await,
            json!({"type": "reply", "req": 2, "ok": true})
        );
        assert_eq!(child.wait().unwrap().signal(), Some(15));
    }

    #[test]
    fn distros() {
        let omarchy = "NAME=\"Omarchy\"\nPRETTY_NAME=\"x\"\nID=omarchy\nID_LIKE=arch\n";
        assert_eq!(
            distro(omarchy),
            json!({"id": "omarchy", "like": ["arch"], "name": "Omarchy"})
        );
        let mint = "NAME='Linux Mint'\nID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(distro(mint)["like"], json!(["ubuntu", "debian"]));
        assert_eq!(distro("")["id"], "linux");
    }

    #[tokio::test]
    async fn a_stale_socket_is_replaced_and_a_live_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e.sock");
        let first = bind(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let err = bind(&path).unwrap_err().to_string();
        assert!(err.contains("already running"), "{err}");
        drop(first);
        assert!(path.exists());
        bind(&path).unwrap();

        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "keep me").unwrap();
        assert!(bind(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
    }
}
