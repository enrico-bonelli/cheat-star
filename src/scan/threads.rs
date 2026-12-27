//! Threads started inside the target for Auto Assembler's `createThread`.
//!
//! Windows code needs a thread that Windows itself created: a bare Linux one
//! has no thread block, so its first API call would crash the game. Under Wine
//! and Proton the first game thread that enters a common wait function is
//! therefore borrowed to call `RtlCreateUserThread`, and the detour is removed.
//! 32-bit games get their memory in the same way, see [`Session::allocate_32`].
//! Native games get a plain thread with its own stack and thread storage.

use super::{AccessError, GuardedPatch, RemoteProt, Session, WritePolicy, asm, modules::Module};
use anyhow::{Context, Result, ensure};
use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind};
use std::{
    collections::BTreeMap,
    thread::sleep,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(5);
/// How long the game has to reach one of the wait functions.
const START_TIMEOUT: Duration = Duration::from_secs(3);
/// How long `dealloc` waits for a thread that was told to stop.
const STOP_TIMEOUT: Duration = Duration::from_secs(1);
/// How long the game has to allocate memory itself.
const ALLOC_TIMEOUT: Duration = Duration::from_secs(1);
/// Windows places memory only at multiples of this.
const GRANULARITY: usize = 64 * 1024;
const WINDOWS_BLOCK: usize = 4096;
const NATIVE_BLOCK: usize = 512 * 1024;
const MAX_EXPORT_BYTES: usize = 4 * 1024 * 1024;

// Layout of the block shared by the detour and the new thread.
const DATA: u64 = 0xF00;
const STATE: u64 = DATA; // 0 = waiting, 1 = creating, 2 = done, 3 = cancelled
const USERS: u64 = DATA + 4; // threads inside the detour
const STATUS: u64 = DATA + 8; // NTSTATUS of the call
const RUNNING: u64 = DATA + 12; // cleared when the new thread ends
const REGION: u64 = DATA + 16; // address of the new memory
const AMOUNT: u64 = DATA + 20; // its size

/// Functions that games enter all the time, with no loader or heap lock held.
const WAITS: [&str; 3] = [
    "NtDelayExecution",
    "NtWaitForSingleObject",
    "NtWaitForMultipleObjects",
];

/// The same in the C library of a native game. Nobody calls them while holding
/// a lock that creating a thread needs. (`read` is omitted because POSIX signal
/// handlers may call it while the interrupted thread holds a libc lock.)
const NATIVE_WAITS: [&str; 11] = [
    "poll",
    "ppoll",
    "select",
    "epoll_wait",
    "usleep",
    "nanosleep",
    "clock_nanosleep",
    "sem_wait",
    "sem_timedwait",
    "pthread_cond_wait",
    "pthread_cond_timedwait",
];

/// A thread started by a script, and the memory it runs on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StartedThread {
    entry: u64,
    block: u64,
    size: usize,
    running: u64,
    /// Where Windows' answer to the creation is, negative after a failure.
    status: Option<u64>,
    /// The game may still enter the block, so it is never freed.
    keep: bool,
}

fn dword(bytes: &[u8], at: usize) -> Result<usize> {
    let raw = bytes.get(at..at + 4).context("Truncated export table")?;
    Ok(u32::from_le_bytes(raw.try_into()?) as usize)
}

/// Where an exported name leads.
pub(super) enum Export {
    Code(u64),
    /// `module.name`, provided by another module.
    Forward(String),
}

/// Exports called `names` of a loaded PE module.
pub(super) fn exports(session: &Session, base: u64, names: &[&str]) -> Result<Vec<Option<Export>>> {
    let dos = session.read_bytes(base, 64)?;
    let header = session.read_bytes(base + dword(&dos, 60)? as u64, 24 + 120)?;
    let directory = match (header[24], header[25]) {
        (0x0B, 0x01) => 24 + 96,
        (0x0B, 0x02) => 24 + 112,
        _ => anyhow::bail!("Unknown PE header"),
    };
    let (start, size) = (dword(&header, directory)?, dword(&header, directory + 4)?);
    ensure!(
        start != 0 && (40..=MAX_EXPORT_BYTES).contains(&size),
        "Module has no usable export table"
    );
    let table = session.read_bytes(base + start as u64, size)?;
    let local = |rva: usize| rva.checked_sub(start).context("Invalid export table");
    let string = |rva: usize| -> Result<&[u8]> {
        let text = table.get(local(rva)?..).context("Invalid export name")?;
        Ok(text.split(|b| *b == 0).next().unwrap_or_default())
    };
    let count = dword(&table, 24)?;
    let functions = local(dword(&table, 28)?)?;
    let strings = local(dword(&table, 32)?)?;
    let ordinals = local(dword(&table, 36)?)?;
    let mut found: Vec<_> = names.iter().map(|_| None).collect();
    for i in 0..count.min(size / 4) {
        let text = string(dword(&table, strings + i * 4)?)?;
        let Some(slot) = names.iter().position(|n| text == n.as_bytes()) else {
            continue;
        };
        let at = ordinals + i * 2;
        let ordinal = table.get(at..at + 2).context("Truncated export table")?;
        let ordinal = usize::from(u16::from_le_bytes(ordinal.try_into()?));
        let rva = dword(&table, functions + ordinal * 4)?;
        found[slot] = Some(if (start..start + size).contains(&rva) {
            Export::Forward(String::from_utf8_lossy(string(rva)?).into_owned())
        } else {
            Export::Code(base + rva as u64)
        });
    }
    Ok(found)
}

/// The code behind `module!name`, or `None` if it does not exist. Follows
/// forwarded names and functions that only jump to another module.
pub(super) fn export(
    session: &Session,
    modules: &[Module],
    module: &str,
    name: &str,
) -> Result<Option<u64>> {
    let (mut module, mut name) = (module.to_owned(), name.to_owned());
    for _ in 0..4 {
        let Some(found) = modules
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(&module))
        else {
            return Ok(None);
        };
        match exports(session, found.base, &[&name])?.pop().flatten() {
            None => return Ok(None),
            Some(Export::Code(at)) => return follow_jump(session, at, found).map(Some),
            Some(Export::Forward(to)) => {
                let Some((dll, function)) = to.rsplit_once('.') else {
                    return Ok(None);
                };
                (module, name) = (format!("{dll}.dll"), function.to_owned());
            }
        }
    }
    Ok(None)
}

/// `jmp [imported address]`, as import libraries generate it.
fn follow_jump(session: &Session, at: u64, module: &Module) -> Result<u64> {
    let code = session.read_bytes(at, 7)?;
    let skip = usize::from(code[0] == 0x48);
    if code[skip..skip + 2] != [0xFF, 0x25] {
        return Ok(at);
    }
    let operand = u32::from_le_bytes(code[skip + 2..skip + 6].try_into()?);
    let width = module.pointer_width.unwrap_or(8);
    let pointer = if width == 4 {
        u64::from(operand)
    } else {
        at.wrapping_add(skip as u64 + 6)
            .wrapping_add_signed((operand as i32).into())
    };
    let mut target = session.read_bytes(pointer, width)?;
    target.resize(8, 0);
    Ok(u64::from_le_bytes(target.as_slice().try_into()?))
}

/// The position-independent start of a Wine system call stub.
fn stub_length(code: &[u8], width: usize) -> Option<usize> {
    match (width, code) {
        (8, [0x4C, 0x8B, 0xD1, 0xB8, ..]) => Some(8), // mov r10,rcx; mov eax,number
        (4, [0xB8, ..]) => Some(5),                   // mov eax,number
        _ => None,
    }
}

/// Length of the first instructions of a native function that a jump can
/// replace, if they work the same at another address.
fn movable_length(code: &[u8]) -> Option<usize> {
    let mut decoder = Decoder::new(64, code, DecoderOptions::NONE);
    while decoder.position() < 5 {
        let instruction = decoder.decode();
        if instruction.is_invalid()
            || matches!(instruction.op0_kind(), OpKind::NearBranch64)
            || matches!(
                instruction.mnemonic(),
                Mnemonic::Call | Mnemonic::Jmp | Mnemonic::Ret | Mnemonic::Int3
            )
            || instruction.is_ip_rel_memory_operand()
        {
            return None;
        }
    }
    Some(decoder.position())
}

/// What the borrowed thread does. The code may change `rax`, `rcx`, `rdx`, `r8`
/// and `r9`, and leaves the answer of Windows in `status`.
enum Call {
    CreateThread {
        entry: u64,
        create: u64,
        close: u64,
    },
    /// `pthread_create` in a native game.
    CreatePthread {
        entry: u64,
        create: u64,
        detach: u64,
    },
    /// Only for 32-bit games.
    Allocate {
        size: usize,
        allocate: u64,
    },
}

impl Call {
    fn code(&self, width: usize) -> String {
        match (self, width) {
            (
                Self::CreateThread {
                    entry,
                    create,
                    close,
                },
                8,
            ) => format!(
                "sub rsp,58
                 mov rcx,FFFFFFFFFFFFFFFF
                 xor edx,edx
                 xor r8d,r8d
                 xor r9d,r9d
                 mov [rsp+20],rdx
                 mov [rsp+28],rdx
                 mov rax,thread
                 mov [rsp+30],rax
                 mov rax,{entry:X}
                 mov [rsp+38],rax
                 lea rax,[rsp+50]
                 mov [rsp+40],rax
                 mov [rsp+48],rdx
                 mov rax,{create:X}
                 call rax
                 mov dword ptr [status],eax
                 test eax,eax
                 js failed
                 mov rcx,[rsp+50]
                 mov rax,{close:X}
                 call rax
                 failed:
                 add rsp,58"
            ),
            (
                Self::CreateThread {
                    entry,
                    create,
                    close,
                },
                _,
            ) => format!(
                "push 0
                 mov eax,esp
                 push 0
                 push eax
                 push {entry:X}
                 push thread
                 push 0
                 push 0
                 push 0
                 push 0
                 push 0
                 push FFFFFFFF
                 mov eax,{create:X}
                 call eax
                 mov dword ptr [status],eax
                 pop ecx
                 test eax,eax
                 js failed
                 push ecx
                 mov eax,{close:X}
                 call eax
                 failed:"
            ),
            // Errors are positive here, but negative in `status`.
            (
                Self::CreatePthread {
                    entry,
                    create,
                    detach,
                },
                _,
            ) => format!(
                "sub rsp,18
                 lea rdi,[rsp+8]
                 xor esi,esi
                 mov rdx,thread
                 mov rcx,{entry:X}
                 mov rax,{create:X}
                 call rax
                 neg eax
                 mov dword ptr [status],eax
                 js failed
                 mov rdi,[rsp+8]
                 mov rax,{detach:X}
                 call rax
                 failed:
                 add rsp,18"
            ),
            // PAGE_EXECUTE_READWRITE, MEM_COMMIT | MEM_RESERVE.
            (Self::Allocate { size, allocate }, _) => format!(
                "mov dword ptr [amount],{size:X}
                 push 40
                 push 3000
                 push amount
                 push 0
                 push region
                 push FFFFFFFF
                 mov eax,{allocate:X}
                 call eax
                 mov dword ptr [status],eax"
            ),
        }
    }
}

/// Borrow the calling thread once, then continue with the original function.
fn detour(width: usize, call: &Call) -> String {
    let (save, restore) = if matches!(call, Call::CreatePthread { .. }) {
        (
            "push rdi\npush rsi\npush rdx\npush rcx\npush r8\npush r9\n",
            "\npop r9\npop r8\npop rcx\npop rdx\npop rsi\npop rdi",
        )
    } else if width == 8 {
        (
            "push rcx\npush rdx\npush r8\npush r9\n",
            "\npop r9\npop r8\npop rdx\npop rcx",
        )
    } else {
        ("", "")
    };
    let code = call.code(width);
    format!(
        "{save}lock inc dword ptr [users]
         xor eax,eax
         mov ecx,1
         lock cmpxchg dword ptr [state],ecx
         jne skip
         {code}
         mov dword ptr [state],2
         skip:
         lock dec dword ptr [users]{restore}"
    )
}

/// First code of the new thread. Its parameter is the script's address.
/// The frame pointer keeps scripts working that end with `ret` or `ret 4`.
fn thread_start(width: usize, call: &Call) -> &'static str {
    if matches!(call, Call::CreatePthread { .. }) {
        "push rbx
         call rdi
         mov dword ptr [running],0
         xor eax,eax
         pop rbx
         ret"
    } else if width == 8 {
        "sub rsp,28
         mov rax,rcx
         xor ecx,ecx
         call rax
         mov dword ptr [running],0
         xor eax,eax
         add rsp,28
         ret"
    } else {
        "push ebp
         mov ebp,esp
         mov eax,[ebp+8]
         push 0
         call eax
         mov dword ptr [running],0
         xor eax,eax
         mov esp,ebp
         pop ebp
         ret 4"
    }
}

pub(super) fn assemble(
    at: u64,
    text: &str,
    width: usize,
    symbols: &BTreeMap<String, u64>,
) -> Result<Vec<u8>> {
    let items: Vec<_> = text
        .lines()
        .map(str::trim)
        .map(|line| match line.strip_suffix(':') {
            Some(label) => asm::AsmItem::Label(label.into()),
            None => asm::AsmItem::Instruction(line.into()),
        })
        .collect();
    asm::assemble_block(at, &items, width as u32 * 8, symbols)
}

/// System functions of the game, from `ntdll.dll` or the C library.
struct Library {
    base: u64,
    width: usize,
    windows: bool,
    /// The requested ones.
    calls: Vec<u64>,
    /// Where threads can be borrowed, and the code there.
    stubs: Vec<(u64, Vec<u8>)>,
}

/// What became of a [`Call`].
struct Borrowed {
    /// The game answered. Otherwise it is still busy with the call.
    answered: bool,
    /// No game thread can be in the block any more.
    drained: bool,
}

struct WindowsPlan {
    code: Vec<u8>,
    hooks: Vec<GuardedPatch>,
}

/// Lay out the block: the thread's first code, then one detour per function.
fn windows_plan(
    block: u64,
    width: usize,
    call: &Call,
    stubs: &[(u64, Vec<u8>)],
) -> Result<WindowsPlan> {
    let symbols = BTreeMap::from([
        ("state".to_owned(), block + STATE),
        ("users".to_owned(), block + USERS),
        ("status".to_owned(), block + STATUS),
        ("running".to_owned(), block + RUNNING),
        ("thread".to_owned(), block),
        ("region".to_owned(), block + REGION),
        ("amount".to_owned(), block + AMOUNT),
    ]);
    let mut code = assemble(block, thread_start(width, call), width, &symbols)?;
    let body = detour(width, call);
    let mut hooks = Vec::new();
    for (address, original) in stubs {
        code.resize(code.len().next_multiple_of(16), 0xCC);
        let at = block + code.len() as u64;
        code.extend(assemble(at, &body, width, &symbols)?);
        code.extend(original);
        let back = address + original.len() as u64;
        let from = block + code.len() as u64;
        code.extend(assemble(from, &format!("jmp {back:X}"), width, &symbols)?);
        let mut jump = assemble(*address, &format!("jmp {at:X}"), width, &symbols)?;
        ensure!(jump.len() <= original.len(), "Detour out of range");
        jump.resize(original.len(), 0x90);
        hooks.push(GuardedPatch {
            address: *address,
            expected: Some(original.clone()),
            bytes: jump,
        });
    }
    ensure!(code.len() as u64 <= DATA, "Thread code is too long");
    code.resize(DATA as usize, 0xCC);
    for word in [0u32, 0, 0, 1, 0, 0] {
        code.extend(word.to_le_bytes());
    }
    Ok(WindowsPlan { code, hooks })
}

fn is_busy(err: &anyhow::Error) -> bool {
    matches!(
        err.downcast_ref::<AccessError>(),
        Some(AccessError::Busy(_))
    )
}

/// Repeat `action` while a game thread is in the way.
pub(super) fn retry<T>(limit: Duration, mut action: impl FnMut() -> Result<T>) -> Result<T> {
    let deadline = Instant::now() + limit;
    loop {
        match action() {
            Err(err) if is_busy(&err) && Instant::now() < deadline => sleep(POLL),
            other => return other,
        }
    }
}

impl Session {
    fn lock_threads(&self) -> std::sync::MutexGuard<'_, Vec<StartedThread>> {
        self.threads.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn read_word(&self, address: u64) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.read_bytes(address, 4)?.as_slice().try_into()?,
        ))
    }

    /// Run the code at `entry` on a new thread of the target.
    ///
    /// Requires `AccessMode::ReadWrite` and `WritePolicy::CodePatch`.
    pub fn start_thread_with_policy(&self, entry: u64, policy: WritePolicy) -> Result<()> {
        self.require_code_patch(policy)?;
        self.process.check()?;
        ensure!(
            super::readable(&self.process.maps()?)
                .any(|row| row.span.contains(&entry) && row.permissions.contains('x')),
            "createThread address {entry:X} is not executable code"
        );
        self.reap_threads(policy);
        let width = self.pointer_width()?;
        let names = ["RtlCreateUserThread", "NtClose"];
        let ntdll = self.ntdll(width, &names).context("createThread")?;
        let started = if let Some(ntdll) = ntdll {
            self.start_borrowed_thread(entry, &ntdll, policy)?
        } else {
            ensure!(
                width == 8,
                AccessError::Unsupported("createThread in a native 32-bit game".into())
            );
            self.start_native_thread(entry, policy)?
        };
        self.lock_threads().push(started);
        Ok(())
    }

    /// The game's `ntdll.dll`, or `None` in a native game.
    fn ntdll(&self, width: usize, names: &[&str]) -> Result<Option<Library>> {
        let modules = self.modules()?;
        let mut windows = modules
            .iter()
            .filter(|m| m.name.eq_ignore_ascii_case("ntdll.dll"))
            .peekable();
        if windows.peek().is_none() {
            return Ok(None);
        }
        // A 32-bit game under recent Wine versions also loads a 64-bit copy.
        let base = windows
            .find(|m| m.pointer_width == Some(width))
            .context("Cannot find the game's ntdll.dll")?
            .base;
        let all: Vec<_> = names.iter().copied().chain(WAITS).collect();
        let mut calls = all
            .iter()
            .zip(exports(self, base, &all)?)
            .map(|(name, export)| match export {
                Some(Export::Code(at)) => Ok(at),
                _ => anyhow::bail!("ntdll.dll does not export {name}"),
            })
            .collect::<Result<Vec<_>>>()?;
        let mut stubs = Vec::new();
        for address in calls.split_off(names.len()) {
            let mut code = self.read_bytes(address, 8)?;
            // Another tool may already have changed one of them.
            if let Some(len) = stub_length(&code, width) {
                code.truncate(len);
                stubs.push((address, code));
            }
        }
        ensure!(
            !stubs.is_empty(),
            AccessError::Unsupported("unknown ntdll.dll system call code".into())
        );
        Ok(Some(Library {
            base,
            width,
            windows: true,
            calls,
            stubs,
        }))
    }

    /// The C library of a native game.
    fn libc(&self) -> Result<Library> {
        const CREATE: [&str; 2] = ["pthread_create", "pthread_detach"];
        let names: Vec<_> = CREATE.iter().chain(&NATIVE_WAITS).copied().collect();
        let mut found = vec![Vec::new(); names.len()];
        let mut base = None;
        for module in self.modules()? {
            let name = module.name.as_str();
            // Before glibc 2.34 threads had a library of their own.
            if !["libc.so", "libc-2", "libpthread"]
                .iter()
                .any(|start| name.starts_with(start))
            {
                continue;
            }
            for (all, more) in
                found
                    .iter_mut()
                    .zip(super::elf::functions(self, module.base, &names)?)
            {
                all.extend(more);
            }
            base.get_or_insert(module.base);
        }
        let mut waits = found.split_off(CREATE.len());
        let calls: Vec<u64> = found.iter().filter_map(|f| f.last().copied()).collect();
        let base = base.filter(|_| calls.len() == CREATE.len());
        let base = base.context("Cannot find the thread functions of the game's C library")?;
        let mut stubs: Vec<(u64, Vec<u8>)> = Vec::new();
        for address in waits.drain(..).flatten() {
            let mut code = self.read_bytes(address, 32)?;
            if let Some(len) = movable_length(&code)
                && stubs.iter().all(|(at, _)| at.abs_diff(address) >= 32)
            {
                code.truncate(len);
                stubs.push((address, code));
            }
        }
        ensure!(
            !stubs.is_empty(),
            AccessError::Unsupported("unknown code in the game's C library".into())
        );
        Ok(Library {
            base,
            width: 8,
            windows: false,
            calls,
            stubs,
        })
    }

    /// Run `entry` on a complete thread, which may use the C library or the
    /// Windows API. A native one started by `createThread` may not.
    pub(super) fn start_full_thread(&self, entry: u64, policy: WritePolicy) -> Result<()> {
        self.require_code_patch(policy)?;
        self.process.check()?;
        self.reap_threads(policy);
        let width = self.pointer_width()?;
        let library = match self.ntdll(width, &["RtlCreateUserThread", "NtClose"])? {
            Some(library) => library,
            None if width == 8 => self.libc()?,
            None => anyhow::bail!(AccessError::Unsupported(
                "threads in a native 32-bit game".into()
            )),
        };
        let started = self.start_borrowed_thread(entry, &library, policy)?;
        self.lock_threads().push(started);
        Ok(())
    }

    /// Let a game thread make `call`. After an error the call was not and will
    /// not be made, and `free` has been used on `block` if that is safe.
    fn borrow_thread(
        &self,
        library: &Library,
        block: u64,
        call: &Call,
        limit: Duration,
        policy: WritePolicy,
        free: &dyn Fn() -> Result<()>,
    ) -> Result<Borrowed> {
        let hooked = windows_plan(block, library.width, call, &library.stubs).and_then(|plan| {
            self.write_bytes_with_policy(block, &plan.code, policy)?;
            let patch = || self.guarded_code_patch_with_policy(&plan.hooks, &[], policy);
            retry(STOP_TIMEOUT, patch)?;
            Ok(plan.hooks)
        });
        let hooks = match hooked {
            Ok(hooks) => hooks,
            Err(err) => {
                // Unreachable code, unless writing the detours was cut short.
                if !matches!(
                    err.downcast_ref::<AccessError>(),
                    Some(AccessError::PartialWrite { .. })
                ) {
                    let _ = free();
                }
                return Err(err);
            }
        };

        let wait = |ready: &dyn Fn() -> Result<bool>, limit| -> Result<bool> {
            let deadline = Instant::now() + limit;
            loop {
                if ready()? {
                    return Ok(true);
                }
                if Instant::now() >= deadline {
                    return Ok(false);
                }
                sleep(POLL);
            }
        };
        let done = || Ok(self.read_word(block + STATE)? == 2);
        let mut answered = wait(&done, limit).unwrap_or(false);
        // From here on nobody may start the call any more: what it needs could
        // be gone by then. Fails if a game thread is making it right now.
        let cancel = GuardedPatch {
            address: block + STATE,
            expected: Some(0u32.to_le_bytes().to_vec()),
            bytes: 3u32.to_le_bytes().to_vec(),
        };
        let cancelled = !answered
            && self
                .guarded_code_patch_with_policy(&[cancel], &[], policy)
                .is_ok();
        if !answered && !cancelled {
            answered = wait(&done, START_TIMEOUT).unwrap_or(false);
        }
        let restore: Vec<_> = hooks
            .into_iter()
            .map(|hook| GuardedPatch {
                address: hook.address,
                bytes: hook.expected.unwrap_or_default(),
                expected: Some(hook.bytes),
            })
            .collect();
        // If this fails the detour stays, which is harmless: it acts only once.
        let removed = retry(START_TIMEOUT, || {
            self.guarded_code_patch_with_policy(&restore, &[], policy)
        });
        let unused = || Ok(self.read_word(block + USERS)? == 0);
        let drained = removed.is_ok() && wait(&unused, START_TIMEOUT).unwrap_or(false);
        self.process.check()?;
        if cancelled {
            if drained {
                let _ = free();
            }
            removed.context("Cannot remove the detour")?;
            anyhow::bail!(AccessError::Busy(
                "the game did not run while creating the thread. Resume it and try again".into()
            ));
        }
        Ok(Borrowed { answered, drained })
    }

    fn start_borrowed_thread(
        &self,
        entry: u64,
        library: &Library,
        policy: WritePolicy,
    ) -> Result<StartedThread> {
        let [create, close] = library.calls[..] else {
            anyhow::bail!("Unknown thread functions");
        };
        let size = WINDOWS_BLOCK;
        let prot = RemoteProt::ReadWriteExec;
        let block = self.allocate_memory_with_policy(size, Some(library.base), prot, policy)?;
        let free = || {
            retry(STOP_TIMEOUT, || {
                self.free_memory_with_policy(block, Some(size), policy)
            })
        };
        let call = if library.windows {
            Call::CreateThread {
                entry,
                create,
                close,
            }
        } else {
            Call::CreatePthread {
                entry,
                create,
                detach: close,
            }
        };
        let borrowed = {
            let _one = self.borrowing.lock().unwrap_or_else(|p| p.into_inner());
            self.borrow_thread(library, block, &call, START_TIMEOUT, policy, &free)?
        };
        let started = StartedThread {
            entry,
            block,
            size,
            running: block + RUNNING,
            status: Some(block + STATUS),
            keep: !borrowed.drained,
        };
        if !borrowed.answered {
            // It can still appear, so its code must stay.
            self.lock_threads().push(StartedThread {
                keep: true,
                ..started
            });
            anyhow::bail!(AccessError::Busy(
                "the game is still creating the thread".into()
            ));
        }
        let status = self.read_word(block + STATUS)?;
        if status >> 31 != 0 {
            if borrowed.drained {
                let _ = free();
            }
            anyhow::bail!("The game could not create the thread ({status:08X})");
        }
        Ok(started)
    }

    /// Whether the whole game was stopped, for example by [`Session::pause`].
    #[cfg(target_os = "linux")]
    fn is_paused(&self) -> bool {
        std::fs::read_to_string(format!("/proc/{}/stat", self.process.pid)).is_ok_and(|stat| {
            // The name in parentheses may contain anything.
            let state = stat.rsplit_once(") ").map(|(_, rest)| rest);
            state.is_some_and(|state| state.starts_with(['T', 't']))
        })
    }

    /// Allocate memory in a 32-bit game, readable, writable and executable.
    ///
    /// Every address reaches every other one, but a game may use all 4 GiB.
    /// Where Wine reserved that space, as version 11 does, it hands it out
    /// without looking for memory that others put there. So the game itself
    /// asks Windows. A paused game cannot, and gets memory from the end of the
    /// address space instead.
    #[cfg(target_os = "linux")]
    pub(super) fn allocate_32(&self, size: usize, policy: WritePolicy) -> Result<u64> {
        let _one = self.borrowing.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(region) = self.lock_budget().take_region(size) {
            return Ok(region);
        }
        let map = |size| {
            let prot = cheat_star_ptrace::MemProt::RWX;
            cheat_star_ptrace::remote_mmap32(self.process.pid, size, prot)
                .map_err(super::remote::map_ptrace_error)
        };
        if self.is_paused() {
            return map(size);
        }
        let Ok(Some(ntdll)) = self.ntdll(4, &["NtAllocateVirtualMemory"]) else {
            return map(size);
        };
        let block = map(WINDOWS_BLOCK)?;
        let free = || {
            retry(STOP_TIMEOUT, || {
                cheat_star_ptrace::remote_munmap(self.process.pid, block, WINDOWS_BLOCK)
                    .map_err(super::remote::map_ptrace_error)
            })
        };
        let capacity = size.next_multiple_of(GRANULARITY);
        let call = Call::Allocate {
            size: capacity,
            allocate: ntdll.calls[0],
        };
        self.invalidate_watch_maps();
        let borrowed = match self.borrow_thread(&ntdll, block, &call, ALLOC_TIMEOUT, policy, &free)
        {
            Ok(borrowed) => borrowed,
            Err(err) if is_busy(&err) => return map(size),
            Err(err) => return Err(err),
        };
        ensure!(
            borrowed.answered,
            AccessError::Busy("the game is still allocating memory".into())
        );
        let (status, region) = (
            self.read_word(block + STATUS)?,
            self.read_word(block + REGION)?,
        );
        if borrowed.drained {
            let _ = free();
        }
        ensure!(
            status >> 31 == 0 && region != 0,
            "Windows refused to allocate memory ({status:08X})"
        );
        self.lock_budget().add_region(region.into(), capacity);
        Ok(region.into())
    }

    /// Keep memory that belongs to Windows for the next [`Self::allocate_32`].
    /// Returns `false` if `address` is other memory.
    #[cfg(target_os = "linux")]
    pub(super) fn recycle_region(
        &self,
        address: u64,
        size: usize,
        policy: WritePolicy,
    ) -> Result<bool> {
        if !self.lock_budget().keeps_region(address) {
            return Ok(false);
        }
        let size = size.next_multiple_of(4096);
        let end = address + size as u64;
        let maps = self.process.maps()?;
        if super::readable(&maps)
            .filter(|row| row.span.start < end && address < row.span.end)
            .any(|row| !row.permissions.starts_with("rwx"))
        {
            let prot = cheat_star_ptrace::MemProt::RWX;
            cheat_star_ptrace::remote_mprotect(self.process.pid, address, size, prot)
                .map_err(super::remote::map_ptrace_error)?;
            self.invalidate_watch_maps();
        }
        // Fails while a thread runs there. Like freed memory, it is then empty.
        let first = GuardedPatch {
            address,
            expected: None,
            bytes: vec![0; 8],
        };
        self.guarded_code_patch_with_policy(&[first], &[(address, end)], policy)?;
        let zeros = vec![0; super::MAX_WRITE];
        for at in (address..end).step_by(zeros.len()) {
            let len = zeros.len().min((end - at) as usize);
            self.write_bytes_with_policy(at, &zeros[..len], policy)?;
        }
        Ok(true)
    }

    #[cfg(target_os = "linux")]
    fn start_native_thread(&self, entry: u64, policy: WritePolicy) -> Result<StartedThread> {
        let size = NATIVE_BLOCK;
        let prot = RemoteProt::ReadWriteExec;
        let block = self.allocate_memory_with_policy(size, None, prot, policy)?;
        let started = StartedThread {
            entry,
            block,
            size,
            running: block + cheat_star_ptrace::THREAD_RUNNING,
            status: None,
            keep: false,
        };
        match cheat_star_ptrace::remote_start_thread(self.process.pid, block, size, entry) {
            Ok(_) => Ok(started),
            Err(err) => {
                // The thread can exist although something failed afterwards. It
                // then uses this block and the script's code.
                let word = self.read_word(block + cheat_star_ptrace::THREAD_STARTED);
                if matches!(word, Ok(0)) {
                    let _ = self.free_memory_with_policy(block, Some(size), policy);
                } else {
                    self.lock_threads().push(started);
                }
                Err(super::remote::map_ptrace_error(err))
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn start_native_thread(&self, _entry: u64, _policy: WritePolicy) -> Result<StartedThread> {
        anyhow::bail!(AccessError::Unsupported(
            "createThread is only supported on Linux".into()
        ))
    }

    fn thread_ended(&self, thread: &StartedThread) -> bool {
        let failed = |at| self.read_word(at).is_ok_and(|status| status >> 31 != 0);
        matches!(self.read_word(thread.running), Ok(0)) || thread.status.is_some_and(failed)
    }

    /// Free the memory of threads that have ended.
    fn reap_threads(&self, policy: WritePolicy) {
        let threads = std::mem::take(&mut *self.lock_threads());
        let kept = threads.into_iter().filter(|thread| {
            !self.thread_ended(thread)
                || !thread.keep
                    && self
                        .free_memory_with_policy(thread.block, Some(thread.size), policy)
                        .is_err()
        });
        let kept: Vec<_> = kept.collect();
        self.lock_threads().extend(kept);
    }

    /// Refuse to free code that a started thread still runs. A thread that
    /// `[DISABLE]` has just told to stop gets a moment to do so.
    pub(super) fn wait_for_threads(&self, start: u64, end: u64) -> Result<()> {
        retry(STOP_TIMEOUT, || {
            let threads = self.lock_threads().clone();
            let running = threads
                .iter()
                .any(|thread| (start..end).contains(&thread.entry) && !self.thread_ended(thread));
            ensure!(
                !running,
                AccessError::Busy("a thread started by createThread is still running".into())
            );
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_code_fits_both_widths() {
        let thread = |base| Call::CreateThread {
            entry: base + 0x10,
            create: base + 0x20,
            close: base + 0x30,
        };
        let memory = |base| Call::Allocate {
            size: 0x10000,
            allocate: base + 0x20,
        };
        for (width, base, stub) in [
            (
                8,
                0x6FFF_FF00_0000,
                vec![0x4C, 0x8B, 0xD1, 0xB8, 1, 0, 0, 0],
            ),
            (4, 0x7BC0_0000, vec![0xB8, 1, 0, 0, 0]),
        ] {
            let stubs: Vec<_> = (0..3u64)
                .map(|i| (base + 0x1000 + i * 32, stub.clone()))
                .collect();
            let calls = [Some(thread(base)), (width == 4).then(|| memory(base))];
            for call in calls.iter().flatten() {
                let plan = windows_plan(base + 0x10_0000, width, call, &stubs).unwrap();
                assert_eq!(plan.code.len() as u64, AMOUNT + 4);
                assert_eq!(plan.hooks.len(), 3);
                for hook in &plan.hooks {
                    assert_eq!(hook.bytes.len(), stub.len());
                    assert_eq!(hook.bytes[0], 0xE9);
                }
            }
        }
        assert_eq!(stub_length(&[0xE9, 0, 0, 0, 0, 0, 0, 0], 8), None);
        assert_eq!(stub_length(&[0xE9, 0, 0, 0, 0, 0, 0, 0], 4), None);
    }
}
