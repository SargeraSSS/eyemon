use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use anyhow::Context;
use eyemon_core::apps::{Origin, choose};
use eyemon_sources::terminate::{Action, act};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;

use super::Hub;
use super::past;
use super::wire::{State, unix_ms};

const MAX_LINE: usize = 4096;
const MAX_CLIENTS: usize = 32;
const PATIENCE: Duration = Duration::from_secs(2);

pub async fn serve(stream: UnixStream, hub: Arc<Hub>) {
    let others = hub.clients.fetch_add(1, Ordering::Relaxed);
    if others < MAX_CLIENTS {
        let (mut reader, writer) = stream.into_split();
        let mut client = Client {
            writer,
            shown: None,
            seek: None,
        };
        match client.run(&mut reader, &hub).await {
            Ok(()) => {}
            Err(err) => tracing::debug!(%err, "client dropped"),
        }
    }
    hub.clients.fetch_sub(1, Ordering::Relaxed);
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
enum Command {
    Close {
        app: String,
    },
    Kill {
        app: String,
    },
    Pause {
        app: String,
    },
    Resume {
        app: String,
    },
    Nice {
        app: String,
    },
    Mute {
        minutes: f64,
    },
    Seek {
        at: Option<f64>,
    },
    History {
        metric: String,
        from: f64,
        to: f64,
        points: Option<f64>,
    },
    Incidents,
    Incident {
        id: i64,
    },
    Sessions,
    Week,
}

fn look_up(hub: &Hub, question: &Command) -> anyhow::Result<Value> {
    let now = unix_ms(SystemTime::now());
    Ok(match question {
        Command::History {
            metric,
            from,
            to,
            points,
        } => {
            let mut answer = past::history(hub, metric, *from, *to, *points, now)?;
            answer["type"] = "history".into();
            answer["metric"] = metric.as_str().into();
            answer
        }
        Command::Incidents => json!({"type": "incidents", "items": hub.store().incidents()?}),
        Command::Incident { id } => {
            let (item, states) = hub.store().incident(*id)?.context("no such incident")?;
            json!({"type": "incident", "item": item, "states": states})
        }
        Command::Sessions => json!({"type": "sessions", "items": hub.store().sessions()?}),
        Command::Week => {
            let mut answer = serde_json::to_value(hub.store().week(now / 1000)?)?;
            answer["type"] = "week".into();
            answer
        }
        _ => anyhow::bail!("not a question"),
    })
}

struct Client {
    writer: OwnedWriteHalf,
    shown: Option<Arc<State>>,
    seek: Option<i64>,
}

impl Client {
    async fn run(
        &mut self,
        reader: &mut (impl AsyncReadExt + Unpin),
        hub: &Arc<Hub>,
    ) -> io::Result<()> {
        self.send(&hub.hello).await?;
        let mut live = hub.live.subscribe();
        live.mark_changed();
        let mut pending = Vec::new();
        loop {
            tokio::select! {
                changed = live.changed() => {
                    changed.map_err(io::Error::other)?;
                    live.borrow_and_update();
                    self.show(hub).await?;
                }
                read = reader.read_buf(&mut pending) => {
                    if read? == 0 {
                        return Ok(());
                    }
                    while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=end).collect();
                        if line.len() > MAX_LINE {
                            return self.refuse_long_line().await;
                        }
                        if !line.trim_ascii().is_empty() {
                            self.answer(&line, hub).await?;
                        }
                    }
                    if pending.len() > MAX_LINE {
                        return self.refuse_long_line().await;
                    }
                }
            }
        }
    }

    async fn refuse_long_line(&mut self) -> io::Result<()> {
        self.reply(&Value::Null, Err("the line is too long".to_owned()))
            .await
    }

    async fn answer(&mut self, line: &[u8], hub: &Arc<Hub>) -> io::Result<()> {
        let value: Value = match serde_json::from_slice(line) {
            Ok(value) => value,
            Err(err) => {
                return self
                    .reply(&Value::Null, Err(format!("not JSON: {err}")))
                    .await;
            }
        };
        let req = value
            .get("req")
            .filter(|r| r.is_number())
            .cloned()
            .unwrap_or_default();
        match serde_json::from_value::<Command>(value) {
            Ok(command) => self.obey(&req, command, hub).await,
            Err(err) => self.reply(&req, Err(err.to_string())).await,
        }
    }

    async fn obey(&mut self, req: &Value, command: Command, hub: &Arc<Hub>) -> io::Result<()> {
        let result = match command {
            Command::Close { app } => self.signal(&app, Action::Close, hub),
            Command::Kill { app } => self.signal(&app, Action::Kill, hub),
            Command::Pause { app } => self.signal(&app, Action::Pause, hub),
            Command::Resume { app } => self.signal(&app, Action::Resume, hub),
            Command::Nice { app } => self.signal(&app, Action::Nice, hub),
            Command::Mute { minutes } => {
                hub.mute(minutes);
                Ok(())
            }
            Command::Seek { at } => {
                self.seek = at.map(|at| at as i64);
                self.reply(req, Ok(())).await?;
                return self.show(hub).await;
            }
            question => {
                let hub = hub.clone();
                let answer = tokio::task::spawn_blocking(move || look_up(&hub, &question))
                    .await
                    .map_err(io::Error::other)?;
                match answer {
                    Ok(mut answer) => {
                        answer["req"] = req.clone();
                        return self.send(&answer).await;
                    }
                    Err(err) => Err(format!("{err:#}")),
                }
            }
        };
        self.reply(req, result).await
    }

    fn signal(&self, app: &str, action: Action, hub: &Hub) -> Result<(), String> {
        let shown = self.shown.as_ref().ok_or("nothing was shown yet")?;
        let origin = Origin {
            demo: hub.demo,
            rewound: !shown.live,
        };
        let app = shown
            .apps
            .iter()
            .find(|a| *a.id == *app)
            .ok_or("no such app")?;
        let victims = choose(app, origin).map_err(|e| e.to_string())?;
        act(victims, action).map_err(|e| e.to_string())
    }

    async fn show(&mut self, hub: &Hub) -> io::Result<()> {
        let state = match self.seek {
            Some(at) => hub.ring().at(at),
            None => hub.live.borrow().clone(),
        };
        if let Some(state) = state {
            self.send(&*state).await?;
            self.shown = Some(state);
        }
        Ok(())
    }

    async fn reply(&mut self, req: &Value, result: Result<(), String>) -> io::Result<()> {
        self.send(&match result {
            Ok(()) => json!({"type": "reply", "req": req, "ok": true}),
            Err(error) => json!({"type": "reply", "req": req, "ok": false, "error": error}),
        })
        .await
    }

    async fn send(&mut self, message: &impl Serialize) -> io::Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        tokio::time::timeout(PATIENCE, self.writer.write_all(&line)).await?
    }
}
