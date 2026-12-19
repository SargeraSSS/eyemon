use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use eyemon_core::apps::App;
use eyemon_core::model::MetricId;

use super::wire::State;

const KEEP: usize = 3600;

type Apps = Arc<[App]>;
type Values = [f32; MetricId::ALL.len()];

#[derive(Default)]
pub struct Ring {
    states: VecDeque<Arc<State>>,
    values: VecDeque<Values>,
    apps: Option<(Apps, Apps)>,
}

impl Ring {
    pub fn push(&mut self, state: &State, values: &BTreeMap<MetricId, f32>) {
        let apps = match &self.apps {
            Some((seen, kept)) if Arc::ptr_eq(seen, &state.apps) => kept.clone(),
            _ => {
                let last = self.apps.as_ref().map(|(_, kept)| kept);
                let kept: Apps = state.apps.iter().map(|a| forget(a, last)).collect();
                self.apps = Some((state.apps.clone(), kept.clone()));
                kept
            }
        };
        if self.states.len() == KEEP {
            self.states.pop_front();
            self.values.pop_front();
        }
        self.values
            .push_back(MetricId::ALL.map(|m| values.get(&m).copied().unwrap_or(f32::NAN)));
        self.states.push_back(Arc::new(State {
            live: false,
            apps,
            ..state.clone()
        }));
    }

    pub fn at(&self, at: i64) -> Option<Arc<State>> {
        let next = self.states.partition_point(|s| s.at <= at);
        self.states.get(next.saturating_sub(1)).cloned()
    }
}

impl Ring {
    pub fn start(&self) -> Option<i64> {
        self.states.front().map(|s| s.at)
    }

    pub fn cores(&self, from: i64, to: i64, bucket: i64) -> Vec<(i64, Vec<u8>)> {
        let mut out: Vec<(i64, Vec<u32>, u32)> = Vec::new();
        for s in self.states.iter().filter(|s| (from..to).contains(&s.at)) {
            let at = from + (s.at - from) / bucket * bucket;
            match out
                .last_mut()
                .filter(|(last, sum, _)| *last == at && sum.len() == s.cpu.cores.len())
            {
                Some((_, sum, n)) => {
                    for (sum, core) in sum.iter_mut().zip(s.cpu.cores.iter()) {
                        *sum += u32::from(*core);
                    }
                    *n += 1;
                }
                None => out.push((at, s.cpu.cores.iter().map(|c| u32::from(*c)).collect(), 1)),
            }
        }
        out.into_iter()
            .map(|(at, sum, n)| (at, sum.iter().map(|s| (s / n) as u8).collect()))
            .collect()
    }

    pub fn metric(&self, metric: MetricId, from: i64, to: i64) -> Vec<(i64, f64)> {
        let i = MetricId::ALL.iter().position(|m| *m == metric);
        self.pick(from, to, |_, values| {
            values[i?].is_finite().then_some(values[i?])
        })
    }

    pub fn latency(&self, target: &str, from: i64, to: i64) -> Vec<(i64, f64)> {
        self.pick(from, to, |state, _| {
            state
                .targets
                .iter()
                .find(|t| *t.name == *target)?
                .latency_ms
        })
    }

    fn pick(
        &self,
        from: i64,
        to: i64,
        value: impl Fn(&State, &Values) -> Option<f32>,
    ) -> Vec<(i64, f64)> {
        self.states
            .iter()
            .zip(&self.values)
            .filter(|(s, _)| (from..to).contains(&s.at))
            .filter_map(|(s, v)| Some((s.at, f64::from(value(s, v)?))))
            .collect()
    }
}

fn forget(app: &App, last: Option<&Apps>) -> App {
    let same = last.and_then(|l| l.iter().find(|a| a.id == app.id && a.name == app.name));
    let known = same.unwrap_or(app);
    App {
        id: known.id.clone(),
        name: known.name.clone(),
        icon: known.icon.clone(),
        members: Arc::from([]),
        ..app.clone()
    }
}
