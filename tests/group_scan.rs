//! Group scans on a live process and from Lua, and the limits of speedhack.
use cheat_star::{
    Table,
    scan::{GROUP, Launched, MemoryImage, Progress, Request, WritePolicy},
};
use std::time::Duration;

fn request(command: &str, range: std::ops::Range<u64>) -> Request {
    Request {
        option: 1,
        vartype: GROUP,
        low: command.into(),
        range,
        ..Default::default()
    }
}

#[test]
fn live_groups_are_found_and_refined() {
    let program = env!("CARGO_BIN_EXE_cheat-star-fixture");
    let game = Launched::command(program, &[]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let session = game.attach().unwrap();
    let module = session.module("cheat-star-fixture").unwrap();
    let range = module.base..module.base + module.size;
    let progress = Progress::default();
    // The marker DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77.
    let command = "4:0x1942ADDE 2R:0xC370-0xC380 W:2 1:17 W:3 4P:0x778D3CE2 BA:1";
    let all = session.query(request(command, range.clone()), None, &progress);
    let all = all.unwrap();
    assert_eq!(all.rows.len(), 1, "{:?}", all.rows);
    let at = all.rows[0].address;
    assert_eq!(all.rows[0].value, 0x778D_3CE2u32.to_string());
    assert_eq!(all.live_addresses(0)[0].location, at + 12);

    let any = "4:0x778D3CE2 1:17 4:0x1942ADDE BS:16 BA:1 OOO:";
    let same = session.query(request(any, range.clone()), Some(&all), &progress);
    assert_eq!(same.unwrap().rows[0].address, at);
    let gone = command.replace("1:17", "1:18");
    let gone = session.query(request(&gone, range.clone()), Some(&all), &progress);
    assert!(gone.unwrap().rows.is_empty());
    // Another alignment or size is another scan.
    for other in ["4:0x1942ADDE W:12", "4:0x1942ADDE BA:1"] {
        assert!(
            session
                .query(request(other, range.clone()), Some(&all), &progress)
                .is_err()
        );
    }
}

#[test]
fn lua_scans_groups() {
    let image = r#"{"pointer_size":8,"segments":[{"address":"1000","protection":"W",
        "bytes":"64 00 00 00 00 00 C0 3F 07 00 00 00 64 00 00 00 00 00 C0 3F 08 00 00 00"}]}"#;
    let image = MemoryImage::parse(image.as_bytes()).unwrap();
    let script = r#"
local ms = createMemScan()
local list = createFoundList(ms)
ms.firstScan(soExactValue, vtGrouped, nil, '4:100 F:1.5 4R:1-10', '', 0x1000, 0x1018, '', fsmNotAligned, '', false, false, false, false)
ms.waitTillDone()
list.initialize()
assert(list.Count == 2, list.Count)
assert(tonumber(list.Address[1], 16) == 0x100C, list.Address[1])
assert(list.Value[0] == '100 · 1.5 · 7', list.Value[0])
list.deinitialize()
ms.nextScan(soExactValue, nil, '4:100 F:1.5 4:8', '', false, false, false, false)
list.initialize()
assert(list.Count == 1 and tonumber(list.Address[0], 16) == 0x100C)
assert(speedhack_getSpeed == nil or speedhack_getSpeed() == 1)
print('done')
"#;
    let table = format!("<CheatTable><LuaScript><![CDATA[{script}]]></LuaScript></CheatTable>");
    let table = Table::parse(table).unwrap();
    let run = table.run_lua_simulated(None, &image, &[], 0).unwrap();
    assert!(
        run.output.iter().any(|l| l.contains("done")),
        "{:?}",
        run.output
    );
}

#[test]
fn speedhack_explains_what_it_cannot_do() {
    let program = env!("CARGO_BIN_EXE_cheat-star-fixture");
    let game = Launched::command(program, &[]).unwrap();
    let read_only = game.attach().unwrap();
    let err = read_only.set_speed_with_policy(2., WritePolicy::CodePatch);
    assert!(err.is_err());
    let session = game.attach_writable_with_policy(WritePolicy::CodePatch);
    let session = session.unwrap();
    assert!(!session.supports_speed());
    assert_eq!(session.speed().unwrap(), 1.);
    session
        .set_speed_with_policy(1., WritePolicy::CodePatch)
        .unwrap();
    let err = session.set_speed_with_policy(2., WritePolicy::CodePatch);
    assert!(format!("{:#}", err.unwrap_err()).contains("Wine or Proton"));
    for speed in [-1., f64::NAN, 1e9] {
        assert!(
            session
                .set_speed_with_policy(speed, WritePolicy::CodePatch)
                .is_err()
        );
    }
}

#[test]
fn group_scan_rejects_signed_wrap_negative_stride_and_picked_wildcard() {
    let image = MemoryImage::parse(
        br#"{"pointer_size":8,"segments":[{"address":"1000","protection":"W","bytes":"01 02 03 04 05 06 07 08"}]}"#,
    )
    .unwrap();
    for bad in ["1R:-5-200", "4:1 BA:-4", "4:1 BS:-8", "4:1 WP:4"] {
        let script = format!(
            "local ms = createMemScan(); ms.firstScan(soExactValue, vtGrouped, 0, '{bad}', '', 0, -1, '', 0, '', false, false, false, false)"
        );
        let table = Table::parse(format!(
            "<CheatTable><LuaScript><![CDATA[{script}]]></LuaScript></CheatTable>"
        ))
        .unwrap();
        assert!(
            table.run_lua_simulated(None, &image, &[], 0).is_err(),
            "expected error for `{bad}`"
        );
    }
}
