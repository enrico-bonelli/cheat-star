//! Speedhack: the game reads clocks that run faster or slower.
//!
//! Under Wine and Proton all common clocks end in two functions: the
//! performance counter of `ntdll` and the tick count. Both are replaced with
//! code that reads the real clock and scales the time since the last change.
//! Times never jump and never run backwards, not even while the speed changes.

use super::{
    AccessError, GuardedPatch, RemoteProt, Session, WritePolicy,
    modules::Module,
    threads::{assemble, export, retry},
};
use anyhow::{Context, Result, ensure};
use iced_x86::{Decoder, DecoderOptions, Mnemonic};
use std::{
    collections::{BTreeMap, BTreeSet},
    thread::sleep,
    time::{Duration, Instant},
};

/// Highest supported speed. Zero stops time.
pub const MAX_SPEED: f64 = 1000.;

const MAGIC: &[u8; 8] = b"CSSPEED1";
const BLOCK: usize = 4096;
const CODE: u64 = 0x100;
const ONE: f64 = 65536.;
const BUSY: Duration = Duration::from_secs(2);

/// One clock as the game's code sees it.
///
/// `out = base + offset + (raw - base) * speed`. A change takes effect at a
/// `base` slightly in the future. Until then the other slot stays in use, and
/// both agree at that moment.
#[derive(Clone, Copy)]
enum Clock {
    /// 100 ns units.
    Counter = 0,
    /// Milliseconds.
    Ticks = 1,
}

impl Clock {
    const ALL: [Self; 2] = [Self::Counter, Self::Ticks];

    fn address(self, block: u64) -> u64 {
        block + 0x40 + self as u64 * 0x40
    }

    /// 20 ms, enough for a thread between reading and scaling the clock.
    fn margin(self) -> u64 {
        match self {
            Self::Counter => 200_000,
            Self::Ticks => 20,
        }
    }
}

// Fields of a clock.
const STATE: u64 = 0; // 0 = never read, 1 = first read in progress, 2 = ready
const INDEX: u64 = 4;
const SLOTS: u64 = 8;
const SLOT_SIZE: u64 = 24;
const LAST: u64 = 0x38;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    base: u64,
    offset: u64,
    speed: u32,
}

impl Slot {
    fn read(bytes: &[u8]) -> Self {
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        Self {
            base: word(0),
            offset: word(8),
            speed: word(16) as u32,
        }
    }

    fn bytes(self) -> Vec<u8> {
        let words = [self.base, self.offset, u64::from(self.speed)];
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// The same arithmetic as the code in the game.
    fn scale(self, raw: u64) -> u64 {
        let delta = u128::from(raw.wrapping_sub(self.base));
        let scaled = (delta * u128::from(self.speed)) >> 16;
        (scaled as u64)
            .wrapping_add(self.base)
            .wrapping_add(self.offset)
    }

    /// Continue from this slot at `base` with another speed.
    fn change(self, base: u64, speed: u32) -> Self {
        Self {
            base,
            offset: self.scale(base).wrapping_sub(base),
            speed,
        }
    }
}

const SCALE_64: &str = "scale:
cmp dword ptr [r11],2
je ready
mov r8,rax
xor eax,eax
mov edx,1
lock cmpxchg dword ptr [r11],edx
mov rax,r8
jne raw
mov [r11+8],rax
mov dword ptr [r11],2
ready:
mov [r11+38],rax
mov r8d,dword ptr [r11+4]
lea r9,[r8+r8*2]
lea r9,[r11+r9*8+8]
mov r10,rax
sub r10,[r9]
jns apply
xor r8d,1
lea r9,[r8+r8*2]
lea r9,[r11+r9*8+8]
mov r10,rax
sub r10,[r9]
apply:
mov rax,r10
mov edx,dword ptr [r9+10]
mul rdx
shrd rax,rdx,10
add rax,[r9]
add rax,[r9+8]
raw:
ret";

const SCALE_32: &str = "scale:
push ebx
push esi
push edi
mov esi,eax
mov edi,edx
cmp dword ptr [ecx],2
je ready
xor eax,eax
mov ebx,1
lock cmpxchg dword ptr [ecx],ebx
jne raw
mov [ecx+8],esi
mov [ecx+C],edi
mov dword ptr [ecx],2
ready:
mov [ecx+38],esi
mov [ecx+3C],edi
mov eax,[ecx+4]
lea ebx,[eax+eax*2]
lea ebx,[ecx+ebx*8+8]
mov eax,esi
mov edx,edi
sub eax,[ebx]
sbb edx,[ebx+4]
jns apply
mov eax,[ecx+4]
xor eax,1
lea ebx,[eax+eax*2]
lea ebx,[ecx+ebx*8+8]
mov eax,esi
mov edx,edi
sub eax,[ebx]
sbb edx,[ebx+4]
apply:
push edx
mul dword ptr [ebx+10]
shrd eax,edx,10
shr edx,10
mov esi,eax
mov edi,edx
pop eax
mul dword ptr [ebx+10]
shld edx,eax,10
shl eax,10
add eax,esi
adc edx,edi
add eax,[ebx]
adc edx,[ebx+4]
add eax,[ebx+8]
adc edx,[ebx+C]
jmp finish
raw:
mov eax,esi
mov edx,edi
finish:
pop edi
pop esi
pop ebx
ret";

/// Replacements for the clock functions, one per [`Clock`], then `scale`.
/// 7FFE0320 is the tick count that Windows shares with every process.
fn code(width: usize, block: u64, counter: u64) -> [String; 3] {
    let clock = |clock: Clock| clock.address(block);
    if width == 8 {
        [
            format!(
                "push rcx
                 sub rsp,20
                 xor edx,edx
                 mov rax,{counter:X}
                 call rax
                 add rsp,20
                 pop rcx
                 mov rax,[rcx]
                 mov r11,{:X}
                 call scale
                 mov [rcx],rax
                 mov eax,1
                 ret",
                clock(Clock::Counter)
            ),
            format!(
                "mov eax,7FFE0320
                 mov rax,[rax]
                 mov r11,{:X}
                 jmp scale",
                clock(Clock::Ticks)
            ),
            SCALE_64.to_owned(),
        ]
    } else {
        [
            format!(
                "push 0
                 push dword ptr [esp+8]
                 mov eax,{counter:X}
                 call eax
                 mov eax,[esp+4]
                 mov edx,[eax+4]
                 mov eax,[eax]
                 mov ecx,{:X}
                 call scale
                 mov ecx,[esp+4]
                 mov [ecx],eax
                 mov [ecx+4],edx
                 mov eax,1
                 ret 4",
                clock(Clock::Counter)
            ),
            format!(
                "again:
                 mov edx,[7FFE0324]
                 mov eax,[7FFE0320]
                 cmp edx,[7FFE0328]
                 jne again
                 mov ecx,{:X}
                 jmp scale",
                clock(Clock::Ticks)
            ),
            SCALE_32.to_owned(),
        ]
    }
}

/// The whole block, and the address of the replacement for each clock.
fn build(width: usize, block: u64, counter: u64, speed: u32) -> Result<(Vec<u8>, [u64; 2])> {
    let parts = code(width, block, counter);
    // `scale` goes first, so that its address is known to the others.
    let scale = block + CODE;
    let mut symbols = BTreeMap::new();
    let mut text = assemble(scale, &parts[2], width, &symbols)?;
    symbols.insert("scale".to_owned(), scale);
    let mut entries = [0; 2];
    for (entry, part) in entries.iter_mut().zip(&parts) {
        text.resize(text.len().next_multiple_of(16), 0xCC);
        *entry = scale + text.len() as u64;
        text.extend(assemble(*entry, part, width, &symbols)?);
    }
    let mut bytes = MAGIC.to_vec();
    bytes.extend(entries.iter().flat_map(|e| e.to_le_bytes()));
    for clock in Clock::ALL {
        bytes.resize((clock.address(0)) as usize, 0);
        bytes.extend([0; SLOTS as usize]);
        for speed in [speed, ONE as u32] {
            let (base, offset) = (0, 0);
            bytes.extend(
                Slot {
                    base,
                    offset,
                    speed,
                }
                .bytes(),
            );
        }
    }
    bytes.resize(CODE as usize, 0);
    bytes.extend(text);
    ensure!(bytes.len() <= BLOCK, "Speedhack code is too long");
    Ok((bytes, entries))
}

struct Clocks {
    width: usize,
    /// `NtQueryPerformanceCounter`, the real counter.
    counter: u64,
    /// Functions to replace, in the order of [`Clock`].
    targets: [BTreeSet<u64>; 2],
}

/// Read a clock that the game may be writing all the time.
///
/// A 32-bit game writes it in two halves. A read between them is wrong by
/// 2^32, so two reads close to each other are both good.
fn settled(read: impl Fn() -> Result<u64>) -> Result<u64> {
    let mut before = read()?;
    for _ in 0..64 {
        let now = read()?;
        if now.abs_diff(before) < 1 << 31 {
            return Ok(now.max(before));
        }
        before = now;
    }
    anyhow::bail!(AccessError::Busy(
        "the game's clock could not be read. Try again".into()
    ))
}

/// Whether the first `len` bytes of a function can become a jump away from it:
/// they belong to it, and no call inside them returns there.
fn replaceable(code: &[u8], width: usize, len: usize) -> bool {
    let mut decoder = Decoder::new(width as u32 * 8, code, DecoderOptions::NONE);
    while decoder.position() < len {
        let instruction = decoder.decode();
        let end = decoder.position();
        if instruction.is_invalid() {
            return false;
        }
        if end >= len {
            break;
        }
        match instruction.mnemonic() {
            Mnemonic::Call => return false,
            // The function ends here. Only padding may follow.
            Mnemonic::Ret | Mnemonic::Jmp | Mnemonic::Int3 => {
                return code[end..len].iter().all(|b| matches!(b, 0 | 0x90 | 0xCC));
            }
            _ => {}
        }
    }
    code.len() >= len
}

impl Session {
    fn word32(&self, at: u64) -> Result<u32> {
        let bytes = self.read_bytes(at, 4)?;
        Ok(u32::from_le_bytes(bytes.as_slice().try_into()?))
    }

    fn word64(&self, at: u64) -> Result<u64> {
        let bytes = self.read_bytes(at, 8)?;
        Ok(u64::from_le_bytes(bytes.as_slice().try_into()?))
    }

    /// How fast the game's clocks run, also if an earlier session set it.
    pub fn speed(&self) -> Result<f64> {
        let mut state = self.speed.lock().unwrap_or_else(|p| p.into_inner());
        if state.is_none() && self.supports_speed() {
            let clocks = self.clocks()?;
            if let Some(block) = self.installed_speed(&clocks)? {
                let at = Clock::Counter.address(block);
                let index = u64::from(self.word32(at + INDEX)? & 1);
                let fixed = self.word32(at + SLOTS + index * SLOT_SIZE + 16)?;
                *state = Some((block, f64::from(fixed) / ONE));
            }
        }
        Ok(state.map_or(1., |(_, speed)| speed))
    }

    /// Whether the clocks of this kind of process can be changed.
    pub fn supports_speed(&self) -> bool {
        let modules = self.modules().unwrap_or_default();
        modules
            .iter()
            .any(|m| m.name.eq_ignore_ascii_case("ntdll.dll"))
    }

    /// Let the game's clocks run `speed` times as fast.
    ///
    /// Requires `AccessMode::ReadWrite` and `WritePolicy::CodePatch`.
    pub fn set_speed_with_policy(&self, speed: f64, policy: WritePolicy) -> Result<()> {
        ensure!(
            speed.is_finite() && (0. ..=MAX_SPEED).contains(&speed),
            "Speed must be between 0 and {MAX_SPEED}"
        );
        self.require_code_patch(policy)?;
        self.process.check()?;
        let fixed = (speed * ONE).round() as u32;
        let mut state = self.speed.lock().unwrap_or_else(|p| p.into_inner());
        let block = match *state {
            Some((block, _)) => block,
            None => {
                if speed == 1. && !self.supports_speed() {
                    return Ok(());
                }
                match self.install_speed(fixed, policy)? {
                    (block, true) => {
                        *state = Some((block, speed));
                        return Ok(());
                    }
                    (block, false) => block,
                }
            }
        };
        for clock in Clock::ALL {
            self.change_clock(clock, clock.address(block), fixed, policy)?;
        }
        *state = Some((block, speed));
        Ok(())
    }

    fn change_clock(&self, clock: Clock, at: u64, speed: u32, policy: WritePolicy) -> Result<()> {
        let index = u64::from(self.word32(at + INDEX)? & 1);
        let slot_at = |index: u64| at + SLOTS + index * SLOT_SIZE;
        let current = Slot::read(&self.read_bytes(slot_at(index), SLOT_SIZE as usize)?);
        let last = || settled(|| self.word64(at + LAST));
        let deadline = Instant::now() + Duration::from_millis(100);
        let mut seen = last()?;
        while self.word32(at + STATE)? == 2 && seen < current.base && Instant::now() < deadline {
            sleep(Duration::from_millis(2));
            seen = last()?;
        }
        if self.word32(at + STATE)? != 2 || seen < current.base {
            // The game has not read this clock since it got its current speed.
            let speed = speed.to_le_bytes();
            return self.write_bytes_with_policy(slot_at(index) + 16, &speed, policy);
        }
        let next = current.change(seen.wrapping_add(clock.margin()), speed);
        let other = index ^ 1;
        self.write_bytes_with_policy(slot_at(other), &next.bytes(), policy)?;
        self.write_bytes_with_policy(at + INDEX, &(other as u32).to_le_bytes(), policy)
    }

    /// Find the functions that read the clocks.
    fn clocks(&self) -> Result<Clocks> {
        let width = self.pointer_width()?;
        let modules: Vec<Module> = self
            .modules()?
            .into_iter()
            .filter(|m| m.pointer_width == Some(width))
            .collect();
        let find = |module: &str, name: &str| export(self, &modules, module, name);
        ensure!(
            modules
                .iter()
                .any(|m| m.name.eq_ignore_ascii_case("ntdll.dll")),
            AccessError::Unsupported(
                "speedhack works in Windows games under Wine or Proton".into()
            )
        );
        let counter = find("ntdll.dll", "NtQueryPerformanceCounter")?
            .context("ntdll.dll does not export NtQueryPerformanceCounter")?;
        // Milliseconds per tick, as a fraction of 2^24.
        ensure!(
            self.word32(0x7FFE_0004)? == 1 << 24,
            AccessError::Unsupported("speedhack: unknown tick count format".into())
        );
        let mut targets = [BTreeSet::new(), BTreeSet::new()];
        for (clock, module, name) in [
            (Clock::Counter, "ntdll.dll", "RtlQueryPerformanceCounter"),
            (Clock::Counter, "kernelbase.dll", "QueryPerformanceCounter"),
            (Clock::Counter, "kernel32.dll", "QueryPerformanceCounter"),
            (Clock::Ticks, "kernelbase.dll", "GetTickCount64"),
            (Clock::Ticks, "kernelbase.dll", "GetTickCount"),
            (Clock::Ticks, "kernel32.dll", "GetTickCount64"),
            (Clock::Ticks, "kernel32.dll", "GetTickCount"),
            (Clock::Ticks, "winmm.dll", "timeGetTime"),
        ] {
            if let Some(address) = find(module, name)? {
                targets[clock as usize].insert(address);
            }
        }
        ensure!(
            targets.iter().all(|t| !t.is_empty()),
            AccessError::Unsupported("speedhack: clock functions not found".into())
        );

        Ok(Clocks {
            width,
            counter,
            targets,
        })
    }

    /// The block that an earlier session left in the same game.
    fn installed_speed(&self, clocks: &Clocks) -> Result<Option<u64>> {
        for &target in clocks.targets.iter().flatten() {
            // A far jump was already followed while looking for the function.
            let mut to = target;
            let jump = self.read_bytes(target, 5)?;
            if jump[0] == 0xE9 {
                let distance = i32::from_le_bytes(jump[1..5].try_into()?);
                to = to.wrapping_add(5).wrapping_add_signed(distance.into());
                if clocks.width == 4 {
                    to &= 0xFFFF_FFFF;
                }
            }
            let block = to & !(BLOCK as u64 - 1);
            if self.read_bytes(block, 8).is_ok_and(|b| b == MAGIC) {
                return Ok(Some(block));
            }
        }
        Ok(None)
    }

    /// Returns the block, and whether it is new.
    fn install_speed(&self, speed: u32, policy: WritePolicy) -> Result<(u64, bool)> {
        let clocks = self.clocks()?;
        if let Some(block) = self.installed_speed(&clocks)? {
            return Ok((block, false));
        }
        let Clocks {
            width,
            counter,
            targets,
        } = clocks;
        let near = targets[0].first().copied();
        let prot = RemoteProt::ReadWriteExec;
        let block = self.allocate_memory_with_policy(BLOCK, near, prot, policy)?;
        let installed = (|| {
            let (bytes, entries) = build(width, block, counter, speed)?;
            self.write_bytes_with_policy(block, &bytes, policy)?;
            let mut patches = Vec::new();
            for (targets, entry) in targets.iter().zip(entries) {
                for &target in targets {
                    let jump =
                        assemble(target, &format!("jmp {entry:X}"), width, &BTreeMap::new())?;
                    let mut code = self.read_bytes(target, jump.len() + 15)?;
                    ensure!(
                        replaceable(&code, width, jump.len()),
                        AccessError::Unsupported(format!(
                            "speedhack: unknown code in the clock function at {target:X}"
                        ))
                    );
                    code.truncate(jump.len());
                    patches.push(GuardedPatch {
                        address: target,
                        expected: Some(code),
                        bytes: jump,
                    });
                }
            }
            retry(BUSY, || {
                self.guarded_code_patch_with_policy(&patches, &[], policy)
            })
        })();
        if let Err(err) = installed {
            let partial = matches!(
                err.downcast_ref::<AccessError>(),
                Some(AccessError::PartialWrite { .. })
            );
            if !partial {
                let _ = self.free_memory_with_policy(block, Some(BLOCK), policy);
            }
            return Err(err);
        }
        Ok((block, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_continuous_and_never_run_backwards() {
        let fixed = |speed: f64| (speed * ONE) as u32;
        let mut slot = Slot {
            base: 1_000_000,
            offset: 0,
            speed: fixed(3.),
        };
        assert_eq!(slot.scale(1_000_100), 1_000_300);
        let mut raw = slot.base;
        for speed in [0.25, 10., 0., 1.] {
            let old = slot;
            raw += 50_000;
            slot = slot.change(raw, fixed(speed));
            assert_eq!(slot.scale(raw), old.scale(raw));
            assert!(slot.scale(raw + 40_000) >= old.scale(raw));
            assert_eq!(Slot::read(&slot.bytes()), slot);
        }
    }

    #[test]
    fn a_busy_clock_is_read_without_waiting_for_it_to_stop() {
        let clock = std::cell::Cell::new(0xFFFF_FF00u64);
        let tick = || {
            clock.set(clock.get() + 0x40);
            // One read in three falls between the two halves of a write.
            let torn = clock.get().is_multiple_of(0xC0);
            Ok(clock.get() ^ if torn { 1 << 32 } else { 0 })
        };
        for _ in 0..100 {
            let value = settled(tick).unwrap();
            assert!(clock.get() - value <= 0x40);
        }
        clock.set(0);
        let broken = || {
            clock.set(clock.get() ^ (1 << 32));
            Ok(clock.get())
        };
        assert!(settled(broken).is_err());
    }

    #[test]
    fn only_whole_functions_are_replaced() {
        let check = |text: &str, width, len| {
            let mut code: Vec<u8> = text
                .split(' ')
                .map(|b| u8::from_str_radix(b, 16).unwrap())
                .collect();
            code.resize(32, 0x55); // the next function
            replaceable(&code, width, len)
        };
        // GetTickCount of Wine, 64-bit and 32-bit.
        let long = "48 8D A4 24 00 00 00 00 8B 04 25 20 03 FE 7F C3";
        assert!(check(long, 8, 5) && check(long, 8, 14) && !check(long, 8, 17));
        assert!(check("8B FF 55 8B EC A1 20 03 FE 7F 5D C3", 4, 5));
        // Too short, unless padding follows.
        assert!(!check("31 C0 C3", 8, 5) && !check("EB 10", 4, 5));
        assert!(check("31 C0 C3 CC CC", 8, 5) && check("EB 10 90 90 90", 4, 5));
        // Another tool's jump, and a call that would return into our jump.
        assert!(check("E9 00 10 00 00", 8, 5));
        assert!(!check("48 83 EC 28 E8 00 00 00 00 48 83 C4 28 C3", 8, 14));
        // Beyond 2 GiB the jump is longer.
        let at = 0x7FFF_0000_0000;
        let far = assemble(at, "jmp 6FFF00000000", 8, &BTreeMap::new()).unwrap();
        assert_eq!(far.len(), 14);
    }

    #[test]
    fn code_fits_both_widths() {
        for (width, block) in [(8, 0x6FFF_FE00_0000), (4, 0xE000_0000)] {
            let (bytes, entries) = build(width, block, block + 0x10_0000, 1 << 17).unwrap();
            assert!(bytes.len() > CODE as usize && bytes.len() <= BLOCK);
            assert_eq!(bytes[..8], *MAGIC);
            assert_eq!(bytes[8..16], entries[0].to_le_bytes());
            assert!(entries[0] < entries[1]);
        }
    }
}
