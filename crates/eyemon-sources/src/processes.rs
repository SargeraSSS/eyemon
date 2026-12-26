//! Process list via sysinfo.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eyemon_core::reading::{ProcInfo, Reading, SourceId};
use sysinfo::{
    ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, ThreadKind, UpdateKind, Users,
};

use crate::{Source, SourceError};

pub struct ProcessSource {
    sys: System,
    users: Users,
    interval: Duration,
    /// While set (the UI is in eco mode), sample half as often.
    slow: Option<Arc<AtomicBool>>,
}

impl ProcessSource {
    pub fn new(interval: Duration) -> Result<Self, SourceError> {
        let fail = |e: sysinfo::Error| SourceError::Failed(e.to_string());
        let mut sys = System::new().map_err(fail)?;
        sys.refresh_memory();
        // Prime CPU counters: process CPU usage is a difference between two refreshes.
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind());
        Ok(ProcessSource {
            sys,
            users: Users::new_with_refreshed_list().map_err(fail)?,
            interval,
            slow: None,
        })
    }

    /// Samples half as often while `flag` is set. Reading ~350 processes is the
    /// most expensive thing eyemon does, and a busy machine needs it least.
    pub fn slow_down_when(mut self, flag: Arc<AtomicBool>) -> Self {
        self.slow = Some(flag);
        self
    }
}

fn refresh_kind() -> ProcessRefreshKind {
    // Without tasks: walking /proc/PID/task for every process (all threads) is
    // the expensive part of a refresh, and threads are not shown anyway.
    ProcessRefreshKind::nothing()
        .without_tasks()
        .with_cpu()
        .with_memory()
        .with_user(UpdateKind::OnlyIfNotSet)
        .with_cmd(UpdateKind::OnlyIfNotSet)
}

impl Source for ProcessSource {
    fn id(&self) -> SourceId {
        SourceId::Processes
    }

    fn interval(&self) -> Duration {
        match &self.slow {
            Some(flag) if flag.load(Ordering::Relaxed) => self.interval * 2,
            _ => self.interval,
        }
    }

    fn sample(&mut self) -> Result<Reading, SourceError> {
        self.sys.refresh_memory();
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind());
        let total = self.sys.total_memory().max(1) as f64;
        let mut list: Vec<ProcInfo> = self
            .sys
            .processes()
            .values()
            // sysinfo lists user threads as processes on Linux; ps does not.
            .filter(|p| p.thread_kind() != Some(ThreadKind::Userland))
            .map(|p| {
                let name = p.name().to_string_lossy().into_owned();
                let cmd = p
                    .cmd()
                    .iter()
                    .map(|a| a.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ");
                let user = p
                    .user_id()
                    .and_then(|uid| self.users.get_user_by_id(uid))
                    .map_or_else(|| "?".to_owned(), |u| u.name().to_owned());
                ProcInfo {
                    pid: p.pid().as_u32(),
                    user,
                    cpu_pct: p.cpu_usage(),
                    mem_bytes: p.memory(),
                    mem_pct: (p.memory() as f64 / total * 100.0) as f32,
                    cmd: if cmd.is_empty() { name.clone() } else { cmd },
                    name,
                    parent: p.parent().map_or(0, |pid| pid.as_u32()),
                    started: p.start_time(),
                    stopped: p.status() == ProcessStatus::Stop,
                }
            })
            .collect();
        list.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct).then(a.pid.cmp(&b.pid)));
        Ok(Reading::Processes(Arc::from(list)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_this_process() {
        let mut s = ProcessSource::new(Duration::from_secs(1)).unwrap();
        let Reading::Processes(list) = s.sample().unwrap() else {
            panic!("wrong reading")
        };
        let me = std::process::id();
        let found = list
            .iter()
            .find(|p| p.pid == me)
            .expect("own process listed");
        assert!(found.mem_bytes > 0);
        assert_ne!(found.user, "?");
    }
}
