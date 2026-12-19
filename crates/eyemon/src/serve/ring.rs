use std::collections::VecDeque;
use std::sync::Arc;

use eyemon_core::apps::App;

use super::wire::State;

const KEEP: usize = 3600;

type Apps = Arc<[App]>;

#[derive(Default)]
pub struct Ring {
    states: VecDeque<Arc<State>>,
    apps: Option<(Apps, Apps)>,
}

impl Ring {
    pub fn push(&mut self, state: &State) {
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
        }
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
