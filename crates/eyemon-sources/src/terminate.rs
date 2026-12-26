use std::os::fd::OwnedFd;

use eyemon_core::apps::{Victim, is_protected};
use rustix::io::Errno;
use rustix::process::{
    Pid, PidfdFlags, Signal, getpriority_process, pidfd_open, pidfd_send_signal,
    setpriority_process,
};

const LOW_PRIORITY: i32 = 10;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TerminateError {
    #[error("it has already exited")]
    Gone,
    #[error("its pid now belongs to {0}")]
    Reused(String),
    #[error("the system cannot run without it")]
    Vital,
    #[error("not allowed: it belongs to another user")]
    Denied,
    #[error("{0}")]
    Os(String),
}

impl From<Errno> for TerminateError {
    fn from(e: Errno) -> Self {
        match e {
            Errno::SRCH => TerminateError::Gone,
            Errno::PERM | Errno::ACCESS => TerminateError::Denied,
            e => TerminateError::Os(e.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Close,
    Kill,
    Pause,
    Resume,
    Nice,
}

pub fn act(victims: &[Victim], action: Action) -> Result<(), TerminateError> {
    let whole = action != Action::Close || victims.iter().all(Victim::helper);
    let mut reached = false;
    let mut problem = None;
    for v in victims.iter().filter(|v| whole || !v.helper()) {
        match one(v, action) {
            Ok(()) => reached = true,
            Err(TerminateError::Gone) => {}
            Err(e) => problem = Some(e),
        }
    }
    tracing::info!(
        ?action,
        processes = victims.len(),
        reached,
        ?problem,
        "app command"
    );
    match problem {
        Some(e) => Err(e),
        None if reached => Ok(()),
        None => Err(TerminateError::Gone),
    }
}

fn one(victim: &Victim, action: Action) -> Result<(), TerminateError> {
    let process = hold(victim)?;
    let send = |signal| pidfd_send_signal(&process, signal);
    match action {
        Action::Close => {
            send(Signal::TERM)?;
            send(Signal::CONT)?;
        }
        Action::Kill => send(Signal::KILL)?,
        Action::Pause => send(Signal::STOP)?,
        Action::Resume => send(Signal::CONT)?,
        Action::Nice => lower_priority(victim.pid())?,
    }
    Ok(())
}

fn hold(victim: &Victim) -> Result<OwnedFd, TerminateError> {
    if victim.pid() == std::process::id() || victim.pid() <= 2 || is_protected(victim.name()) {
        return Err(TerminateError::Vital);
    }
    let pid = i32::try_from(victim.pid())
        .ok()
        .and_then(Pid::from_raw)
        .ok_or(TerminateError::Gone)?;
    let process = pidfd_open(pid, PidfdFlags::empty())?;
    let now = Stat::read(victim.pid()).ok_or(TerminateError::Gone)?;
    if now.name != victim.name() || now.start != victim.start() {
        return Err(TerminateError::Reused(now.name));
    }
    Ok(process)
}

fn lower_priority(pid: u32) -> Result<(), TerminateError> {
    let threads =
        std::fs::read_dir(format!("/proc/{pid}/task")).map_err(|_| TerminateError::Gone)?;
    let ids = threads
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .filter_map(Pid::from_raw);
    for thread in ids {
        if getpriority_process(Some(thread)).is_ok_and(|now| now >= LOW_PRIORITY) {
            continue;
        }
        match setpriority_process(Some(thread), LOW_PRIORITY) {
            Ok(()) | Err(Errno::SRCH) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub name: String,
    pub start: u64,
}

impl Stat {
    pub fn read(pid: u32) -> Option<Self> {
        let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        let open = stat.iter().position(|b| *b == b'(')?;
        let close = stat.iter().rposition(|b| *b == b')')?;
        let rest = std::str::from_utf8(stat.get(close + 2..)?).ok()?;
        let mut fields = rest.split(' ');
        if matches!(fields.next()?, "Z" | "X") {
            return None;
        }
        Some(Stat {
            name: String::from_utf8_lossy(stat.get(open + 1..close)?).into_owned(),
            start: fields.nth(18)?.parse().ok()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use eyemon_core::apps::{Catalog, Entry, Kind, Member, group};

    use super::*;

    struct Dummy(Child);

    impl Dummy {
        fn start(command: &mut Command) -> Self {
            Dummy(command.stdin(Stdio::piped()).spawn().unwrap())
        }

        fn sleep() -> Self {
            let dummy = Self::start(Command::new("sleep").arg("60"));
            dummy.wait_for(|s| s.contains("(sleep)"));
            dummy
        }

        fn wait_for(&self, ready: impl Fn(&str) -> bool) {
            let start = Instant::now();
            let stat = || std::fs::read_to_string(format!("/proc/{}/stat", self.0.id())).unwrap();
            while !ready(&stat()) {
                assert!(start.elapsed() < Duration::from_secs(5), "{}", stat());
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn is_running(&mut self) -> bool {
            std::thread::sleep(Duration::from_millis(50));
            self.0.try_wait().unwrap().is_none()
        }

        fn victim(&self) -> Victim {
            let stat = Stat::read(self.0.id()).unwrap();
            victims(&[(self.0.id(), &stat.name, stat.start, "")]).remove(0)
        }
    }

    impl Drop for Dummy {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn victims(procs: &[(u32, &str, u64, &str)]) -> Vec<Victim> {
        let catalog = Catalog::new(vec![Entry {
            id: "x".into(),
            name: "x".into(),
            icon: String::new(),
            exec: "x".into(),
            plain: true,
            wm_class: None,
            hidden: false,
            kind: Kind::App,
        }]);
        let members: Vec<Member> = procs
            .iter()
            .map(|(pid, name, start, cmd)| Member {
                pid: *pid,
                start: *start,
                name: if is_protected(name) { "x" } else { name },
                cmd,
                cgroup: "/app-x-1.scope",
                mine: true,
                ..Member::default()
            })
            .collect();
        let apps = group(&members, &[], &catalog, 1);
        let app = apps.iter().find(|a| &*a.id == "x").unwrap();
        app.members.to_vec()
    }

    #[test]
    fn close_asks_and_kill_does_not() {
        let mut dummy = Dummy::sleep();
        act(&[dummy.victim()], Action::Close).unwrap();
        assert_eq!(dummy.0.wait().unwrap().signal(), Some(15));

        let mut stubborn =
            Dummy::start(Command::new("sh").args(["-c", "trap '' TERM; echo; read line"]));
        stubborn.wait_for(|s| s.contains("(sh) S"));
        std::thread::sleep(Duration::from_millis(100));
        act(&[stubborn.victim()], Action::Close).unwrap();
        assert!(stubborn.is_running());
        act(&[stubborn.victim()], Action::Kill).unwrap();
        assert_eq!(stubborn.0.wait().unwrap().signal(), Some(9));
    }

    #[test]
    fn a_paused_app_can_be_resumed_and_closed() {
        let mut dummy = Dummy::sleep();
        let victim = [dummy.victim()];
        act(&victim, Action::Pause).unwrap();
        dummy.wait_for(|s| s.contains("(sleep) T"));
        act(&victim, Action::Resume).unwrap();
        dummy.wait_for(|s| s.contains("(sleep) S"));
        act(&victim, Action::Pause).unwrap();
        act(&victim, Action::Close).unwrap();
        assert_eq!(dummy.0.wait().unwrap().signal(), Some(15));
    }

    #[test]
    fn nice_lowers_the_priority() {
        let dummy = Dummy::sleep();
        act(&[dummy.victim()], Action::Nice).unwrap();
        let pid = Pid::from_raw(dummy.0.id() as i32);
        assert!(getpriority_process(pid).unwrap() >= LOW_PRIORITY);
    }

    #[test]
    fn helpers_are_left_to_their_app() {
        let (main, helper) = (Dummy::sleep(), Dummy::sleep());
        let of = |d: &Dummy, cmd: &'static str| {
            let start = Stat::read(d.0.id()).unwrap().start;
            victims(&[(d.0.id(), "sleep", start, cmd)]).remove(0)
        };
        let all = [of(&main, "x"), of(&helper, "x --type=gpu")];
        act(&all, Action::Close).unwrap();
        let (mut main, mut helper) = (main, helper);
        assert_eq!(main.0.wait().unwrap().signal(), Some(15));
        assert!(helper.is_running());
        act(&all[1..], Action::Close).unwrap();
        assert_eq!(helper.0.wait().unwrap().signal(), Some(15));
    }

    #[test]
    fn another_process_under_the_pid_is_left_alone() {
        let mut dummy = Dummy::sleep();
        let pid = dummy.0.id();
        let start = Stat::read(pid).unwrap().start;
        let reused = Err(TerminateError::Reused("sleep".into()));
        for (name, start) in [("firefox", start), ("sleep", start + 1)] {
            let old = victims(&[(pid, name, start, "")]);
            for action in [Action::Close, Action::Kill, Action::Nice] {
                assert_eq!(act(&old, action), reused);
            }
        }
        assert!(dummy.is_running());
    }

    #[test]
    fn a_process_that_has_exited_is_gone() {
        let mut dummy = Dummy::sleep();
        let victim = [dummy.victim()];
        dummy.0.kill().unwrap();
        dummy.wait_for(|s| s.contains("(sleep) Z"));
        assert_eq!(act(&victim, Action::Close), Err(TerminateError::Gone));
        dummy.0.wait().unwrap();
        assert_eq!(act(&victim, Action::Kill), Err(TerminateError::Gone));
    }

    #[test]
    fn eyemon_does_not_signal_itself_or_init() {
        let me = Stat::read(std::process::id()).unwrap();
        for v in [
            (std::process::id(), &*me.name, me.start, ""),
            (1, "a", 0, ""),
        ] {
            assert_eq!(
                act(&victims(&[v]), Action::Kill),
                Err(TerminateError::Vital)
            );
        }
    }
}
