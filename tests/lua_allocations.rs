//! Synthetic, offline diagnostics. A successful review never authorizes an AA operation.
use cheat_star::{
    Table,
    compat::{
        Phase,
        plan::{AllocationClass as Class, AllocationReview},
    },
    lua::{AaBlocker, Session},
};

fn table(scripts: &[&str]) -> Table {
    let rows = scripts
        .iter()
        .map(|s| {
            format!(
                r#"<CheatEntry><ID>41</ID><AssemblerScript><![CDATA[{s}
{{$lua}}
error('unexpected execution')]]></AssemblerScript></CheatEntry>"#
            )
        })
        .collect::<String>();
    Table::parse(format!("<CheatTable><CheatEntries>{rows}</CheatEntries><LuaScript>error('initializer')</LuaScript></CheatTable>")).unwrap()
}

fn review(source: &str) -> AllocationReview {
    table(&[source])
        .check_mixed()
        .unwrap()
        .records
        .remove(0)
        .allocation_review
        .unwrap()
}

#[test]
fn multiple_declarations_use_lines_and_local_lengths() {
    let r = review(
        "define(Limit,#12)\n[ENABLE]\nalloc(Top,Limit)\nalloc(Base,8)\nlabel(Slot)\nTop:\nSlot: dd 1,2\nTop+4: dd 3\nBase: dq Slot\n[DISABLE]\ndealloc(*)",
    );
    assert_eq!(r.class, Class::Data);
    assert_eq!(r.declared_bytes, 20);
    assert_eq!(
        r.locals
            .iter()
            .map(|a| (a.line, a.bytes, a.data_end, a.dealloc_line))
            .collect::<Vec<_>>(),
        [(3, 12, Some(8), Some(11)), (4, 8, Some(8), Some(11))]
    );
    assert_eq!(
        (r.data_rows, r.unplaced_rows, r.unresolved_symbols),
        (3, 0, 0)
    );
    let next = r.next_blocker.unwrap();
    assert_eq!(
        (next.phase, next.line, next.operation.as_str()),
        (Phase::Enable, 5, "label")
    );
}

#[test]
fn diagnostic_has_no_effect_on_strict_preflight_or_other_selectors() {
    let t = table(&[
        "alloc(unused,16)",
        "define(Sample,#1)",
        "label(First)\nalloc(later,2)",
    ]);
    let xml = t.to_xml().unwrap();
    let report = t.check_mixed().unwrap();
    assert_eq!(report.prepared_records, 1);
    let r = report.records[0].allocation_review.as_ref().unwrap();
    assert_eq!(r.class, Class::Declarations);
    assert!(r.first_declaration_valid && r.next_blocker.is_none());
    assert_eq!(r.lifecycle_warnings["missing_dealloc"], 1);
    assert!(
        report.records[1..]
            .iter()
            .all(|row| row.allocation_review.is_none())
    );
    let err = t
        .run_lua_selected(Session {
            id: Some("41@0".parse().unwrap()),
            ..Session::default()
        })
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<AaBlocker>().unwrap().finding.operation,
        "alloc"
    );
    assert_eq!(xml, t.to_xml().unwrap());
}

#[test]
fn check_later_phases_without_scanning_lua_strings_or_comments() {
    let r = review(
        "alloc(Pool,8)\n{$lua}\nlocal s='label(not_a_declaration)'\n{$asm}\n// unknown\n[DISABLE]\nassert(1100,00)\ndealloc(Pool)",
    );
    let next = r.next_blocker.unwrap();
    assert_eq!(
        (next.phase, next.line, next.operation.as_str()),
        (Phase::Disable, 8, "dealloc")
    );
    assert_eq!(r.locals[0].dealloc_line, Some(8));
    let r = review("alloc(Pool,8)\nassert(0,00)\ndealloc(Pool)");
    assert_eq!(r.next_blocker.unwrap().code, "invalid_source");
}

#[test]
fn invalid_declarations_are_never_skipped() {
    let r = review("alloc(Bad,0)\nalloc(Other,16)");
    assert_eq!(r.class, Class::Invalid);
    assert!(!r.first_declaration_valid && r.next_blocker.is_none());
    let r = review("alloc(Good,4)\nalloc(broken,0)\nlabel(Later)");
    let f = r.next_blocker.unwrap();
    assert_eq!((f.line, f.operation.as_str()), (2, "alloc"));
    assert_eq!(r.declared_bytes, 4);
}

#[test]
fn bounds_and_unplaced_data_never_produce_a_verified_end() {
    for s in ["alloc(Pool,4)\nPool: dq 0", "alloc(Pool,4)\nPool-1: db 0"] {
        let r = review(s);
        assert_eq!(
            (r.class, r.out_of_bounds_rows, r.locals[0].data_end),
            (Class::Invalid, 1, None)
        );
    }
    let r = review("alloc(Pool,8)\nPool:\nalign 8\ndd 1");
    assert_eq!(
        (r.class, r.unplaced_rows, r.unknown_alignments),
        (Class::Unresolved, 1, 1)
    );
    let r = review("alloc(Pool,8)\nMissing: dd 1");
    assert_eq!((r.class, r.unresolved_symbols), (Class::Unresolved, 1));
}

#[test]
fn external_ambiguous_and_unknown_dependencies_are_counted_once() {
    let owner = "registersymbol(SharedValue)";
    let dependent = "alloc(Pool,16)\nPool: dd SharedValue,SharedValue,UnknownValue";
    for (scripts, expected) in [
        (vec![dependent, owner], (1, 1)),
        (vec![dependent, owner, owner], (0, 2)),
    ] {
        let t = table(&scripts);
        let r = t
            .check_mixed()
            .unwrap()
            .records
            .remove(0)
            .allocation_review
            .unwrap();
        assert_eq!(r.class, Class::Unresolved);
        assert_eq!((r.external_symbols, r.unresolved_symbols), expected);
        let report = serde_json::to_string(&r).unwrap().to_lowercase();
        assert!(!report.contains("sharedvalue") && !report.contains("unknownvalue"));
    }
}

#[test]
fn unknown_operations_are_not_evidence_of_native_code() {
    assert_eq!(review("alloc(Pool,8)\nopaqueOp").class, Class::Opaque);
    assert_eq!(review("alloc(Pool,8)\nNOP").class, Class::Native);
    let r = review("alloc(Pool,8)\nglobalalloc(SharedValue,16)\n[DISABLE]\ndealloc(Pool)");
    assert_eq!(
        (r.global_count, r.locals.len(), r.declared_bytes),
        (1, 1, 8)
    );
    assert_eq!(r.next_blocker.unwrap().operation, "globalalloc");
    assert_eq!(r.class, Class::Opaque);
}

#[test]
fn declaration_export_and_release_warnings_are_separate() {
    let r = review(
        "[ENABLE]\nalloc(Pool,16)\nregistersymbol(Pool)\n[DISABLE]\ndealloc(Pool)\ndealloc(Pool)",
    );
    assert_eq!(r.exports, 1);
    assert_eq!(r.lifecycle_warnings["duplicate_dealloc"], 1);
    assert_eq!(r.lifecycle_warnings["missing_unregister"], 1);
    assert_eq!(r.locals[0].dealloc_line, Some(5));
    assert_eq!(r.next_blocker.unwrap().operation, "registersymbol");
}
