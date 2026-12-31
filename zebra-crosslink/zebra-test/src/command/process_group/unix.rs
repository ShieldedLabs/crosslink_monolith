//! Owned Unix process groups for test commands.
//!
//! The leader must not be reaped outside this module until the group is retired. In particular,
//! callers must not install a reaping SIGCHLD handler, SIG_IGN, or SA_NOCLDWAIT. Keeping an exited
//! leader waitable reserves its PID until cleanup, so its group ID cannot refer to another group.
//! Descendants that deliberately leave this group are outside its ownership boundary. Kernel signal
//! permissions still apply, including when descendants change credentials.

use std::{
    io,
    os::unix::process::CommandExt,
    process::{Child, Command, ExitStatus},
};

use nix::{
    errno::Errno,
    sys::signal::{kill, Signal},
    unistd::Pid,
};

#[cfg(any(target_os = "redox", target_os = "cygwin", target_os = "l4re"))]
compile_error!("owned test process groups require a native waitid API with WNOWAIT support");

/// A group whose leader's unreaped PID reserves the group ID until cleanup.
#[derive(Debug)]
pub(super) struct ProcessGroup {
    /// `None` after cleanup, even if the caller has not yet reaped the leader.
    leader: Option<Pid>,
}

/// Configure group ownership in the child before it executes the command.
pub(super) fn spawn(command: &mut Command) -> io::Result<(Child, ProcessGroup)> {
    let child = command.process_group(0).spawn()?;
    // Unix allocated a positive pid_t; Child::id converts that native value to u32.
    let leader = Pid::from_raw(child.id() as nix::libc::pid_t);
    Ok((
        child,
        ProcessGroup {
            leader: Some(leader),
        },
    ))
}

impl ProcessGroup {
    /// Kill the owned group without reaping the leader. Repeated cleanup cannot reuse its ID.
    pub(super) fn kill(&mut self, _child: &mut Child) -> io::Result<()> {
        let Some(leader) = self.leader else {
            return Ok(());
        };
        // Detect a lost ownership reservation before signalling any saved numeric ID.
        self.observe_exit(leader)?;
        self.terminate(leader)
    }

    /// Observe exit without reaping, clean up the group, then preserve the leader's actual status.
    pub(super) fn try_wait(&mut self, child: &mut Child) -> io::Result<Option<ExitStatus>> {
        let Some(leader) = self.leader else {
            // Cleanup has retired the numeric ID, so std may safely reap or return cached status.
            return child.try_wait();
        };
        if !self.observe_exit(leader)? {
            return Ok(None);
        }
        self.terminate(leader)?;
        child.wait().map(Some)
    }

    /// Preserve genuine observation failures; ECHILD also revokes permission to signal this ID.
    fn observe_exit(&mut self, leader: Pid) -> io::Result<bool> {
        match leader_exited(leader) {
            Ok(exited) => Ok(exited),
            Err(error) => {
                if error == Errno::ECHILD {
                    self.leader = None;
                }
                Err(error.into())
            }
        }
    }

    /// Signal only while the leader is still unreaped, then permanently retire the saved ID.
    fn terminate(&mut self, leader: Pid) -> io::Result<()> {
        // A spawned leader's PID is positive, so negating it selects exactly its process group.
        match kill(Pid::from_raw(-leader.as_raw()), Signal::SIGKILL) {
            Ok(()) | Err(Errno::ESRCH) => {
                // ESRCH means the owned group has no signalable members, not a cleanup failure.
                self.leader = None;
                Ok(())
            }
            // macOS answers EPERM, not ESRCH, when the group exists but none of its members can
            // take the signal: a group holding only its leader's unreaped zombie, or a leader
            // still exiting, before waitid reports it. A leader that exited by itself would fail
            // every cleanup. So on EPERM, wait a bounded time for the leader's exit to show, then
            // signal once more for any member still running. A leader that never exits leaves
            // EPERM an error, as is every other error.
            Err(Errno::EPERM) if cfg!(target_os = "macos") && leader_exits_soon(leader)? => {
                match kill(Pid::from_raw(-leader.as_raw()), Signal::SIGKILL) {
                    Ok(()) | Err(Errno::ESRCH) | Err(Errno::EPERM) => {
                        self.leader = None;
                        Ok(())
                    }
                    Err(error) => Err(error.into()),
                }
            }
            Err(error) => Err(error.into()),
        }
    }
}

/// Whether the leader's exit shows within a second, observed without reaping it.
fn leader_exits_soon(leader: Pid) -> nix::Result<bool> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        if leader_exited(leader)? {
            return Ok(true);
        }
        if std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Observe terminal presence without decoding real-time signals through nix's closed Signal enum.
#[allow(unsafe_code)]
fn leader_exited(leader: Pid) -> nix::Result<bool> {
    use nix::libc;

    let id = leader.as_raw().try_into().map_err(|_| Errno::EINVAL)?;
    // SAFETY: siginfo_t is a C data structure whose fields admit an all-zero representation.
    // Initialize it because older waitid implementations can leave it unchanged with WNOHANG.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: info is valid writable storage; P_PID selects only our unreaped child. WNOWAIT
    // preserves its PID reservation, and WEXITED requests only terminal status information.
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        )
    };
    Errno::result(result)?;
    // Successful exit observation sets si_signo to SIGCHLD; WNOHANG without exit leaves zero.
    Ok(info.si_signo != 0)
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
        time::{Duration, Instant},
    };

    use super::*;

    /// Waits, without reaping it, until the group's leader has exited.
    fn wait_for_leader_exit(leader: Pid) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !leader_exited(leader).expect("the leader is our unreaped child") {
            assert!(Instant::now() < deadline, "the leader never exited");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A leader that exits by itself leaves a group holding only its unreaped zombie. Signalling
    /// that group fails with ESRCH on Linux and EPERM on macOS, and cleanup takes either as a
    /// group with nothing left to kill.
    #[test]
    fn a_group_whose_leader_exited_by_itself_is_retired() {
        let (mut child, mut group) = spawn(Command::new("sh").args(["-c", "exit 0"])).expect("sh spawns");
        let leader = group.leader.expect("a spawned group has a leader");
        wait_for_leader_exit(leader);

        let signalled = kill(Pid::from_raw(-leader.as_raw()), Signal::SIGKILL);
        let expected = if cfg!(target_os = "macos") { Errno::EPERM } else { Errno::ESRCH };
        assert_eq!(signalled, Err(expected), "signalling a group holding only an exited leader");

        group.kill(&mut child).expect("cleanup retires a group with nothing left to kill");
        assert_eq!(group.leader, None);
        assert!(child.wait().expect("the leader reaps").success());
    }

    /// As `a_group_whose_leader_exited_by_itself_is_retired`, with a member still running after
    /// the leader exits: cleanup kills it.
    #[test]
    fn a_group_whose_leader_exited_by_itself_is_retired_control() {
        let (mut child, mut group) = spawn(
            Command::new("sh").args(["-c", "sleep 30 & echo $!; exit 0"]).stdout(Stdio::piped()),
        )
        .expect("sh spawns");
        let leader = group.leader.expect("a spawned group has a leader");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("stdout is piped"))
            .read_line(&mut line)
            .expect("sh prints the member's pid");
        let member = Pid::from_raw(line.trim().parse().expect("a pid"));
        wait_for_leader_exit(leader);

        group.kill(&mut child).expect("cleanup kills a group with a live member");
        assert_eq!(group.leader, None);
        let deadline = Instant::now() + Duration::from_secs(10);
        while kill(member, None) != Err(Errno::ESRCH) {
            assert!(Instant::now() < deadline, "the group's live member survived cleanup");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(child.wait().expect("the leader reaps").success());
    }
}
