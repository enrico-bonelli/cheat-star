//! Launch and own a direct child process for live scanning or writing.
use super::{AccessMode, Process, Session, WritePolicy};
use anyhow::{Context, Result};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::fs::MetadataExt,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

const SETTLE_TIMEOUT: Duration = Duration::from_millis(500);
const SELF_EXEC_CAP: Duration = Duration::from_millis(50);
const SETTLE_STEP: Duration = Duration::from_millis(2);

/// Enable Linux `PR_SET_CHILD_SUBREAPER` for the calling process.
///
/// Safe and idempotent. Orphaned descendants spawned inside the current
/// process's subtree (such as Wine/Proton WoW64 32-bit child processes) are
/// reparented to this process instead of `systemd --user` or PID 1, preserving
/// parent-child ancestry under Yama `ptrace_scope = 1`.
#[cfg(target_os = "linux")]
pub fn enable_subreaper() -> Result<()> {
    rustix::process::set_child_subreaper(Some(rustix::process::Pid::INIT))
        .context("Failed to enable Linux child subreaper")
}

/// Enable Linux `PR_SET_CHILD_SUBREAPER` for the calling process.
#[cfg(not(target_os = "linux"))]
pub fn enable_subreaper() -> Result<()> {
    anyhow::bail!("Child subreaper is only supported on Linux")
}

/// Query whether Linux `PR_SET_CHILD_SUBREAPER` is active for this process.
#[cfg(target_os = "linux")]
pub fn is_subreaper() -> Result<bool> {
    Ok(rustix::process::child_subreaper()
        .context("Failed to query Linux child subreaper state")?
        .is_some())
}

/// Query whether Linux `PR_SET_CHILD_SUBREAPER` is active for this process.
#[cfg(not(target_os = "linux"))]
pub fn is_subreaper() -> Result<bool> {
    Ok(false)
}

#[cfg(target_os = "linux")]
fn is_adopted_zombie(pid: u32, my_pid: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some((_, fields)) = stat.rsplit_once(')') else {
        return false;
    };
    let mut parts = fields.split_whitespace();
    let Some(state) = parts.next() else {
        return false;
    };
    let Some(ppid) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    state == "Z" && ppid == my_pid
}

/// Reap already-exited (`Z` / zombie) children or adopted descendants whose
/// `PPid` equals this process's PID, skipping every PID in `exclude`.
///
/// Each matching zombie is reaped individually with `waitpid(Some(pid), NOHANG)`
/// so live `std::process::Child` exit statuses are never stolen, and running
/// adopted processes are never signaled or terminated.
#[cfg(target_os = "linux")]
pub fn reap_adopted(exclude: &[u32]) -> usize {
    let my_pid = std::process::id();
    let Ok(entries) = fs::read_dir("/proc") else {
        return 0;
    };
    let mut reaped = 0;
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == my_pid || exclude.contains(&pid) || !is_adopted_zombie(pid, my_pid) {
            continue;
        }
        let Ok(raw_pid) = i32::try_from(pid) else {
            continue;
        };
        if raw_pid <= 0 {
            continue;
        }
        let Some(rpid) = rustix::process::Pid::from_raw(raw_pid) else {
            continue;
        };
        loop {
            match rustix::process::waitpid(Some(rpid), rustix::process::WaitOptions::NOHANG) {
                Ok(Some(_)) => {
                    reaped += 1;
                    break;
                }
                Err(rustix::io::Errno::INTR) => continue,
                Ok(None) | Err(_) => break,
            }
        }
    }
    reaped
}

/// Reap already-exited adopted zombie descendants.
#[cfg(not(target_os = "linux"))]
pub fn reap_adopted(_exclude: &[u32]) -> usize {
    0
}

/// A direct child process launched by Cheat Star.
/// Owning the child guarantees parent-child ptrace/procfs visibility under Yama
/// and ensures clean teardown on drop.
pub struct Launched {
    child: Child,
    process: Process,
}

impl Launched {
    /// Spawn a configured command and wait briefly for `/proc/{pid}` to settle.
    pub fn spawn(command: &mut Command) -> Result<Self> {
        let self_image = fs::metadata("/proc/self/exe")
            .ok()
            .map(|m| (m.dev(), m.ino()));
        let mut child = command.spawn().context("Failed to launch process")?;
        let pid = child.id();
        let started_wait = Instant::now();
        let deadline = started_wait + SETTLE_TIMEOUT;
        let self_exec_deadline = started_wait + SELF_EXEC_CAP;
        loop {
            if let Some(status) = child.try_wait()? {
                anyhow::bail!("Launched process exited immediately ({status})");
            }
            match Process::by_pid(pid) {
                Ok(process) => {
                    // Under Linux posix_spawn/vfork, the parent can resume while the child's
                    // execve is still transitioning mm->exe_file away from /proc/self/exe.
                    if self_image.is_some_and(|mine| process.image == mine)
                        && Instant::now() < self_exec_deadline
                    {
                        std::thread::sleep(SETTLE_STEP);
                        continue;
                    }
                    if process.maps().is_err() && Instant::now() < deadline {
                        std::thread::sleep(SETTLE_STEP);
                        continue;
                    }
                    if let Some(status) = child.try_wait()? {
                        anyhow::bail!("Launched process exited immediately ({status})");
                    }
                    return Ok(Self { child, process });
                }
                Err(err) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(err).context("Launched process did not settle");
                    }
                    std::thread::sleep(SETTLE_STEP);
                }
            }
        }
    }

    /// Launch a program safely for terminal/JSONL sessions without sharing
    /// parent stdin or stdout, while inheriting stderr.
    pub fn command(program: impl AsRef<OsStr>, args: &[OsString]) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        Self::spawn(&mut cmd)
    }

    pub fn process(&self) -> &Process {
        &self.process
    }

    pub fn pid(&self) -> u32 {
        self.process.pid
    }

    pub fn attach(&self) -> Result<Session> {
        self.process.attach()
    }

    pub fn attach_writable(&self) -> Result<Session> {
        self.process.attach_writable()
    }

    pub fn attach_writable_with_policy(&self, policy: WritePolicy) -> Result<Session> {
        self.process.attach_writable_with_policy(policy)
    }

    pub fn attach_mode(&self, mode: AccessMode) -> Result<Session> {
        self.process.attach_mode(mode)
    }

    pub fn child_mut(&mut self) -> &mut Child {
        &mut self.child
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// Reap already-exited adopted zombie descendants without touching this
    /// direct child or any still-running adopted process.
    pub fn reap_orphans(&self) -> usize {
        reap_adopted(&[self.child.id()])
    }

    /// Terminate and reap the child if it is still running.
    /// When Linux child subreaper mode is active, also reaps any
    /// already-exited adopted zombie descendants.
    pub fn stop(&mut self) -> Result<()> {
        drop(self.child.stdin.take());
        if self.child.try_wait()?.is_none() {
            match self.child.kill() {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::InvalidInput => {}
                Err(err) => return Err(err.into()),
            }
            self.child.wait()?;
        }
        if is_subreaper().unwrap_or(false) {
            reap_adopted(&[]);
        }
        Ok(())
    }
}

impl Drop for Launched {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
