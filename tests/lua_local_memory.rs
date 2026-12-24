//! Only synthetic XML is activated, in isolated Rust buffers.
use cheat_star::{
    Table,
    compat::plan::{LocalLayout, LocalModel},
    lua::{AaBlocker, Session},
};
use serde_json::json;

fn table(scripts: &[&str]) -> Table {
    let rows=scripts.iter().map(|body|format!(
        "<CheatEntry><ID>41</ID><AssemblerScript><![CDATA[{body}\n{{$lua}}\nerror('unexpected execution')]]></AssemblerScript></CheatEntry>"
    )).collect::<String>();
    Table::parse(format!("<CheatTable><CheatEntries>{rows}</CheatEntries><LuaScript>error('initializer')</LuaScript></CheatTable>")).unwrap()
}

fn model(source: &str) -> Option<LocalModel> {
    table(&[source])
        .check_mixed()
        .unwrap()
        .records
        .remove(0)
        .local_model
}

fn layout(source: &str) -> LocalLayout {
    match model(source) {
        Some(LocalModel::Ready(layout)) => layout,
        other => panic!("expected a local layout, got {other:?}"),
    }
}

fn rejected(source: &str, expected: &str) {
    match model(source) {
        Some(LocalModel::Rejected { code, .. }) => assert_eq!(code, expected),
        other => panic!("expected {expected}, got {other:?}"),
    }
}

fn bank(body: &str) -> String {
    format!(
        "[ENABLE]\nalloc(Pool,64)\nregistersymbol(Pool)\n{body}\n[DISABLE]\nunregistersymbol(Pool)\ndealloc(Pool)"
    )
}

#[test]
fn literal_widths_radices_signed_bounds_and_padding() {
    let l = layout(&bank(
        "Pool: db FF,-#128,+#10,10\ndw $1234,-8000\ndd 0x12345678\ndq FFFFFFFFFFFFFFFF,-8000000000000000",
    ));
    let active = l.activate();
    assert_eq!(
        active.read("POOL", 0, 8).unwrap(),
        [255, 128, 10, 16, 0x34, 0x12, 0, 128]
    );
    assert_eq!(
        active.read("pool", 8, 4).unwrap(),
        0x12345678u32.to_le_bytes()
    );
    assert_eq!(active.read("pool", 12, 8).unwrap(), u64::MAX.to_le_bytes());
    assert_eq!(active.read("pool", 20, 8).unwrap(), i64::MIN.to_le_bytes());
    assert_eq!(active.read("pool", 28, 36).unwrap(), [0; 36]);
    assert_eq!(json!(l)["integer_values"], 9);
    assert_eq!(json!(l)["initialized_bytes"], 28);
}

#[test]
fn floating_values_are_finite_little_endian_and_keep_negative_zero() {
    let l = layout(&bank(
        "Pool: dd (float)1.5,(FLOAT)-0.0 // ignored\ndq (double)-2.25",
    ));
    let active = l.activate();
    assert_eq!(active.read("Pool", 0, 4).unwrap(), 1.5f32.to_le_bytes());
    assert_eq!(active.read("Pool", 4, 4).unwrap(), (-0.0f32).to_le_bytes());
    assert_eq!(active.read("Pool", 8, 8).unwrap(), (-2.25f64).to_le_bytes());
    assert_eq!(json!(l)["float_values"], 3);
}

#[test]
fn exported_labels_share_bytes_but_private_labels_are_hidden() {
    let l = layout(
        "[ENABLE]\nalloc(Pool,16)\nlabel(Slot)\nlabel(Hidden)\nregistersymbol(Pool Slot)\nPool: dd #10\nSlot: dw #20\nHidden: db #30\n[DISABLE]\nunregistersymbol(*)\ndealloc(*)",
    );
    let mut m = l.activate();
    assert_eq!(m.read("slot", 0, 3).unwrap(), [20, 0, 30]);
    assert!(m.read("Hidden", 0, 1).is_none());
    m.write("Slot", 0, &[88, 99]).unwrap();
    assert_eq!(m.read("pOoL", 4, 2).unwrap(), [88, 99]);
    let meta = json!(l);
    assert_eq!(
        meta["exports"][1],
        json!({"allocation_line":2,"offset":4,"register_line":5,"unregister_line":10})
    );
    let text = meta.to_string().to_ascii_lowercase();
    assert!(!text.contains("slot") && !text.contains("pool") && !text.contains("hidden"));
}

#[test]
fn independent_activations_and_release_invalidate_all_exports() {
    let l = layout(&bank("Pool: dd 7"));
    let mut first = l.activate();
    let second = l.activate();
    first.write("pool", 0, &[11]).unwrap();
    assert_eq!(second.read("pool", 0, 1).unwrap(), [7]);
    first.release();
    first.release();
    assert!(!first.is_active());
    assert!(first.read("pool", 0, 1).is_none());
    assert!(first.write("pool", 0, &[42]).is_none());
    assert!(second.is_active());
    assert_eq!(l.activate().read("pool", 0, 1).unwrap(), [7]);
}

#[test]
fn writes_are_atomic_and_never_cross_banks_or_wrap() {
    let l = layout(
        "[ENABLE]\nalloc(Top,4)\nalloc(Base,4)\nregistersymbol(Top Base)\nTop: dd 1\nBase: dd 2\n[DISABLE]\nunregistersymbol(*)\ndealloc(*)",
    );
    let mut m = l.activate();
    assert!(m.write("Top", 3, &[1, 2]).is_none());
    assert!(m.write("Base", usize::MAX, &[1]).is_none());
    assert!(m.read("Top", 1, usize::MAX).is_none());
    assert_eq!(m.read("Top", 0, 4).unwrap(), 1u32.to_le_bytes());
    assert_eq!(m.read("Base", 0, 4).unwrap(), 2u32.to_le_bytes());
}

#[test]
fn out_of_order_adjacency_is_valid_but_any_overlap_fails() {
    let l = layout(&bank("Pool+4: dd 2\nPool: dd 1"));
    assert_eq!(
        l.activate().read("pool", 0, 8).unwrap(),
        [1, 0, 0, 0, 2, 0, 0, 0]
    );
    for body in [
        "Pool+4: dd 2\nPool+2: dd 1",
        "Pool: dq 0\nPool+1: db 0",
        "Pool: db 1\nPool: db 1",
        "Pool+2: db 0\nPool: dd 0",
    ] {
        rejected(&bank(body), "overlapping_data");
    }
}

#[test]
fn numeric_overflow_and_symbolic_data_are_never_truncated() {
    for data in [
        "db 100",
        "db -81",
        "dw #65536",
        "dd 100000000",
        "dq 10000000000000000",
        "dq -8000000000000001",
    ] {
        rejected(&bank(&format!("Pool: {data}")), "integer_range");
    }
    rejected(&bank("Pool: dq Pool"), "nonliteral_data");
}

#[test]
fn missing_or_reversed_cleanup_and_invalid_exports_are_rejected() {
    rejected("alloc(Pool,8)", "missing_dealloc");
    rejected(
        "alloc(Pool,8)\nregistersymbol(Pool)\n[DISABLE]\ndealloc(Pool)\nunregistersymbol(Pool)",
        "export_lifetime",
    );
    rejected(
        "alloc(Pool,4)\nlabel(EndMark)\nPool: dd 1\nEndMark:\nregistersymbol(EndMark)\n[DISABLE]\nunregistersymbol(*)\ndealloc(*)",
        "export_bounds",
    );
    rejected(
        "alloc(Pool,4)\n[DISABLE]\nPool: db 1\ndealloc(*)",
        "disable_data",
    );
    rejected(
        "alloc(Pool,1048577)\n[DISABLE]\ndealloc(*)",
        "local_size_limit",
    );
}

#[test]
fn declaration_only_storage_and_duplicate_ids_stay_independent() {
    let t = table(&[&bank(""), &bank("Pool: db 19")]);
    let before = t.to_xml().unwrap();
    let report = t.check_mixed().unwrap();
    assert_eq!(report.prepared_records, 0);
    for (index, row) in report.records.iter().enumerate() {
        let Some(LocalModel::Ready(l)) = &row.local_model else {
            panic!("{row:?}")
        };
        assert_eq!(
            l.activate().read("pool", 0, 1).unwrap(),
            [if index == 0 { 0 } else { 0x19 }]
        );
        let error = t
            .run_lua_selected(Session {
                id: Some(row.selector.as_ref().unwrap().parse().unwrap()),
                ..Session::default()
            })
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<AaBlocker>().unwrap().finding.operation,
            "alloc"
        );
    }
    assert_eq!(before, t.to_xml().unwrap());
}

#[test]
fn only_data_and_declaration_candidates_get_a_model() {
    for body in [
        "NOP",
        "unknownOp",
        "Pool: dq MissingSymbol",
        "Pool: db 1\nalign 8\ndd 1",
        "Pool-1: db 1",
    ] {
        assert!(model(&bank(body)).is_none(), "{body}");
    }
    assert!(model("define(MyValue,#4)").is_none());
    let l = layout(&bank(
        "Pool: db 1\n{$lua}\nlocal s=[=[\nPool: db 12\n]=]\n{$asm}",
    ));
    assert_eq!(l.activate().read("Pool", 0, 2).unwrap(), [1, 0]);
}
