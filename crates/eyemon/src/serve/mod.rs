mod client;
mod tick;
mod wire;

use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};

use anyhow::{Context, Result, bail};
use eyemon_core::config::Config;
use eyemon_core::model::{Event as SysEvent, Severity};
use eyemon_sources::sim::Scenario;
use serde_json::{Value, json};
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{broadcast, watch};

use crate::engine::{hostname, spawn_state};
use crate::paths::Paths;
use wire::State;

const VERSION: u32 = 1;
const HISTORY_MINUTES: u32 = 5;

pub struct Hub {
    live: watch::Sender<Option<Arc<State>>>,
    clients: AtomicUsize,
    quiet: Arc<AtomicBool>,
    hello: Value,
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
    let hub = Arc::new(Hub {
        live: watch::Sender::new(None),
        clients: AtomicUsize::new(0),
        quiet: Arc::new(AtomicBool::new(true)),
        hello: json!({
            "type": "hello",
            "version": VERSION,
            "host": host,
            "distro": distro(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()),
        }),
    });
    let (events, _) = broadcast::channel::<SysEvent>(64);
    let (_preset_tx, preset_rx) = watch::channel(preset);
    let snapshots = spawn_state(
        &config,
        preset_rx,
        simulate,
        hub.quiet.clone(),
        events.clone(),
    )?;
    if let Some(note) = note {
        let _ = events.send(SysEvent::note(Severity::Warn, "eyemon", note));
    }
    tick::spawn(hub.clone(), &config, mapping, snapshots, simulate.is_some())?;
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
    tracing::info!("stopped");
    Ok(())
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
