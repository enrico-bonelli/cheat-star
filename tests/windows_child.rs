//! Optional, read-only smoke tests against the Windows fixture we just started.
#![cfg(target_os = "linux")]
use cheat_star::{
    Table,
    scan::{
        AccessError, AccessMode, Kind, ModuleFormat, PointerScanOptions, Process, Progress, Request,
    },
};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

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
