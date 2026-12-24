use cheat_star::{Table, scan::MemoryImage};
fn table(s: &str) -> Table {
    Table::parse(format!(
        "<CheatTable><LuaScript><![CDATA[{s}]]></LuaScript></CheatTable>"
    ))
    .unwrap()
}
fn image() -> MemoryImage {
    MemoryImage::parse(br#"{"pointer_size":8,
       "modules":[{"name":"demo.exe","base":"1000","size":"8"}],
       "segments":[
       {"address":"1008","bytes":"AA BB DD","protection":"WC"},
       {"address":"1001","bytes":"AA BB","protection":"X"},
       {"address":"1003","bytes":"CA AA BB CB FF","protection":"XW"},
       {"address":"1010","bytes":"AA AA AA BB","protection":"W"},
       {"address":"1100","bytes":"01 00 00 00 08 00 00 00 01 00 00 00","protection":"W"},
       {"address":"2000","bytes":"01 00 00 00 00 00 00 F0 02 00 00 00 00 00 00 F0 03 00 00 00 00 00 00 F0","protection":"W"},
       {"address":"3000","bytes":"4e 6f 76 61 4e 00 4f 00 56 00 41 00 41 01"},
       {"address":"123456789AB","bytes":"AA BB CD","protection":"X"}
       ]}"#).unwrap()
}
fn run(s: &str) {
    table(s).run_lua_with_image(None, Some(&image())).unwrap();
}

#[test]
fn string_lists_are_standalone_owned_and_memory_functions_are_gated() {
    table(
        r#"
assert(AOBScan==nil and createMemScan==nil and CreateFoundList==nil)
local sl=CreateStringList()
assert(sl.add('Alpha',9)==0 and sl:add('Gamma')==1)
sl.insert(1,'Beta')
assert(sl.Text=='Alpha\nBeta\nGamma\n' and #sl==3 and sl.Data[0]==9)
local other=createStringList()
other.Text=sl.Text
other[0]='A'
assert(sl[0]=='Alpha' and strings_indexOf(other,'a')==0)
local saved,strings=sl.add,sl.String
sl:destroy()
assert(not pcall(saved,'extra'))
assert(not pcall(function() return sl.Count end))
assert(not pcall(function() return strings[0] end))
assert(other.Count==3)
other.destroy()
"#,
    )
    .run_lua(None)
    .unwrap();
}

#[test]
fn aobscan_matches_nibbles_numeric_wildcards_and_overlaps_in_address_order() {
    run(r#"
local a=AOBScan('aAbb c?','+X')
assert(a.Count==3 and a[0]=='00001001' and a.String[1]=='00001004' and a[2]=='123456789AB')
assert(readByte(a[0])==170)
assert(AOBScan('aa * ?A').Count==2)
assert(AOBScan(170, nil, 202)[0]==a[0])
assert(AOBScan(170, 300, 203)[0]==a[1])
assert(AOBScan('AA AA').Count==2)
assert(AOBScan('AA BB','+W-C').Count==2)
assert(AOBScan('AA BB','+W-C-X').Count==1)
assert(AOBScan('AA BB','*X*W*C').Count==5)
assert(AOBScan('AA BB DD AA')==nil and AOBScan('FF AA','+X')==nil)
assert(AOBScan('FF AA')[0]=='00001007')
local x=AOBScan('AA BB C?','+X-W')
assert(x.Count==1 and x[0]=='123456789AB')
assert(AOBScan('DE AD BE EF')==nil)
a:destroy()
assert(not pcall(function() return a[0] end))
"#)
}

#[test]
fn alignment_uses_absolute_addresses_hexadecimal_strides_and_leading_zeroes() {
    run(r#"
assert(AOBScan('AA BB','',fsmAligned,'4').Count==2)
assert(AOBScan('AA','',fsmAligned,'10')[0]=='00001010')
assert(AOBScan('AA BB','',fsmLastDigits,'08')[0]=='00001008')
assert(AOBScan('AA BB','',fsmLastDigits,'008').Count==1)
assert(AOBScan('AA BB','',fsmLastDigits,'0008')==nil)
assert(AOBScan('AA BB','',fsmLastDigits,'00000123456789AB').Count==1)
assert(AOBScan('AA BB','',fsmAligned,'3')[0]=='00001008')
"#)
}

#[test]
fn module_limited_scan_and_found_list_can_be_constructed_before_scanning() {
    run(r#"
local m=createMemScan()
local f=createFoundList(m)
assert(m.FoundList==f and m.getAttachedFoundlist()==f)
assert(not pcall(f.initialize))
local base=getAddress('demo.exe')
m.firstScan(soExactValue,vtByteArray,rtRounded,'AA BB ??',nil,
  base,base+getModuleSize('demo.exe'),'',fsmNotAligned,'',true,false,false,false)
m.waitTillDone()
f.initialize()
assert(f.Count==2 and f.Address[0]=='00001001' and f[1]=='00001004')
assert(f.Value[1]=='AA BB CB' and f:getAddress(0)==f[0])
assert(f:getValue(0)=='AA BB CA' and #f==2)
assert(not pcall(f.getValue,2) and not pcall(f.getAddress,-1))
registerSymbol('sample',f.Address[f.Count-1])
assert(getAddress('sample')==0x1004)
m.destroy()
assert(not pcall(function() return f.Count end))
f.destroy()
"#)
}

#[test]
fn full_precision_qword_between_and_found_list_created_after_scanning() {
    run(r#"
local ms=CreateMemScan()
ms:firstScan(soValueBetween,vtQword,rtRounded,'F000000000000001','F000000000000002',
  0,0x7FFFFFFFFFFF,'+W-C',fsmAligned,'8',true,true,false,false)
ms:waitTillDone()
local fl=CreateFoundList(ms)
fl:initialize()
assert(fl.Count==2 and tonumber(fl.Address[0],16)==0x2000 and fl[1]=='00002008')
assert(fl.Value[1]=='17293822569102704642')
fl.destroy()
assert(ms.FoundList==nil)
ms:destroy()
"#)
}

#[test]
fn refinements_compare_snapshots_but_found_values_follow_the_current_private_image() {
    let t = table(
        r#"
local ms=createMemScan()
local fl=createFoundList(ms)
ms.firstScan(soUnknownValue,vtDword,rtRounded,nil,nil,0x1100,0x110c,'',fsmAligned,'4')
fl.initialize()
assert(fl.Count==3)
writeInteger(0x1100,5)
writeInteger(0x1104,7)
assert(fl.Value[0]=='5' and fl.Value[1]=='7')
ms.nextScan(soChanged,rtRounded)
assert(not pcall(function() return fl.Address[0] end))
fl.initialize()
assert(fl.Count==2)
writeInteger(0x1100,6)
ms:nextScan(soIncreasedValue,rtRounded)
fl.initialize()
assert(fl.Count==1 and fl[0]=='00001100')
ms.nextScan(soUnchanged,rtRounded)
writeInteger(0x1100,1)
ms.nextScan(soDecreasedValue,rtRounded)
fl.initialize()
assert(fl.Count==1 and fl.Value[0]=='1')
ms.nextScan(soExactValue,rtRounded,'2')
fl.initialize()
assert(fl.Count==0)
fl.destroy()
ms.destroy()
"#,
    );
    let im = image();
    let r = t.run_lua_simulated(None, &im, &[], 0).unwrap();
    assert_eq!(r.writes.unwrap().bytes, 16);
    table("assert(readInteger(0x1104)==8)")
        .run_lua_with_image(None, Some(&im))
        .unwrap();
}

#[test]
fn legacy_aliases_work_and_errors_preserve_the_last_successful_snapshot() {
    run(r#"
local m=createMemScan()
local f=createFoundList(m)
assert(not pcall(m.nextScan,soChanged,0))
memscan_firstScan(m,soBiggerThan,vtDword,0,1,nil,'1100','110C','',fsmAligned,'4')
memscan_waitTillDone(m)
foundlist_initialize(f)
assert(foundlist_getCount(f)==1 and foundlist_getAddress(f,0)=='00001104')
assert(not pcall(m.firstScan,soValueBetween,vtByte,0,'10','2',0,-1))
assert(not pcall(m.nextScan,soExactValue,0,'FFFFFFFFF',nil,true))
assert(not pcall(m.nextScan,soExactValue,0,'10',nil,true,false,false,false,true))
assert(foundlist_getValue(f,0)=='8')
memscan_nextScan(m,soSmallerThan,0,9)
foundlist_initialize(f)
assert(f.Count==1)
foundlist_deinitialize(f)
assert(not pcall(f.getCount))
m.newScan()
assert(not pcall(f.initialize))
memscan_returnOnlyOneResult(m,true)
m.firstScan(soExactValue,vtByteArray,0,'AA BB',nil,0,-1)
assert(m.Result==0x1001 and memscan_getOnlyResult(m)==0x1001)
m.firstScan(soExactValue,vtByteArray,0,'FF EE DD',nil,0,-1)
assert(m.Result==nil)
m.OnlyOneResult=false
m.firstScan(soExactValue,vtByte,0,'AA',nil,0x1001,0x1004,'',0,'',true)
f.initialize()
assert(f.Count==1 and f[0]=='00001001')
"#)
}

#[test]
fn text_matches_are_case_aware_and_wide_scans_compare_code_units() {
    run(r#"
local m=createMemScan()
local f=createFoundList(m)
m.firstScan(soExactValue,vtString,0,'nova',nil,0x3000,0x300e,'',0,'',false,false,false,false)
f.initialize()
assert(f.Count==1 and f.Value[0]=='Nova')
m.firstScan(soExactValue,vtString,0,'Nova',nil,0x3000,0x300e,'',0,'',false,false,true,false)
f.initialize()
assert(f.Count==1 and f.Value[0]=='NOVA')
m.firstScan(soExactValue,vtString,0,'Nova',nil,0x3000,0x300e,'',0,'',false,false,true,true)
f.initialize()
assert(f.Count==0)
m.firstScan(soExactValue,vtUnicodeString,0,'š',nil,0x300C,0x300e)
f.initialize()
assert(f.Count==0)
"#)
}

#[test]
fn invalid_options_patterns_and_metadata_are_rejected() {
    run(r#"
for _,s in ipairs({'','  ','FF B','1?X','CCGG','--',string.rep('00',4097)}) do
  assert(not pcall(AOBScan,s))
end
for _,s in ipairs({'+Z','X','+W-W','-','++X'}) do assert(not pcall(AOBScan,'00',s)) end
for _,n in ipairs({'0','-1','abcg','1234567890ABCDEF1'}) do assert(not pcall(AOBScan,'00','',fsmAligned,n)) end
local m=createMemScan()
assert(not pcall(m.firstScan,soExactValue,vtByte,0,'256',nil,0,-1))
assert(not pcall(m.firstScan,soExactValue,vtByte,0,'1',nil,3,2))
assert(not pcall(m.firstScan,soExactValue,vtBinary,0,'2',nil,0,-1))
assert(not pcall(createFoundList,{}))
"#);
    for protection in ["+W", "ZX", "Ww"] {
        let json = serde_json::json!({"pointer_size":4,"segments":[{"address":"10","bytes":"AB","protection":protection}]});
        assert!(MemoryImage::parse(&serde_json::to_vec(&json).unwrap()).is_err())
    }
}

#[test]
fn result_and_run_limits_fail_without_truncating() {
    let json = serde_json::json!({"pointer_size":4,"segments":[{"address":"1000","bytes":"AA".repeat(16385)}]});
    let image = MemoryImage::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
    table("assert(not pcall(AOBScan,'AA')) local a=AOBScan('AA AA') assert(a.Count==16384 and a[16383]=='00004FFF')").run_lua_with_image(None,Some(&image)).unwrap();
    run(
        "for i=1,256 do assert(AOBScan('DEADBEEF')==nil) end assert(not pcall(AOBScan,'DEADBEEF'))",
    );
}

#[test]
fn absolute_last_bytes_and_overflowing_strides_are_safe() {
    for (width, at, expected) in [
        (4, "FFFFFFFF", "FFFFFFFF"),
        (8, "7FFFFFFFFFFFFFFF", "7FFFFFFFFFFFFFFF"),
    ] {
        let json =
            serde_json::json!({"pointer_size":width,"segments":[{"address":at,"bytes":"FE"}]});
        let im = MemoryImage::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
        table(&format!(
            r#"
local a=AOBScan('FE')
assert(a[0]=='{expected}' and readByte(a[0])==254)
assert(AOBScan('FE','',fsmAligned,'FFFFFFFFFFFFFFFF')==nil)
local f=AOBScan('FE','',fsmLastDigits,'{at}')
assert(f.Count==1 and f[0]==a[0])
"#
        ))
        .run_lua_with_image(None, Some(&im))
        .unwrap();
    }
}

#[test]
fn changes_to_matching_bytes_are_seen_in_callbacks_and_not_shared_across_scanners() {
    let r = table(
        r#"
local one,two=createMemScan(),createMemScan()
local x,y=createFoundList(one),createFoundList(two)
for _,m in ipairs({one,two}) do
  m.firstScan(soExactValue,vtByteArray,rtRounded,'AA BB C?',nil,0,-1,'+X')
end
createTimer(1,function()
  writeByte(0x1003,0)
  one.nextScan(soChanged,rtRounded)
  two.nextScan(soUnchanged,rtRounded)
  x.initialize()
  y.initialize()
  assert(x.Count==1 and x.Value[0]=='AA BB 00' and y.Count==2)
  assert(not pcall(one.nextScan,soExactValue,rtRounded,'AA'))
  assert(x.Count==1)
  assert(AOBScan('AA BB C?').Count==2)
  local stale=y.Address
  y.destroy()
  assert(not pcall(function() return stale[0] end))
end)
"#,
    )
    .run_lua_simulated(None, &image(), &[], 1)
    .unwrap();
    assert_eq!(r.writes.unwrap().bytes, 1);
}

#[test]
fn aobscan_matches_a_reference_search_for_mixed_protections_and_absolute_alignment() {
    let mut segments = vec![];
    let mut bytes = vec![];
    for i in 0..87usize {
        let value = if i % 3 == 0 {
            0xAB
        } else {
            0x40 + (i % 16) as u8
        };
        let writable = i % 7 != 2;
        segments.push(serde_json::json!({"address":format!("{:X}",0x101+i),"bytes":format!("{value:02X}"),"protection":if writable{"W"}else{"X"}}));
        bytes.push((value, writable))
    }
    segments.reverse();
    let json = serde_json::json!({"pointer_size":4,"segments":segments});
    let im = MemoryImage::parse(&serde_json::to_vec(&json).unwrap()).unwrap();
    for stride in 1..=16 {
        let expected: Vec<_> = bytes
            .windows(2)
            .enumerate()
            .filter(|(i, b)| {
                (i + 0x101) % stride == 0
                    && b[0].0 == 0xab
                    && b[1].0 & 0xf0 == 0x40
                    && b[0].1
                    && b[1].1
            })
            .map(|(i, _)| format!("{:08X}", i + 0x101))
            .collect();
        let r=table(&format!("local hits=AOBScan('AB 4?','+W',fsmAligned,'{stride:X}') if hits then for i=0,hits.Count-1 do print(hits[i]) end end")).run_lua_with_image(None,Some(&im)).unwrap();
        assert_eq!(r.output, expected)
    }
}
