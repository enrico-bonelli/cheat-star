use cheat_star::{
    Table,
    compat::{Phase, plan::Status},
    scan::MemoryImage,
};
use std::{fs, process::Command};

fn xml(scripts: &[&str]) -> String {
    let mut text = String::from("<CheatTable><CheatEntries>");
    for (i, source) in scripts.iter().enumerate() {
        text.push_str(&format!(r#"<CheatEntry><ID>{}</ID><AssemblerScript><![CDATA[{source}]]></AssemblerScript></CheatEntry>"#,42+i));
    }
    text.push_str("</CheatEntries><LuaScript>error('must not run')</LuaScript></CheatTable>");
    text
}
fn table(source: &str) -> Table {
    Table::parse(xml(&[source])).unwrap()
}
fn demo() -> MemoryImage {
    MemoryImage::parse(include_bytes!("../examples/tour.json")).unwrap()
}

#[test]
fn checks_compare_original_bytes_and_do_not_enable_lua_execution() {
    let t = table(
        r#"define(Energy,"demo"+100)
[ENABLE]
assert(energy,6? ?0 ?? 00)
Energy: dd 0
assert(ENERGY,64000000)
{$lua}
error('must not run')
{$asm}
[DISABLE]
readmem(Energy,4)"#,
    );
    let before = t.to_xml().unwrap();
    let report = t.check_aa().unwrap();
    assert_eq!(
        (
            report.errors,
            report.mixed_partial_records,
            report.verification.unchecked
        ),
        (0, 0, 3)
    );
    assert_eq!(report.records[0].checks[0].line, 3);
    assert!(!report.records[0].defines_only);
    assert!(
        t.run_lua(Some(42))
            .unwrap_err()
            .to_string()
            .contains("--check-aa")
    );
    let report = t.check_aa_with_image(&demo()).unwrap();
    let v = &report.verification;
    assert!(!v.failed());
    assert_eq!((v.matched, v.readable, v.unchecked), (2, 1, 0));
    assert_eq!(report.records[0].checks[2].phase, Phase::Disable);
    assert_eq!(t.to_xml().unwrap(), before);
}

#[test]
fn scoped_aliases_pointer_chains_table_symbols_and_forward_labels() {
    let source = r#"define(rootptr,modbase+128)
[ENABLE]
define(whereTo,[[rootptr]+8]+20)
assert(whereTo,00 00 C? ?F)
label(later)
assert(later,00)
modbase+100: db FF
later: db 55
[DISABLE]
assert(whereTo,00)
define(whereTo,modbase+100)
assert(whereTo,64)"#;
    let t = Table::parse(xml(&[source]).replace("</CheatEntries>",r#"</CheatEntries><UserDefinedSymbols><SymbolEntry><Name>modbase</Name><Address>"demo"</Address></SymbolEntry></UserDefinedSymbols>"#)).unwrap();
    let report = t.check_aa_with_image(&demo()).unwrap();
    assert_eq!(report.errors, 0, "{report:?}");
    let checks = &report.records[0].checks;
    assert_eq!(
        checks
            .iter()
            .map(|c| c.address.as_deref())
            .collect::<Vec<_>>(),
        [Some("00003020"), Some("00001101"), None, Some("00001100")]
    );
    assert_eq!(report.verification.matched, 3);
    assert_eq!(checks[2].status, Status::Unresolved);
}

#[test]
fn distinguishes_mismatch_unmapped_and_unknown() {
    let t =
        table("assert(1100, 64 ?? 01 00)\nreadmem(1101,4)\nassert(unknown,00)\nreadmem(1400,10)");
    let report = t.check_aa_with_image(&demo()).unwrap();
    let v = report.verification;
    assert!(v.failed());
    assert_eq!(
        (
            report.errors,
            v.mismatched,
            v.missing,
            v.unresolved,
            v.readable
        ),
        (0, 1, 1, 1, 1)
    );
    let checks = &report.records[0].checks;
    assert_eq!(checks[0].mismatch_offset, Some(2));
    assert_eq!(checks[1].address.as_deref(), Some("00001101"));
    assert_eq!(checks[2].address, None);
}

#[test]
fn layout_tracks_alignment_and_readmem_only_when_placed() {
    let t = table(
        "1001: db 1\nalign 10 CC\nreadmem(1400,10)\ndb 1\nalloc(pool,10)\npool: readmem(1400,#10)\nalign 10\ndb 2\n(demo+100): db 0\nalign 4\ndb 3",
    );
    let r = t
        .check_aa_with_image(&demo())
        .unwrap()
        .records
        .pop()
        .unwrap();
    assert_eq!((r.errors, r.unsupported), (0, 0), "{r:?}");
    assert_eq!(
        r.alignments.iter().map(|a| a.padding).collect::<Vec<_>>(),
        [Some(14), None, Some(3)]
    );
    assert_eq!(r.alignments[0].fill, 0xcc);
    assert_eq!(r.checks[0].destination.as_ref().unwrap().offset, 15);
    assert_eq!(r.data[1].position.as_ref().unwrap().offset, 25);
    assert!(r.data[2].position.is_none());
    assert_eq!(r.data[4].position.as_ref().unwrap().offset, 0x104);
    assert!(
        t.check_aa().unwrap().records[0].alignments[2]
            .padding
            .is_none()
    );
}

#[test]
fn malformed_directives_and_out_of_bounds_spans_are_errors() {
    for (source, code) in [
        (
            "alloc(pool,2)\npool: readmem(1400,3)",
            "allocation_overflow",
        ),
        (
            "alloc(pool,2)\nlabel(endptr)\npool: db 1\nendptr:\nassert(endptr,00 00)",
            "source_out_of_bounds",
        ),
        ("alloc(pool,4)\nreadmem(pool-1,2)", "source_out_of_bounds"),
        ("assert(1100,ABC)", "invalid_pattern"),
        ("assert(0,00)", "invalid_source"),
        ("readmem(1100,0)", "invalid_size"),
        ("readmem(1100,1,2)", "bad_arguments"),
        ("align 0", "invalid_alignment"),
        ("align 4 100", "invalid_fill"),
        ("align 4 00 01", "bad_alignment"),
        ("aobscanmodule(key,\"  \",AA)", "invalid_module"),
        ("aobscan(key,??)\nlabel(KEY)", "duplicate_declaration"),
        ("aobscan(key,ZZ)", "invalid_pattern"),
    ] {
        let r = table(source).check_aa().unwrap().records.pop().unwrap();
        assert_eq!(r.errors, 1, "{source} {r:?}");
        assert_eq!(r.findings[0].code, code, "{source}");
    }
}

#[test]
fn patterns_never_bind_addresses_and_links_preserve_ambiguous_providers() {
    let t=Table::parse(xml(&[
        "aobscanmodule(Demo,\"Game, two.exe\",64 00 00 ??)\nassert(demo+100,64)\nassert(\"demo\"+100,64)\nregistersymbol(demo)",
        "aobscan(demo,64)\nregistersymbol(DEMO)",
        "dq Demo\nassert(demo,00)\nreadmem(DEMO,2)",
        "createthread(demo)",
    ])).unwrap();
    let report = t.check_aa_with_image(&demo()).unwrap();
    assert_eq!(report.errors, 0, "{report:?}");
    let r = &report.records[0];
    assert_eq!(r.pattern_symbols["demo"].bytes, 4);
    assert_eq!(
        r.pattern_symbols["demo"].module.as_deref(),
        Some("Game, two.exe")
    );
    assert_eq!(r.checks[0].status, Status::Unresolved);
    assert_eq!(r.checks[1].status, Status::Matched);
    assert_eq!(report.records[2].checks[0].status, Status::Unresolved);
    assert_eq!(report.symbol_links["demo"].providers, [0, 1]);
    assert_eq!(report.symbol_links["demo"].consumers, [2, 3]);
    assert_eq!(report.unsupported_operations["createthread"], 1);
}

#[test]
fn a_later_export_shadows_a_module_but_a_private_label_does_not_leak() {
    let source = xml(&[
        "assert(demo+100,64)\ndemo: align 10",
        "registersymbol(demo)",
        "label(here)\n1100:\nhere: assert(here,64)",
        "assert(here,64)",
    ]);
    let report = Table::parse(source)
        .unwrap()
        .check_aa_with_image(&demo())
        .unwrap();
    assert_eq!(report.records[0].checks[0].status, Status::Unresolved);
    assert!(report.records[0].alignments[0].padding.is_none());
    assert_eq!(report.records[2].checks[0].status, Status::Matched);
    assert_eq!(report.records[3].checks[0].status, Status::Unresolved);
}

#[test]
fn histogram_is_complete_beyond_the_findings_limit() {
    let report = table(&("other arg\n".repeat(22) + "assert(1100,ZZ)"))
        .check_aa()
        .unwrap();
    assert_eq!(report.records[0].findings.len(), 16);
    assert_eq!(report.records[0].findings[15].code, "invalid_pattern");
    assert_eq!(report.unsupported_operations["other"], 22);
}

#[test]
fn cli_reports_failure_in_json_and_leaves_inputs_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("checks.CT");
    let image = dir.path().join("snapshot.json");
    let source = xml(&["assert(1100,64 00 01)\nreadmem(1400,10)"]);
    let snapshot = include_bytes!("../examples/tour.json");
    fs::write(&input, &source).unwrap();
    fs::write(&image, snapshot).unwrap();
    let run = |options: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cheat-star"))
            .arg("--check-aa")
            .arg(&input)
            .args(options)
            .output()
            .unwrap()
    };
    assert!(run(&[]).status.success());
    assert_eq!(run(&["--memory"]).status.code(), Some(2));
    let result = run(&["--memory", image.to_str().unwrap()]);
    assert_eq!(result.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(json["records"][0]["checks"][0]["mismatch_offset"], 2);
    assert_eq!(json["verification"]["readable"], 1);
    assert_eq!(fs::read_to_string(input).unwrap(), source);
    assert_eq!(fs::read(image).unwrap(), snapshot);
}
