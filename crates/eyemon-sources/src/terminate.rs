//! Asking one process to exit (SIGTERM), after it was chosen from the list.
//!
//! The list is a moment old, and pids are used again: before the signal, the
//! process must still have the name it was chosen by. A pidfd holds on to that
//! very process, so it cannot be swapped between the check and the signal.

use eyemon_core::procs::Victim;
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TerminateError {
    #[error("it has already exited")]
    Gone,
    #[error("its pid now belongs to {0}")]
    Reused(String),
    #[error("that is eyemon itself: press q")]
    Myself,
    #[error("not allowed: it belongs to another user")]
    Denied,
    #[error("{0}")]
    Os(String),
}

impl From<Errno> for TerminateError {
    fn from(e: Errno) -> Self {
        match e {
            Errno::SRCH => TerminateError::Gone,
            Errno::PERM => TerminateError::Denied,
            e => TerminateError::Os(e.to_string()),
        }
    }
}

/// Sends SIGTERM. `Ok` means it was delivered; the process may take its time,
/// or ignore it.
pub fn terminate(victim: &Victim) -> Result<(), TerminateError> {
    if victim.pid() == std::process::id() {
        return Err(TerminateError::Myself);
    }
    let pid = i32::try_from(victim.pid())
        .ok()
        .and_then(Pid::from_raw)
        .ok_or(TerminateError::Gone)?;
    let process = pidfd_open(pid, PidfdFlags::empty())?;
    // Read after the pidfd is open: if the pid changed hands before that, the
    // name shows it; if it changes later, the signal finds nobody.
    let name = name_of(victim.pid()).ok_or(TerminateError::Gone)?;
    if name != victim.name() {
        return Err(TerminateError::Reused(name));
    }
    pidfd_send_signal(&process, Signal::TERM)?;
    tracing::info!(pid = victim.pid(), name = victim.name(), "sent SIGTERM");
    Ok(())
}

/// The name of a running process as the process list has it, or `None` if it
/// is gone or a zombie.
fn name_of(pid: u32) -> Option<String> {
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    // `pid (name) state …`; the name itself may hold parentheses and spaces.
    let open = stat.iter().position(|b| *b == b'(')?;
    let close = stat.iter().rposition(|b| *b == b')')?;
    let state = stat.get(close + 2)?;
    if matches!(state, b'Z' | b'X') {
        return None;
    }
    Some(String::from_utf8_lossy(stat.get(open + 1..close)?).into_owned())
}

/// Every signal here goes to a process that the test itself started.
#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use eyemon_core::procs::{Origin, Row, choose};
    use eyemon_core::reading::{ProcInfo, Reading};

    use super::*;
    use crate::Source;
    use crate::processes::ProcessSource;

    /// Killed when the test ends, however it ends.
    struct Dummy(Child);

    impl Dummy {
        fn start(command: &mut Command) -> Self {
            Dummy(command.stdin(Stdio::piped()).spawn().unwrap())
        }

        fn sleep() -> Self {
            let dummy = Self::start(Command::new("sleep").arg("60"));
            dummy.wait_for_name("sleep");
            dummy
        }

        /// Between fork and exec a child still has our name.
        fn wait_for_name(&self, name: &str) {
            let start = Instant::now();
            while name_of(self.0.id()).as_deref() != Some(name) {
                assert!(start.elapsed() < Duration::from_secs(5), "no {name}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn is_running(&mut self) -> bool {
            self.0.try_wait().unwrap().is_none()
        }
    }

    impl Drop for Dummy {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn victim(pid: u32, name: &str) -> Victim {
        let p = ProcInfo {
            pid,
            user: String::new(),
            cpu_pct: 0.0,
            mem_bytes: 0,
            mem_pct: 0.0,
            name: name.into(),
            cmd: String::new(),
        };
        choose(&Row::from(&p), Origin::default()).unwrap()
    }

    #[test]
    fn the_chosen_process_gets_sigterm() {
        let mut dummy = Dummy::sleep();
        terminate(&victim(dummy.0.id(), "sleep")).unwrap();
        assert_eq!(dummy.0.wait().unwrap().signal(), Some(15));
    }

    #[test]
    fn another_name_under_the_pid_is_left_alone() {
        let mut dummy = Dummy::sleep();
        assert_eq!(
            terminate(&victim(dummy.0.id(), "firefox")),
            Err(TerminateError::Reused("sleep".into()))
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(dummy.is_running());
    }

    #[test]
    fn a_process_that_has_exited_is_gone() {
        let mut dummy = Dummy::sleep();
        let v = victim(dummy.0.id(), "sleep");
        dummy.0.kill().unwrap();
        // Dead but not waited for: a zombie.
        let start = Instant::now();
        while name_of(v.pid()).is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(terminate(&v), Err(TerminateError::Gone));
        dummy.0.wait().unwrap();
        assert_eq!(terminate(&v), Err(TerminateError::Gone));
    }

    #[test]
    fn eyemon_does_not_terminate_itself() {
        let me = std::process::id();
        let v = victim(me, &name_of(me).unwrap());
        assert_eq!(terminate(&v), Err(TerminateError::Myself));
    }

    /// The kernel cuts names to 15 bytes; the list and the check must agree
    /// on that, and on odd characters.
    #[test]
    fn a_row_of_the_real_list_can_be_terminated() {
        let dir = tempfile::tempdir().unwrap();
        let odd = dir.path().join("eyemon (dummy) for a test");
        std::os::unix::fs::symlink("/bin/sh", &odd).unwrap();
        // Waits for a line that never comes.
        let mut dummy = Dummy::start(Command::new(&odd).args(["-c", "read line"]));
        dummy.wait_for_name("eyemon (dummy) ");

        let mut source = ProcessSource::new(Duration::from_secs(1)).unwrap();
        let Reading::Processes(list) = source.sample().unwrap() else {
            panic!("wrong reading")
        };
        let p = list.iter().find(|p| p.pid == dummy.0.id()).unwrap();
        terminate(&choose(&Row::from(p), Origin::default()).unwrap()).unwrap();
        assert_eq!(dummy.0.wait().unwrap().signal(), Some(15));
    }
}
