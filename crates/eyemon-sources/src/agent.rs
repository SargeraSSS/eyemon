//! A machine running `eyemon-agent` (M7): one gRPC stream of reports,
//! reconnected with exponential backoff and jitter.

use std::time::{Duration, Instant};

use eyemon_core::config::AgentConfig;
use eyemon_core::reading::SourceMsg;
use eyemon_core::target::{HostReading, TargetUpdate};
use eyemon_proto::client::{connect, status_reason};
use eyemon_proto::pb::SubscribeRequest;
use tokio::sync::mpsc;

/// First and largest pause between reconnects.
pub const BACKOFF_MIN: Duration = Duration::from_secs(1);
pub const BACKOFF_MAX: Duration = Duration::from_secs(30);

/// `delay` plus up to half of it, so many clients do not reconnect in step.
pub fn with_jitter(delay: Duration, seed: u64) -> Duration {
    // xorshift: good enough to spread reconnects, no dependency needed.
    let mut x = seed | 1;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    let frac = (x % 1000) as f64 / 2000.0; // 0 .. 0.5
    delay + delay.mul_f64(frac)
}

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(7, |d| d.as_nanos() as u64)
}

/// Runs until the receiver of `tx` is dropped. `ca_pem` is the agent's
/// certificate, already read (or the reason it could not be).
pub fn spawn_agent(
    index: usize,
    cfg: AgentConfig,
    ca_pem: Result<Option<String>, String>,
    tx: mpsc::Sender<SourceMsg>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = BACKOFF_MIN;
        loop {
            let (reason, delivered) = match &ca_pem {
                Ok(ca) => session(index, &cfg, ca.as_deref(), &tx).await,
                Err(e) => (e.clone(), false),
            };
            if tx.is_closed() {
                return;
            }
            tracing::debug!(agent = %cfg.name, %reason, "agent stream ended");
            let msg = SourceMsg::Target {
                index,
                at: Instant::now(),
                update: TargetUpdate::Host(Err(reason)),
            };
            if tx.send(msg).await.is_err() {
                return;
            }
            if delivered {
                backoff = BACKOFF_MIN;
            }
            tokio::time::sleep(with_jitter(backoff, seed())).await;
            backoff = (backoff * 2).min(BACKOFF_MAX);
        }
    })
}

/// One connection. Returns why it ended and whether any report came through.
async fn session(
    index: usize,
    cfg: &AgentConfig,
    ca: Option<&str>,
    tx: &mpsc::Sender<SourceMsg>,
) -> (String, bool) {
    let mut client = match connect(&cfg.url, ca, cfg.token.trim()).await {
        Ok(c) => c,
        Err(e) => return (e, false),
    };
    let request = SubscribeRequest {
        interval_ms: (cfg.interval_s * 1000) as u32,
        top_processes: cfg.processes,
    };
    let mut stream = match client.subscribe(request).await {
        Ok(r) => r.into_inner(),
        Err(s) => return (status_reason(&s), false),
    };
    // A report that is this late means the link is dead even if TCP says not.
    let patience = Duration::from_secs(cfg.interval_s * 3 + 10);
    let mut delivered = false;
    loop {
        match tokio::time::timeout(patience, stream.message()).await {
            Ok(Ok(Some(report))) => {
                delivered = true;
                let reading: HostReading = eyemon_proto::host_reading(report);
                let msg = SourceMsg::Target {
                    index,
                    at: Instant::now(),
                    update: TargetUpdate::Host(Ok(reading)),
                };
                if tx.send(msg).await.is_err() {
                    return ("eyemon is shutting down".to_owned(), delivered);
                }
            }
            Ok(Ok(None)) => return ("the agent closed the stream".to_owned(), delivered),
            Ok(Err(s)) => return (status_reason(&s), delivered),
            Err(_) => {
                return (format!("no report for {}s", patience.as_secs()), delivered);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_adds_up_to_half() {
        for seed in 0..1000 {
            let d = with_jitter(Duration::from_secs(10), seed);
            assert!(
                d >= Duration::from_secs(10) && d <= Duration::from_secs(15),
                "{d:?}"
            );
        }
        let spread: std::collections::HashSet<_> = (0..100)
            .map(|s| with_jitter(Duration::from_secs(10), s).as_millis())
            .collect();
        assert!(spread.len() > 20, "jitter should vary");
    }

    #[tokio::test]
    async fn an_unreachable_agent_reports_why() {
        let (tx, mut rx) = mpsc::channel(4);
        let cfg = AgentConfig {
            name: "vps".into(),
            // Nothing listens on port 9 (discard) on loopback.
            url: "http://127.0.0.1:9".into(),
            token: "0123456789abcdef0123".into(),
            ca: None,
            interval_s: 1,
            processes: 0,
        };
        let task = spawn_agent(0, cfg, Ok(None), tx);
        match rx.recv().await.unwrap() {
            SourceMsg::Target {
                update: TargetUpdate::Host(Err(reason)),
                ..
            } => assert_eq!(reason, "connection refused"),
            other => panic!("unexpected {other:?}"),
        }
        task.abort();
    }

    #[tokio::test]
    async fn an_unreadable_certificate_is_the_reason() {
        let (tx, mut rx) = mpsc::channel(4);
        let cfg = AgentConfig {
            name: "vps".into(),
            url: "https://127.0.0.1:9".into(),
            token: "0123456789abcdef0123".into(),
            ca: Some("/nope.pem".into()),
            interval_s: 1,
            processes: 0,
        };
        let task = spawn_agent(0, cfg, Err("cannot read /nope.pem".into()), tx);
        match rx.recv().await.unwrap() {
            SourceMsg::Target {
                update: TargetUpdate::Host(Err(reason)),
                ..
            } => assert_eq!(reason, "cannot read /nope.pem"),
            other => panic!("unexpected {other:?}"),
        }
        task.abort();
    }
}
