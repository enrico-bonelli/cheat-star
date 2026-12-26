use cheat_star::{
    Table,
    compat::{Phase, plan::Record},
};

fn table(source: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries><CheatEntry><ID>42</ID>
<AssemblerScript><![CDATA[{source}]]></AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#
    ))
    .unwrap()
}

fn parse(source: &str) -> Record {
    table(source).check_aa().unwrap().records.pop().unwrap()
}

#[test]
fn literal_storage_tracks_offsets_names_and_cleanup_without_execution() {
    let source = r#"[ENABLE]
alloc(Bank,$20)
label(Health)
label(Rate)
registersymbol(health Rate)
Bank:
Health: dd 3, 5
Rate:
dq (double)1.25
db 05 FF
dw -1 #22
dd (float)1.25
{$lua}
error('must not run')
{$asm}
[DISABLE]
unregistersymbol(HEALTH)
unregistersymbol(*)
dealloc(bank)"#;
    let t = table(&source.replace('\n', "\r\n"));
    let xml = t.to_xml().unwrap();
    let report = t.check_aa().unwrap();
    assert_eq!(report.mixed_records, 1);
    assert_eq!(report.mixed_partial_records, 0);
    assert_eq!(report.errors, 0);
    assert_eq!(t.check_lua().unwrap().mixed_records, report.mixed_records);
    let r = &report.records[0];
    assert_eq!(r.entry, 0);
    assert_eq!(r.id, "42");
    assert_eq!(r.allocations["bank"].bytes, 32);
    assert_eq!(r.allocations["bank"].dealloc_line, Some(19));
    assert_eq!(r.exports["health"].unregister_line, Some(17));
    assert_eq!(r.exports["rate"].unregister_line, Some(18));
    assert_eq!(r.labels["rate"].placed_line, Some(8));
    let rate = r.labels["rate"].position.as_ref().unwrap();
    assert_eq!(rate.base, "bank");
    assert_eq!(rate.offset, 8);
    assert_eq!(
        r.data
            .iter()
            .map(|d| d.position.as_ref().unwrap().offset)
            .collect::<Vec<_>>(),
        [0, 8, 16, 18, 22]
    );
    assert!(
        t.run_lua(Some(42))
            .unwrap_err()
            .to_string()
            .contains("--check-aa")
    );
    assert_eq!(t.to_xml().unwrap(), xml);
}

#[test]
fn comments_and_lua_strings_never_become_aa_declarations() {
    let r = parse(
        r#"{ alloc(fake, 3) }
[ENABLE]
/* registersymbol(fake)
label(other) */
{$lua}
local sample=[=[
{$asm}
[DISABLE]
alloc(fake,4)
]=]
--[[
{$asm}
registersymbol(wrong)
]]
{$asm}
flag: dd setting // unknown scalar
[disable]
flag: dd 0"#,
    );
    assert_eq!(
        (r.lua_blocks, r.assembly_lines, r.errors, r.unsupported),
        (1, 2, 0, 0)
    );
    assert!(r.exports.is_empty() && r.allocations.is_empty() && r.labels.is_empty());
    assert_eq!(r.data[0].references, ["setting"]);
    assert_eq!(r.data[0].phase, Phase::Enable);
    assert_eq!(r.data[1].phase, Phase::Disable);
    assert_eq!(r.data[1].position.as_ref().unwrap().offset, 0);
}

#[test]
fn opaque_code_breaks_offsets_until_an_independent_origin() {
    let report = table("start: dd 1\nunknown(thing)\ndq 0\nother: db 0\n{$lua}\nreturn 'stuff'\n{$asm}\ndw 2\n[DISABLE]\ndd 0").check_aa().unwrap();
    let r = &report.records[0];
    assert_eq!(report.partial_records, 1);
    assert_eq!(report.mixed_partial_records, 1);
    assert_eq!((r.unsupported, r.errors), (1, 0));
    assert_eq!(r.findings[0].line, 2);
    assert_eq!(r.findings[0].operation, "unknown");
    assert_eq!(
        r.data
            .iter()
            .map(|d| d.position.is_some())
            .collect::<Vec<_>>(),
        [true, false, true, false, false]
    );
}

#[test]
fn sizes_are_decimal_by_default_and_overruns_keep_the_source_location() {
    let r = parse("alloc(buf,10,game)\nlabel(flag)\nbuf:\ndq 0\nflag: dd 1\ndb 0");
    assert_eq!(r.allocations["buf"].bytes, 10);
    assert_eq!(r.errors, 1);
    assert_eq!(r.findings[0].code, "allocation_overflow");
    assert_eq!(r.findings[0].line, 5);
    assert!(r.data[2].position.is_none());
}

#[test]
fn wildcard_cleanup_excludes_global_storage_and_preserves_earlier_lines() {
    let r = parse(
        "globalalloc(Shared,0x20)\nalloc(Scratch,4)\nalloc(Another,4)\n[disable]\ndealloc(Scratch)\ndealloc(*)\ndealloc(*)",
    );
    assert_eq!(r.errors, 0);
    assert_eq!(r.allocations["shared"].dealloc_line, None);
    assert_eq!(r.allocations["scratch"].dealloc_line, Some(5));
    assert_eq!(r.allocations["another"].dealloc_line, Some(6));
    assert!(r.allocations["shared"].global && r.exports.contains_key("shared"));
}

#[test]
fn malformed_directives_and_duplicate_definitions_are_diagnosed() {
    for (input, code) in [
        ("alloc(one)", "missing_size"),
        ("alloc(one,0)", "invalid_size"),
        ("label(x)\nalloc(X,8)", "duplicate_declaration"),
        ("label(x)\nx:\nX:", "duplicate_placement"),
        ("dd 1,,3", "missing_data"),
        ("registersymbol(x,,y)", "invalid_names"),
        ("registersymbol(x", "bad_parentheses"),
        ("{ unfinished", "incomplete_index"),
    ] {
        let r = parse(input);
        assert_eq!(r.errors, 1, "{input}");
        assert_eq!(r.findings[0].code, code);
    }
    let r = parse(&"alloc(,4)\n".repeat(90));
    assert_eq!(r.errors, 90);
    assert_eq!(r.findings.len(), 16);
    let late = parse(&format!("{}alloc(x,0)", "opaque()\n".repeat(32)));
    assert_eq!(late.findings.last().unwrap().code, "invalid_size");
    assert_eq!(late.findings.last().unwrap().line, 33);
    let t = table("{$broken\n{$lua}\nprint(1)");
    assert!(t.check_aa().unwrap().records[0].mixed);
    assert!(t.run_lua(Some(42)).is_err());
}

#[test]
fn pure_lua_and_empty_blocks_agree_with_the_lua_checker() {
    for (source, mixed) in [
        ("{$lua}\nprint(1)", false),
        ("{$lua}\n\n{$asm}\nflag: db 0", false),
        ("{$lua}\nprint(1)\n{$asm}\nunsupported()", true),
    ] {
        let t = table(source);
        let aa = t.check_aa().unwrap();
        assert_eq!(aa.records[0].mixed, mixed);
        assert_eq!(aa.mixed_records, t.check_lua().unwrap().mixed_records);
    }
}

#[test]
fn scoped_defines_evaluate_sizes_offsets_and_symbolic_data_references() {
    let source = r#"define(Count,#3)
define(Stride,$4)
[ENABLE]
Define ( Capacity, (count+1)*STRIDE )
alloc(Pool,Capacity)
define(Target,Pool+Stride)
label(score)
Target:
score: dd Count Player+Stride
[DISABLE]
define(Capacity,10)
Pool+Count*Stride: dd 0
dealloc(pool)"#;
    let r = parse(source);
    assert_eq!((r.unsupported, r.errors), (0, 0), "{r:?}");
    assert!(!r.defines_only);
    assert_eq!(r.definitions.len(), 5);
    assert_eq!(r.definitions[2].number, Some(16));
    assert_eq!(r.definitions[3].number, None);
    assert_eq!(r.definitions[4].phase, Phase::Disable);
    assert_eq!(r.definitions[4].number, Some(16));
    assert_eq!(r.allocations["pool"].bytes, 16);
    let at = r.labels["score"].position.as_ref().unwrap();
    assert_eq!((at.base.as_str(), at.offset), ("pool", 4));
    assert_eq!(r.data[0].references, ["player"]);
    assert_eq!(r.data[1].position.as_ref().unwrap().offset, 12);
    let overflow = parse(&source.replace("dd 0", "dq 0"));
    assert_eq!(overflow.findings[0].code, "allocation_overflow");
}

#[test]
fn definitions_are_bounded_and_invalid_names_and_cycles_are_reported() {
    for (s, code) in [
        ("define(Name,)", "bad_define"),
        ("define(FACE,#3)", "bad_define"),
        ("define(Name,1)\ndefine(NAME,2)", "duplicate_define"),
        ("define(Loop,loop+4)", "invalid_define_expression"),
        (
            "define(First,Second)\ndefine(Second,First)",
            "invalid_define_expression",
        ),
        (
            "define(Amount,#9223372036854775807+1)",
            "invalid_define_expression",
        ),
        ("define(Text,asm(1))", "invalid_define_expression"),
        ("define(Length,0)\nalloc(pool,Length)", "invalid_size"),
    ] {
        let r = parse(s);
        assert_eq!(r.errors, 1, "{r:?}");
        assert_eq!(r.findings[0].code, code);
        assert!(!r.defines_only);
    }
    let many = (0..257)
        .map(|i| format!("define(key{i},1)\n"))
        .collect::<String>();
    let r = parse(&many);
    assert_eq!(r.definitions.len(), 256);
    assert_eq!(r.findings[0].code, "define_limit");
}

#[test]
fn aliases_are_scoped_by_line_phase_and_run_and_leave_lua_text_untouched() {
    let source = r#"// define(Ignored,1)
define(SharedValue,#10)
{$lua}
assert(SharedValue == nil and getAddress('SharedValue')==10)
local sample=[[
{$asm}
define(Decoy,#2)
]]
assert(getAddressSafe('decoy')==nil and getAddressSafe('Ignored')==nil)
{$asm}
[ENABLE]
{$lua}
assert(getAddressSafe('Amount')==nil)
{$asm}
define(Amount,SharedValue*2)
define(OnlyEnable,$20)
{$lua}
assert(getAddress('AMOUNT')==20)
assert(getAddress('1000+Amount')==0x1014)
assert(getAddress('OnlyEnable')==32)
assert(not pcall(registerSymbol,'amount',90))
print('Amount',getAddress('Amount'))
{$asm}
[DISABLE]
define(Amount,#7)
{$lua}
assert(getAddress('Amount')==7 and getAddress('SharedValue')==10)
assert(getAddressSafe('OnlyEnable')==nil)
print('Off',getAddress('Amount'))"#;
    let t = table(source);
    let before = t.to_xml().unwrap();
    let report = t.check_aa().unwrap();
    let r = &report.records[0];
    assert!(r.mixed && r.defines_only);
    assert_eq!(r.definitions.len(), 4);
    for _ in 0..2 {
        let result = t.run_lua(Some(42)).unwrap();
        assert_eq!(result.output, ["Amount\t20", "Off\t7"]);
        assert!(result.symbols.is_empty());
    }
    assert_eq!(t.to_xml().unwrap(), before);
}

#[test]
fn mixed_preflight_rejects_late_aa_before_any_lua_runs() {
    for bad in [
        "dd 0",
        "registersymbol(foo)",
        "label: define(foo,#1)",
        "define(invalid,invalid)",
        "include(file)",
        "alloc(pool,8)",
        "{open",
    ] {
        let source = format!(
            "[ENABLE]\ndefine(SafeValue,1)\n{{$lua}}\nerror('early')\n{{$asm}}\n[DISABLE]\n{bad}"
        );
        let xml = table(&source).to_xml().unwrap().replace(
            "</CheatTable>",
            "<LuaScript>error('initializer')</LuaScript></CheatTable>",
        );
        let error = Table::parse(xml).unwrap().run_lua(Some(42)).unwrap_err();
        assert!(error.to_string().contains("--check-aa"), "{bad} {error:#}");
    }
}

#[test]
fn numeric_and_quoted_origins_keep_module_names_distinct_from_defines() {
    let r = parse(
        r#"define(Demo,1000)
define(Index,#4)
Demo+Index: dd 1
"Demo"+Index: dd 2
[Demo]+Index: dd 3"#,
    );
    assert_eq!(r.errors, 0);
    assert_eq!(r.unsupported, 1);
    let absolute = r.data[0].position.as_ref().unwrap();
    let module = r.data[1].position.as_ref().unwrap();
    assert_eq!((absolute.base.as_str(), absolute.offset), ("1004", 0));
    assert_eq!((module.base.as_str(), module.offset), ("\"demo\"", 4));
    assert_eq!(r.findings[0].line, 5);
}

#[test]
fn ce_unmodified_templates_64bit_and_32bit_with_implicit_labels_and_multi_hit_aob() {
    use cheat_star::{compat::run_aa_script_image, scan::MemoryImage};
    use std::collections::BTreeMap;

    let hex_bytes = |bs: &[u8]| -> String {
        bs.iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    };

    // 1. 64-bit CE template: non-unique AOB (2 hits -> picks first), implicit labels
    //    (no `label()`), `nop 2`, `mov [rbx+10], (float)100`, `vmovss`, `sqrtss`.
    let mut text64 = vec![0x90u8; 0x200];
    let pat = [0xF3, 0x0F, 0x10, 0x43, 0x10, 0x90, 0x90];
    text64[0x20..0x27].copy_from_slice(&pat);
    text64[0x80..0x87].copy_from_slice(&pat); // duplicate hit
    let cave64 = vec![0u8; 0x100];
    let json64 = format!(
        r#"{{"pointer_size":8,"modules":[{{"name":"game.exe","base":"140001000","size":"200"}}],"segments":[{{"address":"140001000","protection":"WX","bytes":"{}"}},{{"address":"140002000","protection":"WX","bytes":"{}"}}]}}"#,
        hex_bytes(&text64),
        hex_bytes(&cave64),
    );
    let img64 = MemoryImage::parse(json64.as_bytes()).unwrap();
    let script64 = r#"
[ENABLE]
aobscanmodule(INJECT, game.exe, F3 0F 10 43 10 90 90)
registersymbol(INJECT)
registersymbol(my_flag)

140002000:
  cmp [my_flag], 0
  je originalcode
  mov [rbx+10], (float)100
  mov [rbx+14], 1
  vmovss xmm0, [rbx+10]
  sqrtss xmm0, xmm0
originalcode:
  jmp return
my_flag:
  dd 1

INJECT:
  jmp 140002000
  nop 2
return:

[DISABLE]
INJECT:
  db F3 0F 10 43 10 90 90
unregistersymbol(INJECT)
unregistersymbol(my_flag)
"#;
    let mut syms64 = BTreeMap::new();
    let mut live64 = img64.clone();
    let res64 = run_aa_script_image(&mut live64, script64, true, &mut syms64).unwrap();
    // Picks the FIRST AOB hit (`0x140001020`), not the duplicate at `0x140001080`.
    assert_eq!(syms64["inject"], 0x0001_4000_1020);
    assert!(syms64["my_flag"] > 0x0001_4000_2000);
    // `jmp 140002000` (5 bytes) + `nop 2` (2 bytes `66 90`) = 7 bytes at INJECT.
    let hook64 = res64
        .patches
        .iter()
        .find(|p| p.address == 0x0001_4000_1020)
        .expect("hook patch at INJECT");
    assert_eq!(hook64.bytes.len(), 7);
    assert_eq!(hook64.bytes[0], 0xE9);
    assert_eq!(&hook64.bytes[5..7], &[0x66, 0x90]);
    // Disable cleanly restores original 7 bytes.
    let dis64 = run_aa_script_image(&mut live64, script64, false, &mut syms64).unwrap();
    let restore64 = dis64
        .patches
        .iter()
        .find(|p| p.address == 0x0001_4000_1020)
        .expect("restore patch at INJECT");
    assert_eq!(restore64.bytes, pat);

    // 2. 32-bit CE template: pushad/fld/fstp/popad, short `inc eax`/`mov eax,[addr]`,
    //    implicit labels, `nop 2`.
    let text32 = vec![0x90u8; 0x200];
    let cave32 = vec![0u8; 0x100];
    let json32 = format!(
        r#"{{"pointer_size":4,"modules":[{{"name":"game32.exe","base":"401000","size":"200"}}],"segments":[{{"address":"401000","protection":"WX","bytes":"{}"}},{{"address":"402000","protection":"WX","bytes":"{}"}}]}}"#,
        hex_bytes(&text32),
        hex_bytes(&cave32),
    );
    let img32 = MemoryImage::parse(json32.as_bytes()).unwrap();
    let script32 = r#"
[ENABLE]
00402000:
  pushad
  fld dword ptr [ebx+10]
  fadd dword ptr [bonus]
  fstp dword ptr [ebx+10]
  popad
  inc eax
  mov eax, [00402080]
  jmp return
bonus:
  dd (float)50

game32.exe+40:
  jmp 00402000
  nop 2
return:
"#;
    let mut syms32 = BTreeMap::new();
    let mut live32 = img32.clone();
    let res32 = run_aa_script_image(&mut live32, script32, true, &mut syms32).unwrap();
    let hook32 = res32
        .patches
        .iter()
        .find(|p| p.address == 0x0040_1040)
        .expect("hook patch at game32.exe+40");
    assert_eq!(hook32.bytes.len(), 7);
    assert_eq!(hook32.bytes[0], 0xE9);
    assert_eq!(&hook32.bytes[5..7], &[0x66, 0x90]);
}

#[test]
fn shared_lua_local_functions_work_in_enable_and_disable() {
    let source = r#"{$lua}
if syntaxcheck then return end
local factor = 3
local function double_it(x)
  return x * factor
end

[ENABLE]
print('on', double_it(4))

[DISABLE]
print('off', double_it(5))
"#;
    let t = table(source);
    let run = t.run_lua(Some(42)).unwrap();
    assert_eq!(run.output, ["on\t12", "off\t15"]);
}
