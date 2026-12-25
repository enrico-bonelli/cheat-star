//! Optional, read-only smoke tests against the Windows fixture we just started.
#![cfg(target_os = "linux")]
use cheat_star::{
    Table,
    scan::{
        AccessError, AccessMode, Kind, ModuleFormat, PointerScanOptions, Process, Progress,
        Request, WritePolicy,
    },
};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

fn maps_contains_addr(pid: u32, addr: u64) -> bool {
    let Ok(text) = fs::read_to_string(format!("/proc/{pid}/maps")) else {
        return false;
    };
    text.lines().any(|line| {
        line.split_whitespace()
            .next()
            .and_then(|span| span.split_once('-'))
            .and_then(|(s, e)| {
                Some((
                    u64::from_str_radix(s, 16).ok()?,
                    u64::from_str_radix(e, 16).ok()?,
                ))
            })
            .is_some_and(|(s, e)| addr >= s && addr < e)
    })
}

fn replay(mut cmd: Command) {
    cheat_star::scan::enable_subreaper().unwrap();
    let exe = std::env::var("SCORE_EXE").unwrap();
    let path = format!("Z:{}", exe.replace('/', "\\"));
    let mut child = cmd
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut read = || {
        let mut line = String::new();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "fixture exited early"
        );
        u64::from_str_radix(line.trim(), 16).unwrap()
    };
    let score = read();
    let root = read();
    // Wine can insert start.exe for WoW64. Match the private per-run
    // image path, never a process name alone or the launcher PID.
    let processes: Vec<_> = Process::list()
        .unwrap()
        .into_iter()
        .filter(|p| {
            (p.pid == child.id() || p.name.starts_with("cs-score"))
                && fs::read_to_string(format!("/proc/{}/maps", p.pid))
                    .is_ok_and(|maps| maps.lines().any(|line| line.ends_with(&exe)))
        })
        .collect();
    eprintln!("Windows fixture {processes:?}");
    assert_eq!(processes.len(), 1);
    let session = processes[0].attach().unwrap();
    let width = if exe.ends_with("32.exe") { 4 } else { 8 };
    assert_eq!(session.pointer_width().unwrap(), width);
    eprintln!("Verified {}-bit pointer width", 8 * width);

    let exe_basename = Path::new(&exe).file_name().unwrap().to_str().unwrap();
    let module = session.module(exe_basename).unwrap();
    assert_eq!(module.format, ModuleFormat::Pe);
    assert_eq!(module.pointer_width, Some(width));
    // Compare the loaded span against the actual PE fixture produced by
    // this linker, including any alignment or section layout differences.
    let bytes = fs::read(&exe).unwrap();
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let pe = word(0x3c) as usize;
    let entry_rva = u64::from(word(pe + 24 + 16));
    let size_of_image = word(pe + 24 + 56);
    assert_eq!(module.size, u64::from(size_of_image));
    let pe_code = module.base + entry_rva;
    let pe_insns = session.disassemble(pe_code, 8).unwrap();
    assert!(!pe_insns.is_empty());
    assert_eq!(pe_insns[0].address, pe_code);
    assert!(!pe_insns[0].text.is_empty());
    assert_eq!(
        session.instruction_size(pe_code).unwrap(),
        pe_insns[0].bytes.len()
    );
    eprintln!(
        "Verified live PE disassembly at {pe_code:#x}: {}",
        pe_insns[0].text
    );
    assert!(
        score >= module.base && score < module.base + module.size,
        "score {score:#x} outside PE module {}..{}",
        module.base,
        module.base + module.size
    );
    let module_watch = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>42</ID><VariableType>4 Bytes</VariableType><Address>\"{exe_basename}\"+{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        score - module.base
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    let mod_reading = session
        .observe(&[&module_watch], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(
        (mod_reading.location, mod_reading.value),
        (score, "40".into())
    );

    let progress = Progress::default();
    let guard_addr = root + width as u64;
    let aob_hits = session
        .aob_scan_module(exe_basename, "78 56 34 12", "", &progress)
        .unwrap();
    assert!(
        aob_hits.rows.iter().any(|row| row.address == guard_addr),
        "expected PE AOB hit at guard {guard_addr:#x}, got {:?}",
        aob_hits.rows
    );
    eprintln!(
        "Verified PE module {} ({:#x}, size {:#x}) and module AOB scan",
        module.name, module.base, module.size
    );

    // Verify live pointer scan + rescan on Windows PE image under Wine/Proton.
    let ptr_opts = PointerScanOptions {
        max_depth: 2,
        max_offset: 0x100,
        static_only: true,
        ..Default::default()
    };
    let ptr_res = session.scan_pointers(score, &ptr_opts, &progress).unwrap();
    assert_eq!(ptr_res.width, width);
    let expected_root_rva = root - module.base;
    let pe_path = ptr_res
        .paths
        .iter()
        .find(|p| {
            p.module
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(exe_basename))
                && p.base_offset == expected_root_rva
                && p.offsets == [0]
        })
        .unwrap_or_else(|| {
            panic!(
                "missing static PE pointer root rva={expected_root_rva:#x} in {:?}",
                ptr_res.paths
            )
        })
        .clone();
    let rescanned = session
        .rescan_pointers(&ptr_res.paths, score, &progress)
        .unwrap();
    assert!(
        rescanned.iter().any(|p| p == &pe_path),
        "static PE pointer path failed rescan: {rescanned:?}"
    );
    eprintln!(
        "Verified PE pointer scan & rescan: {}",
        pe_path.expression()
    );

    let table=Table::parse(format!("<CheatTable><CheatEntries><CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><Address>[{root:X}]</Address></CheatEntry></CheatEntries></CheatTable>")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("score.CT");
    table.save_copy(&path).unwrap();
    let watch = Table::open(&path).unwrap().watch(0).unwrap();
    let request = |option| Request {
        range: score..score + 4,
        option,
        vartype: 2,
        low: "40".into(),
        ..Default::default()
    };
    for _ in 0..2 {
        let mut hits = session.query(request(1), None, &progress).unwrap();
        assert_eq!(hits.rows[0].value, "40");
        for (command, value, option) in [(b'+', 42, 5), (b'-', 40, 7)] {
            child.stdin.as_mut().unwrap().write_all(&[command]).unwrap();
            assert_eq!(read(), value);
            hits = session
                .query(request(option), Some(&hits), &progress)
                .unwrap();
            assert_eq!(hits.rows.len(), 1);
            assert_eq!(hits.rows[0].address, score);
            assert_eq!(hits.rows[0].value, value.to_string());
            let reading = session
                .observe(&[&watch], &Default::default())
                .unwrap()
                .remove(0)
                .unwrap();
            assert_eq!(
                (reading.location, reading.value),
                (score, value.to_string())
            );
        }
    }
    assert_eq!(
        session
            .write_value(score, Kind::U32, "999")
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::ReadOnly)
    );
    let writable = processes[0].attach_writable().unwrap();
    assert_eq!(writable.mode(), AccessMode::ReadWrite);
    assert!(writable.is_writable());
    writable.write_value(score, Kind::U32, "999").unwrap();
    child.stdin.as_mut().unwrap().write_all(b"i").unwrap();
    assert_eq!(read(), 1000);
    let reading = writable
        .observe(&[&watch], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!((reading.location, reading.value), (score, "1000".into()));
    let (written_at, _) = writable
        .write_watch(&watch, &Default::default(), "1234")
        .unwrap();
    assert_eq!(written_at, score);
    child.stdin.as_mut().unwrap().write_all(b"+").unwrap();
    assert_eq!(read(), 1236);
    let reading = writable
        .observe(&[&watch], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!((reading.location, reading.value), (score, "1236".into()));

    // Verify live Lua bridge against the Windows PE process under Wine/Proton.
    let is64 = width == 8;
    let lua_ro = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(getOpenedProcessID() > 0)
assert(targetIs64Bit() == {is64})
local found = false
for _, m in ipairs(enumModules()) do
  if m.Name:lower() == '{exe_basename_lower}' then found = true end
end
assert(found, 'PE module missing in enumModules()')
assert(readInteger(0x{score:X}) == 1236)
local dline = disassemble(0x{pe_code:X})
local dsz = getInstructionSize(0x{pe_code:X})
assert(dsz >= 1 and dsz <= 15)
local dextra, dopcode, dbytes, daddr = splitDisassembledString(dline)
assert(type(dextra) == 'string' and #dopcode > 0 and #dbytes > 0 and #daddr > 0)
local asm_bytes = assemble('mov eax, #999', 0x{pe_code:X})
assert(type(asm_bytes) == 'table' and #asm_bytes == 5 and asm_bytes[1] == 0xB8)
local chk_ok, chk_err = autoAssembleCheck(string.format('assert(%X, %s)\n%X:\n  nop', 0x{pe_code:X}, dbytes, 0x{pe_code:X}), true)
assert(chk_ok == true and chk_err == nil, tostring(chk_err))
local ro_aa_ok, ro_aa_err = autoAssemble(string.format('%X:\n  nop', 0x{score:X}))
assert(ro_aa_ok == false and ro_aa_err:find('read_only'), tostring(ro_aa_err))
assert(writeInteger == nil)
print('wine-ro-ok')
]]></LuaScript></CheatTable>"#,
        exe_basename_lower = exe_basename.to_ascii_lowercase(),
    ))
    .unwrap();
    let ro_run = lua_ro
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&session),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["wine-ro-ok"]);

    let lua_rw = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(getOpenedProcessID() > 0)
assert(readInteger(0x{score:X}) == 1236)
assert(writeInteger(0x{score:X}, 4321))
assert(readInteger(0x{score:X}) == 4321)
print('wine-rw-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let rw_run = lua_rw
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&writable),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rw_run.output, ["wine-rw-ok"]);
    assert_eq!(rw_run.writes.unwrap().bytes, 4);
    child.stdin.as_mut().unwrap().write_all(b"i").unwrap();
    assert_eq!(read(), 4322);
    eprintln!("Verified live Lua read/write bridge on {exe_basename}");

    // Query `compute_bonus` address and verify baseline `compute_bonus(41) == 42`.
    child.stdin.as_mut().unwrap().write_all(b"a").unwrap();
    let compute_bonus = read();
    assert!(
        compute_bonus >= module.base && compute_bonus < module.base + module.size,
        "compute_bonus {compute_bonus:#x} outside PE module {:#x}..{:#x}",
        module.base,
        module.base + module.size
    );
    child.stdin.as_mut().unwrap().write_all(b"b").unwrap();
    assert_eq!(read(), 42);

    let target_pid = processes[0].pid;
    let writable_code = processes[0]
        .attach_writable_with_policy(WritePolicy::CodePatch)
        .unwrap();

    if width == 8 {
        // Wine x64 & Proton x64: live Auto Assembler [ENABLE]/[DISABLE] code cave!
        let bonus_insns = writable_code.disassemble(compute_bonus, 8).unwrap();
        let mut covered = Vec::new();
        let mut hook_len = 0usize;
        for insn in &bonus_insns {
            assert!(insn.valid, "invalid compute_bonus prologue: {insn:?}");
            covered.push(insn.clone());
            hook_len += insn.bytes.len();
            if hook_len >= 5 {
                break;
            }
        }
        assert!(
            hook_len >= 5,
            "compute_bonus too short to hook: {bonus_insns:?}"
        );
        let orig_hex: String = covered
            .iter()
            .flat_map(|i| i.bytes.iter())
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ");
        let nops = "  nop\n".repeat(hook_len - 5);
        let aa_script = format!(
            r#"[ENABLE]
alloc(newmem, 2048, {compute_bonus:X})
label(cave_hits)
assert({compute_bonus:X}, {orig_hex})

newmem:
  inc dword ptr [cave_hits]
  lea eax, [rcx+#1000]
  ret
cave_hits:
  dd 0

{compute_bonus:X}:
  jmp newmem
{nops}
[DISABLE]
{compute_bonus:X}:
  db {orig_hex}
dealloc(newmem)
"#
        );

        let mut syms = BTreeMap::new();
        let enabled = cheat_star::compat::run_aa_script_session(
            &writable_code,
            &aa_script,
            true,
            WritePolicy::CodePatch,
            &mut syms,
        )
        .unwrap();
        let &(cave_addr, cave_size) = enabled
            .allocations
            .get("newmem")
            .expect("missing newmem allocation");
        assert!(cave_size >= 2048);
        assert!(
            maps_contains_addr(target_pid, cave_addr),
            "allocated code cave {cave_addr:#x} not present in /proc/{target_pid}/maps"
        );
        assert!(
            cave_addr.abs_diff(compute_bonus) <= (i32::MAX as u64),
            "code cave {cave_addr:#x} outside ±2 GiB of compute_bonus {compute_bonus:#x}"
        );

        for _ in 0..3 {
            child.stdin.as_mut().unwrap().write_all(b"b").unwrap();
            assert_eq!(read(), 1041);
        }
        let cave_hits_addr = *enabled
            .symbols
            .get("cave_hits")
            .expect("missing cave_hits label");
        let hits_bytes = writable_code.read_bytes(cave_hits_addr, 4).unwrap();
        assert_eq!(u32::from_le_bytes(hits_bytes.try_into().unwrap()), 3);

        let disabled = cheat_star::compat::run_aa_script_session(
            &writable_code,
            &aa_script,
            false,
            WritePolicy::CodePatch,
            &mut syms,
        )
        .unwrap();
        assert!(disabled.deallocated.iter().any(|n| n == "newmem"));
        assert!(
            !maps_contains_addr(target_pid, cave_addr),
            "code cave {cave_addr:#x} still mapped after [DISABLE]"
        );
        child.stdin.as_mut().unwrap().write_all(b"b").unwrap();
        assert_eq!(read(), 42);
        eprintln!(
            "Verified live Auto Assembler code cave on x64 PE {exe_basename} (cave={cave_addr:#x})"
        );

        // Live Lua allocateMemory / writeInteger / readInteger / deAlloc on Wine/Proton x64.
        let lua_alloc = Table::parse(format!(
            r#"<CheatTable><LuaScript><![CDATA[
local mem = allocateMemory(4096, 0x{compute_bonus:X})
assert(type(mem) == 'number' and mem > 0, tostring(mem))
assert(writeInteger(mem, 0x13572468))
assert(readInteger(mem) == 0x13572468)
assert(deAlloc(mem) == true)
print(string.format('lua-alloc=%X', mem))
]]></LuaScript></CheatTable>"#
        ))
        .unwrap();
        let alloc_run = lua_alloc
            .run_lua_with_options(cheat_star::lua::Session {
                live: Some(&writable_code),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(alloc_run.output.len(), 1, "{:?}", alloc_run.output);
        let mem_hex = alloc_run.output[0]
            .strip_prefix("lua-alloc=")
            .expect("unexpected lua-alloc output");
        let mem_addr = u64::from_str_radix(mem_hex, 16).unwrap();
        assert!(!maps_contains_addr(target_pid, mem_addr));
        child.stdin.as_mut().unwrap().write_all(b"b").unwrap();
        assert_eq!(read(), 42);
        eprintln!("Verified live Lua allocateMemory/deAlloc on x64 PE {exe_basename}");
    } else {
        // Wine32 / Proton32 WoW64: remote_mmap cleanly returns Unsupported and leaves child healthy.
        let err = writable_code
            .allocate_memory(4096, Some(compute_bonus))
            .unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<AccessError>(),
                Some(AccessError::Unsupported(_))
            ),
            "expected AccessError::Unsupported on 32-bit WoW64, got: {err:#}"
        );
        child.stdin.as_mut().unwrap().write_all(b"b").unwrap();
        assert_eq!(read(), 42);
        eprintln!("Verified clean Unsupported on 32-bit WoW64 PE {exe_basename}: {err}");
    }

    child.stdin.take().unwrap().write_all(b"q").unwrap();
    assert!(child.wait().unwrap().success());
    cheat_star::scan::reap_adopted(&[]);
    assert!(session.observe(&[&watch], &Default::default()).is_err());
    assert_eq!(
        writable
            .write_value(score, Kind::U32, "1")
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Closed)
    );
}
#[test]
#[ignore = "packaging/windows-check.sh wine"]
fn wine_score() {
    replay(Command::new("wine"));
}
#[test]
#[ignore = "packaging/windows-check.sh proton"]
fn proton_score() {
    // Use the Proton prefix and its own x64 loader directly, so the test
    // remains the parent of the PE process under Linux ptrace_scope=1.
    let files = std::path::PathBuf::from(std::env::var_os("PROTON").unwrap())
        .parent()
        .unwrap()
        .join("files");
    let prefix =
        std::path::PathBuf::from(std::env::var_os("STEAM_COMPAT_DATA_PATH").unwrap()).join("pfx");
    let loader = files.join("lib/wine/x86_64-unix");
    let mut cmd = Command::new(loader.join("wine-preloader"));
    cmd.arg(loader.join("wine"))
        .env("WINELOADERNOEXEC", "1")
        .env("WINEPREFIX", prefix)
        .env("WINESERVER", files.join("bin/wineserver"));
    replay(cmd);
}
