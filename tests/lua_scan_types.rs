use cheat_star::{Table, scan::MemoryImage};

fn table(script: &str) -> Table {
    Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local m=createMemScan()
local f=createFoundList(m)
{script}
]]></LuaScript></CheatTable>"#
    ))
    .unwrap()
}

fn image(data: &[u8]) -> MemoryImage {
    let hex = data.iter().map(|b| format!("{b:02X}")).collect::<String>();
    let json = serde_json::json!({"pointer_size":8,"segments":[{"address":"1000","bytes":hex}]});
    MemoryImage::parse(&serde_json::to_vec(&json).unwrap()).unwrap()
}

fn both_widths(values: &[f64], script: &str) {
    for (kind, width) in [("vtSingle", 4), ("vtDouble", 8)] {
        let bytes: Vec<_> = if width == 4 {
            values
                .iter()
                .flat_map(|x| (*x as f32).to_le_bytes())
                .collect()
        } else {
            values.iter().flat_map(|x| x.to_le_bytes()).collect()
        };
        let t = table(&format!(
            r#"
local kind,width={kind},{width}
local function scan(option,lo,hi,rounding)
  m.firstScan(option,kind,rounding or rtRounded,lo,hi,0x1000,-1,'',fsmAligned,tostring(width))
  f.initialize()
  return f.Count
end
{script}"#
        ));
        t.run_lua_with_image(None, Some(&image(&bytes)))
            .unwrap_or_else(|e| panic!("{kind}: {e:#}"));
    }
}

#[test]
fn float_rounds_ties_to_even_and_preserves_input_precision() {
    both_widths(
        &[1.5, 1.9, 1.96, 2.0, 2.04, 2.1, 2.5, 3.5],
        r#"
assert(scan(soExactValue,'2')==7)
assert(scan(soExactValue,'3')==0)
assert(scan(soExactValue,'2.0')==3)
assert(scan(soExactValue,'2,00')==1)
assert(tonumber(f[0],16)==0x1000+3*width)
assert(tonumber(f.Value[0])==2 and f.BitStart[0]==nil)
assert(scan(soExactValue,'2E0')==7)
assert(scan(soValueBetween,'1.50','2.50')==7)
assert(scan(soSmallerThan,'2')==3 and scan(soBiggerThan,'2')==4)
"#,
    );
}

#[test]
fn extreme_and_truncated_use_different_endpoints_for_both_signs() {
    both_widths(
        &[-4., -3.1, -3., -2.9, -2., 2., 2.9, 3., 3.1, 4.],
        r#"
for _,target in ipairs({'3','-3'}) do
  assert(scan(soExactValue,target,nil,rtExtremerounded)==(kind==vtSingle and 5 or 3))
  assert(scan(soExactValue,target,nil,rtTruncated)==2)
  assert(tonumber(f.Value[0])==tonumber(target))
end
assert(scan(soExactValue,'3.00',nil,rtTruncated)==1)
"#,
    );
}

#[test]
fn decimal_boundaries_are_evaluated_at_the_storage_precision() {
    both_widths(
        &[1.15, 1.25, 1.35],
        r#"
assert(scan(soExactValue,'1.2')==(kind==vtSingle and 2 or 1))
assert(scan(soExactValue,'1.4')==1)
assert(scan(soExactValue,'1,1')==(kind==vtSingle and 0 or 1))
"#,
    );
}

#[test]
fn invalid_float_inputs_preserve_found_list() {
    both_widths(
        &[1.25],
        r#"
assert(scan(soExactValue,'1.25')==1)
for _,bad in ipairs({'','inf','-Inf','NaN','1.2.3','1e999','0.'..string.rep('1',38)}) do
  assert(not pcall(m.nextScan,soExactValue,rtRounded,bad))
end
assert(not pcall(m.nextScan,soExactValue,rtRounded,'1',nil,true))
assert(not pcall(m.nextScan,soExactValue,44,'1'))
assert(not pcall(m.nextScan,soValueBetween,rtRounded,'3','1'))
assert(f.Count==1 and f.Value[0]=='1.25')
"#,
    )
}

#[test]
fn simulations_compare_floats_by_value_and_delta_and_keep_the_normal_path_read_only() {
    let im = image(&[0; 32]);
    let t = table(
        r#"
for _,kind in ipairs({vtSingle,vtDouble}) do
  local w=kind==vtSingle and 4 or 8
  local write=kind==vtSingle and writeFloat or writeDouble
  write(0x1000,0.0)
  write(0x1000+w,1.5)
  m.firstScan(soUnknownValue,kind,rtRounded,nil,nil,0x1000,0x1000+2*w,'',fsmAligned,tostring(w))
  write(0x1000,-0.0)
  write(0x1000+w,1.75)
  m.nextScan(soChanged)
  f.initialize()
  assert(f.Count==1 and f.Value[0]=='1.75')
  write(0x1000+w,2)
  m.nextScan(soIncreasedValueBy,rtRounded,'0.25')
  f.initialize()
  assert(f.Count==1 and f.Value[0]=='2')
  write(0x1000+w,1.5)
  m.nextScan(soDecreasedValueBy,rtRounded,'0.50')
  m.nextScan(soUnchanged)
  f.initialize()
  assert(f.Count==1)
  write(0x1000+w,3.25)
  m.nextScan(soIncreasedValue)
  write(0x1000+w,3.0)
  m.nextScan(soDecreasedValue)
  m.nextScan(soExactValue,rtRounded,'3.00')
  f.initialize()
  assert(f.Count==1)
end
"#,
    );
    t.run_lua_simulated(None, &im, &[], 0).unwrap();
    table("assert(readQword(0x1000)==0)")
        .run_lua_with_image(None, Some(&im))
        .unwrap();
}

#[test]
fn integer_delta_refinement_avoids_wraparound_and_double_precision_loss() {
    let im = image(&[0; 16]);
    table(
        r#"
writeQword(0x1000,0x20000000000001)
writeQword(0x1008,-1)
m.firstScan(soUnknownValue,vtQword,0,nil,nil,0,-1,'',fsmAligned,'8')
writeQword(0x1000,0x20000000000002)
writeQword(0x1008,0)
m.nextScan(soIncreasedValueBy,0,'1')
f.initialize()
assert(f.Count==1 and f[0]=='00001000')
writeQword(0x1000,0x20000000000000)
m.nextScan(soDecreasedValueBy,0,'2')
f.initialize()
assert(f.Count==1 and f.Value[0]=='9007199254740992')
"#,
    )
    .run_lua_simulated(None, &im, &[], 0)
    .unwrap();
}

#[test]
fn overlapping_bit_matches_keep_their_start_positions() {
    table(
        r#"
m.firstScan(soExactValue,vtBinary,rtRounded,'1 ? 1',nil,0,-1)
f.initialize()
assert(f.Count==3)
for i=0,2 do
 assert(f[i]=='00001000' and f.BitStart[i]==i*2 and f:getBitStart(i)==i*2)
 assert(f.Value[i]=='101')
end
assert(not pcall(f.getBitStart,3))
m.OnlyOneResult=true
m.firstScan(soExactValue,vtBinary,0,'01*',nil,0,-1)
assert(m.Result==0x1000 and m.ResultBit==1)
m.firstScan(soExactValue,vtBinary,0,'1111',nil,0,-1)
assert(m.Result==nil and m.ResultBit==nil)
"#,
    )
    .run_lua_with_image(None, Some(&image(&[0x55])))
    .unwrap();
}

#[test]
fn binary_fields_cross_bytes_only_when_every_byte_is_eligible() {
    let im = MemoryImage::parse(
        br#"{"pointer_size":4,"segments":[
      {"address":"1000","bytes":"80","protection":"W"},
      {"address":"1001","bytes":"01","protection":"X"},
      {"address":"1003","bytes":"80"},
      {"address":"1005","bytes":"01"}]}"#,
    )
    .unwrap();
    table(
        r#"
local function count(stop,flags,mode,param)
 m.firstScan(soExactValue,vtBinary,0,'0011',nil,0,stop,flags,mode,param)
 f.initialize()
 return f.Count
end
assert(count(-1,'',fsmAligned,'4')==1)
assert(f.BitStart[0]==7 and f.Value[0]=='0011')
assert(count(-1,'+W')==0 and count(0x1001,'')==0)
assert(count(-1,'',fsmLastDigits,'1')==0)
assert(count(-1,'')==1)
"#,
    )
    .run_lua_with_image(None, Some(&im))
    .unwrap();
}

#[test]
fn binary_refinements_ignore_neighboring_bits_and_reuse_width_for_numeric_input() {
    table(
        r#"
m.firstScan(soExactValue,vtBinary,0,'101',nil,0,-1)
writeByte(0x1000,0x85)
m.nextScan(soUnchanged)
f.initialize()
assert(f.Count==1 and f.BitStart[0]==0 and f.Value[0]=='101')
writeByte(0x1000,0x81)
assert(f.Value[0]=='001')
m.nextScan(soChanged)
m.nextScan(soExactValue,0,'1',nil,false,true)
f.initialize()
assert(f.Count==1 and f.Value[0]=='1')
writeByte(0x1000,0x86)
m.nextScan(soIncreasedValue)
writeByte(0x1000,0x82)
m.nextScan(soDecreasedValue)
m.nextScan(soExactValue,0,'010')
f.initialize()
assert(f.Count==1 and f.Value[0]=='010')
"#,
    )
    .run_lua_simulated(None, &image(&[5]), &[], 0)
    .unwrap();
}

#[test]
fn binary_decimal_and_hex_input_preserve_full_unsigned_values() {
    table(
        r#"
m.firstScan(soExactValue,vtBinary,0,'FFFFFFFFFFFFFFFF',nil,0,-1,'',0,'',true,true)
f.initialize()
assert(f.Count==1 and f.Value[0]=='18446744073709551615' and f.BitStart[0]==0)
m.nextScan(soExactValue,0,'18446744073709551615',nil,false,true)
f.initialize()
assert(f.Count==1)
m.firstScan(soExactValue,vtBinary,0,'0',nil,0,-1,'',0,'',false,true)
f.initialize()
assert(f.Count==0)
"#,
    )
    .run_lua_with_image(None, Some(&image(&[255; 8])))
    .unwrap();
}

#[test]
fn malformed_binary_requests_preserve_previous_results() {
    table(
        r#"
m.firstScan(soExactValue,vtBinary,0,'0001',nil,0,-1)
f.initialize()
for _,bad in ipairs({'','01x1','100',string.rep('0',65)}) do
 assert(not pcall(m.nextScan,soExactValue,0,bad))
end
assert(not pcall(m.nextScan,soExactValue,0,16,nil,false,true))
assert(not pcall(m.firstScan,soUnknownValue,vtBinary,0,nil,nil,0,-1))
assert(f.Count==1 and f.Value[0]=='0001')
"#,
    )
    .run_lua_with_image(None, Some(&image(&[1])))
    .unwrap();
}

#[test]
fn every_bit_width_and_offset_matches_a_bitwise_reference() {
    let bytes = [0x92u8, 0x43, 0x56, 0xBD, 0x33, 0xe1, 0xaa, 0x80, 0x72];
    let im = image(&bytes);
    let r = table(
        r#"
for size=1,64 do
 m.firstScan(soExactValue,vtBinary,0,string.rep('?',size),nil,0,-1,'',fsmAligned,'10')
 f.initialize()
 assert(f.Count==8)
 local values={}
 for i=0,7 do
  assert(f.BitStart[i]==i)
  values[i+1]=f.Value[i]
 end
 print(table.concat(values,','))
end
"#,
    )
    .run_lua_with_image(None, Some(&im))
    .unwrap();
    for size in 1..=64 {
        let expected = (0..8)
            .map(|start| {
                (start..start + size)
                    .rev()
                    .map(|bit| char::from(b'0' + ((bytes[bit / 8] >> (bit % 8)) & 1)))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(r.output[size - 1], expected)
    }
}
