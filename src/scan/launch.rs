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

    /// Terminate and reap the child if it is still running.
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
        Ok(())
    }
}

impl Drop for Launched {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
