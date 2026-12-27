//! Calls functions of the game on a thread of its own inside the game.
//!
//! A runtime like Mono only answers threads that it knows. The game therefore
//! creates one that waits for lists of calls in a block of shared memory. It
//! leaves the runtime and ends by itself when nobody asked for a few seconds,
//! also after Cheat Star has been closed.
use super::super::{AccessError, RemoteProt, Session, WritePolicy, threads};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    os::unix::fs::FileExt,
    thread::{sleep, yield_now},
    time::{Duration, Instant},
};

const BLOCK: usize = 0x4_0000;
const COLLECT: u64 = 0x800;
const DATA: u64 = 0x1000;
/// Set monotonically by the worker once it leaves the wait loop to exit.
const EXITED_FLAG: u64 = DATA + 8;
/// Two calls that the thread makes before it ends: function, two arguments.
const EXIT: u64 = DATA + 0x40;
const INTERVAL: u64 = DATA + 0x20;
/// The lowest stack address that the waiting loop uses.
const STACK: u64 = DATA + 0x30;
const RECORDS: u64 = DATA + 0x80;
const RECORD: u64 = 0x60;
const SCRATCH: u64 = 0x1_0000;
/// Calls that fit in one list.
pub(super) const MAX_CALLS: usize = ((SCRATCH - RECORDS) / RECORD) as usize;
/// Pointers that fit in the scratch area.
const SLOTS: usize = (BLOCK as u64 - SCRATCH) as usize / 8;
const ANSWER: Duration = Duration::from_secs(10);

// Values of the first word of the data.
const POSTED: u32 = 1;
const DONE: u32 = 2;

/// The waiting loop. Between two lists it first spins for a moment, because
/// the next one often follows at once, and then sleeps 1 ms at a time.
fn worker(width: usize, windows: bool, sleep: u64) -> String {
    if width == 4 {
        return format!(
            "push ebx
             push esi
             push edi
             push ebp
             push 0
             mov ebx,data
             mov [ebx+30],esp
             wait:
             mov eax,1
             mov ecx,5
             lock cmpxchg dword ptr [ebx],ecx
             je run
             cmp eax,3
             je quit
             inc dword ptr [esp]
             cmp dword ptr [esp],800
             jae idle
             pause
             jmp wait
             idle:
             cmp dword ptr [esp],1800
             jae timeout
             push interval
             push 0
             mov eax,{sleep:X}
             call eax
             jmp wait
             run:
             mov esi,records
             mov edi,[ebx+4]
             next:
             test edi,edi
             je done
             xor ebp,ebp
             again:
             push dword ptr [esi+48]
             push dword ptr [esi+40]
             push dword ptr [esi+38]
             push dword ptr [esi+30]
             push dword ptr [esi+28]
             push dword ptr [esi+20]
             push dword ptr [esi+18]
             push dword ptr [esi+10]
             call dword ptr [esi]
             add esp,20
             cmp dword ptr [esi+8],0
             je store
             test eax,eax
             je last
             mov ecx,[esi+58]
             mov [ecx+ebp*8],eax
             mov dword ptr [ecx+ebp*8+4],0
             inc ebp
             cmp ebp,[esi+8]
             jb again
             last:
             mov eax,ebp
             store:
             mov [esi+50],eax
             mov dword ptr [esi+54],0
             add esi,60
             dec edi
             jmp next
             done:
             mov dword ptr [ebx],2
             mov dword ptr [esp],0
             jmp wait
             timeout:
             mov ecx,4
             lock cmpxchg dword ptr [ebx],ecx
             jne wait
             quit:
             mov dword ptr [ebx+8],1
             add ebx,40
             xor edi,edi
             last_call:
             cmp dword ptr [ebx],0
             je leave
             push dword ptr [ebx+10]
             push dword ptr [ebx+8]
             call dword ptr [ebx]
             add esp,8
             leave:
             add ebx,18
             inc edi
             cmp edi,2
             jb last_call
             add esp,4
             pop ebp
             pop edi
             pop esi
             pop ebx
             ret"
        );
    }
    let (arguments, first, second, sleep) = if windows {
        (
            "mov rax,[r13+30]
             mov [rsp+20],rax
             mov rax,[r13+38]
             mov [rsp+28],rax
             mov rax,[r13+40]
             mov [rsp+30],rax
             mov rax,[r13+48]
             mov [rsp+38],rax
             mov rcx,[r13+10]
             mov rdx,[r13+18]
             mov r8,[r13+20]
             mov r9,[r13+28]",
            "rcx",
            "rdx",
            format!(
                "xor ecx,ecx
                 mov rdx,interval
                 mov rax,{sleep:X}
                 call rax"
            ),
        )
    } else {
        (
            "mov rax,[r13+40]
             mov [rsp],rax
             mov rax,[r13+48]
             mov [rsp+8],rax
             mov rdi,[r13+10]
             mov rsi,[r13+18]
             mov rdx,[r13+20]
             mov rcx,[r13+28]
             mov r8,[r13+30]
             mov r9,[r13+38]
             xor eax,eax",
            "rdi",
            "rsi",
            "mov rdi,interval
             xor esi,esi
             mov eax,23
             syscall"
                .to_owned(),
        )
    };
    format!(
        "push rbx
         push rbp
         push rsi
         push rdi
         push r12
         push r13
         push r14
         push r15
         sub rsp,48
         mov rbx,data
         mov [rbx+30],rsp
         xor r12d,r12d
         wait:
         mov eax,1
         mov ecx,5
         lock cmpxchg dword ptr [rbx],ecx
         je run
         cmp eax,3
         je quit
         inc r12d
         cmp r12d,800
         jae idle
         pause
         jmp wait
         idle:
         cmp r12d,1800
         jae timeout
         {sleep}
         jmp wait
         run:
         mov r13,records
         mov r14d,dword ptr [rbx+4]
         next:
         test r14d,r14d
         je done
         xor ebp,ebp
         again:
         {arguments}
         call qword ptr [r13]
         cmp qword ptr [r13+8],0
         je store
         test rax,rax
         je last
         mov rcx,[r13+58]
         mov [rcx+rbp*8],rax
         inc rbp
         cmp rbp,[r13+8]
         jb again
         last:
         mov rax,rbp
         store:
         mov [r13+50],rax
         add r13,60
         dec r14d
         jmp next
         done:
         mov dword ptr [rbx],2
         xor r12d,r12d
         jmp wait
         timeout:
         mov ecx,4
         lock cmpxchg dword ptr [rbx],ecx
         jne wait
         quit:
         mov dword ptr [rbx+8],1
         add rbx,40
         xor r12d,r12d
         last_call:
         cmp qword ptr [rbx],0
         je leave
         mov {first},[rbx+8]
         mov {second},[rbx+10]
         call qword ptr [rbx]
         leave:
         add rbx,18
         inc r12d
         cmp r12d,2
         jb last_call
         add rsp,48
         pop r15
         pop r14
         pop r13
         pop r12
         pop rdi
         pop rsi
         pop rbp
         pop rbx
         ret"
    )
}

/// `collect(item, list)`, where the list is its length, its limit, the items.
fn collect(width: usize, windows: bool) -> &'static str {
    match (width, windows) {
        (4, _) => {
            "mov ecx,[esp+8]
             mov eax,[ecx]
             cmp eax,[ecx+8]
             jae full
             mov edx,[esp+4]
             mov [ecx+eax*8+10],edx
             mov dword ptr [ecx+eax*8+14],0
             inc dword ptr [ecx]
             full:
             ret"
        }
        (_, true) => {
            "mov rax,[rdx]
             cmp rax,[rdx+8]
             jae full
             mov [rdx+rax*8+10],rcx
             inc qword ptr [rdx]
             full:
             ret"
        }
        _ => {
            "mov rax,[rsi]
             cmp rax,[rsi+8]
             jae full
             mov [rsi+rax*8+10],rdi
             inc qword ptr [rsi]
             full:
             ret"
        }
    }
}

/// One function call. Integers and pointers only.
#[derive(Clone, Debug)]
pub(super) struct Call {
    pub function: u64,
    pub args: Vec<u64>,
}

impl Call {
    pub fn new(function: u64, args: &[u64]) -> Self {
        Self {
            function,
            args: args.to_vec(),
        }
    }
}

/// The helper thread and the memory that it shares with Cheat Star.
#[derive(Debug)]
pub(super) struct Worker {
    block: u64,
    pub width: usize,
    policy: WritePolicy,
    /// A call did not return. The thread may still be busy with it.
    stuck: bool,
}

fn words(values: impl IntoIterator<Item = u64>) -> Vec<u8> {
    values.into_iter().flat_map(u64::to_le_bytes).collect()
}

fn numbers(bytes: &[u8]) -> Vec<u64> {
    let word = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    bytes.as_chunks::<8>().0.iter().map(|w| word(w)).collect()
}

impl Worker {
    pub fn start(session: &Session, policy: WritePolicy) -> Result<Self> {
        session.require_code_patch(policy)?;
        let width = session.pointer_width()?;
        let modules = session.modules()?;
        let sleep = threads::export(session, &modules, "ntdll.dll", "NtDelayExecution");
        let windows = modules
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case("ntdll.dll"));
        let sleep = if windows {
            // Recent Wine versions load a 64-bit copy into 32-bit games too.
            let own = modules.iter().filter(|m| m.pointer_width == Some(width));
            let own: Vec<_> = own.cloned().collect();
            threads::export(session, &own, "ntdll.dll", "NtDelayExecution")
                .or(sleep)?
                .context("Cannot find the game's sleep function")?
        } else {
            0
        };
        let prot = RemoteProt::ReadWriteExec;
        let block = session.allocate_memory_with_policy(BLOCK, None, prot, policy)?;
        let worker = Self {
            block,
            width,
            policy,
            stuck: false,
        };
        let symbols = BTreeMap::from([
            ("data".to_owned(), block + DATA),
            ("records".to_owned(), block + RECORDS),
            ("interval".to_owned(), block + INTERVAL),
        ]);
        let assemble = |at, text: &str| threads::assemble(at, text, width, &symbols);
        let prepared = (|| {
            let mut code = assemble(block, &self::worker(width, windows, sleep))?;
            ensure!(code.len() as u64 <= COLLECT, "Helper code is too long");
            code.resize(COLLECT as usize, 0xCC);
            code.extend(assemble(block + COLLECT, collect(width, windows))?);
            code.resize(DATA as usize, 0xCC);
            // 1 ms: 100 ns units, negative when relative, or a `timespec`.
            let interval = if windows {
                [-10_000i64 as u64, 0]
            } else {
                [0, 1_000_000]
            };
            code.extend(words([0, 0, 0, 0]));
            code.extend(words(interval));
            code.resize(RECORDS as usize, 0);
            session.write_bytes_with_policy(block, &code, policy)?;
            session.start_full_thread(block, policy)
        })();
        if let Err(err) = prepared {
            let _ = session.free_memory_with_policy(block, Some(BLOCK), policy);
            return Err(err);
        }
        Ok(worker)
    }

    pub fn collector(&self) -> u64 {
        self.block + COLLECT
    }

    pub fn span(&self) -> std::ops::Range<u64> {
        self.block..self.block + BLOCK as u64
    }

    /// Address of the scratch area. Every list may overwrite it.
    pub fn scratch(&self) -> u64 {
        self.block + SCRATCH
    }

    /// What the thread calls before it ends: functions with two arguments.
    pub fn on_exit(&self, session: &Session, calls: [[u64; 3]; 2]) -> Result<()> {
        self.write(session, EXIT, &words(calls.into_iter().flatten()))
    }

    /// Where the frames of the functions that the thread calls begin.
    pub fn stack(&self, session: &Session) -> Result<u64> {
        let begin = Instant::now();
        loop {
            let bytes = session.read_bytes(self.block + STACK, 8)?;
            let at = numbers(&bytes)[0];
            if at != 0 {
                return Ok(at);
            }
            ensure!(
                begin.elapsed() < ANSWER,
                AccessError::Busy("the helper thread did not start".into())
            );
            sleep(Duration::from_millis(1));
        }
    }

    /// The block belongs to the helper, so its map entry need not be checked.
    fn write(&self, session: &Session, at: u64, bytes: &[u8]) -> Result<()> {
        session
            .memory
            .write_all_at(bytes, self.block + at)
            .map_err(|e| super::super::access::classify_at(e.into(), self.block + at))
    }

    fn state(&self, session: &Session) -> Result<u32> {
        let mut word = [0; 4];
        session
            .memory
            .read_exact_at(&mut word, self.block + DATA)
            .map_err(|e| super::super::access::classify_at(e.into(), self.block + DATA))?;
        Ok(u32::from_le_bytes(word))
    }

    fn exited(&self, session: &Session) -> bool {
        let mut word = [0; 4];
        session
            .memory
            .read_exact_at(&mut word, self.block + EXITED_FLAG)
            .is_ok_and(|()| u32::from_le_bytes(word) != 0)
    }

    /// The thread has ended or is about to.
    pub fn gone(&self, session: &Session) -> bool {
        self.exited(session) || !matches!(self.state(session), Ok(0 | POSTED | DONE | 5))
    }

    /// Ask the helper thread to exit promptly (best effort).
    pub fn stop(&self, session: &Session) {
        let _ = self.write(session, DATA, &3u32.to_le_bytes());
    }

    /// Reuse the memory after the thread has ended.
    pub fn free(self, session: &Session) {
        let _ = session.free_memory_with_policy(self.block, Some(BLOCK), self.policy);
    }

    fn post(&mut self, session: &Session, records: &[[u64; 12]]) -> Result<Vec<u64>> {
        let current = self.state(session)?;
        ensure!(
            !self.exited(session) && matches!(current, 0 | DONE),
            AccessError::Busy(if self.stuck && matches!(current, POSTED | 5) {
                "the game has not answered an earlier request yet".into()
            } else {
                "the helper thread has ended".into()
            })
        );
        self.stuck = false;
        let bytes = words(records.iter().flatten().copied());
        self.write(session, RECORDS, &bytes)?;
        self.write(session, DATA + 4, &(records.len() as u32).to_le_bytes())?;
        self.write(session, DATA, &POSTED.to_le_bytes())?;
        let begin = Instant::now();
        loop {
            if self.exited(session) {
                anyhow::bail!(AccessError::Busy("the helper thread has ended".into()));
            }
            match self.state(session)? {
                DONE => break,
                POSTED | 5 => {}
                _ => anyhow::bail!(AccessError::Busy("the helper thread has ended".into())),
            }
            let waited = begin.elapsed();
            if waited > ANSWER {
                self.stuck = true;
                session.process.check()?;
                anyhow::bail!(AccessError::Busy(
                    "the game does not answer. Resume it and try again".into()
                ));
            }
            if waited < Duration::from_micros(200) {
                yield_now();
            } else {
                sleep(Duration::from_micros(100));
            }
        }
        let bytes = session.read_bytes(self.block + RECORDS, records.len() * RECORD as usize)?;
        Ok(numbers(&bytes).chunks(12).map(|r| r[10]).collect())
    }

    fn record(call: &Call) -> [u64; 12] {
        let mut record = [0; 12];
        record[0] = call.function;
        record[2..2 + call.args.len()].copy_from_slice(&call.args);
        record
    }

    /// Make all calls in order and return their results.
    pub fn run(&mut self, session: &Session, calls: &[Call]) -> Result<Vec<u64>> {
        let mut out = Vec::with_capacity(calls.len());
        for part in calls.chunks(MAX_CALLS) {
            let records: Vec<_> = part.iter().map(Self::record).collect();
            out.extend(self.post(session, &records)?);
        }
        Ok(out)
    }

    /// Runs `function(object, &cursor)` for each object until it returns null.
    pub fn iterate(
        &mut self,
        session: &Session,
        function: u64,
        objects: &[u64],
    ) -> Result<Vec<Vec<u64>>> {
        const GROUP: usize = 64;
        const EACH: usize = (SLOTS - GROUP) / GROUP;
        let mut out = Vec::with_capacity(objects.len());
        for group in objects.chunks(GROUP) {
            let mut lists = vec![Vec::new(); group.len()];
            self.write(session, SCRATCH, &vec![0; GROUP * 8])?;
            let mut open: Vec<usize> = (0..group.len()).collect();
            while !open.is_empty() {
                let scratch = self.scratch();
                let slot = |i: usize| scratch + i as u64 * 8;
                let items = |i: usize| slot(GROUP + i * EACH);
                let records: Vec<_> = open
                    .iter()
                    .map(|&i| {
                        let call = Call::new(function, &[group[i], slot(i)]);
                        let mut record = Self::record(&call);
                        record[1] = EACH as u64;
                        record[11] = items(i);
                        record
                    })
                    .collect();
                let counts = self.post(session, &records)?;
                let mut more = Vec::new();
                for (&i, count) in open.iter().zip(counts) {
                    let count = (count as usize).min(EACH);
                    if count > 0 {
                        let bytes = session.read_bytes(items(i), count * 8)?;
                        lists[i].extend(numbers(&bytes));
                    }
                    ensure!(lists[i].len() < 1 << 20, "The game's class data is damaged");
                    if count == EACH {
                        more.push(i);
                    }
                }
                open = more;
            }
            out.append(&mut lists);
        }
        Ok(out)
    }

    /// Runs `function(callback, list)`, which calls back for each item.
    pub fn callback(&mut self, session: &Session, function: u64) -> Result<Vec<u64>> {
        let limit = SLOTS - 2;
        self.write(session, SCRATCH, &words([0, limit as u64]))?;
        let call = Call::new(function, &[self.collector(), self.scratch()]);
        self.run(session, &[call])?;
        let head = numbers(&session.read_bytes(self.scratch(), 16)?);
        let count = (head[0] as usize).min(limit);
        if count == 0 {
            return Ok(Vec::new());
        }
        Ok(numbers(
            &session.read_bytes(self.scratch() + 16, count * 8)?,
        ))
    }

    /// Put `bytes` in the scratch area for calls with pointer arguments.
    pub fn stage(&self, session: &Session, bytes: &[u8]) -> Result<u64> {
        ensure!(bytes.len() <= SLOTS * 8, "Request is too long");
        self.write(session, SCRATCH, bytes)?;
        Ok(self.scratch())
    }
}
