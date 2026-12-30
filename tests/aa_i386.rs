//! Unmodified 32-bit scripts from an old Windows table, run against a tiny
//! i386 process that has the same instructions at the same addresses.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use cheat_star::{
    Table,
    compat::{
        repair::{Outcome, VersionCheck, repair_table},
        run_aa_script_session,
    },
    scan::{
        DebugCommand, DebugRegister, DebugSnapshot, GameDebugger, GpReg, Process, RemoteProt,
        Session, WritePolicy,
    },
};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    process::{Child, Command},
    time::{Duration, Instant},
};

const HIT: u32 = 0x1083_4000;
const MASS: u32 = 0x102C_3000;
const AMMO: u32 = 0x1047_2000;
const DATA: u32 = 0x10A0_0000;
const HEALTH: u64 = DATA as u64 + 0x0C;
const IS_PLAYER: u64 = DATA as u64 + 0x38;
const ROUNDS: u64 = DATA as u64 + 0x100;

const GOD: &str = "[ENABLE]
alloc(newmem,128)
label(god)
label(returnhere)
label(originalcode)
label(exit)

newmem:
cmp byte ptr [esi+38],1
je god
originalcode:
subss xmm0,xmm3
comiss xmm0,xmm2
jmp exit
god:
comiss xmm0,xmm2
exit:
jmp returnhere

10834B0B:
jmp newmem
nop
nop
returnhere:

[DISABLE]
dealloc(newmem)
10834B0B:
subss xmm0,xmm3
comiss xmm0,xmm2
";
const KILL: &str = "[ENABLE]
alloc(newmem,128)
label(god)
label(returnhere)
label(originalcode)
label(exit)

newmem:
cmp byte ptr [esi+38],1
je god
originalcode:
mov [esi+0C],0
jmp exit
god:
//mov eax,[esi+14]
movss [esi+0c],xmm0
exit:
jmp returnhere

10834B1B:
jmp newmem
returnhere:

[DISABLE]
dealloc(newmem)
10834B1B:
movss [esi+0C],xmm0
";
const NO_MASS_LOSS: &str = "[ENABLE]
102c31aa:
db 90 90 90 90 90 90 90 90
[DISABLE]
102c31aa:
subss xmm0,[ecx+000001B8]
";
const NO_AMMO_LOSS: &str = "[ENABLE]
1047205d:
nop
nop
nop
nop
[DISABLE]
1047205d:
add dword ptr [esi+1c],ff
";

/// A static ELF32 with one page per segment and no section headers. As in real
/// programs, the headers are mapped too, in the page before the first segment.
fn elf32(entry: u32, segments: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"\x7fELF\x01\x01\x01\0\0\0\0\0\0\0\0\0".to_vec();
    out.extend([2, 0, 3, 0]); // ET_EXEC, EM_386
    for word in [1, entry, 52, 0, 0] {
        out.extend(u32::to_le_bytes(word));
    }
    for half in [52, 32, segments.len() as u16 + 1, 40, 0, 0] {
        out.extend(half.to_le_bytes());
    }
    let header = (segments[0].0 - 0x1000, 4);
    let mapped = segments.iter().map(|&(address, flags, _)| (address, flags));
    for (i, (address, flags)) in std::iter::once(header).chain(mapped).enumerate() {
        let offset = 0x1000 * i as u32;
        for word in [1, offset, address, address, 0x1000, 0x1000, flags, 0x1000] {
            out.extend(word.to_le_bytes());
        }
    }
    for (i, (_, _, page)) in segments.iter().enumerate() {
        out.resize(0x1000 * (i + 1), 0);
        out.extend(page);
    }
    out.resize(0x1000 * (segments.len() + 1), 0);
    out
}

fn page(parts: &[(usize, &[u8])]) -> Vec<u8> {
    let mut page = vec![0x90; 0x1000];
    for (at, bytes) in parts {
        page[*at..at + bytes.len()].copy_from_slice(bytes);
    }
    page
}

/// Hits the character for 10 of 100 health points, over and over. `moved` is
/// how much further the code is than where the scripts expect it.
fn game(moved: usize) -> Vec<u8> {
    let mut main = [
        &[0xBE][..], // mov esi,DATA
        &DATA.to_le_bytes(),
        &[0xF3, 0x0F, 0x10, 0x86, 0x04, 1, 0, 0], // movss xmm0,[esi+104]
        &[0xF3, 0x0F, 0x10, 0x9E, 0x08, 1, 0, 0], // movss xmm3,[esi+108]
        &[0x0F, 0x57, 0xD2],                      // xorps xmm2,xmm2
        &[0xE8],                                  // call 10834B0B
        &(0xB0B_i32 + moved as i32 - (0x100 + 5 + 8 + 8 + 3 + 5)).to_le_bytes(),
        &[0xFF, 0x86, 0x00, 1, 0, 0], // inc dword [esi+100]
        &[0xB8, 162, 0, 0, 0],        // nanosleep([esi+110], 0)
        &[0x8D, 0x9E, 0x10, 1, 0, 0],
        &[0x31, 0xC9],
        &[0xCD, 0x80],
        &[0xEB, 0], // jmp to the start, filled in below
    ]
    .concat();
    let back = -(main.len() as i32) as i8 as u8;
    *main.last_mut().unwrap() = back;
    let mut data = vec![0; 0x1000];
    data[0x104..0x108].copy_from_slice(&100f32.to_le_bytes());
    data[0x108..0x10C].copy_from_slice(&10f32.to_le_bytes());
    data[0x114..0x118].copy_from_slice(&500_000u32.to_le_bytes());
    let hit = page(&[
        (0x100, &main),
        // The same instruction once more, so that it alone proves nothing.
        (0xC1B, &[0xF3, 0x0F, 0x11, 0x46, 0x0C, 0xC3]),
        (0xB0B + moved, &[0xF3, 0x0F, 0x5C, 0xC3, 0x0F, 0x2F, 0xC2]),
        (0xB1B + moved, &[0xF3, 0x0F, 0x11, 0x46, 0x0C, 0xC3]),
    ]);
    let mass = page(&[(0x1AA + moved, &[0xF3, 0x0F, 0x5C, 0x81, 0xB8, 1, 0, 0])]);
    let ammo = page(&[(0x05D + moved, &[0x83, 0x46, 0x1C, 0xFF])]);
    elf32(
        HIT + 0x100,
        &[
            (MASS, 5, mass),
            (AMMO, 5, ammo),
            (HIT, 5, hit),
            (DATA, 6, data),
        ],
    )
}

struct Game {
    child: Child,
    session: Session,
    _dir: tempfile::TempDir,
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Game {
    /// `None` when the kernel cannot run 32-bit programs.
    fn start() -> Option<Self> {
        Self::version(0)
    }

    fn version(moved: usize) -> Option<Self> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game32");
        let mut options = OpenOptions::new();
        let mut file = options
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&path)
            .unwrap();
        file.write_all(&game(moved)).unwrap();
        drop(file);
        let deadline = Instant::now() + Duration::from_secs(5);
        let child = loop {
            match Command::new(&path).spawn() {
                Ok(child) => break child,
                // Another test forked while the file was still open for writing.
                Err(e) if e.raw_os_error() == Some(26) && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) if e.raw_os_error() == Some(8) => {
                    eprintln!("skipped: no 32-bit support in this kernel");
                    return None;
                }
                Err(e) => panic!("{e}"),
            }
        };
        std::thread::sleep(Duration::from_millis(20));
        let process = Process::by_pid(child.id()).unwrap();
        let session = process
            .attach_writable_with_policy(WritePolicy::CodePatch)
            .unwrap();
        assert_eq!(session.pointer_width().unwrap(), 4);
        Some(Self {
            child,
            session,
            _dir: dir,
        })
    }

    fn u32(&self, address: u64) -> u32 {
        let bytes = self.session.read_bytes(address, 4).unwrap();
        u32::from_le_bytes(bytes.try_into().unwrap())
    }

    /// Health after the game has surely completed a whole new hit.
    fn health(&self) -> f32 {
        let start = self.u32(ROUNDS);
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.u32(ROUNDS).wrapping_sub(start) < 3 {
            assert!(Instant::now() < deadline, "the game stopped running");
            std::thread::sleep(Duration::from_millis(1));
        }
        f32::from_bits(self.u32(HEALTH))
    }

    fn run(&self, script: &str, enable: bool) {
        let mut symbols = BTreeMap::new();
        run_aa_script_session(
            &self.session,
            script,
            enable,
            WritePolicy::CodePatch,
            &mut symbols,
        )
        .unwrap();
    }

    fn maps(&self) -> String {
        fs::read_to_string(format!("/proc/{}/maps", self.child.id())).unwrap()
    }
}

#[test]
fn old_32_bit_scripts_run_unmodified() {
    let Some(game) = Game::start() else { return };
    let before = game.maps();
    let code = |at, len| game.session.read_bytes(at, len).unwrap();
    let original = code(HIT.into(), 0x1000);
    assert_eq!(game.health(), 90.0);

    for _ in 0..3 {
        game.run(GOD, true);
        assert_eq!(game.health(), 90.0, "only the player is protected");
        game.session.write_bytes(IS_PLAYER, &[1]).unwrap();
        assert_eq!(game.health(), 100.0);

        // Both hooks at once, each with its own `newmem`.
        game.run(KILL, true);
        assert_eq!(game.health(), 100.0);
        game.session.write_bytes(IS_PLAYER, &[0]).unwrap();
        assert_eq!(game.health(), 0.0);

        game.run(GOD, false);
        game.run(KILL, false);
        assert_eq!(game.health(), 90.0);
        assert_eq!(code(HIT.into(), 0x1000), original);
        assert_eq!(game.maps(), before, "every cave is gone");
    }
}

#[test]
fn restored_instructions_match_the_original_bytes() {
    let Some(game) = Game::start() else { return };
    for (script, at, len) in [
        (NO_MASS_LOSS, 0x102C_31AA, 8),
        (NO_AMMO_LOSS, 0x1047_205D, 4),
    ] {
        // Including the instruction that follows.
        let read = || game.session.read_bytes(at, len + 8).unwrap();
        let original = read();
        game.run(script, true);
        assert_eq!(read()[..len], vec![0x90; len]);
        game.run(script, false);
        assert_eq!(read(), original);
    }
}

#[test]
fn memory_for_32_bit_code_is_always_reachable() {
    let Some(game) = Game::start() else { return };
    let before = game.maps();
    let mut blocks = Vec::new();
    for size in [1, 4096, 70_000, 16 << 20] {
        let address = game.session.allocate_memory(size, None).unwrap();
        assert!(address + size as u64 <= 1 << 32, "{address:X}");
        game.session.write_bytes(address, b"cave").unwrap();
        assert_eq!(game.session.read_bytes(address, 4).unwrap(), b"cave");
        blocks.push(address);
    }
    game.session
        .protect_memory(blocks[1], 4096, RemoteProt::ReadExec)
        .unwrap();
    assert!(game.maps().contains(&format!("{:08x}-", blocks[1])));
    for address in blocks {
        game.session.free_memory(address, None).unwrap();
    }
    assert_eq!(game.maps(), before);
    assert_eq!(game.health(), 90.0);
}

#[test]
fn scripts_for_another_version_are_recognised_and_repaired() {
    let scripts = [GOD, KILL, NO_MASS_LOSS, NO_AMMO_LOSS];
    let entry = |script: &&str| {
        format!(
            "<CheatEntry><ID>1</ID><Description>\"Cheat\"</Description><VariableType>Auto \
             Assembler Script</VariableType><AssemblerScript>{script}</AssemblerScript></CheatEntry>"
        )
    };
    let entries: String = scripts.iter().map(entry).collect();
    let xml = format!("<CheatTable><CheatEntries>{entries}</CheatEntries></CheatTable>");
    let mut table = Table::parse(xml).unwrap();

    // The version they were written for. `add [esi+1c],ff` is assembled longer
    // today, which is no difference.
    let Some(game) = Game::start() else { return };
    let check = VersionCheck::new(&game.session, scripts.into_iter()).unwrap();
    for script in scripts {
        assert_eq!(check.mismatches(script), [], "{script}");
    }
    let report = repair_table(&game.session, &table).unwrap();
    assert_eq!(report.scripts.len(), 4, "{:?}", game.session.modules());
    assert!(report.scripts.iter().all(|s| s.outcome == Outcome::Fits));
    // Neither does an active script count as another version.
    game.run(GOD, true);
    assert_eq!(check.mismatches(GOD), []);
    game.run(GOD, false);
    drop(check);
    drop(game);

    let Some(game) = Game::version(0x40) else {
        return;
    };
    let check = VersionCheck::new(&game.session, scripts.into_iter()).unwrap();
    for script in scripts {
        assert_eq!(check.mismatches(script).len(), 1, "{script}");
    }
    let found = &check.mismatches(GOD)[0];
    assert!(found.address.ends_with("+572B0B"), "{found:?}");
    assert_eq!(found.expected, "subss xmm0,xmm3; comiss xmm0,xmm2");
    assert!(found.found.starts_with("nop"), "{found:?}");

    let report = repair_table(&game.session, &table).unwrap();
    let outcomes: Vec<_> = report.scripts.iter().map(|s| s.outcome).collect();
    // The kill script finds its place through its neighbour, and four bytes
    // that occur once are still only a likely match.
    assert_eq!(
        outcomes,
        [
            Outcome::Repaired,
            Outcome::Repaired,
            Outcome::Repaired,
            Outcome::Likely
        ],
        "{report:#?}"
    );
    assert_eq!(
        report.apply(&mut table, |o| o != Outcome::Missing).unwrap(),
        4
    );
    let text = |i: usize| table.entries[i].script.clone().unwrap();
    assert_eq!(text(0), GOD.replace("10834B0B", "10834B4B"));
    assert_eq!(text(1), KILL.replace("10834B1B", "10834B5B"));
    assert_eq!(text(2), NO_MASS_LOSS.replace("102c31aa", "102c31ea"));
    assert_eq!(text(3), NO_AMMO_LOSS.replace("1047205d", "1047209d"));

    // They do their job in the new version and leave no trace.
    assert_eq!(game.health(), 90.0);
    let player = 1u32.to_le_bytes();
    game.session.write_bytes(IS_PLAYER, &player).unwrap();
    game.run(&text(0), true);
    assert_eq!(game.health(), 100.0);
    game.run(&text(0), false);
    assert_eq!(game.health(), 90.0);
    for i in 1..4 {
        game.run(&text(i), true);
        game.run(&text(i), false);
        assert_eq!(check.mismatches(&text(i)), []);
    }
}

#[test]
fn the_debugger_steps_through_32_bit_code() {
    let Some(game) = Game::start() else { return };
    let session = Process::by_pid(game.child.id())
        .unwrap()
        .attach_writable()
        .unwrap();
    let mut debugger = GameDebugger::start(std::sync::Arc::new(session)).unwrap();
    let wait = |seen: u64| -> DebugSnapshot {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let now = debugger.snapshot();
            assert!(now.active && now.refused.is_none(), "{now:?}");
            if now.paused.is_some() && !now.stepping && now.revision > seen {
                return now;
            }
            assert!(Instant::now() < deadline, "{now:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // The call of the function that lowers health.
    let call = u64::from(HIT) + 0x118;
    debugger
        .send(DebugCommand::Breakpoints(vec![call]))
        .unwrap();
    let hit = wait(0);
    assert_eq!(hit.registers.unwrap().rip, call);
    debugger.send(DebugCommand::StepInto).unwrap();
    let inside = wait(hit.revision);
    let regs = inside.registers.unwrap();
    assert_eq!(regs.rip, 0x1083_4B0B);
    let view = debugger.view(regs.rip, regs.rsp, 32)();
    assert_eq!(
        (view.bits, view.code[0].text.as_str()),
        (32, "subss xmm0,xmm3")
    );
    assert_eq!(
        (view.stack[0].value, view.stack[0].returns),
        (call + 5, true)
    );
    debugger
        .send(DebugCommand::SetRegister(
            DebugRegister::General(GpReg::Rdi),
            0x1234,
        ))
        .unwrap();
    debugger.send(DebugCommand::StepOut).unwrap();
    let out = wait(inside.revision + 1);
    let regs = out.registers.unwrap();
    assert_eq!((regs.rip, regs.rdi), (call + 5, 0x1234));
    debugger.send(DebugCommand::Continue).unwrap();
    let again = wait(out.revision);
    assert_eq!(again.registers.unwrap().rip, call);
    debugger.send(DebugCommand::StepOver).unwrap();
    assert_eq!(wait(again.revision).registers.unwrap().rip, call + 5);
    debugger.stop().unwrap();
    assert_eq!(game.health(), 90.0);
}
