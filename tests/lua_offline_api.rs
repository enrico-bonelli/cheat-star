use cheat_star::{Table, scan::MemoryImage};
fn table(s: &str) -> Table {
    Table::parse(format!(
        "<CheatTable><LuaScript><![CDATA[{s}]]></LuaScript></CheatTable>"
    ))
    .unwrap()
}

fn image() -> MemoryImage {
    MemoryImage::parse(br#"{"pointer_size":8,"modules":[{"name":"demo","base":"1000","size":"40"},{"name":"nosize","base":"2000"}],"segments":[{"address":"1000","bytes":"41 00 00 00 00 00 00 00 77 77 77 77 77 77 77 77"}]}"#).unwrap()
}

#[test]
fn ce_aliases_preserve_capabilities_and_rawget_stays_inside_the_environment() {
    table(
        r#"
assert(GetOpenedProcessID()==0 and getOpenedProcessID()==0)
assert(GetAddressList()==AddressList and Print==print)
assert(Addresslist_getCount(AddressList)==0 and CreateTimer==createTimer)
assert(GetAddressSafe==getAddressSafe and GetaddressSafe==nil and GETADDRESS==nil)
assert(Rawget==nil and Pcall==nil and Assert==nil and rawset==nil)
assert(ReadInteger==nil and WriteInteger==nil and GetModuleSize==nil)
assert(rawget(_G,'host')==nil and rawget(_G,'_G')==_G and rawget(_G,'io')==nil)
assert(rawget(AddressList,'Count')==nil)
"#,
    )
    .run_lua(None)
    .unwrap();
    table(
        r#"
assert(ReadInteger('demo')==65 and readInteger==ReadInteger)
assert(WriteInteger==nil and WriteBytes==nil and WriteString==nil)
assert(GetModuleSize('DEMO')==64 and getModuleSize('nosize')==nil and getModuleSize('missing')==nil)
assert(ReadByte('demo+30')==nil)
"#,
    )
    .run_lua_with_image(None, Some(&image()))
    .unwrap();
}

#[test]
fn explicit_sizes_respect_the_address_range() {
    for size in ["0", "-1", "no", "11", "100000000"] {
        let data = format!(
            r#"{{"pointer_size":4,"modules":[{{"name":"x","base":"fffffff0","size":"{size}"}}],"segments":[{{"address":"10","bytes":"00"}}]}}"#
        );
        assert!(MemoryImage::parse(data.as_bytes()).is_err());
    }
}

#[test]
fn message_output_shares_the_print_budget_and_returns_no_values() {
    let r = table(
        r#"
showMessage()
assert(select('#',ShowMessage('ignored','hello'))==0)
Print('after')
showMessage(42)
"#,
    )
    .run_lua(None)
    .unwrap();
    assert_eq!(
        r.output,
        ["[showMessage] hello", "after", "[showMessage] 42"]
    );
    assert!(
        table("for i=1,256 do showMessage(i) end print(0)")
            .run_lua(None)
            .is_err()
    );
}

#[test]
fn sleep_is_virtual_and_overdue_timers_do_not_run_reentrantly() {
    let t = table(
        r#"
assert(not pcall(sleep,-1) and not pcall(sleep,1.5) and not pcall(sleep,4294967296))
CreateTimer(5,function()
  Print(GetTickCount())
  Sleep(30)
  print(getTickCount())
end)
createTimer(15,function() print(getTickCount()) end)
createTimer(21,function() error('outside dispatch window') end)
sleep(10)
print('ready',GetTickCount())
"#,
    );
    let r = t.run_lua(None).unwrap();
    assert_eq!(r.output, ["ready\t10"]);
    assert_eq!(r.timers.unwrap().elapsed_ms, 10);
    let r = t.run_lua_for(None, None, &[], 10).unwrap();
    assert_eq!(r.output, ["ready\t10", "10", "40", "40"]);
    let timers = r.timers.unwrap();
    assert_eq!((timers.elapsed_ms, timers.callbacks), (40, 2));
    let huge = table("sleep(4294967295) Sleep(1)").run_lua(None).unwrap();
    assert_eq!(huge.timers.unwrap().elapsed_ms, 4294967296);
}

#[test]
fn simulated_strings_stop_before_nul_and_preserve_the_following_bytes() {
    let memory = image();
    let r = table(
        r#"
assert(WriteInteger('demo',66) and ReadInteger('demo')==66)
assert(WriteQword(0x1000,0) and ReadQword('demo')==0)
assert(WriteString('demo','café\0rest'))
assert(ReadString('demo')=='café')
assert(writeString('demo+8','é🌙',true))
assert(readString(0x1008,6,true)=='é🌙' and ReadByte(0x100E)==0x77)
assert(WriteBytes('demo',0xff,0x80)==2 and ReadBytes('demo',2,true)[2]==0x80)
"#,
    )
    .run_lua_simulated(None, &memory, &[], 0)
    .unwrap();
    let writes = r.writes.unwrap();
    assert_eq!((writes.operations, writes.bytes), (5, 25));
    table("assert(ReadQword('demo')==65 and ReadByte('demo+8')==0x77)")
        .run_lua_with_image(None, Some(&memory))
        .unwrap();
}

#[test]
fn rejected_string_writes_do_not_modify_the_image_or_spend_the_budget() {
    let r = table(
        r#"
assert(not pcall(writeString,'demo+E','too long'))
assert(not pcall(writeString,'demo',''))
assert(not pcall(writeString,'demo','\xff',true))
assert(not pcall(writeString,'demo',string.rep('x',4097)))
assert(not pcall(writeString,'demo',string.rep('x',2049),true))
assert(readByte('demo+E')==0x77 and readByte('demo')==65)
assert(WriteString('demo','\xff') and readByte('demo')==255)
"#,
    )
    .run_lua_simulated(None, &image(), &[], 0)
    .unwrap();
    assert_eq!(r.writes.unwrap().bytes, 1);
}
