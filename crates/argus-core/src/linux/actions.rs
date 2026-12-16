//! Process actions on Linux: ending, priority, suspend and resume.
//!
//! Every action names a process instance by PID and creation time. The PID is
//! pinned with a pidfd before the creation time is checked, so a PID reused in
//! between is never signalled.

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use super::process::{PF_KTHREAD, create_offset_ms, parse_stat};
use super::procfs::{self, boot_time_ms, clock_ticks};
use crate::actions::{ActionError, Priority};
use crate::identity::ProcessBirthMs;

fn last_error() -> ActionError {
    match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::EPERM | libc::EACCES) => ActionError::AccessDenied,
        Some(libc::ESRCH) => ActionError::NotFound,
        _ => ActionError::Failed,
    }
}

/// A verified process instance, held by a pidfd.
struct Instance {
    fd: OwnedFd,
    kernel_thread: bool,
}

fn open_instance(pid: u32, create_time: ProcessBirthMs) -> Result<Instance, ActionError> {
    if create_time.is_pending() || pid == 0 {
        return Err(ActionError::NotFound);
    }
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::c_int, 0) };
    if raw < 0 {
        return Err(last_error());
    }
    // SAFETY: the call returned a new descriptor that nothing else owns.
    let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    let mut buf = Vec::new();
    if !procfs::read_small(&format!("/proc/{pid}/stat"), &mut buf) {
        return Err(ActionError::NotFound);
    }
    let stat = parse_stat(&buf).ok_or(ActionError::NotFound)?;
    let actual = boot_time_ms() + create_offset_ms(stat.start_ticks, clock_ticks());
    if actual != create_time.raw() {
        return Err(ActionError::NotFound);
    }
    Ok(Instance {
        fd,
        kernel_thread: stat.flags & PF_KTHREAD != 0,
    })
}

impl Instance {
    fn signal(&self, signal: libc::c_int) -> Result<(), ActionError> {
        let result = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.fd.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        if result < 0 {
            Err(last_error())
        } else {
            Ok(())
        }
    }

    /// Whether the process has exited, within `wait`.
    fn exited_within(&self, wait: Duration) -> bool {
        let mut poll = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = wait.as_millis().min(i32::MAX as u128) as libc::c_int;
        unsafe { libc::poll(&mut poll, 1, ms) > 0 }
    }
}

/// Init and Argus itself are never ended.
fn refused(pid: u32) -> bool {
    pid <= 1 || pid == std::process::id()
}

/// Kills the process instance identified by `pid` + `create_time`.
pub fn terminate(
    pid: u32,
    create_time: ProcessBirthMs,
    allow_critical: bool,
) -> Result<(), ActionError> {
    if refused(pid) {
        return Err(ActionError::Refused);
    }
    let instance = open_instance(pid, create_time)?;
    // Kernel threads ignore signals; asking is what "critical" means here.
    if instance.kernel_thread && !allow_critical {
        return Err(ActionError::Critical);
    }
    instance.signal(libc::SIGKILL)
}

/// Like [`terminate`]; Linux logs nothing for a denied signal, so the two agree.
pub fn terminate_quiet_denied(
    pid: u32,
    create_time: ProcessBirthMs,
    allow_critical: bool,
) -> Result<(), ActionError> {
    terminate(pid, create_time, allow_critical)
}

/// Kills the instances and waits up to `wait` for them to be gone; returns how
/// many were ended.
pub fn end_and_wait(targets: &[(u32, ProcessBirthMs)], wait: Duration) -> usize {
    let ended: Vec<Instance> = targets
        .iter()
        .filter(|&&(pid, _)| !refused(pid))
        .filter_map(|&(pid, create_time)| {
            let instance = open_instance(pid, create_time).ok()?;
            if instance.kernel_thread {
                return None;
            }
            instance.signal(libc::SIGKILL).ok()?;
            Some(instance)
        })
        .collect();
    let deadline = Instant::now() + wait;
    for instance in &ended {
        instance.exited_within(deadline.saturating_duration_since(Instant::now()));
    }
    ended.len()
}

fn nice_of(priority: Priority) -> libc::c_int {
    match priority {
        Priority::Idle => 19,
        Priority::BelowNormal => 10,
        Priority::Normal => 0,
        Priority::AboveNormal => -5,
        Priority::High => -10,
        Priority::Realtime => -20,
    }
}

fn priority_of(nice: i32) -> Priority {
    match nice {
        i32::MIN..=-10 => Priority::High,
        -9..=-1 => Priority::AboveNormal,
        0 => Priority::Normal,
        1..=14 => Priority::BelowNormal,
        _ => Priority::Idle,
    }
}

/// Sets the nice value of every thread of the instance (the kernel keeps one
/// per thread) and returns the class it ended up with: without the privilege
/// to lower the value, raising the priority is refused. "Realtime" is the
/// strongest nice value, not a real-time scheduling policy.
pub fn set_priority(
    pid: u32,
    create_time: ProcessBirthMs,
    priority: Priority,
) -> Result<Priority, ActionError> {
    if refused(pid) {
        return Err(ActionError::Refused);
    }
    let _held = open_instance(pid, create_time)?;
    let nice = nice_of(priority);
    let mut set_any = false;
    let mut first_error = None;
    let tasks =
        std::fs::read_dir(format!("/proc/{pid}/task")).map_err(|_| ActionError::NotFound)?;
    for tid in tasks
        .flatten()
        .filter_map(|e| procfs::parse_pid(e.file_name().as_encoded_bytes()))
    {
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, tid, nice) } == 0 {
            set_any = true;
        } else if first_error.is_none() {
            first_error = Some(last_error());
        }
    }
    match (set_any, first_error) {
        (false, Some(error)) => Err(error),
        _ => {
            // getpriority returns -1 as a valid value, so errno tells failure.
            unsafe { *libc::__errno_location() = 0 };
            let now = unsafe { libc::getpriority(libc::PRIO_PROCESS, pid) };
            Ok(priority_of(now))
        }
    }
}

/// Stops (`SIGSTOP`) or continues (`SIGCONT`) the instance.
pub fn set_suspended(
    pid: u32,
    create_time: ProcessBirthMs,
    suspend: bool,
) -> Result<(), ActionError> {
    if refused(pid) {
        return Err(ActionError::Refused);
    }
    open_instance(pid, create_time)?.signal(if suspend {
        libc::SIGSTOP
    } else {
        libc::SIGCONT
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    /// The creation time of a process as the tracker reports it.
    fn create_time_of(pid: u32) -> ProcessBirthMs {
        let mut buf = Vec::new();
        assert!(procfs::read_small(&format!("/proc/{pid}/stat"), &mut buf));
        let stat = parse_stat(&buf).unwrap();
        ProcessBirthMs::from_raw(boot_time_ms() + create_offset_ms(stat.start_ticks, clock_ticks()))
    }

    fn sleeper() -> std::process::Child {
        Command::new("sleep")
            .arg("60")
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_child_is_stopped_resumed_reniced_and_killed_by_instance() {
        let mut child = sleeper();
        let pid = child.id();
        let born = create_time_of(pid);
        // A wrong creation time names another instance.
        let other = ProcessBirthMs::from_raw(born.raw() + 5_000);
        assert_eq!(terminate(pid, other, false), Err(ActionError::NotFound));

        set_suspended(pid, born, true).unwrap();
        let state = |pid| {
            let mut buf = Vec::new();
            procfs::read_small(&format!("/proc/{pid}/stat"), &mut buf);
            parse_stat(&buf).map(|s| s.state)
        };
        assert!((0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            state(pid) == Some(b'T')
        }));
        set_suspended(pid, born, false).unwrap();

        assert_eq!(set_priority(pid, born, Priority::Idle), Ok(Priority::Idle));
        assert_eq!(terminate(pid, born, false), Ok(()));
        child.wait().unwrap();
        assert_eq!(terminate(pid, born, false), Err(ActionError::NotFound));
    }

    #[test]
    fn init_and_the_caller_are_refused() {
        let me = std::process::id();
        assert_eq!(
            terminate(1, ProcessBirthMs::from_raw(1), true),
            Err(ActionError::Refused)
        );
        assert_eq!(
            terminate(me, create_time_of(me), true),
            Err(ActionError::Refused)
        );
    }

    #[test]
    fn end_and_wait_counts_what_it_ended() {
        let (mut a, mut b) = (sleeper(), sleeper());
        let targets = [
            (a.id(), create_time_of(a.id())),
            (b.id(), create_time_of(b.id())),
            (b.id(), ProcessBirthMs::from_raw(1)),
        ];
        assert_eq!(end_and_wait(&targets, Duration::from_secs(2)), 2);
        a.wait().unwrap();
        b.wait().unwrap();
    }
}
