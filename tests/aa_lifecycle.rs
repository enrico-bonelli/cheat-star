use cheat_star::{
    Table,
    compat::{Phase, plan::Record},
    scan::MemoryImage,
};

fn table(scripts: &[&str]) -> Table {
    let mut xml = String::from("<CheatTable><CheatEntries>");
    for (i, script) in scripts.iter().enumerate() {
        xml.push_str(&format!("<CheatEntry><ID>{i}</ID><AssemblerScript><![CDATA[{script}]]></AssemblerScript></CheatEntry>"));
    }
    xml.push_str("</CheatEntries></CheatTable>");
    Table::parse(xml).unwrap()
}

fn record(source: &str) -> Record {
    table(&[source]).check_aa().unwrap().records.pop().unwrap()
}

#[test]
fn explicit_cleanup_lists_and_wildcards_retain_first_lines() {
    let r = record(
        "globalalloc(Shared,4)
[ENABLE]
alloc(One,8)
alloc(Two,16)
alloc(Three,4)
alloc(Four,4)
registersymbol(One, TWO Three)
[DISABLE]
dealloc(one,TWO three)
unregistersymbol(ONE)
dealloc(*)
unregistersymbol(*)
dealloc(*)
unregistersymbol(*)",
    );
    assert_eq!((r.unsupported, r.errors), (0, 0));
    assert!(r.lifecycle.warnings.is_empty(), "{r:?}");
    assert_eq!(r.allocations["shared"].dealloc_line, None);
    for name in ["one", "two", "three"] {
        assert_eq!(r.allocations[name].dealloc_line, Some(9));
    }
    assert_eq!(r.allocations["four"].dealloc_line, Some(11));
    assert_eq!(r.exports["one"].unregister_line, Some(10));
    assert_eq!(r.exports["two"].unregister_line, Some(12));
}

#[test]
fn numeric_extra_is_an_unmatched_name_and_never_resizes_storage() {
    let r = record("[ENABLE]\nalloc(pool,16)\n[DISABLE]\ndealloc(Pool,8)");
    assert_eq!((r.errors, r.unsupported), (0, 0));
    assert_eq!(r.allocations["pool"].bytes, 16);
    assert_eq!(r.allocations["pool"].dealloc_line, Some(4));
    let w = &r.lifecycle.warnings[0];
    assert_eq!(
        (w.phase, w.line, w.code, w.name.as_deref()),
        (Phase::Disable, 4, "unmatched_dealloc", Some("8"))
    );
    for args in ["pool,,x", "pool, *", "pool,", "pool,(bad)"] {
        let r = record(&format!("alloc(pool,4)\n[DISABLE]\ndealloc({args})"));
        assert_eq!(r.findings[0].code, "invalid_names");
        assert_eq!(r.allocations["pool"].dealloc_line, None);
    }
}

#[test]
fn duplicates_report_previous_lines_instead_of_overwriting_them() {
    let r = record(
        "[ENABLE]
alloc(Pool,8)
registersymbol(HealtH)
registersymbol(health)
[DISABLE]
unregistersymbol(*)
dealloc(*)
unregistersymbol(HEALTH)
dealloc(POOL)",
    );
    let warnings: Vec<_> = r
        .lifecycle
        .warnings
        .iter()
        .map(|w| (w.code, w.line, w.previous_line))
        .collect();
    assert_eq!(
        warnings,
        [
            ("duplicate_export", 4, Some(3)),
            ("duplicate_unregister", 8, Some(6)),
            ("duplicate_dealloc", 9, Some(7))
        ]
    );
    assert_eq!(r.allocations["pool"].dealloc_line, Some(7));
    assert_eq!(r.exports["health"].unregister_line, Some(6));
}

#[test]
fn cleanup_is_record_local_and_ignores_lua_comments_and_strings() {
    let t = table(&[
        r#"[ENABLE]
alloc(Pool,4)
registersymbol(Key)
label(unused)
{$lua}
local text = [=[
[DISABLE]
unregistersymbol(*)
dealloc(pool)
]=]
error('do not run')
{$asm}
// [DISABLE]
{ dealloc(*) }"#,
        "[DISABLE]\ndealloc(Pool)\nunregistersymbol(KEY)",
    ]);
    let before = t.to_xml().unwrap();
    let report = t.check_aa().unwrap();
    assert_eq!(
        (report.errors, report.partial_records, report.mixed_records),
        (0, 0, 1)
    );
    assert_eq!(report.records[0].lifecycle.disable_line, None);
    for code in [
        "missing_disable",
        "missing_dealloc",
        "missing_unregister",
        "unplaced_label",
        "unmatched_dealloc",
        "unmatched_unregister",
    ] {
        assert_eq!(report.lifecycle_warnings[code], 1, "{report:?}");
    }
    assert_eq!(t.to_xml().unwrap(), before);
    assert!(t.run_lua(Some(0)).is_err());
}

#[test]
fn global_storage_is_persistent_and_explicit_release_is_visible() {
    let r = record("[ENABLE]\nglobalalloc(Shared,8)");
    assert!(r.lifecycle.warnings.is_empty());
    let r = record("[ENABLE]\nglobalalloc(Shared,8)\n[DISABLE]\ndealloc(shared)");
    assert_eq!(r.lifecycle.counts["global_dealloc"], 1);
    assert_eq!(r.lifecycle.warnings[0].previous_line, Some(2));
}

#[test]
fn repeated_sections_restart_layout_and_wildcards_apply_only_to_prior_names() {
    let r = record(
        "[DISABLE]
dealloc(*)
[ENABLE]
alloc(next,4)
next: db 0
[ENABLE]
db 1
[DISABLE]
dealloc(*)",
    );
    assert_eq!(r.lifecycle.enable_line, Some(3));
    assert_eq!(r.lifecycle.disable_line, Some(1));
    assert_eq!(r.lifecycle.counts["enable_after_disable"], 1);
    assert_eq!(r.lifecycle.counts["duplicate_section"], 2);
    assert_eq!(r.allocations["next"].dealloc_line, Some(9));
    assert!(r.data[1].position.is_none());
}

#[test]
fn warning_and_unsupported_counts_survive_separate_sample_limits() {
    let r = record(&format!(
        "db 1\n[ENABLE]\n{}dealloc(outside)\n[DISABLE]\n{}registersymbol(late)",
        "unknown()\n".repeat(40),
        "unregistersymbol(absent)\n".repeat(35)
    ));
    assert_eq!(r.findings.len(), 16);
    assert_eq!(r.lifecycle.warnings.len(), 32);
    assert_eq!(r.lifecycle.counts["unexpected_phase"], 2);
    assert_eq!(r.lifecycle.counts["unmatched_unregister"], 35);
    assert_eq!(r.coverage[&Phase::Shared].assembly_lines, 1);
    assert_eq!(r.coverage[&Phase::Enable].unsupported, 41);
    assert_eq!(r.coverage[&Phase::Enable].first_unsupported_line, Some(3));
    assert_eq!(r.coverage[&Phase::Disable].first_unsupported_line, Some(80));
    assert_eq!(r.unsupported, 42);
}

#[test]
fn signed_offsets_preserve_forward_references_and_disable_layout() {
    let t = table(&[r#"define(anchor,"demo")
[ENABLE]
label(first)
assert(first,64)
anchor-4:
first: db FF
align 4
[DISABLE]
anchor-4: readmem(1100,4)
db 1"#]);
    let image = MemoryImage::parse(br#"{"pointer_size":8,"modules":[{"name":"demo","base":"1104","size":"40"}],"segments":[{"address":"1100","bytes":"64 00 00 00"}]}"#).unwrap();
    let report = t.check_aa_with_image(&image).unwrap();
    assert_eq!(
        (report.errors, report.partial_records),
        (0, 0),
        "{report:?}"
    );
    assert_eq!(
        (report.verification.matched, report.verification.readable),
        (1, 1)
    );
    let r = &report.records[0];
    assert_eq!(r.alignments[0].padding, Some(3));
    assert_eq!(r.checks[1].destination.as_ref().unwrap().offset, -4);
    let r = record("anchor-4C: db 1\n[DISABLE]\nanchor-4C: readmem(1100,4)\ndb 2");
    assert_eq!(r.data[0].position.as_ref().unwrap().offset, -0x4c);
    assert_eq!(r.data[1].position.as_ref().unwrap().offset, -0x48);
    assert_eq!(r.coverage[&Phase::Disable].unsupported, 0);
}

#[test]
fn negative_relative_positions_do_not_wrap_or_bypass_allocation_bounds() {
    let r = record("alloc(pool,8)\npool-1: dd 0");
    assert_eq!(r.findings[0].code, "allocation_underflow");
    let r = record("alloc(pool,8)\nlabel(flag)\npool-2:\nflag:\nassert(flag+1,00)");
    assert_eq!(r.findings[0].code, "source_out_of_bounds");
    let r = record("alloc(pool,8)\nlabel(flag)\npool: db 0\nflag:\n[DISABLE]\nflag-2: dd 0");
    assert_eq!(r.findings[0].code, "allocation_underflow");
    let r = record("anchor+7FFFFFFFFFFFFFFF: db 1");
    assert_eq!(r.findings[0].code, "offset_overflow");
}

#[test]
fn literal_lua_calls_are_evidence_only_and_never_clear_aa_warnings() {
    let r = record(
        r#"[ENABLE]
registersymbol(Pool)
{$lua}
-- registerSymbol("comment", 1)
local text = 'registerSymbol("quoted", 1)'
registerSymbol("Shared", 1)
registerSymbol("SHARED", 2)
unregisterSymbol('onlyInEnable')
registerSymbol(variable, 1)
error('must not run')
[DISABLE]
if flag then unregisterSymbol('Shared') end
unregisterSymbol("POOL")
unregisterSymbol("Pool")
{$asm}"#,
    );
    assert_eq!(r.errors, 0);
    assert!(r.lifecycle.lua_index_partial);
    let calls = &r.lifecycle.lua_symbols;
    assert_eq!(calls.len(), 2);
    assert_eq!(calls["shared"].register_line, Some(6));
    assert_eq!(calls["shared"].disable_unregister_line, Some(12));
    assert_eq!(calls["pool"].disable_unregister_line, Some(13));
    assert_eq!(r.exports["pool"].unregister_line, None);
    assert_eq!(r.lifecycle.counts["missing_unregister"], 1);
    assert!(!r.exports.contains_key("shared"));
}
