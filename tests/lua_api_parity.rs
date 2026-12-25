//! Comprehensive offline unit/integration tests for Step 9 CE Lua API parity.
use cheat_star::{
    Table,
    lua::{Availability, Session},
    scan::MemoryImage,
};

fn table(init: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
  <CheatEntry><ID>1</ID><Description>"Fixed"</Description><VariableType>Custom</VariableType>
  <CustomType>Stellaris Integer8 (x100000)</CustomType><Address>2000</Address></CheatEntry>
</CheatEntries><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn demo_image() -> MemoryImage {
    MemoryImage::parse(
        br#"{
  "pointer_size": 8,
  "modules": [{"name": "demo.bin", "base": "1000", "size": "2000"}],
  "segments": [
    {"address": "1000", "bytes": "55 48 89 E5 83 C0 01 C3 90 90 90 90", "protection": "X"},
    {"address": "2000", "bytes": "A0 86 01 00 00 00 00 00 2A 00 00 00 00 00 00 00", "protection": "W"}
  ]
}"#,
    )
    .unwrap()
}

#[test]
fn byte_table_conversions_cover_all_14_functions_signed_offsets_utf16_and_errors() {
    let run = table(
        r#"
        -- Word (unsigned & signed + offset + short-table zero-padding)
        local wt = wordToByteTable(0x1234)
        assert(#wt == 2 and wt[1] == 0x34 and wt[2] == 0x12)
        assert(byteTableToWord(wt) == 0x1234)
        assert(byteTableToWord({0xFF, 0xFF}) == 65535)
        assert(byteTableToWord({0xFF, 0xFF}, false) == 65535)
        assert(byteTableToWord({0xFF, 0xFF}, true) == -1)
        assert(byteTableToWord({0xAA, 0x34, 0x12}, false, 2) == 0x1234)
        assert(byteTableToWord({0xAA, 0xFE, 0xFF}, true, 2) == -2)
        assert(byteTableToWord({0x5A}) == 0x005A)
        assert(ByteTableToWord(WordToByteTable(-1), true) == -1)

        -- Dword (unsigned & signed + offset + short-table zero-padding)
        local dt = dwordToByteTable(0x80000001)
        assert(#dt == 4 and dt[1] == 1 and dt[2] == 0 and dt[3] == 0 and dt[4] == 0x80)
        assert(byteTableToDword(dt) == 0x80000001)
        assert(byteTableToDword(dt, false) == 0x80000001)
        assert(byteTableToDword(dt, true) == -2147483647)
        assert(byteTableToDword({0x99, 0x78, 0x56, 0x34, 0x12}, false, 2) == 0x12345678)
        assert(byteTableToDword({0x34, 0x12}) == 0x00001234)

        -- Qword (signed 64-bit Lua integer + offset)
        local qt = qwordToByteTable(0x0102030405060708)
        assert(#qt == 8 and qt[1] == 8 and qt[8] == 1)
        assert(byteTableToQword(qt) == 0x0102030405060708)
        assert(byteTableToQword(qwordToByteTable(-42)) == -42)
        assert(byteTableToQword({0xFF, 8, 7, 6, 5, 4, 3, 2, 1}, 2) == 0x0102030405060708)

        -- Float & Double
        local ft = floatToByteTable(1.5)
        assert(#ft == 4 and byteTableToFloat(ft) == 1.5)
        assert(byteTableToFloat({0xAA, ft[1], ft[2], ft[3], ft[4]}, 2) == 1.5)
        local dbt = doubleToByteTable(-3.25)
        assert(#dbt == 8 and byteTableToDouble(dbt) == -3.25)
        assert(byteTableToDouble({0xBB, dbt[1], dbt[2], dbt[3], dbt[4], dbt[5], dbt[6], dbt[7], dbt[8]}, 2) == -3.25)

        -- String & WideString (UTF-16LE incl. non-ASCII & astral emoji + NUL termination)
        local st = stringToByteTable('Hello\0World')
        assert(#st == 11 and st[1] == 72 and byteTableToString(st) == 'Hello\0World')
        assert(byteTableToString(st, 7) == 'World')
        assert(#stringToByteTable('') == 0 and byteTableToString({}) == '')

        local sample = 'Hi € 🚀'
        local wst = wideStringToByteTable(sample)
        assert(#wst == 14)
        assert(byteTableToWideString(wst) == sample)
        -- NUL-terminated UTF-16LE stops at 0x0000
        local nulled = {0x41, 0x00, 0x42, 0x00, 0x00, 0x00, 0x43, 0x00}
        assert(byteTableToWideString(nulled) == 'AB')
        assert(byteTableToWideString(nulled, 3) == 'B')

        -- Malformed input errors
        assert(not pcall(byteTableToWord, 'not-a-table'))
        assert(not pcall(byteTableToDword, {-1, 0, 0, 0}))
        assert(not pcall(byteTableToQword, {256, 0, 0, 0}))
        assert(not pcall(byteTableToFloat, {1.5, 0, 0, 0}))
        assert(not pcall(byteTableToString, {'bad'}))
        assert(not pcall(byteTableToWideString, {300, 0}))
        assert(not pcall(wordToByteTable, 1.5))
        assert(not pcall(dwordToByteTable, '123'))
        assert(not pcall(qwordToByteTable, nil))
        assert(not pcall(floatToByteTable, '1.5'))
        assert(not pcall(doubleToByteTable, {}))
        assert(not pcall(stringToByteTable, 42))
        assert(not pcall(wideStringToByteTable, 42))
        print('bytetable-ok')
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(run.output, ["bytetable-ok"]);
}

#[test]
fn global_bitwise_operators_are_always_available_without_extended_stdlib() {
    let run = table(
        r#"
        -- Verify extendedStdlib is OFF (bit32 == nil), yet CE bAnd..bNot exist!
        assert(bit32 == nil)
        assert(bAnd(0xF0F0, 0x0FF0) == 0x00F0)
        assert(bOr(0xF000, 0x000F) == 0xF00F)
        assert(bXor(0xAAAA, 0xFFFF) == 0x5555)
        assert(bShl(1, 40) == (1 << 40))
        assert(bShr(0x100, 4) == 0x10)
        assert(bNot(0) == -1 and bNot(-1) == 0)
        assert(BAnd(0xFF, 0x0F) == 0x0F)
        assert(not pcall(bAnd, 1.5, 2))
        assert(not pcall(bNot, 'x'))
        -- Strict arity matching LuaBinary.pas:16-67
        assert(not pcall(bOr, 1, 2, 4))
        assert(not pcall(bNot, 0, 9))
        assert(not pcall(bAnd, 1))
        assert(not pcall(bAnd, 1, 2, 3))
        assert(not pcall(bXor, 1))
        assert(not pcall(bXor, 1, 2, 3))
        assert(not pcall(bShl, 1))
        assert(not pcall(bShl, 1, 2, 3))
        assert(not pcall(bShr, 1))
        assert(not pcall(bShr, 1, 2, 3))
        assert(not pcall(bNot))
        print('bitwise-ok')
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(run.output, ["bitwise-ok"]);
}

#[test]
fn collectgarbage_and_load_enforce_sandbox_and_reject_unsafe_modes() {
    let run = table(
        r#"
        -- Safe collectgarbage modes work
        collectgarbage()
        collectgarbage('collect')
        local kb = collectgarbage('count')
        assert(type(kb) == 'number' and kb > 0)
        assert(type(collectgarbage('isrunning')) == 'boolean')
        assert(type(collectgarbage('step', 0)) == 'boolean')
        -- Unsafe modes that could disable GC or alter pacing are rejected
        for _, bad in ipairs({'stop', 'restart', 'setpause', 'setstepmul', 'bogus'}) do
          assert(not pcall(collectgarbage, bad), 'expected rejection for ' .. bad)
        end

        -- Safe text-only load()
        local f, err = load('return 20 + 22', 'calc', 't')
        assert(type(f) == 'function' and err == nil and f() == 42)
        -- Defaults to sandboxed _ENV (never host _G)
        local envCheck = load('return io, os, debug, getCEVersion()')
        local vIo, vOs, vDbg, vCe = envCheck()
        assert(vIo == nil and vOs == nil and vDbg == nil and vCe == 7.5)
        -- Custom env works
        local customFn = load('return x * 3', 'expr', 't', {x = 7})
        assert(customFn() == 21)
        -- Binary chunks and binary modes are rejected
        local bf1, berr1 = load('\27Lua\x53\x00')
        assert(bf1 == nil and type(berr1) == 'string')
        local bf2, berr2 = load('return 1', 'x', 'b')
        assert(bf2 == nil and berr2:find('Binary'))
        local bf3, berr3 = load('return 1', 'x', 'bt')
        assert(bf3 == nil and berr3:find('Binary'))
        -- Syntax error returns nil, msg
        local sf, serr = load('return +')
        assert(sf == nil and type(serr) == 'string')
        -- Oversized chunk (> 256 KiB) rejected
        assert(not pcall(load, string.rep(' ', 256 * 1024 + 1)))
        print('gc-load-ok')
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(run.output, ["gc-load-ok"]);

    // Infinite loop inside load() still hits instruction limit!
    let err = table("local f = load('while true do end'); f()")
        .run_lua(None)
        .unwrap_err();
    assert!(err.to_string().contains("limit"), "{err:#}");
}

#[test]
fn process_metadata_auto_attach_list_strings_and_memory_view_form_work_offline() {
    let run = table(
        r#"
        assert(process == nil)
        assert(getCEVersion() == 7.5 and GetCEVersion() == 7.5)
        local pl = getProcesslist()
        assert(type(pl) == 'table' and next(pl) == nil)
        assert(type(getProcessList) == 'function' and type(getProcesslist) == 'function')
        local pl2 = getProcessList()
        assert(type(pl2) == 'table' and next(pl2) == nil)
        local sl = createStringList()
        sl.add('old')
        getProcesslist(sl)
        assert(sl.Count == 0)
        sl.add('old2')
        getProcessList(sl)
        assert(sl.Count == 0)
        assert(not pcall(getProcesslist, {add = function() end}))
        assert(getProcessIDFromProcessName('RDR2.exe') == nil)
        assert(openProcess('RDR2.exe') == false)
        assert(OpenProcess(1234) == false)

        -- Session-persistent getAutoAttachList() + legacy strings_* wrappers
        local aa = getAutoAttachList()
        assert(aa == getAutoAttachList())
        assert(strings_getCount(aa) == 0)
        strings_add(aa, 'RDR2.exe')
        strings_add(aa, 'BG3.exe')
        assert(strings_getCount(aa) == 2)
        assert(strings_getString(aa, 0) == 'RDR2.exe')
        assert(strings_indexOf(aa, 'bg3.exe') == 1)
        strings_setString(aa, 1, 'bg3_dx11.exe')
        assert(strings_getString(aa, 1) == 'bg3_dx11.exe')
        assert(strings_getText(aa):find('RDR2.exe', 1, true))
        strings_remove(aa, 'RDR2.exe')
        assert(strings_getCount(aa) == 1)
        strings_delete(aa, 0)
        assert(strings_getCount(aa) == 0)
        strings_setText(aa, 'foo.exe\nbar.exe')
        assert(strings_getCount(aa) == 2)
        strings_clear(aa)
        assert(strings_getCount(aa) == 0)

        -- Virtual getMemoryViewForm()
        local mv = getMemoryViewForm()
        assert(mv == getMemoryViewForm() and mv == MemoryBrowser)
        assert(mv.Caption == 'Memory Viewer')
        assert(mv.Visible == false)
        mv.Show()
        assert(mv.Visible == true)
        mv.hide()
        assert(mv.Visible == false)
        assert(mv.DisassemblerView ~= nil and mv.HexadecimalView ~= nil)
        mv.DisassemblerView.SelectedAddress = 0x1000
        assert(mv.DisassemblerView.SelectedAddress == 0x1000)
        mv.HexadecimalView.Address = 0x2000
        assert(mv.HexadecimalView.Address == 0x2000)
        assert(not pcall(mv.destroy))
        print('meta-ui-ok')
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(run.output, ["meta-ui-ok"]);
    assert!(run.virtual_ui.is_some());
}

#[test]
fn register_custom_type_auto_assembler_emulates_stellaris_bswap_and_validates_asm() {
    let img = demo_image();
    let run = table(
        r#"
        local ct = registerCustomTypeAutoAssembler([[
alloc(TypeName,256)
alloc(ByteSize,8)
alloc(ConvertRoutine,1024)
alloc(ConvertBackRoutine,1024)

TypeName:
db 'Stellaris Integer8 (x100000)',0

ByteSize:
dd 8

ConvertRoutine:
push rdx
push r8
mov r8, #100000
mov rax,[rcx]
xor rdx,rdx
idiv r8
pop r8
pop rdx
ret

ConvertBackRoutine:
push rax
push rcx
push rdx
push r8

mov r8, #100000
imul rcx,rcx,#100000
mov rax,[rdx]
xor rdx,rdx
idiv r8
mov rax,rdx
add rax,rcx

pop r8
pop rdx
pop rcx
mov [rdx],rax
pop rax
ret
]])
        assert(ct ~= nil and ct == getCustomType('Stellaris Integer8 (x100000)'))
        assert(ct.Name == 'Stellaris Integer8 (x100000)' and ct.ByteSize == 8 and ct.scriptUsesFloat == false)
        assert(ct.CustomTypeType == 0)
        -- 100000 (0x0186A0) -> 1; 250000 -> 2; -250000 -> -2 (truncating toward zero)
        assert(ct.byteTableToValue(qwordToByteTable(100000)) == 1)
        assert(ct.byteTableToValue(qwordToByteTable(250000)) == 2)
        assert(ct.byteTableToValue(qwordToByteTable(-250000)) == -2)
        -- Remainder-preserving converter MUST reject isolated valueToByteTable without a readable target
        local okIso, errIso = pcall(ct.valueToByteTable, 42)
        assert(not okIso and tostring(errIso):find('remainder', 1, true), tostring(errIso))
        -- With a readable target address (0x2000 currently holds 100000, remainder 0), it encodes faithfully
        local enc = ct.valueToByteTable(42, 0x2000)
        assert(#enc == 8 and byteTableToQword(enc) == 4200000)
        assert(ct.byteTableToValue(enc, 0x2000) == 42)

        -- Works with a Custom memory record on simulated memory!
        local rec = getAddressList().getMemoryRecordByID(1)
        assert(rec.NumericalValue == 1)
        rec.Value = '7'
        assert(readQword(0x2000) == 700000 and rec.NumericalValue == 7)

        -- ByteSwap custom type round-trip
        local be = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'BigEndian4',0
ByteSize:
dd 4
ConvertRoutine:
mov eax,[rcx]
bswap eax
ret
ConvertBackRoutine:
mov eax,ecx
bswap eax
mov [rdx],eax
ret
]])
        assert(be.byteTableToValue({0x12, 0x34, 0x56, 0x78}) == 0x12345678)
        local beb = be.valueToByteTable(0x12345678)
        assert(beb[1] == 0x12 and beb[2] == 0x34 and beb[3] == 0x56 and beb[4] == 0x78)

        -- Unrecognized valid assembly registers metadata and errors cleanly on convert
        local custom = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'ObfuscatedXor',0
ByteSize:
dd 4
ConvertRoutine:
mov eax,[rcx]
xor eax,12345678
ret
ConvertBackRoutine:
mov eax,ecx
xor eax,12345678
mov [rdx],eax
ret
]])
        assert(custom == getCustomType('ObfuscatedXor') and custom.ByteSize == 4)
        local okConv, errConv = pcall(custom.byteTableToValue, {1, 2, 3, 4})
        assert(not okConv and tostring(errConv):find('unsupported native conversion routine', 1, true))

        -- Invalid AA script rejected
        assert(not pcall(registerCustomTypeAutoAssembler, 'TypeName:\ndb "NoRoutines",0'))
        assert(not pcall(registerCustomTypeAutoAssembler, [[
TypeName:
db 'BadAsm',0
ByteSize:
dd 4
ConvertRoutine:
totally_invalid_mnemonic eax
ret
ConvertBackRoutine:
ret
]]))
        print('custom-aa-ok')
    "#,
    )
    .run_lua_with_options(Session {
        image: Some(&img),
        simulate: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(run.output, ["custom-aa-ok"]);
}

#[test]
fn offline_image_previous_opcode_patch_cas_full_access_pause_and_ro_rejections() {
    let img = demo_image();

    // 1. Read-only image: getPreviousOpcode works; mutating ops fail with read_only; debug_setBreakpoint fails cleanly.
    let ro_run = table(
        r#"
        assert(getPreviousOpcode(0x1008) == 0x1007)
        assert(getPreviousOpcode(0x1007) == 0x1004)
        assert(getPreviousOpcode(0x1004) == 0x1001)
        assert(getPreviousOpcode(0x1001) == 0x1000)

        local ok1, e1 = pcall(patchCode, 0x1000, '55 48', '90 90')
        assert(not ok1 and tostring(e1):find('read_only'), tostring(e1))
        local ok2, e2 = pcall(compareExchangeInteger, 0x2008, 42, 99)
        assert(not ok2 and tostring(e2):find('read_only'), tostring(e2))
        local ok3, e3 = pcall(fullAccess, 0x1000, 8)
        assert(not ok3 and tostring(e3):find('read_only'), tostring(e3))
        local ok4, e4 = pcall(pause)
        assert(not ok4 and tostring(e4):find('read_only'), tostring(e4))
        local ok5, e5 = pcall(unpause)
        assert(not ok5 and tostring(e5):find('read_only'), tostring(e5))

        -- Offline debugger APIs
        assert(bptExecute == 0 and bptAccess == 1 and bptWrite == 2)
        assert(bpmInt3 == 0 and bpmDebugRegister == 1 and bpmException == 2)
        assert(#debug_getBreakpointList() == 0)
        assert(debug_removeBreakpoint(0x2008) == false)
        local hits = debug_getBreakpointHits()
        assert(hits.active == false and hits.total_hits == 0 and #hits.hits == 0)
        local okBp, errBp = pcall(debug_setBreakpoint, 0x2008, 4, bptWrite, bpmDebugRegister)
        assert(not okBp and tostring(errBp):find('live Linux session'), tostring(errBp))
        local okInt3, errInt3 = pcall(debug_setBreakpoint, 0x2008, 4, bptWrite, bpmInt3)
        assert(not okInt3 and tostring(errInt3):find('bpmDebugRegister'), tostring(errInt3))
        print('ro-offline-ok')
    "#,
    )
    .run_lua_with_image(None, Some(&img))
    .unwrap();
    assert_eq!(ro_run.output, ["ro-offline-ok"]);

    // 2. Simulated writable image: patchCode, compareExchangeInteger, fullAccess, pause/unpause all work!
    let sim_run = table(
        r#"
        -- patchCode: match writes replacement (with and without spaces), mismatch fails with StaleBytes
        assert(patchCode(0x1000, '55 48 89 E5', '90909090') == true)
        local b1, b2, b3, b4 = readBytes(0x1000, 4)
        assert(b1 == 0x90 and b2 == 0x90 and b3 == 0x90 and b4 == 0x90)
        local okStale, errStale = pcall(patchCode, 0x1000, '55 48 89 E5', 'CC CC CC CC')
        assert(not okStale and tostring(errStale):lower():find('did not match'), tostring(errStale))
        assert(not pcall(patchCode, 0x1000, '90', '90 90'))
        assert(not pcall(patchCode, 0x1000, '', ''))

        -- compareExchangeInteger: 42 -> 99 succeeds, stale 42 -> 100 returns false
        assert(readInteger(0x2008) == 42)
        assert(compareExchangeInteger(0x2008, 42, 99) == true)
        assert(readInteger(0x2008) == 99)
        assert(compareExchangeInteger(0x2008, 42, 100) == false)
        assert(readInteger(0x2008) == 99)

        -- fullAccess on mapped span succeeds, unmapped fails
        assert(fullAccess(0x1000, 8) == true)
        assert(not pcall(fullAccess, 0x9999000, 8))

        -- pause / unpause track virtual paused state
        assert(pause() == true)
        assert(unpause() == true)
        print('sim-offline-ok')
    "#,
    )
    .run_lua_with_options(Session {
        image: Some(&img),
        simulate: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(sim_run.output, ["sim-offline-ok"]);
    assert!(sim_run.writes.unwrap().operations >= 3);
}

#[test]
fn audit_classifies_all_step9_apis_accurately() {
    let report = table(
        r#"
        getCEVersion()
        getProcesslist()
        getProcessList()
        getProcessIDFromProcessName('x')
        openProcess('x')
        OpenProcess(1)
        getAutoAttachList()
        collectgarbage()
        load('return 1')
        registerCustomTypeAutoAssembler('')
        byteTableToWord({})
        byteTableToDword({})
        byteTableToQword({})
        byteTableToFloat({})
        byteTableToDouble({})
        byteTableToString({})
        byteTableToWideString({})
        wordToByteTable(1)
        dwordToByteTable(1)
        qwordToByteTable(1)
        floatToByteTable(1)
        doubleToByteTable(1)
        stringToByteTable('a')
        wideStringToByteTable('a')
        bAnd(1, 2)
        bOr(1, 2)
        bXor(1, 2)
        bShl(1, 2)
        bShr(1, 2)
        bNot(1)
        getMemoryViewForm()
        getPreviousOpcode(0x1000)
        debug_setBreakpoint(0x1000)
        debug_getBreakpointList()
        debug_removeBreakpoint(0x1000)
        debug_getBreakpointHits()
        patchCode(0x1000, '90', '90')
        compareExchangeInteger(0x1000, 1, 2)
        fullAccess(0x1000, 4)
        pause()
        unpause()
    "#,
    )
    .audit_lua()
    .unwrap();
    assert_eq!(report.unresolved_calls, 0, "{report:?}");
    let avail = |name: &str| {
        report
            .globals
            .iter()
            .find(|g| g.name == name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .availability
    };
    assert_eq!(avail("getMemoryViewForm"), Availability::Virtual);
    assert_eq!(avail("getPreviousOpcode"), Availability::Memory);
    assert_eq!(avail("debug_setBreakpoint"), Availability::Memory);
    assert_eq!(avail("debug_getBreakpointList"), Availability::Memory);
    assert_eq!(avail("debug_removeBreakpoint"), Availability::Memory);
    assert_eq!(avail("debug_getBreakpointHits"), Availability::Memory);
    assert_eq!(avail("patchCode"), Availability::Simulation);
    assert_eq!(avail("compareExchangeInteger"), Availability::Simulation);
    assert_eq!(avail("fullAccess"), Availability::Simulation);
    assert_eq!(avail("pause"), Availability::Simulation);
    assert_eq!(avail("unpause"), Availability::Simulation);
    assert_eq!(avail("getCEVersion"), Availability::Offline);
    assert_eq!(avail("getProcesslist"), Availability::Offline);
    assert_eq!(avail("getProcessList"), Availability::Offline);
    assert_eq!(avail("openProcess"), Availability::Offline);
    assert_eq!(avail("OpenProcess"), Availability::Offline);
    assert_eq!(avail("load"), Availability::Offline);
    assert_eq!(avail("collectgarbage"), Availability::Offline);
    assert_eq!(avail("bAnd"), Availability::Offline);
    assert_eq!(avail("byteTableToWord"), Availability::Offline);
    assert_eq!(
        avail("registerCustomTypeAutoAssembler"),
        Availability::Offline
    );
}

#[test]
fn adversarial_step9_regressions_gc_step_aa_load_cas_custom_aa_and_bounds() {
    let img = demo_image();

    // 1. Plain offline run (backend == None) matches --audit-lua availability (no backend-only globals)
    //    and rejects collectgarbage('step', ...) above 65536 or C int sign-wrap 0x80000000,
    //    plus byteTable startIndex == math.maxinteger never wraps to math.mininteger!
    let offline_run = table(
        r#"
        assert(pause == nil and unpause == nil)
        assert(patchCode == nil and fullAccess == nil and compareExchangeInteger == nil)
        assert(getPreviousOpcode == nil and debug_setBreakpoint == nil)

        -- #1: collectgarbage('step', arg) rejects C int truncation / huge values
        assert(not pcall(collectgarbage, 'step', 0x80000000))
        assert(not pcall(collectgarbage, 'step', 65537))
        assert(not pcall(collectgarbage, 'step', -1))
        assert(not pcall(collectgarbage, 'step', '10'))
        assert(type(collectgarbage('step', 64)) == 'boolean')

        -- #6b: math.maxinteger start index must zero-pad, never wrap to math.mininteger
        local evil = {[math.mininteger] = 0x42, [math.mininteger + 1] = 0x43}
        assert(byteTableToWord(evil, false, math.maxinteger) == 0)
        assert(byteTableToDword(evil, false, math.maxinteger) == 0)

        -- #5a: UTF-8 TypeName preserved without double-encoding
        local utf8_ct = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'Café x100',0
ByteSize:
dd 4
ConvertRoutine:
mov eax,[rcx]
ret
ConvertBackRoutine:
mov [rdx],ecx
ret
]])
        assert(utf8_ct.Name == 'Café x100' and getCustomType('Café x100') == utf8_ct)

        -- #5b: alloc'd data label placed AFTER ConvertRoutine parses & emulates FixedPointFloat
        local fp = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(UsesFloat,1)
alloc(Scale,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'FloatScale100',0
ByteSize:
dd 4
UsesFloat:
db 1
ConvertRoutine:
mov eax,[rcx]
cvtsi2ss xmm0,eax
divss xmm0,[Scale]
ret
ConvertBackRoutine:
mulss xmm0,[Scale]
cvttss2si eax,xmm0
mov [rdx],eax
ret
Scale:
dd (float)100.0
]])
        assert(fp == getCustomType('FloatScale100') and fp.scriptUsesFloat == true)
        assert(math.abs(fp.byteTableToValue(dwordToByteTable(250)) - 2.5) < 0.001)
        assert(byteTableToDword(fp.valueToByteTable(2.5)) == 250)

        -- #5c: mismatched float ConvertBackRoutine scale -> Unsupported
        local mismatch_fp = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(UsesFloat,1)
alloc(ScaleA,4)
alloc(ScaleB,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'MismatchFloat',0
ByteSize:
dd 4
UsesFloat:
db 1
ConvertRoutine:
mov eax,[rcx]
cvtsi2ss xmm0,eax
divss xmm0,[ScaleA]
ret
ConvertBackRoutine:
mulss xmm0,[ScaleB]
cvttss2si eax,xmm0
mov [rdx],eax
ret
ScaleA:
dd (float)100.0
ScaleB:
dd (float)10.0
]])
        local okMis, errMis = pcall(mismatch_fp.byteTableToValue, {1, 0, 0, 0})
        assert(not okMis and tostring(errMis):find('unsupported native conversion routine', 1, true))

        -- #5c: extra xor/arithmetic alongside idiv must NOT be misclassified as pure FixedPointInt
        local sneaky = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'SneakyXorDiv',0
ByteSize:
dd 4
ConvertRoutine:
mov eax,[rcx]
xor eax,12345678
mov r8d,#10
xor edx,edx
idiv r8d
ret
ConvertBackRoutine:
imul eax,ecx,#10
xor eax,12345678
mov [rdx],eax
ret
]])
        local okSn, errSn = pcall(sneaky.byteTableToValue, {100, 0, 0, 0})
        assert(not okSn and tostring(errSn):find('unsupported native conversion routine', 1, true))

        -- #5c: fixed-point integer overflow in valueToByteTable is rejected
        local scaled8 = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'OverflowCheck',0
ByteSize:
dd 8
ConvertRoutine:
mov r8,#100000
mov rax,[rcx]
xor rdx,rdx
idiv r8
ret
ConvertBackRoutine:
imul rcx,rcx,#100000
mov [rdx],rcx
ret
]])
        assert(not pcall(scaled8.valueToByteTable, math.maxinteger))
        assert(not pcall(scaled8.valueToByteTable, math.mininteger))
        print('offline-reg-ok')
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(offline_run.output, ["offline-reg-ok"]);

    // 2. Simulated image: #3 load() inside autoAssembleCheck must not leak globals,
    //    #4 compareExchangeInteger rejects out-of-range 64-bit ints & strings,
    //    #6c patchCode rejects > 4096-byte whitespace-padded hex strings.
    let sim_run = table(
        r#"
        -- #3: load() inside autoAssembleCheck writes only to check sandbox, never caller _ENV
        assert(leaked_from_aa == nil)
        local okChk, errChk = autoAssembleCheck("{$lua}\nload('leaked_from_aa = 123')()\n{$asm}", true)
        assert(okChk == true, tostring(errChk))
        assert(leaked_from_aa == nil, 'load() inside autoAssembleCheck leaked into caller _ENV!')

        -- #4: compareExchangeInteger rejects out-of-32-bit-range ints and numeric strings
        assert(readInteger(0x2008) == 42)
        assert(not pcall(compareExchangeInteger, 0x2008, 0x10000002A, 99))
        assert(not pcall(compareExchangeInteger, 0x2008, 42, 0x100000000))
        assert(not pcall(compareExchangeInteger, 0x2008, -0x80000001, 1))
        assert(not pcall(compareExchangeInteger, 0x2008, '42', 99))
        assert(readInteger(0x2008) == 42)
        -- Signed i32 negative & unsigned u32 max are accepted
        assert(compareExchangeInteger(0x2008, 42, -1) == true)
        assert(compareExchangeInteger(0x2008, 0xFFFFFFFF, 42) == true)

        -- #6c: oversized padded hex string rejected before compact allocation
        local hugeHex = string.rep(' ', 4100) .. '90'
        assert(not pcall(patchCode, 0x1000, hugeHex, '90'))
        print('sim-reg-ok')
    "#,
    )
    .run_lua_with_options(Session {
        image: Some(&img),
        simulate: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(sim_run.output, ["sim-reg-ok"]);
}

#[test]
fn step9_valutazione_findings_1_to_5_custom_aa_precision_remainder_and_metadata() {
    // Finding #1: strict identity & byte-swap width matching (asymmetric values)
    let run_f1_f3_f4_f5 = table(
        r#"
        -- #1a: constant-7 converter MUST be rejected as Unsupported (never returns 42)
        local const7 = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'Const7',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, 7
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
]])
        assert(const7.CustomTypeType == 0)
        local okC7, errC7 = pcall(const7.byteTableToValue, dwordToByteTable(42))
        assert(not okC7 and tostring(errC7):find('unsupported native conversion routine', 1, true), tostring(errC7))

        -- #1b: 32-bit rol/ror by 8 is a rotation, NOT a 4-byte swap -> Unsupported
        local rol32 = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'Rol32By8',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
rol eax, 8
ret
ConvertBackRoutine:
mov eax, ecx
ror eax, 8
mov [rdx], eax
ret
]])
        local okRol, errRol = pcall(rol32.byteTableToValue, dwordToByteTable(0x12345678))
        assert(not okRol and tostring(errRol):find('unsupported native conversion routine', 1, true), tostring(errRol))

        -- #1c: valid 2/4/8-byte swaps tested with asymmetric values
        local swap2_xchg = registerCustomTypeAutoAssembler([[
TypeName:
db 'Swap2Xchg',0
ByteSize:
dd 2
ConvertRoutine:
movzx eax, word ptr [rcx]
xchg al, ah
ret
ConvertBackRoutine:
mov ax, cx
xchg al, ah
mov [rdx], ax
ret
]])
        assert(swap2_xchg.byteTableToValue({0x12, 0x34}) == 0x1234)
        local s2x = swap2_xchg.valueToByteTable(0x1234)
        assert(s2x[1] == 0x12 and s2x[2] == 0x34)

        local swap2_rol = registerCustomTypeAutoAssembler([[
TypeName:
db 'Swap2Rol',0
ByteSize:
dd 2
ConvertRoutine:
mov ax, [rcx]
rol ax, 8
ret
ConvertBackRoutine:
mov ax, cx
ror ax, 8
mov [rdx], ax
ret
]])
        assert(swap2_rol.byteTableToValue({0x12, 0x34}) == 0x1234)
        local s2r = swap2_rol.valueToByteTable(0x1234)
        assert(s2r[1] == 0x12 and s2r[2] == 0x34)

        local swap4 = registerCustomTypeAutoAssembler([[
TypeName:
db 'Swap4Asym',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
bswap eax
ret
ConvertBackRoutine:
mov eax, ecx
bswap eax
mov [rdx], eax
ret
]])
        assert(swap4.byteTableToValue({0x12, 0x34, 0x56, 0x78}) == 0x12345678)
        local s4 = swap4.valueToByteTable(0x12345678)
        assert(s4[1] == 0x12 and s4[2] == 0x34 and s4[3] == 0x56 and s4[4] == 0x78)

        local swap8 = registerCustomTypeAutoAssembler([[
TypeName:
db 'Swap8Asym',0
ByteSize:
dd 8
ConvertRoutine:
mov rax, [rcx]
bswap rax
ret
ConvertBackRoutine:
mov rax, rcx
bswap rax
mov [rdx], rax
ret
]])
        assert(swap8.byteTableToValue({0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF}) == 0x0123456789ABCDEF)
        local s8 = swap8.valueToByteTable(0x0123456789ABCDEF)
        assert(s8[1] == 0x01 and s8[2] == 0x23 and s8[7] == 0xCD and s8[8] == 0xEF)

        -- #3a: FloatScale100 with cvttss2si truncates toward zero (1.125 -> 112, -1.125 -> -112)
        local fp_trunc = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(UsesFloat,1)
alloc(Scale,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'FloatTrunc100',0
ByteSize:
dd 4
UsesFloat:
db 1
ConvertRoutine:
mov eax, [rcx]
cvtsi2ss xmm0, eax
divss xmm0, [Scale]
ret
ConvertBackRoutine:
mulss xmm0, [Scale]
cvttss2si eax, xmm0
mov [rdx], eax
ret
Scale:
dd (float)100.0
]])
        assert(byteTableToDword(fp_trunc.valueToByteTable(1.125), true) == 112)
        assert(byteTableToDword(fp_trunc.valueToByteTable(-1.125), true) == -112)

        -- #3b: cvtss2si uses IEEE round-to-nearest-even (112.5 -> 112, 113.5 -> 114, -112.5 -> -112, -113.5 -> -114)
        local fp_rne = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(UsesFloat,1)
alloc(Scale,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'FloatRne100',0
ByteSize:
dd 4
UsesFloat:
db 1
ConvertRoutine:
mov eax, [rcx]
cvtsi2ss xmm0, eax
divss xmm0, [Scale]
ret
ConvertBackRoutine:
mulss xmm0, [Scale]
cvtss2si eax, xmm0
mov [rdx], eax
ret
Scale:
dd (float)100.0
]])
        assert(byteTableToDword(fp_rne.valueToByteTable(1.125), true) == 112)
        assert(byteTableToDword(fp_rne.valueToByteTable(1.135), true) == 114)
        assert(byteTableToDword(fp_rne.valueToByteTable(-1.125), true) == -112)
        assert(byteTableToDword(fp_rne.valueToByteTable(-1.135), true) == -114)

        -- #3b2: integer-backed float without cvtt*/cvt* in ConvertBackRoutine -> Unsupported
        local fp_no_cvt = registerCustomTypeAutoAssembler([[
alloc(TypeName,64)
alloc(ByteSize,4)
alloc(UsesFloat,1)
alloc(Scale,4)
alloc(ConvertRoutine,64)
alloc(ConvertBackRoutine,64)
TypeName:
db 'FloatNoCvt',0
ByteSize:
dd 4
UsesFloat:
db 1
ConvertRoutine:
mov eax, [rcx]
cvtsi2ss xmm0, eax
divss xmm0, [Scale]
ret
ConvertBackRoutine:
mulss xmm0, [Scale]
movss [rdx], xmm0
ret
Scale:
dd (float)100.0
]])
        assert(not pcall(fp_no_cvt.valueToByteTable, 1.5))

        -- #3c: sar 1-bit on -3 returns -2; shr 1-bit on -3 (0xFFFFFFFD) returns 0x7FFFFFFE
        local sar1 = registerCustomTypeAutoAssembler([[
TypeName:
db 'SarOne',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
sar eax, 1
ret
ConvertBackRoutine:
mov eax, ecx
shl eax, 1
mov [rdx], eax
ret
]])
        assert(sar1.byteTableToValue(dwordToByteTable(-3)) == -2)
        assert(byteTableToDword(sar1.valueToByteTable(-2), true) == -4)

        local shr1 = registerCustomTypeAutoAssembler([[
TypeName:
db 'ShrOne',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
shr eax, 1
ret
ConvertBackRoutine:
mov eax, ecx
shl eax, 1
mov [rdx], eax
ret
]])
        assert(shr1.byteTableToValue(dwordToByteTable(-3)) == 0x7FFFFFFE)
        assert(byteTableToDword(shr1.valueToByteTable(0x7FFFFFFE), false) == 0xFFFFFFFC)

        -- #3d: unsigned div vs signed idiv on 0xFFFFFFFF
        local udiv10 = registerCustomTypeAutoAssembler([[
TypeName:
db 'UDiv10',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
xor edx, edx
mov r8d, #10
div r8d
ret
ConvertBackRoutine:
mov eax, ecx
mov r8d, #10
mul r8d
mov [rdx], eax
ret
]])
        assert(udiv10.byteTableToValue(dwordToByteTable(0xFFFFFFFF)) == 429496729)
        assert(byteTableToDword(udiv10.valueToByteTable(429496729), false) == 4294967290)
        assert(not pcall(udiv10.valueToByteTable, -1))

        -- #4: internal labels (label-only, label + valid insn, label + const mov, label + invalid insn)
        local lbl_only = registerCustomTypeAutoAssembler([[
TypeName:
db 'LblOnly',0
ByteSize:
dd 4
ConvertRoutine:
inner:
mov eax, [rcx]
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
]])
        assert(lbl_only.byteTableToValue(dwordToByteTable(1234)) == 1234)

        local lbl_nop = registerCustomTypeAutoAssembler([[
TypeName:
db 'LblNop',0
ByteSize:
dd 4
ConvertRoutine:
inner: nop
mov eax, [rcx]
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
]])
        assert(lbl_nop.byteTableToValue(dwordToByteTable(5678)) == 5678)

        local lbl_const = registerCustomTypeAutoAssembler([[
TypeName:
db 'LblConst',0
ByteSize:
dd 4
ConvertRoutine:
mov eax, [rcx]
inner: mov eax, 7
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
]])
        assert(not pcall(lbl_const.byteTableToValue, dwordToByteTable(42)))

        assert(not pcall(registerCustomTypeAutoAssembler, [[
TypeName:
db 'LblBadInsn',0
ByteSize:
dd 4
ConvertRoutine:
inner: totally_invalid_mnemonic eax
mov eax, [rcx]
ret
ConvertBackRoutine:
mov [rdx], ecx
ret
]]))

        -- #5: CustomTypeType enum (0=AA, 1=Lua) & metadata reset on overwrite
        assert(swap4.CustomTypeType == 0 and #swap4.script > 0 and swap4.ByteSize == 4)
        local replaced = registerCustomTypeLua('Swap4Asym', 1,
          function(a) return a end, function(a) return a end)
        assert(replaced == swap4)
        assert(replaced.CustomTypeType == 1)
        assert(replaced.script == '')
        assert(replaced.functiontypename == '')
        assert(replaced.ByteSize == 1)
        assert(replaced.byteTableToValue({11}) == 11)
        print('valutazione-1-3-4-5-ok')
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(run_f1_f3_f4_f5.output, ["valutazione-1-3-4-5-ok"]);

    // Finding #2: Stellaris x100000 remainder preservation (raw 250000 -> read 2 -> write 7 -> raw 750000!)
    let rem_img = MemoryImage::parse(
        br#"{
  "pointer_size": 8,
  "modules": [{"name": "demo.bin", "base": "1000", "size": "2000"}],
  "segments": [
    {"address": "2000", "bytes": "90 D0 03 00 00 00 00 00 00 00 00 00 00 00 00 00", "protection": "W"}
  ]
}"#,
    )
    .unwrap();
    let run_f2 = table(
        r#"
        local ct = registerCustomTypeAutoAssembler([[
alloc(TypeName,256)
alloc(ByteSize,8)
alloc(ConvertRoutine,1024)
alloc(ConvertBackRoutine,1024)

TypeName:
db 'Stellaris Integer8 (x100000)',0

ByteSize:
dd 8

ConvertRoutine:
push rdx
push r8
mov r8, #100000
mov rax,[rcx]
xor rdx,rdx
idiv r8
pop r8
pop rdx
ret

ConvertBackRoutine:
push rax
push rcx
push rdx
push r8

mov r8, #100000
imul rcx,rcx,#100000
mov rax,[rdx]
xor rdx,rdx
idiv r8
mov rax,rdx
add rax,rcx

pop r8
pop rdx
pop rcx
mov [rdx],rax
pop rax
ret
]])
        -- Isolated call without target address MUST fail clearly (never silently drop remainder)
        local okIso, errIso = pcall(ct.valueToByteTable, 7)
        assert(not okIso and tostring(errIso):find('remainder', 1, true), tostring(errIso))

        -- Explicit readable address preserves the 50000 remainder (7 * 100000 + 50000 = 750000)
        local encAt = ct.valueToByteTable(7, 0x2000)
        assert(byteTableToQword(encAt) == 750000)

        -- Record read/write starting from raw 250000 (90 D0 03 00 00 00 00 00) -> 2, assign 7 -> raw 750000!
        assert(readQword(0x2000) == 250000)
        local rec = getAddressList().getMemoryRecordByID(1)
        assert(rec.NumericalValue == 2)
        rec.Value = '7'
        assert(rec.NumericalValue == 7)
        assert(readQword(0x2000) == 750000)
        local b1, b2, b3, b4 = readBytes(0x2000, 4)
        assert(b1 == 0xB0 and b2 == 0x71 and b3 == 0x0B and b4 == 0x00)
        print('valutazione-2-ok')
    "#,
    )
    .run_lua_with_options(Session {
        image: Some(&rem_img),
        simulate: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(run_f2.output, ["valutazione-2-ok"]);
}

#[test]
fn step9_valutazione_finding_7_direct_memory_browser_alias_reports_virtual_ui() {
    let run = table(
        r#"
        local mv = MemoryBrowser
        local n = 0
        mv.OnShow = function() n = n + 1 end
        mv.Show()
        assert(n == 1 and mv.Visible == true)
        print(n, mv.Visible)
    "#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(run.output, ["1\ttrue"]);
    let ui = run
        .virtual_ui
        .expect("virtual_ui report must be populated when firing events on MemoryBrowser");
    assert_eq!(ui.events, 1);
}

#[test]
fn patch_code_allows_large_trampoline_guard_span_and_rejects_u64_overflow() {
    let img = demo_image();
    let run = table(
        r#"
        -- Large PE module guard range (90 MiB > MAX_REMOTE_SIZE) must succeed:
        -- the guard span only performs RIP range comparisons and allocates zero bytes.
        assert(patchCode(0x1000, '55 48 89 E5', '90 90 90 90', 0x7FF600000000, 90 * 1024 * 1024) == true)
        local b1, b2, b3, b4 = readBytes(0x1000, 4)
        assert(b1 == 0x90 and b2 == 0x90 and b3 == 0x90 and b4 == 0x90)

        -- Overflowing tramp_addr + tramp_size must still fail cleanly with Trampoline address overflow.
        local okOv, errOv = pcall(patchCode, 0x1000, '90 90 90 90', '55 48 89 E5', 'FFFFFFFFFFFFF000', 0x2000)
        assert(not okOv and tostring(errOv):find('Trampoline address overflow', 1, true), tostring(errOv))
        print('patchcode-guard-ok')
    "#,
    )
    .run_lua_with_options(Session {
        image: Some(&img),
        simulate: true,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(run.output, ["patchcode-guard-ok"]);
}
