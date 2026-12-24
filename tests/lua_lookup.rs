use cheat_star::{Table, lua::Availability, scan::MemoryImage};

fn fixture(init: &str, record: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><CheatEntries>
<CheatEntry><ID>41</ID><AssemblerScript><![CDATA[{record}]]></AssemblerScript></CheatEntry>
<CheatEntry><ID>42</ID><VariableType>4 Bytes</VariableType><Address>Pair*2+10</Address></CheatEntry>
</CheatEntries><UserDefinedSymbols>
<SymbolEntry><Name>Pair</Name><Address>400*2</Address></SymbolEntry>
<SymbolEntry><Name>Energy</Name><Address>"Demo.dll"+100</Address></SymbolEntry>
<SymbolEntry><Name>Indirect</Name><Address>[1128]+8</Address></SymbolEntry>
<SymbolEntry><Name>Loop</Name><Address>Loop+1</Address></SymbolEntry>
<SymbolEntry><Name>Ambiguous</Name><Address>1200</Address></SymbolEntry>
<SymbolEntry><Name>AMBIGUOUS</Name><Address>1201</Address></SymbolEntry>
</UserDefinedSymbols><LuaScript><![CDATA[{init}]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn image() -> MemoryImage {
    MemoryImage::parse(
        br#"{"pointer_size":8,"modules":[
        {"name":"With plus+.dll","base":"5000","size":"40"},
        {"name":"Demo.dll","base":"1000","size":"500","path":"/fictional/Binaries/Demo.dll"},
        {"name":"FACE","base":"4000"},
        {"name":"Nested","base":"1400","size":"10"}],
        "segments":[
        {"address":"1102","bytes":"00 00","protection":"X","type":"image"},
        {"address":"1010","bytes":"01 00 00 00"},
        {"address":"1100","bytes":"64 00","protection":"W","type":"private"},
        {"address":"1128","bytes":"00 20 00 00 00 00 00 00","protection":"CX","type":"mapped"}
        ]}"#,
    )
    .unwrap()
}

#[test]
fn lookup_mode_is_per_session_and_does_not_weaken_registration_or_safe_reads() {
    let t = fixture(
        r#"
assert(not pcall(getAddress,'missing'))
assert(ErrorOnLookupFailure(false)==true)
assert(getAddress('missing')==0 and getAddressSafe('missing')==nil)
assert(getAddress('[1014]')==0 and getAddressSafe('[1014]')==nil)
assert(getAddress('Loop')==0 and getAddress('Ambiguous')==0)
assert(not pcall(registerSymbol,'wrong','missing') and getAddressSafe('wrong')==nil)
assert(not pcall(getAddress,'1100',true))
assert(getAddressSafe('1100',true)==nil)
assert(readInteger('missing')==nil and getMemoryRegion('missing')==nil)
assert(not pcall(errorOnLookupFailure,1))
assert(errorOnLookupFailure(true)==false and not pcall(getAddress,'missing'))
assert(errorOnLookupFailure(false)==true)
"#,
        "",
    );
    for _ in 0..2 {
        assert!(
            t.run_lua_with_image(None, Some(&image()))
                .unwrap()
                .symbols
                .is_empty()
        );
    }
}

#[test]
fn numeric_products_share_precedence_with_records_and_aa() {
    let t = fixture(
        r#"
assert(getAddress('Pair')==0x800)
assert(getAddress('Pair*2+10')==AddressList[1].CurrentAddress)
assert(AddressList[1].NumericalValue==1)
assert(getAddress('(#2048 + 8)*2')==0x1010)
assert(getAddress('10*2*3+4*5')==0x74)
assert(getAddress('[#2196*2]+8')==0x2008)
registerSymbol('Unit',0x400)
assert(getAddress('Unit * 4 + #16')==0x1010)
assert(getAddress('(Unit + 4) * 4')==0x1010)
unregisterSymbol('UNIT')
assert(getAddressSafe('Unit*4')==nil)
"#,
        r#"[ENABLE]
define(chunk,Pair*2)
assert(chunk+10,01 00 00 00)"#,
    );
    let snap = image();
    let xml = t.to_xml().unwrap();
    t.run_lua_with_image(None, Some(&snap)).unwrap();
    let report = t.check_aa_with_image(&snap).unwrap();
    assert_eq!(report.verification.matched, 1);
    let mut other = fixture("", "");
    other.entries[1].address.value = "1000+10".into();
    assert_eq!(t.watch(1).unwrap(), other.watch(1).unwrap());
    assert_eq!(t.to_xml().unwrap(), xml);
}

#[test]
fn invalid_products_cannot_fold_pointer_reads_or_wrap_addresses() {
    fixture(
        r#"
for _,expr in ipairs({'0*2','1000*0','[1128]*2','(Indirect+4)*2','"Demo.dll"*2','Demo.dll*2',
   'FFFF**2','(1-2)*2','100*','7FFFFFFFFFFFFFFF*2','1000*(2+3','Loop*2','Pair*(1+)'}) do
  assert(getAddressSafe(expr)==nil,expr)
end
"#,
        "",
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn enum_modules_returns_detached_image_metadata_and_handles_unknown_sizes() {
    fixture(
        r#"
local modules=EnumModules(0)
assert(#modules==4 and modules[1].Name=='Demo.dll')
local m=modules[1]
assert(m.Is64Bit and m.Address==0x1000 and m.Size==0x500)
assert(m.PathToFile=='/fictional/Binaries/Demo.dll')
assert(m.Size==getModuleSize('DEMO.DLL'))
assert(modules[3].Name=='FACE' and modules[3].Size==nil and modules[3].PathToFile==nil)
assert(inModule(0x4000) and not inModule(0x4001))
assert(inModule(0x14ff) and not inModule(0x1500) and not inModule('unknown'))
assert(inModule('Demo.dll+40') and readByte('Demo.dll+40')==nil)
m.Name='other'
modules[1]=nil
assert(enumModules()[1].Name=='Demo.dll')
assert(not pcall(enumModules,12345))
"#,
        "",
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn original_region_boundaries_survive_coalesced_reads_and_holes() {
    fixture(
        r#"
assert(readInteger('Energy')==100)
local r=getMemoryRegion('Energy+1')
assert(r.BaseAddress==0x1100 and r.RegionSize==2 and r.Protect==4 and r.Type==0x20000)
r.Protect=0
assert(GetMemoryRegion(0x1100).Protect==4)
r=getMemoryRegion(0x1102)
assert(r.BaseAddress==0x1102 and r.RegionSize==2 and r.Protect==0x20 and r.Type==0x1000000)
assert(getMemoryRegion(0x1104)==nil and getMemoryRegion(0x10ff)==nil)
r=getMemoryRegion(0x112f)
assert(r.Protect==0x80 and r.Type==0x40000)
assert(getMemoryRegion(0x1010).Type==0 and getMemoryRegion(0x1010).Protect==2)
"#,
        "",
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn reverse_names_are_deterministic_and_round_trip_even_when_shadowed() {
    fixture(
        r#"
assert(getNameFromAddress('1100')=='Energy')
assert(getNameFromAddress(0x1100,true,false)=='Demo.dll+100')
assert(getNameFromAddress(0x1100,false,false)=='00001100')
assert(getNameFromAddress(0x1200)=='Demo.dll+200')
assert(getNameFromAddress(0x4000)=='"FACE"')
assert(getNameFromAddress(0x1403)=='Nested+3')
assert(getNameFromAddress(0x1410)=='Demo.dll+410')
assert(getNameFromAddress(0x5010)=='"With plus+.dll"+10')
registerSymbol('Demo.dll',0x3000)
assert(getNameFromAddress(0x1010)=='"Demo.dll"+10')
registerSymbol('MyHP',0x1100)
registerSymbol('Another',0x1100)
assert(GetNameFromAddress(0x1100)=='Another')
unregisterSymbol('another')
assert(getNameFromAddress(0x1100)=='MyHP')
registerSymbol('MYhp',0x3020)
assert(getNameFromAddress(0x1100)=='Energy' and getNameFromAddress(0x3020)=='MYhp')
for _,at in ipairs({0x1100,0x1010,0x2008,0x3020,0x4000,0x5010,0x31337}) do
  assert(getAddress(getNameFromAddress(at))==at)
end
assert(not pcall(getNameFromAddress,0x1000,true,true,true))
"#,
        "",
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn pointer_dependent_reverse_names_follow_simulated_writes_only_in_that_run() {
    let t = fixture(
        r#"
assert(getNameFromAddress(0x2008)=='Indirect')
if cheatStarSimulation then
  writeQword(0x1128,0x3000)
  assert(getNameFromAddress(0x2008)=='00002008')
  assert(getNameFromAddress(0x3008)=='Indirect')
end
"#,
        "",
    );
    let snapshot = image();
    t.run_lua_simulated(None, &snapshot, &[], 0).unwrap();
    t.run_lua_with_image(None, Some(&snapshot)).unwrap();
}

#[test]
fn reverse_names_do_not_escape_an_aa_scope() {
    let t = fixture(
        "assert(getNameFromAddress(0x3010)=='00003010')",
        r#"[ENABLE]
define(AliasHere,3010)
{$lua}
assert(getNameFromAddress(0x3010)=='aliashere')
{$asm}
[DISABLE]
define(AliasHere,3020)
{$lua}
assert(getNameFromAddress(0x3010)=='00003010')
assert(getNameFromAddress(0x3020)=='aliashere')
"#,
    );
    t.run_lua(Some(41)).unwrap();
}

#[test]
fn products_and_module_ranges_respect_a_32_bit_image_boundary() {
    let snap=MemoryImage::parse(br#"{"pointer_size":4,"modules":[{"name":"Top","base":"FFFFFFF0","size":"10"}],"segments":[{"address":"FFFFFFFF","bytes":"AB","protection":"WX"}]}"#).unwrap();
    fixture(
        r#"
assert(not enumModules()[1].Is64Bit)
assert(inModule(0xffffffff) and not inModule(0x100000000))
assert(getMemoryRegion(0xffffffff).Protect==0x40)
assert(getNameFromAddress(0xffffffff)=='Top+F')
assert(not pcall(getNameFromAddress,0x100000000))
assert(getAddressSafe('80000000*2')==nil)
assert(getAddress('7FFFFFFF*2+1')==0xffffffff)
"#,
        "",
    )
    .run_lua_with_image(None, Some(&snap))
    .unwrap();
}

#[test]
fn audit_distinguishes_plain_symbol_lookups_from_snapshot_queries() {
    let t = fixture(
        r#"
assert(enumModules==nil and getMemoryRegion==nil and inModule==nil)
registerSymbol('Player',0x1000)
assert(getNameFromAddress(0x1000)=='Player')
if false then enumModules() getMemoryRegion(1) inModule(1) errorOnLookupFailure(false) end
"#,
        "",
    );
    t.run_lua(None).unwrap();
    let audit = t.audit_lua().unwrap();
    assert_eq!(audit.unresolved_calls, 0);
    for g in audit.globals {
        let expected = match g.name.as_str() {
            "enumModules" | "getMemoryRegion" | "inModule" => Availability::Memory,
            _ => Availability::Offline,
        };
        assert_eq!(g.availability, expected, "{}", g.name);
    }
}

#[test]
fn reverse_index_preserves_new_spelling_across_rebinding_and_aliases() {
    let t = fixture(
        r#"
registerSymbol('LiveValue',0x3100)
assert(getNameFromAddress(0x3100)=='LiveValue')
registerSymbol('LIVEValue',0x3100)
assert(getNameFromAddress(0x3100)=='LIVEValue')
registerSymbol('Empty',0)
assert(getAddressSafe('(Empty+4)*2')==nil)
"#,
        r#"[ENABLE]
define(LocalName,3100)
{$lua}
assert(getNameFromAddress(0x3100)=='LIVEValue')
unregisterSymbol('livevalue')
assert(getNameFromAddress(0x3100)=='localname')
{$asm}
[DISABLE]
{$lua}
assert(getNameFromAddress(0x3100)=='00003100')
"#,
    );
    t.run_lua(Some(41)).unwrap();
}

#[test]
fn supplied_metadata_is_bounded_and_unknown_types_are_rejected() {
    let mut snapshot: serde_json::Value =
        serde_json::from_slice(include_bytes!("../examples/tour.json")).unwrap();
    for path in ["x".repeat(4097), "/invalid\0name".into()] {
        snapshot["modules"][0]["path"] = path.into();
        assert!(MemoryImage::parse(&serde_json::to_vec(&snapshot).unwrap()).is_err());
    }
    snapshot["modules"][0]["path"] = "/synthetic/demo".into();
    snapshot["segments"][0]["type"] = "undocumented".into();
    assert!(MemoryImage::parse(&serde_json::to_vec(&snapshot).unwrap()).is_err());
}

#[test]
fn names_at_the_same_base_keep_their_own_sizes() {
    let snap=MemoryImage::parse(br#"{"pointer_size":8,"modules":[{"name":"Wide","base":"1000","size":"50"},{"name":"Tiny","base":"1000","size":"10"}],"segments":[{"address":"1000","bytes":"01"}]}"#).unwrap();
    fixture(
        r#"
assert(getModuleSize('wide')==0x50 and getModuleSize('Tiny')==0x10)
assert(getNameFromAddress(0x1005)=='Tiny+5')
assert(getNameFromAddress(0x1010)=='Wide+10')
assert(getNameFromAddress(0x1050)=='00001050')
"#,
        "",
    )
    .run_lua_with_image(None, Some(&snap))
    .unwrap();
}
