//! Offline & Lua integration tests for the multi-pass Auto Assembler engine.
#![forbid(unsafe_code)]
use cheat_star::{
    Table,
    compat::{AaBackend, check_aa_script_image, run_aa_script, run_aa_script_image},
    scan::{AccessError, MemoryImage, disassemble_bytes},
};
use std::collections::BTreeMap;

fn sample_image() -> MemoryImage {
    // 0x1000: 55                   push rbp
    // 0x1001: 48 89 E5             mov rbp,rsp
    // 0x1004: 48 8B 05 15 00 00 00 mov rax,[rip+0x15]  -> target 0x1020
    // 0x100B: E8 20 00 00 00       call 0x1030
    // 0x1010: 5D                   pop rbp
    // 0x1011: C3                   ret
    // 0x1012..0x1020: 90 padding
    // 0x1020..0x1030: data (8 bytes value + 8 bytes scratch)
    // 0x1030..0x1050: target & patch scratch area (32 bytes of 0x90)
    MemoryImage::parse(
        br#"{
            "pointer_size": 8,
            "modules": [{"name": "game.exe", "base": "1000", "size": "1000"}],
            "segments": [{
                "address": "1000",
                "bytes": "55 48 89 E5 48 8B 05 15 00 00 00 E8 20 00 00 00 5D C3 90 90 90 90 90 90 90 90 90 90 90 90 90 90 2A 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90",
                "protection": "XW"
            }]
        }"#,
    )
    .unwrap()
}

fn read_img(img: &MemoryImage, addr: u64, len: usize) -> Vec<u8> {
    let page = img.memory_window(addr & !0xfff, 4096).unwrap();
    (0..len)
        .map(|i| page.byte(addr + i as u64).unwrap())
        .collect()
}

#[test]
fn multipass_aobscanmodule_define_assert_readmem_reassemble_labels_and_rollback() {
    let mut img = sample_image();
    let original_1000 = read_img(&img, 0x1000, 0x50);
    let mut symbols = BTreeMap::new();

    let script = r#"
define(BONUS, #777)
define(PATCH_LOAD, mov eax, BONUS)

[ENABLE]
aobscanmodule(HOOK_SITE, game.exe, 55 48 89 E5 48 8B 05)
registersymbol(HOOK_SITE)
assert(HOOK_SITE, 55 48 89 E5)
label(skip_nop)
label(exported_tail)
registersymbol(exported_tail)

HOOK_SITE:
  PATCH_LOAD
  jmp skip_nop
  nop
skip_nop:
  ret
exported_tail:
  db 'OK', 00

// Reassemble RIP-relative load + call at a different IP (0x1030) and copy raw bytes with readmem.
1030:
  reassemble(1004)
  reassemble(100B)
  readmem(1020, 4)

[DISABLE]
HOOK_SITE:
  db 55 48 89 E5 48 8B 05 15 00 00 00 E8
1030:
  db 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90
unregistersymbol(HOOK_SITE, exported_tail)
"#;

    // 1. Dry-run check performs ZERO writes.
    let check = check_aa_script_image(&img, script, true, &symbols);
    assert!(check.ok, "check failed: {:?}", check.error);
    assert_eq!(check.patches.len(), 2);
    assert_eq!(read_img(&img, 0x1000, 0x50), original_1000);

    // 2. Apply [ENABLE].
    let enabled = run_aa_script_image(&mut img, script, true, &mut symbols).unwrap();
    assert_eq!(enabled.patches.len(), 2);
    assert_eq!(enabled.registered["hook_site"], 0x1000);
    assert!(enabled.registered["exported_tail"] > 0x1000);
    assert_eq!(symbols["hook_site"], 0x1000);

    // Verify assembled instructions at 0x1000: mov eax, 777; jmp short skip; nop; ret; 'O','K',0.
    let insns = disassemble_bytes(0x1000, &read_img(&img, 0x1000, 12), 64, 5, |_| None).unwrap();
    assert_eq!(insns[0].bytes, [0xB8, 0x09, 0x03, 0x00, 0x00]); // mov eax, 777
    assert_eq!(insns[1].branch_target, Some(0x1008)); // jmp skip_nop over 1-byte nop
    assert_eq!(insns[2].text, "nop");
    assert_eq!(insns[3].text, "ret");
    assert_eq!(
        read_img(&img, enabled.registered["exported_tail"], 3),
        b"OK\0"
    );

    // Verify reassembled instructions at 0x1030 still point to exact original targets (0x1020 and 0x1030)!
    let reasm = disassemble_bytes(0x1030, &read_img(&img, 0x1030, 16), 64, 2, |_| None).unwrap();
    assert_eq!(reasm[0].branch_target, Some(0x1020));
    assert_eq!(reasm[1].branch_target, Some(0x1030));
    let copied_off = 0x1030 + (reasm[0].bytes.len() + reasm[1].bytes.len()) as u64;
    assert_eq!(read_img(&img, copied_off, 4), [0x2A, 0x00, 0x00, 0x00]);

    // 3. Apply [DISABLE] and verify byte-exact rollback + symbol unregistration.
    let disabled = run_aa_script_image(&mut img, script, false, &mut symbols).unwrap();
    assert_eq!(disabled.patches.len(), 2);
    assert!(symbols.is_empty(), "symbols not cleaned: {symbols:?}");
    assert_eq!(read_img(&img, 0x1000, 0x50), original_1000);
}

#[test]
fn assert_failure_overlapping_patches_cycle_define_and_alloc_diagnostic() {
    let mut img = sample_image();
    let before = read_img(&img, 0x1000, 0x50);
    let mut syms = BTreeMap::new();

    // Failing assert prevents all writes.
    let bad_assert = "assert(1000, FF FF)\n1000:\n  nop";
    let chk = check_aa_script_image(&img, bad_assert, true, &syms);
    assert!(!chk.ok);
    assert!(chk.error.as_deref().unwrap().contains("assert mismatch"));
    assert!(run_aa_script_image(&mut img, bad_assert, true, &mut syms).is_err());
    assert_eq!(read_img(&img, 0x1000, 0x50), before);

    // Overlapping spans rejected atomically before any write.
    let overlap = "1000:\n  db 90 90 90 90\n1002:\n  db CC CC";
    let err = run_aa_script_image(&mut img, overlap, true, &mut syms).unwrap_err();
    assert!(format!("{err:#}").contains("Overlapping"), "{err:#}");
    assert_eq!(read_img(&img, 0x1000, 0x50), before);

    // Cyclic define rejected cleanly.
    let cycle = "define(FOO, BAR)\ndefine(BAR, FOO)\n1000:\n  db FOO";
    let err = run_aa_script_image(&mut img, cycle, true, &mut syms).unwrap_err();
    assert!(format!("{err:#}").contains("define cycle"), "{err:#}");

    // Remote allocation directives on offline images report clear Unsupported diagnostic.
    for alloc_script in [
        "alloc(newmem, 2048)\n1000:\n  nop",
        "globalalloc(sharedmem, 64)\n1000:\n  nop",
    ] {
        let err = run_aa_script_image(&mut img, alloc_script, true, &mut syms).unwrap_err();
        assert!(
            matches!(
                err.downcast_ref::<AccessError>(),
                Some(AccessError::Unsupported(_))
            ) || err.chain().any(|c| matches!(
                c.downcast_ref::<AccessError>(),
                Some(AccessError::Unsupported(_))
            )),
            "expected Unsupported diagnostic on offline image, got: {err:#}"
        );
    }
}

#[test]
fn lua_assemble_auto_assemble_check_and_lua_to_aa_splicing() {
    let img = sample_image();
    let table = Table::parse(
        r#"<CheatTable>
        <CheatEntries>
            <CheatEntry>
                <ID>10</ID>
                <Description>"LuaToAA"</Description>
                <VariableType>Auto Assembler Script</VariableType>
                <AssemblerScript><![CDATA[
[ENABLE]
{$lua}
if syntaxcheck then return end
local b = assemble('mov eax, #1234', 0x1000)
assert(type(b) == 'table' and #b == 5 and b[1] == 0xB8)
local b2 = Assemble('ret', 0x1005)
assert(#b2 == 1 and b2[1] == 0xC3)
local bad, berr = assemble('totally_invalid_op eax', 0x1000)
assert(bad == nil and type(berr) == 'string')

-- Return an AA string from {$lua} inside <AssemblerScript>!
return [[
assert(1000, 55 48 89 E5)
1000:
  mov eax, #1234
  ret
]]
{$asm}
[DISABLE]
{$lua}
if syntaxcheck then return end
return [[
1000:
  db 55 48 89 E5 48 8B
]]
{$asm}
                ]]></AssemblerScript>
            </CheatEntry>
        </CheatEntries>
        <LuaScript><![CDATA[
local script = [[
[ENABLE]
{$lua}
if syntaxcheck then
  print('syntax-pass')
end
return string.format("1020:\n  dd #%d\n  dd (float)2.5\n", 4242)
{$asm}
aobscanmodule(MY_SITE, game.exe, 55 48 89 E5)
registersymbol(MY_SITE)
[DISABLE]
1020:
  dd #42
  dd 0
unregistersymbol(*)
]]

-- targetSelf == true rejected cleanly.
local tsOk, tsErr = autoAssembleCheck(script, true, true)
assert(tsOk == false and tsErr:find('targetSelf'))
local tsOk2, tsErr2 = autoAssemble(script, true)
assert(tsOk2 == false and tsErr2:find('targetSelf'))

-- Dry-run check succeeds without mutating memory.
local chkOk, chkErr = AutoAssembleCheck(script, true)
assert(chkOk == true and chkErr == nil, tostring(chkErr))
assert(readInteger(0x1020) == 42)

-- Execute [ENABLE] via AutoAssemble with embedded {$lua} returning AA!
local ok, info = AutoAssemble(script)
assert(ok == true and type(info) == 'table', tostring(info))
assert(getAddress('MY_SITE') == 0x1000)
assert(readInteger(0x1020) == 4242)
assert(readFloat(0x1024) == 2.5)

-- Execute [DISABLE] via autoAssemble(script, disableInfo) -> returns true, nil (1 value).
local dok, derr = autoAssemble(script, info)
assert(dok == true and derr == nil, 'expected (true, nil), got: ' .. tostring(dok) .. ', ' .. tostring(derr))
assert(select('#', autoAssemble(script, info)) == 1)
assert(readInteger(0x1020) == 42)
assert(getAddressSafe('MY_SITE') == nil)
print('lua-aa-ok')
        ]]></LuaScript>
        </CheatTable>"#
            .into(),
    )
    .unwrap();

    // 1. Read-only image: autoAssembleCheck works, autoAssemble with writes fails with read_only!
    let ro_table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = autoAssembleCheck("1000:\n  nop")
assert(ok == true, tostring(err))
local wok, werr = autoAssemble("1000:\n  nop")
assert(wok == false and werr:find('read_only'), 'expected read_only, got: ' .. tostring(werr))
print('ro-ok')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let ro_run = ro_table.run_lua_with_image(None, Some(&img)).unwrap();
    assert_eq!(ro_run.output, ["ro-ok"]);

    // 2. Simulated writable image: runs table Lua + activates/deactivates record #10 ({$lua}->AA).
    let (run, final_img) = table
        .simulate_image("10".parse().unwrap(), &img, 0)
        .unwrap();
    assert_eq!(run.output, ["syntax-pass", "lua-aa-ok"]);
    // After record #10 enables & disables, 0x1000 is restored to its exact original bytes!
    assert_eq!(read_img(&final_img, 0x1000, 6), read_img(&img, 0x1000, 6));
}

#[test]
fn cross_block_mutual_labels_converge_in_either_order_and_reject_duplicates() {
    let make_img = || {
        MemoryImage::parse(
            br#"{
                "pointer_size": 8,
                "segments": [
                    {"address": "1000", "bytes": "90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90", "protection": "XW"},
                    {"address": "2000", "bytes": "90 90 90 90 90 90 90 90 90 90 90 90 90 90 90 90", "protection": "XW"}
                ]
            }"#,
        )
        .unwrap()
    };

    // Order A: cave block first, hook block second.
    let script_cave_first = r#"
label(cave)
label(returnhere)
2000:
cave:
  mov eax, #999
  jmp returnhere
1000:
  jmp cave
  nop
returnhere:
  ret
"#;

    // Order B: hook block first, cave block second.
    let script_hook_first = r#"
label(cave)
label(returnhere)
1000:
  jmp cave
  nop
returnhere:
  ret
2000:
cave:
  mov eax, #999
  jmp returnhere
"#;

    for (label, script) in [
        ("cave_first", script_cave_first),
        ("hook_first", script_hook_first),
    ] {
        let mut img = make_img();
        let mut syms = BTreeMap::new();
        let res = run_aa_script_image(&mut img, script, true, &mut syms)
            .unwrap_or_else(|e| panic!("{label} failed: {e:#}"));
        assert_eq!(res.patches.len(), 2);

        let hook_insns =
            disassemble_bytes(0x1000, &read_img(&img, 0x1000, 10), 64, 3, |_| None).unwrap();
        assert_eq!(hook_insns[0].branch_target, Some(0x2000), "{label}");
        assert_eq!(hook_insns[1].text, "nop", "{label}");
        let expected_returnhere = hook_insns[2].address;
        assert_eq!(hook_insns[2].text, "ret", "{label}");

        let cave_insns =
            disassemble_bytes(0x2000, &read_img(&img, 0x2000, 12), 64, 2, |_| None).unwrap();
        assert_eq!(cave_insns[0].bytes, [0xB8, 0xE7, 0x03, 0x00, 0x00]);
        assert_eq!(
            cave_insns[1].branch_target,
            Some(expected_returnhere),
            "{label}: expected jmp to {expected_returnhere:X}, got {:?}",
            cave_insns[1]
        );
    }

    // Duplicate label placed in two different origin blocks is rejected cleanly.
    let dup = r#"
label(shared_lbl)
1000:
shared_lbl:
  nop
2000:
shared_lbl:
  ret
"#;
    let mut img = make_img();
    let mut syms = BTreeMap::new();
    let err = run_aa_script_image(&mut img, dup, true, &mut syms).unwrap_err();
    assert!(format!("{err:#}").contains("Duplicate label"), "{err:#}");
}

#[test]
fn top_level_lua_directive_spans_enable_and_disable_sections() {
    let img = sample_image();
    let table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
local top_lua_script = [[
{$lua}
marker = 7777
[ENABLE]
if syntaxcheck then return "1020:\n  dd #7777" end
return string.format("1020:\n  dd #%d", marker)
[DISABLE]
return "1020:\n  dd #42"
]]

local chk_en, chk_en_err = autoAssembleCheck(top_lua_script, true)
assert(chk_en == true and chk_en_err == nil, tostring(chk_en_err))
local chk_dis, chk_dis_err = autoAssembleCheck(top_lua_script, false)
assert(chk_dis == true and chk_dis_err == nil, tostring(chk_dis_err))

local ok, info = autoAssemble(top_lua_script)
assert(ok == true and type(info) == 'table', tostring(info))
assert(readInteger(0x1020) == 7777)

local dok, derr = autoAssemble(top_lua_script, info)
assert(dok == true and derr == nil, tostring(derr))
assert(readInteger(0x1020) == 42)
print('top-lua-ok')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let run = table.run_lua_simulated(None, &img, &[], 0).unwrap();
    assert_eq!(run.output, ["top-lua-ok"]);
}

#[test]
fn pass3_rolls_back_on_mid_batch_non_partial_failure_but_not_on_partial_write() {
    struct MockBackend {
        mem: BTreeMap<u64, u8>,
        fail_on_call: usize,
        fail_partial: bool,
        write_calls: usize,
    }
    impl AaBackend for MockBackend {
        fn bitness(&self) -> anyhow::Result<u32> {
            Ok(64)
        }
        fn check_progress(&self) -> anyhow::Result<()> {
            if self.fail_on_call == usize::MAX && self.write_calls > 0 {
                return Err(AccessError::Cancelled.into());
            }
            Ok(())
        }
        fn module_base(&self, name: &str) -> anyhow::Result<u64> {
            anyhow::bail!("unknown module {name}")
        }
        fn aob_scan(&mut self, _module: Option<&str>, _pattern: &str) -> anyhow::Result<u64> {
            anyhow::bail!("unused")
        }
        fn read_bytes(&self, address: u64, len: usize) -> anyhow::Result<Vec<u8>> {
            (0..len)
                .map(|i| {
                    self.mem
                        .get(&(address + i as u64))
                        .copied()
                        .ok_or_else(|| AccessError::Missing(address + i as u64).into())
                })
                .collect()
        }
        fn read_available(&self, address: u64, limit: usize) -> anyhow::Result<Vec<u8>> {
            self.read_bytes(address, limit)
        }
        fn is_writable(&self) -> bool {
            true
        }
        fn can_write(&self, _address: u64, _len: usize) -> anyhow::Result<bool> {
            Ok(true)
        }
        fn write_bytes(&mut self, address: u64, data: &[u8]) -> anyhow::Result<()> {
            self.write_calls += 1;
            if self.write_calls == self.fail_on_call
                || (self.fail_on_call == 0 && self.write_calls > 1)
            {
                if self.fail_partial {
                    self.mem.insert(address, data[0]);
                    return Err(anyhow::anyhow!("fault").context(AccessError::PartialWrite {
                        address,
                        written: 1,
                        total: data.len(),
                    }));
                }
                return Err(AccessError::Cancelled.into());
            }
            for (i, &b) in data.iter().enumerate() {
                self.mem.insert(address + i as u64, b);
            }
            Ok(())
        }
        fn resolve_symbol(&self, _name: &str) -> Option<u64> {
            None
        }
    }

    let make_mem = || {
        let mut m = BTreeMap::new();
        for a in [0x1000u64, 0x1001, 0x2000, 0x2001] {
            m.insert(a, 0x11);
        }
        m
    };
    let script = "1000:\n  db AA BB\n2000:\n  db CC DD\n";

    // 1. Non-partial failure on patch #2 -> rolls back patch #1 to original 0x11, 0x11!
    let mut b_rollback = MockBackend {
        mem: make_mem(),
        fail_on_call: 2,
        fail_partial: false,
        write_calls: 0,
    };
    let err = run_aa_script(&mut b_rollback, script, true).unwrap_err();
    assert_eq!(
        err.downcast_ref::<AccessError>(),
        Some(&AccessError::Cancelled)
    );
    assert_eq!(b_rollback.mem[&0x1000], 0x11);
    assert_eq!(b_rollback.mem[&0x1001], 0x11);
    assert_eq!(b_rollback.mem[&0x2000], 0x11);
    assert_eq!(b_rollback.mem[&0x2001], 0x11);

    let mut cancelled = MockBackend {
        mem: make_mem(),
        fail_on_call: usize::MAX,
        fail_partial: false,
        write_calls: 0,
    };
    let err = run_aa_script(&mut cancelled, script, true).unwrap_err();
    assert_eq!(
        err.downcast_ref::<AccessError>(),
        Some(&AccessError::Cancelled)
    );
    assert_eq!(cancelled.mem, make_mem());
    assert_eq!(cancelled.write_calls, 2);

    let mut stuck = MockBackend {
        mem: make_mem(),
        fail_on_call: 0,
        fail_partial: false,
        write_calls: 0,
    };
    let err = run_aa_script(&mut stuck, script, true).unwrap_err();
    assert!(matches!(
        err.downcast_ref::<AccessError>(),
        Some(AccessError::PartialWrite {
            address: 0x1000,
            written: 2,
            total: 4
        })
    ));
    assert!(format!("{err:#}").contains("Rollback incomplete at 1000"));

    // 2. PartialWrite on patch #2 -> terminal, propagates PartialWrite WITHOUT rolling back patch #1!
    let mut b_partial = MockBackend {
        mem: make_mem(),
        fail_on_call: 2,
        fail_partial: true,
        write_calls: 0,
    };
    let err = run_aa_script(&mut b_partial, script, true).unwrap_err();
    assert_eq!(
        err.downcast_ref::<AccessError>(),
        Some(&AccessError::PartialWrite {
            address: 0x2000,
            written: 1,
            total: 2,
        })
    );
    assert_eq!(b_partial.mem[&0x1000], 0xAA);
    assert_eq!(b_partial.mem[&0x1001], 0xBB);
    assert_eq!(b_partial.mem[&0x2000], 0xCC);
    assert_eq!(b_partial.mem[&0x2001], 0x11);
}

fn simulated(source: &str, image: &MemoryImage) -> cheat_star::lua::Run {
    let table = Table::parse(format!(
        "<CheatTable><LuaScript><![CDATA[{source}]]></LuaScript></CheatTable>"
    ))
    .unwrap();
    table.run_lua_simulated(None, image, &[], 0).unwrap()
}

fn large_image() -> MemoryImage {
    MemoryImage::parse(format!(r#"{{"pointer_size":8,"segments":[{{"address":"1000","bytes":"{}","protection":"W"}}]}}"#, "00 ".repeat(8192)).as_bytes()).unwrap()
}

#[test]
fn preparation_blocks_direct_and_nested_mutations_even_on_assert_failure() {
    let run = simulated(
        r#"
registerSymbol('Original',0x1020)
existing = createTimer(nil,false)
existing.Interval = 1
existing.OnTimer = function() writeInteger(0x1020,98) end
local prep = [=[
{$lua}
if syntaxcheck then
  checkOnly = 123
  assert(not pcall(writeInteger,0x1020,77) and not pcall(sleep,1))
end
assert(not pcall(createTimer,1,function() writeInteger(0x1020,77) end))
assert(not pcall(function() existing.Enabled = true end))
assert(not pcall(function() existing.OnTimer = nil end))
assert(not pcall(createHotkey,function() writeInteger(0x1020,77) end,VK_F1))
assert(not pcall(registerSymbol,'Leak',0x1020))
assert(not pcall(unregisterSymbol,'Original'))
assert(not autoAssemble("1020:\ndd #88"))
{$asm}
1020:
dd #24
]=]
assert(autoAssembleCheck(prep))
assert(checkOnly == nil)
assert(not autoAssembleCheck(prep.."\nassert(1020, FF)"))
assert(not autoAssemble(prep.."\nassert(1020, FF)"))
assert(not autoAssembleCheck("{$lua}\nwriteInteger(0x1020,99)\n{$asm}"))
sleep(2)
processMessages()
assert(getAddress('Original') == 0x1020 and getAddressSafe('Leak') == nil)
assert(readInteger(0x1020)==42)
"#,
        &sample_image(),
    );
    assert_eq!(run.writes.unwrap_or_default().operations, 0);
}

#[test]
fn budgets_and_symbol_capacity_are_checked_before_writes() {
    let run = simulated(
        r#"
for i=1,4095 do writeInteger(0x1028,0) end
local batch="1020:\ndd #100\n1024:\ndd #200"
assert(not autoAssembleCheck(batch))
assert(not autoAssemble(batch))
assert(readInteger(0x1020)==42 and readInteger(0x1024)==0)
assert(autoAssemble("1020:\ndd #24"))
"#,
        &sample_image(),
    );
    assert_eq!(run.writes.unwrap().operations, 4096);
    let run = simulated(
        r#"
local buf=string.rep("x",4096)
for i=1,255 do writeString(0x2000,buf) end
writeString(0x2000,string.rep("x",4092))
local batch="1020:\ndd #100\n1024:\ndd #200"
assert(not autoAssemble(batch))
assert(readInteger(0x1020)==0 and readInteger(0x1024)==0)
assert(autoAssemble("1020:\ndd #24"))
"#,
        &large_image(),
    );
    assert_eq!(run.writes.unwrap().bytes, 1024 * 1024);
    let run = simulated(
        r#"
for i=1,4096 do registerSymbol('key'..i,0x1020) end
local extra="label(ExtraKey)\n1020:\nExtraKey:\ndd #76\nregistersymbol(ExtraKey)"
assert(not autoAssembleCheck(extra))
assert(not autoAssemble(extra))
assert(readInteger(0x1020)==42)
assert(autoAssemble("unregistersymbol(key1)\n"..extra))
assert(readInteger(0x1020)==76)
assert(getAddressSafe('key1')==nil and getAddress('ExtraKey')==0x1020)
"#,
        &sample_image(),
    );
    assert_eq!(run.writes.unwrap().operations, 1);
}

#[test]
fn private_labels_and_wildcards_belong_to_one_activation() {
    simulated(
        r#"
local script = [[
[ENABLE]
label(MyPrivate)
label(MyNewKey)
1020:
MyPrivate:
dd #24
MyNewKey:
db 00
registersymbol(MyNewKey)
[DISABLE]
MyPrivate:
dd #42
unregistersymbol(*)
]]
local ok,a=autoAssemble(script)
assert(ok and a.symbols.MyPrivate==0x1020)
assert(#a.registeredsymbols==1 and a.registeredsymbols[1]=='MyNewKey')
assert(getAddressSafe('MyPrivate')==nil and readInteger(0x1020)==24)
assert(getNameFromAddress(0x1024)=='MyNewKey')
local ok2,b=autoAssemble(script)
assert(ok2 and b~=a)
assert(autoAssemble(script,a))
assert(getAddress('MyNewKey')==0x1024)
assert(autoAssemble(script,b))
assert(readInteger(0x1020)==42 and getAddressSafe('MyNewKey')==nil)
registerSymbol('MyNewKey',0x1030)
assert(autoAssemble(script,b))
assert(autoAssemble("unregistersymbol(*)"))
assert(getAddress('MyNewKey')==0x1030)
"#,
        &sample_image(),
    );
    let mut image = sample_image();
    let mut symbols = BTreeMap::from([("outside".to_owned(), 0x1040)]);
    let script = "[ENABLE]\nlabel(MyNewKey)\n1020:\nMyNewKey:\ndd #42\nregistersymbol(MyNewKey)\n[DISABLE]\nunregistersymbol(*)";
    run_aa_script_image(&mut image, script, true, &mut symbols).unwrap();
    assert_eq!(symbols.len(), 2);
    run_aa_script_image(&mut image, script, false, &mut symbols).unwrap();
    assert_eq!(symbols, BTreeMap::from([("outside".to_owned(), 0x1040)]));
}

#[test]
fn image_patch_size_limit_is_shared_by_check_and_execution() {
    for size in [4095, 4096, 4097] {
        let mut image = large_image();
        let mut symbols = BTreeMap::new();
        let script = format!("1000:\ndb 01\n1010:\nreadmem(1000,#{size})");
        let check = check_aa_script_image(&image, &script, true, &symbols);
        assert_eq!(check.ok, size <= 4096, "{:?}", check.error);
        assert_eq!(
            run_aa_script_image(&mut image, &script, true, &mut symbols).is_ok(),
            check.ok
        );
        assert_eq!(read_img(&image, 0x1000, 1), [u8::from(check.ok)]);
    }
    simulated(
        r#"
local batch="1000:\ndb 01\n1010:\nreadmem(1000,1001)"
assert(not autoAssembleCheck(batch))
assert(not autoAssemble(batch))
assert(readInteger(0x1000)==0)
"#,
        &large_image(),
    );
}

#[test]
fn simulate_records_as_a_single_assembly_stream() {
    for source in [
        "[ENABLE]\n1000: dd 1\n[DISABLE]\n1000: nop",
        "[ENABLE]\nlabel(PrivateLabel)\n1000:\nPrivateLabel:\nnop\n[DISABLE]\nPrivateLabel:\ndb 55",
        "[ENABLE]\n1000:\nnop\n[DISABLE]\nassert(1000,90)\n1000:\ndb 55",
        "[ENABLE]\n{$lua}\nreturn '1020:'\n{$asm}\ndd #24\n[DISABLE]\nassert(1020,18)\n1020:\ndd #42",
    ] {
        let table = Table::parse(format!(
            "<CheatTable><CheatEntries><CheatEntry><ID>10</ID>
             <VariableType>Auto Assembler Script</VariableType>
             <AssemblerScript><![CDATA[{source}]]></AssemblerScript>
             </CheatEntry></CheatEntries></CheatTable>"
        ))
        .unwrap();
        let img = sample_image();
        let (run, after) = table
            .simulate_image("10".parse().unwrap(), &img, 0)
            .unwrap();
        assert_eq!(run.writes.unwrap().operations, 2);
        if source.ends_with("1000: nop") {
            assert_eq!(read_img(&after, 0x1000, 4), [0x90, 0, 0, 0]);
        } else {
            assert_eq!(read_img(&after, 0x1000, 0x30), read_img(&img, 0x1000, 0x30));
        }
    }
}

#[test]
fn luacall_runs_table_lua_but_checks_only_compile_it() {
    let table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
calls = 0
function add(n) calls = calls + n end
local script = "[ENABLE]\nLuaCall(function twice(n); local text=('x'):rep(n); add(#text * 2); end; twice(3))\n"
  .. "[DISABLE]\nluacall(add(-1))"
assert(autoAssembleCheck(script, true))
assert(calls == 0)
local ok, info = autoAssemble(script)
assert(ok, tostring(info))
assert(calls == 6)
assert(autoAssemble(script, info))
assert(calls == 5)
local good, err = autoAssembleCheck("luacall(add()", true)
assert(not good and tostring(err):find('luacall'), tostring(err))
assert(not autoAssembleCheck("createthread(1000)", true))
-- Unlike a {$lua} block, a luacall is there for its effects.
assert(autoAssemble("luacall(writeInteger(0x1020, 7))\n1024:\ndd #8"))
assert(readInteger(0x1020) == 7 and readInteger(0x1024) == 8)
function again() local ok, err = autoAssemble("luacall(again())") assert(ok, err) end
local deep, reason = pcall(again)
assert(not deep and tostring(reason):find('nesting'), tostring(reason))
print('ok')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let img = sample_image();
    let run = table.run_lua_simulated(None, &img, &[], 0).unwrap();
    assert_eq!(run.output, ["ok"]);
}

#[test]
fn luacall_has_no_effect_in_a_read_only_session() {
    let mut game = std::process::Command::new("sleep")
        .arg("20")
        .spawn()
        .unwrap();
    // Let it become `sleep` first.
    std::thread::sleep(std::time::Duration::from_millis(100));
    let process = cheat_star::scan::Process::by_pid(game.id()).unwrap();
    let session = process.attach().unwrap();
    let table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
calls = 0
local ok, err = autoAssemble("luacall(calls = calls + 1)")
print(ok, calls, err)
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let run = table.run_lua_with_options(cheat_star::lua::Session {
        live: Some(&session),
        ..Default::default()
    });
    game.kill().unwrap();
    game.wait().unwrap();
    let output = run.unwrap().output;
    assert!(output[0].starts_with("false\t0\t"), "{output:?}");
    assert!(output[0].contains("read-only"), "{output:?}");
}

#[test]
fn luacall_preserves_lua_syntax_and_defers_past_failed_asserts() {
    let table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
hits = 0
local ok, info = autoAssemble(
  "/* note */ luacall(local t = {1, 2, 3}; local q = 7 // 2; local s = 'it\\'s'; hits = #t + q + #s)"
)
assert(ok, tostring(info))
assert(hits == 10, tostring(hits))

-- A failed assert must prevent luacall side effects from executing.
local before = hits
local bad, err = autoAssemble("luacall(hits = hits + 100)\nassert(1000, FF FF FF FF)")
assert(not bad, tostring(err))
assert(hits == before, tostring(hits))
print('ok')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let img = sample_image();
    let run = table.run_lua_simulated(None, &img, &[], 0).unwrap();
    assert_eq!(run.output, ["ok"]);
}

#[test]
fn a_failed_luacall_undoes_the_script() {
    let table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
writeInteger(0x1020, 5)
assert(autoAssemble("label(Kept)\nregistersymbol(Kept)\n1020:\nKept:"))
local seen
function check() seen = readInteger(0x1020) + getAddress('Fresh') error('boom') end
local ok, err = autoAssemble([[
label(Fresh)
label(Kept)
registersymbol(Fresh)
registersymbol(Kept)
luacall(check())
1020:
dd #8
1024:
Fresh:
Kept:
dd #9
]])
assert(not ok and tostring(err):find('boom'), tostring(err))
-- The command saw the script in place, and nothing of it is left.
assert(seen == 8 + 0x1024, tostring(seen))
assert(readInteger(0x1020) == 5 and readInteger(0x1024) ~= 9)
assert(getAddressSafe('Fresh') == nil)
assert(getAddress('Kept') == 0x1020)
assert(autoAssemble("1020:\ndd #8\nluacall(seen = 1)") and readInteger(0x1020) == 8)
print('ok')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let img = sample_image();
    let run = table.run_lua_simulated(None, &img, &[], 0).unwrap();
    assert_eq!(run.output, ["ok"]);
}

#[test]
fn a_region_scan_stays_between_its_ends() {
    let image = MemoryImage::parse(
        br#"{"pointer_size":8,"segments":[{"address":"1000","protection":"XW",
        "bytes":"90 48 8B 01 90 48 8B 02 90 48 8B 03 90 90 90 90"}]}"#,
    )
    .unwrap();
    let run = |start: &str, end: &str| {
        let script = format!(
            "[ENABLE]\naobscanregion(found,{start},{end},48 8B ?? 90)\nregistersymbol(found)\nfound:\n db 90\n[DISABLE]\n"
        );
        let mut symbols = BTreeMap::new();
        run_aa_script_image(&mut image.clone(), &script, true, &mut symbols)
            .map(|_| symbols["found"])
    };
    assert_eq!(run("1000", "1010").unwrap(), 0x1001);
    assert_eq!(run("1002", "1010").unwrap(), 0x1005);
    // The match may reach beyond the end, but has to begin before it.
    assert_eq!(run("1002", "1006").unwrap(), 0x1005);
    assert!(run("1002", "1005").is_err());
    assert_eq!(run("1006", "1010").unwrap(), 0x1009);
    assert!(run("1010", "1000").is_err());
}

#[test]
fn align_fills_up_to_the_next_multiple() {
    let segment = vec!["90"; 0x40].join(" ");
    let json = format!(
        r#"{{"pointer_size":8,"segments":[{{"address":"1000","protection":"XW","bytes":"{segment}"}}]}}"#
    );
    let image = MemoryImage::parse(json.as_bytes()).unwrap();
    let run = |code: &str| {
        let script = format!(
            "[ENABLE]\nlabel(data)\nregistersymbol(data)\n1001:\n{code}\ndata:\n db AA\n[DISABLE]\n"
        );
        let (mut image, mut symbols) = (image.clone(), BTreeMap::new());
        run_aa_script_image(&mut image, &script, true, &mut symbols)
            .map(|result| (symbols["data"], result.patches[0].bytes.clone()))
    };
    // The jump over the padding and the label see the same place.
    let (data, bytes) = run(" jmp data\n align 10 CC").unwrap();
    assert_eq!(data, 0x1010);
    assert_eq!(bytes, [&[0xEB, 0x0D][..], &[0xCC; 13], &[0xAA]].concat());
    assert_eq!(run(" align 4").unwrap().1, [0, 0, 0, 0xAA]);
    // Nothing to fill.
    assert_eq!(run(" align 1").unwrap().0, 0x1001);
    for wrong in [
        "align",
        "align 0",
        "align 10 100",
        "align 10 0 0",
        "align x",
    ] {
        assert!(run(wrong).is_err(), "{wrong}");
    }
}
