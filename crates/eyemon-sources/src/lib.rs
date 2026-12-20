//! Metric sources for eyemon: local system (sysinfo, hwmon, NVML, zram)
//! and, after the MVP, remote ones (node_exporter, the eyemon agent).
//!
//! A [`Source`] is synchronous: its calls may block (sysinfo, NVML, sysfs), so
//! every source runs on its own thread via [`spawn`]. The runner restarts a
//! failing source with exponential backoff and reports everything as
//! [`SourceMsg`]s.

pub mod agent;
pub mod apps;
pub mod audio;
pub mod battery;
pub mod cert;
pub mod gpu;
pub mod processes;
pub mod prom;
pub mod remote;
pub mod sensors;
pub mod services;
pub mod sim;
pub mod system;
pub mod terminate;
pub mod zram;

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use eyemon_core::reading::{Reading, SourceId, SourceMsg};
use tokio::sync::mpsc;

/// How long to wait before retrying a source that is unavailable on this machine.
pub const UNAVAILABLE_RETRY: Duration = Duration::from_secs(30);
/// Upper bound for the restart backoff of a failing source.
pub const MAX_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// The source cannot work here (no driver, no sensor). Not worth an alarm.
    Unavailable(String),
    /// Something broke; the runner retries with backoff.
    Failed(String),
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceError::Unavailable(r) => write!(f, "unavailable: {r}"),
            SourceError::Failed(e) => write!(f, "failed: {e}"),
        }
    }
}

impl std::error::Error for SourceError {}

pub trait Source: Send {
    fn id(&self) -> SourceId;
    /// How often to call [`Source::sample`].
    fn interval(&self) -> Duration;
    fn sample(&mut self) -> Result<Reading, SourceError>;
}

/// Builds a source; called again after a failure.
pub type Factory = Box<dyn FnMut() -> Result<Box<dyn Source>, SourceError> + Send>;

/// Runs a source on its own thread until the receiver of `tx` is dropped.
pub fn spawn(
    id: SourceId,
    mut factory: Factory,
    tx: mpsc::Sender<SourceMsg>,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new()
        .name(format!("eyemon-{id}"))
        .spawn(move || {
            let mut source: Option<Box<dyn Source>> = None;
            let mut backoff = Duration::from_secs(1);
            loop {
                let started = Instant::now();
                let result = match source.as_mut() {
                    Some(s) => s.sample(),
                    None => factory().and_then(|mut s| {
                        let first = s.sample();
                        source = Some(s);
                        first
                    }),
                };
                let (msg, sleep) = match result {
                    Ok(reading) => {
                        backoff = Duration::from_secs(1);
                        let interval = source
                            .as_ref()
                            .map_or(Duration::from_secs(1), |s| s.interval());
                        let msg = SourceMsg::Sample {
                            source: id,
                            at: Instant::now(),
                            reading,
                        };
                        (msg, interval.saturating_sub(started.elapsed()))
                    }
                    Err(SourceError::Unavailable(reason)) => {
                        source = None;
                        (
                            SourceMsg::Unavailable {
                                source: id,
                                at: Instant::now(),
                                reason,
                            },
                            UNAVAILABLE_RETRY,
                        )
                    }
                    Err(SourceError::Failed(error)) => {
                        tracing::warn!(source = %id, %error, retry_in = ?backoff, "source failed");
                        source = None;
                        let sleep = backoff;
                        backoff = (backoff * 2).min(MAX_BACKOFF);
                        (
                            SourceMsg::Failed {
                                source: id,
                                at: Instant::now(),
                                error,
                            },
                            sleep,
                        )
                    }
                };
                if tx.blocking_send(msg).is_err() {
                    break; // The monitor is shutting down.
                }
                std::thread::sleep(sleep);
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eyemon_core::reading::ZramReading;
    use std::sync::{Arc, Mutex};

    struct Flaky {
        calls: Arc<Mutex<u32>>,
    }

    impl Source for Flaky {
        fn id(&self) -> SourceId {
            SourceId::Zram
        }
        fn interval(&self) -> Duration {
            Duration::from_millis(1)
        }
        fn sample(&mut self) -> Result<Reading, SourceError> {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            if *calls == 2 {
                Err(SourceError::Failed("boom".into()))
            } else {
                Ok(Reading::Zram(ZramReading::default()))
            }
        }
    }

    #[test]
    fn runner_reports_failures_and_restarts() {
        let calls = Arc::new(Mutex::new(0));
        let built = Arc::new(Mutex::new(0));
        let (c, b) = (calls.clone(), built.clone());
        let factory: Factory = Box::new(move || {
            *b.lock().unwrap() += 1;
            Ok(Box::new(Flaky { calls: c.clone() }) as Box<dyn Source>)
        });
        let (tx, mut rx) = mpsc::channel(16);
        let handle = spawn(SourceId::Zram, factory, tx).unwrap();

        let kinds: Vec<&str> = (0..3)
            .map(|_| match rx.blocking_recv().unwrap() {
                SourceMsg::Sample { .. } => "sample",
                SourceMsg::Failed { .. } => "failed",
                SourceMsg::Unavailable { .. } => "unavailable",
                SourceMsg::Target { .. } => "target",
            })
            .collect();
        assert_eq!(kinds, ["sample", "failed", "sample"]);
        assert_eq!(
            *built.lock().unwrap(),
            2,
            "the source is rebuilt after a failure"
        );
        drop(rx);
        handle.join().unwrap();
    }

    #[test]
    fn unavailable_factory_is_reported() {
        let factory: Factory = Box::new(|| Err(SourceError::Unavailable("no driver".into())));
        let (tx, mut rx) = mpsc::channel(4);
        let _handle = spawn(SourceId::Gpu, factory, tx).unwrap();
        match rx.blocking_recv().unwrap() {
            SourceMsg::Unavailable { reason, .. } => assert_eq!(reason, "no driver"),
            other => panic!("unexpected {other:?}"),
        }
    }
}
