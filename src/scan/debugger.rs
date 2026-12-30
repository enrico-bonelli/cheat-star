//! Breakpoints and single steps in an attached game.
use super::{Instruction, Module, Session, disasm::resolve_module_in, disassemble_bytes};
use anyhow::{Result, ensure};
pub use cheat_star_ptrace::{
    DebugCommand, DebugRegister, DebugSnapshot, GpReg, MAX_BREAKPOINTS, StopReason,
};
use std::sync::Arc;

/// `call` takes 2 to 7 bytes.
const LONGEST_CALL: usize = 7;

/// Holds the game while it is paused. Lets it go when dropped.
pub struct GameDebugger {
    inner: cheat_star_ptrace::Debugger,
    session: Arc<Session>,
    modules: Vec<Module>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackSlot {
    pub address: u64,
    pub value: u64,
    /// Module and offset that the value points to.
    pub place: Option<String>,
    /// The value looks like the address that a function returns to.
    pub returns: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CodeView {
    pub bits: u32,
    pub code: Vec<Instruction>,
    pub stack: Vec<StackSlot>,
}

impl GameDebugger {
    pub fn start(session: Arc<Session>) -> Result<Self> {
        session.process.check()?;
        let modules = session.modules().unwrap_or_default();
        let inner = cheat_star_ptrace::Debugger::start(session.process.pid)
            .map_err(super::remote::map_ptrace_error)?;
        // The number may belong to another program by now.
        session.process.check()?;
        Ok(Self {
            inner,
            session,
            modules,
        })
    }

    /// Continue with another access mode for the same game.
    pub fn set_session(&mut self, session: Arc<Session>) {
        self.session = session;
    }

    pub fn send(&self, command: DebugCommand) -> Result<()> {
        ensure!(
            self.session.is_writable() || !matches!(command, DebugCommand::SetRegister(..)),
            super::AccessError::ReadOnly
        );
        self.inner.send(command);
        Ok(())
    }

    pub fn snapshot(&self) -> DebugSnapshot {
        self.inner.snapshot()
    }

    /// Module and offset of an address.
    pub fn place(&self, address: u64) -> Option<String> {
        resolve_module_in(&self.modules, address)
    }

    /// A function that reads the code at `code` and the stack at `stack`.
    pub fn view(
        &self,
        code: u64,
        stack: u64,
        bits: u32,
    ) -> impl FnOnce() -> CodeView + Send + 'static {
        const INSTRUCTIONS: usize = 48;
        const SLOTS: usize = 32;
        let (session, modules) = (self.session.clone(), self.modules.clone());
        move || {
            let width = bits as usize / 8;
            let resolve = |at| resolve_module_in(&modules, at);
            CodeView {
                bits,
                code: read_most(&session, code, INSTRUCTIONS * 8)
                    .and_then(|bytes| {
                        disassemble_bytes(code, &bytes, bits, INSTRUCTIONS, resolve).ok()
                    })
                    .unwrap_or_default(),
                stack: read_most(&session, stack, SLOTS * width)
                    .unwrap_or_default()
                    .chunks_exact(width)
                    .zip((stack..).step_by(width))
                    .map(|(bytes, address)| {
                        let mut word = [0; 8];
                        word[..width].copy_from_slice(bytes);
                        let value = u64::from_le_bytes(word);
                        let place = resolve(value);
                        // Most values are no addresses at all.
                        let returns = place.is_some() && follows_call(&session, value, bits);
                        StackSlot {
                            address,
                            value,
                            place,
                            returns,
                        }
                    })
                    .collect(),
            }
        }
    }

    pub fn stop(&mut self) -> Result<()> {
        self.inner.stop().map_err(super::remote::map_ptrace_error)
    }
}

/// Up to `count` bytes, less near the end of a mapping.
fn read_most(session: &Session, at: u64, count: usize) -> Option<Vec<u8>> {
    let to_page_end = 4096 - (at % 4096) as usize;
    session.read_bytes(at, count).ok().or_else(|| {
        let count = count.min(to_page_end);
        session.read_bytes(at, count).ok()
    })
}

fn follows_call(session: &Session, at: u64, bits: u32) -> bool {
    let Some(from) = at.checked_sub(LONGEST_CALL as u64) else {
        return false;
    };
    let Ok(bytes) = session.read_bytes(from, LONGEST_CALL) else {
        return false;
    };
    (2..=LONGEST_CALL).any(|length| {
        let code = &bytes[LONGEST_CALL - length..];
        disassemble_bytes(at - length as u64, code, bits, 1, |_| None).is_ok_and(|found| {
            found.first().is_some_and(|insn| {
                insn.valid && insn.bytes.len() == length && insn.text.starts_with("call")
            })
        })
    })
}
