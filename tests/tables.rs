use cheat_star::Table;

const TOUR: &str = include_str!("../examples/tour.CT");

#[test]
fn tree_and_search_preserve_hidden_parents() {
    let table = Table::parse(TOUR.into()).unwrap();
    assert_eq!(table.entries.len(), 5);
    assert_eq!(table.entries[2].offsets, ["20", "8"]);
    assert_eq!(table.visible("", &[true]), [0, 3, 4]);
    assert_eq!(table.visible("SPEED", &[true]), [0, 2]);
    assert_eq!(table.visible("demo", &[]), [0, 1, 2]);
    assert!(table.visible("unknown", &[]).is_empty());
    assert_eq!(table.to_xml().unwrap(), TOUR);
}

#[test]
fn edit_keeps_unknown_data_comments_scripts_and_line_endings() {
    let xml = "\u{feff}<CheatTable>\r\n<!-- keep -->\r\n<CheatEntries><CheatEntry><ID>5</ID><Address>123</Address><Description>\"Café &amp; tea\"</Description><Extension a='1'/><AssemblerScript><![CDATA[<raw>]]></AssemblerScript></CheatEntry></CheatEntries><LuaScript>print(1)</LuaScript></CheatTable>";
    let mut table = Table::parse(xml.into()).unwrap();
    assert_eq!(table.entries[0].description.value, "Café & tea");
    table.entries[0].description.value = "One < two & three".into();
    table.entries[0].address.value = "456".into();
    let edited = table.to_xml().unwrap();
    assert_eq!(
        edited,
        xml.replace("Café &amp; tea", "One &lt; two &amp; three")
            .replace("123", "456")
    );
    let copy = Table::parse(edited).unwrap();
    assert_eq!(copy.entries[0].script.as_deref(), Some("<raw>"));
    assert_eq!(copy.lua.as_deref(), Some("print(1)"));
    assert!(!copy.changed());
}

#[test]
fn save_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.CT");
    let mut table = Table::parse(TOUR.into()).unwrap();
    table.save_copy(&path).unwrap();
    table.entries[1].description.value.push_str(" edited");
    assert!(table.save_copy(&path).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), TOUR);
    assert!(table.changed());
    table.entries[1].description.reset();
    assert!(!table.changed());
}

#[test]
fn invalid_documents_and_embedded_dtd_are_rejected() {
    for input in [
        "<CheatTable>",
        "<other/>",
        "<!DOCTYPE CheatTable [<!ENTITY x 'test'>]><CheatTable>&x;</CheatTable>",
    ] {
        assert!(Table::parse(input.into()).is_err());
    }
}

#[test]
fn nested_markup_is_read_only() {
    let input = TOUR.replace("Energy", "<b>Energy</b>");
    let table = Table::parse(input.clone()).unwrap();
    assert!(!table.entries[1].description.editable());
    assert_eq!(table.to_xml().unwrap(), input);
}

use cheat_star::{Address, Record, scan::Kind};

fn record(kind: Kind) -> Record {
    Record {
        description: "Gemme & <oro> — ✨".into(),
        address: Address::parse(" 0x7f1234 ", kind, 12).unwrap(),
    }
}

#[test]
fn all_types_keep_signedness_and_text_lengths_after_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new.CT");
    let mut t = Table::empty();
    t.append(Kind::ALL.into_iter().map(record).collect())
        .unwrap();
    assert!(t.changed());
    assert_eq!(t.entries[0].id, "0");
    let saved = t.save_copy(&path).unwrap();
    assert!(!saved.changed());
    let reopened = Table::open(&path).unwrap();
    for (entry, kind) in reopened.entries.iter().zip(Kind::ALL) {
        assert_eq!(entry.direct_address().unwrap(), record(kind).address);
        assert_eq!(entry.description.value, record(kind).description);
        assert_eq!(entry.address.value, "7F1234");
    }
    let xml = reopened.to_xml().unwrap();
    assert_eq!(xml.matches("<Length>12</Length>").count(), 2);
    assert_eq!(xml.matches("<ShowAsSigned>1").count(), 4);
    assert_eq!(xml.matches("<ShowAsSigned>0").count(), 4);
    assert_eq!(xml.matches("<Unicode>1").count(), 1);
    assert_eq!(xml.matches("<ZeroTerminate>0").count(), 2);
}

#[test]
fn additions_preserve_nested_ids_and_existing_edits() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    let old_len = t.entries.len();
    let max_id = t
        .entries
        .iter()
        .map(|e| e.id.parse::<u32>().unwrap())
        .max()
        .unwrap();
    t.entries[1].description.value = "Pending & edited".into();
    let edited = t.to_xml().unwrap();
    let first = t.append(vec![record(Kind::U8), record(Kind::I64)]).unwrap();
    assert_eq!(first, old_len);
    assert_eq!(t.entries[first].id, (max_id + 1).to_string());
    t.discard_new(first);
    t.entries[first].address.value = "0XCAFE".into();
    assert_eq!(t.visible("", &[]).len(), old_len + 1);
    let loaded = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(loaded.entries[first].address.value, "CAFE");
    assert_eq!(loaded.entries[first].parent, None);
    assert_eq!(loaded.entries[1].description.value, "Pending & edited");
    assert_eq!(loaded.lua, t.lua);
    t.discard_new(first);
    assert_eq!(t.to_xml().unwrap(), edited);
    t.entries[1].description.reset();
    assert!(!t.changed());
}

#[test]
fn creates_missing_containers_and_preserves_opaque_extensions() {
    for source in [
        "<CheatTable/>",
        "<CheatTable><CheatEntries attr='1'/></CheatTable>",
        "<CheatTable><Extra a='1'/></CheatTable>",
        "<CheatTable><CheatEntries><!-- hello --></CheatEntries><LuaScript><![CDATA[x < y]]></LuaScript></CheatTable>",
    ] {
        let mut t = Table::parse(source.into()).unwrap();
        t.append(vec![record(Kind::I32)]).unwrap();
        let exported = t.to_xml().unwrap();
        let copy = Table::parse(exported.clone()).unwrap();
        assert_eq!(copy.entries.len(), 1);
        assert_eq!(copy.lua, t.lua);
        for keep in [
            "attr='1'",
            "<Extra a='1'/>",
            "<!-- hello -->",
            "<![CDATA[x < y]]>",
        ] {
            if source.contains(keep) {
                assert!(exported.contains(keep));
            }
        }
    }
}

#[test]
fn invalid_addresses_and_sizes_are_rejected_atomically() {
    for bad in [
        "",
        "0",
        "-1",
        "0x",
        "10+4",
        "FFFFFFFFFFFFFFFF",
        "12ZZ",
        "12345678901234567",
    ] {
        assert!(Address::parse(bad, Kind::U64, 1).is_err());
    }
    assert!(Address::parse("AB", Kind::Utf16, 2049).is_err());
    assert!(Address::parse("AB", Kind::Utf8, 0).is_err());
    let mut table = Table::empty();
    let mut bad = record(Kind::F32);
    bad.address.bytes = 2;
    assert!(table.append(vec![record(Kind::I8), bad]).is_err());
    assert!(!table.changed());
}

use cheat_star::Arrange;

#[test]
fn nested_moves_preserve_extensions_pending_edits_and_duplicate_ids() {
    let source = "\u{feff}<?xml version=\"1.0\"?>\r\n<CheatTable><CheatEntries attr='1'>\r\n<CheatEntry a='kept'><ID>4</ID><GroupHeader>1</GroupHeader><CheatEntries data='ok'><CheatEntry><ID>4</ID><Address>+8</Address><Offsets><Offset>F</Offset></Offsets><Description>\"A\"</Description><Hotkeys><Hotkey><ID>7</ID></Hotkey></Hotkeys></CheatEntry></CheatEntries><Description>\"After children\"</Description></CheatEntry><!--note--><CheatEntry><ID>4</ID><Description>\"B\"</Description><AssemblerScript><![CDATA[x < y]]></AssemblerScript></CheatEntry><Extension><CheatEntry/></Extension></CheatEntries><LuaScript>abc</LuaScript></CheatTable>\r\n";
    let mut t = Table::parse(source.into()).unwrap();
    t.entries[0].description.value = "Edited & after".into();
    t.entries[1].address.value = "+C".into();
    let before = t.outline();
    assert!(t.arrange(&[1, 0, 0], Arrange::Down).unwrap());
    assert_eq!(
        t.entries.iter().map(|e| e.key()).collect::<Vec<_>>(),
        [2, 0, 1]
    );
    assert_eq!(t.entries[2].parent, Some(1));
    let xml = t.to_xml().unwrap();
    for keep in [
        "a='kept'",
        "attr='1'",
        "data='ok'",
        "<!--note-->",
        "<![CDATA[x < y]]>",
        "<Hotkeys><Hotkey><ID>7</ID></Hotkey></Hotkeys>",
        "<Extension><CheatEntry/></Extension>",
    ] {
        assert_eq!(xml.matches(keep).count(), 1, "{keep}");
    }
    let loaded = Table::parse(xml).unwrap();
    assert_eq!(loaded.entries.len(), 3);
    assert_eq!(loaded.entries[1].description.value, "Edited & after");
    assert_eq!(loaded.entries[2].address.value, "+C");
    assert_eq!(loaded.entries[2].offsets, ["F"]);
    t.restore(before, None).unwrap();
    t.entries[0].description.reset();
    t.entries[1].address.reset();
    assert_eq!(t.to_xml().unwrap(), source);
    assert!(!t.changed());
}

#[test]
fn group_move_discard_and_undo_preserve_tree_and_new_entries() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    let before = t.outline();
    t.arrange(&[2, 1], Arrange::Group).unwrap();
    assert_eq!(t.entries[1].kind, "Group");
    assert_eq!(t.entries[1].end, 4);
    assert_eq!(t.entries[1].parent, Some(0));
    assert_eq!(t.entries[2].parent, Some(1));
    assert_eq!(t.entries[3].depth, 2);
    assert!(t.is_new(1));
    assert!(!t.is_new(2));
    assert!(t.discard_new(1).is_none());
    t.entries[1].description.value = "Gems <&> \"nested\"".into();
    let grouped = t.to_xml().unwrap();
    assert!(t.arrange(&[0], Arrange::MoveTo(Some(1))).is_err());
    assert!(t.arrange(&[1], Arrange::MoveTo(Some(1))).is_err());
    assert!(t.arrange(&[1], Arrange::MoveTo(Some(2))).is_err());
    assert_eq!(t.to_xml().unwrap(), grouped);
    t.append(vec![record(Kind::Fixed32x1000)]).unwrap();
    t.arrange(&[6], Arrange::MoveTo(Some(1))).unwrap();
    assert!(t.is_new(4));
    let snapshot = t.outline();
    let removed = t.discard_new(4);
    assert_eq!(t.to_xml().unwrap(), grouped);
    t.restore(snapshot, removed).unwrap();
    t.arrange(&[1, 2], Arrange::MoveTo(None)).unwrap();
    let loaded = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(loaded.entries.len(), 7);
    assert_eq!(loaded.entries[3].description.value, "Gems <&> \"nested\"");
    assert_eq!(loaded.entries[3].parent, None);
    assert_eq!(loaded.entries[3].end, 7);
    assert_eq!(loaded.entries[6].parent, Some(3));
    assert_eq!(loaded.watch(6).unwrap().kind, Kind::Fixed32x1000);
    t.restore(before, None).unwrap();
    assert_eq!(t.to_xml().unwrap(), TOUR);
    assert!(!t.changed());
}

#[test]
fn stable_noncontiguous_moves_and_empty_groups() {
    let mut t = Table::empty();
    t.append((0..5).map(|_| record(Kind::U8)).collect())
        .unwrap();
    let ids = |t: &Table| t.entries.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
    t.arrange(&[1, 2, 4], Arrange::Up).unwrap();
    assert_eq!(ids(&t), ["1", "2", "0", "4", "3"]);
    t.arrange(&[0, 1, 3], Arrange::Down).unwrap();
    assert_eq!(ids(&t), ["0", "1", "2", "3", "4"]);
    assert!(!t.arrange(&[0, 1], Arrange::Up).unwrap());
    assert!(!t.arrange(&[3, 4], Arrange::Down).unwrap());
    t.arrange(&[], Arrange::Group).unwrap();
    let mut t = Table::parse(t.to_xml().unwrap()).unwrap();
    t.arrange(&[0, 3], Arrange::MoveTo(Some(5))).unwrap();
    let reopened = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(ids(&reopened), ["1", "2", "4", "5", "0", "3"]);
    assert_eq!(reopened.entries[3].end, 6);
    assert_eq!(reopened.entries[5].parent, Some(3));
    assert_eq!(
        reopened.visible("", &[false, false, false, true]),
        [0, 1, 2, 3]
    );
}

#[test]
fn stale_history_and_excessive_nesting_do_not_mutate_the_table() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    let other = Table::parse(TOUR.into()).unwrap();
    assert!(t.restore(other.outline(), None).is_err());
    assert_eq!(t.to_xml().unwrap(), TOUR);
    let mut nested = Table::empty();
    nested.append(vec![record(Kind::U8)]).unwrap();
    for depth in 0..128 {
        assert!(nested.arrange(&[depth], Arrange::Group).unwrap());
    }
    let xml = nested.to_xml().unwrap();
    assert!(nested.arrange(&[128], Arrange::Group).is_err());
    assert_eq!(nested.to_xml().unwrap(), xml);
    assert_eq!(Table::parse(xml).unwrap().entries[128].depth, 128);
}

#[test]
fn edit_type_and_chain_then_revert_to_the_original_bytes() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    let mut v = t.entries[2].settings().unwrap();
    assert_eq!(v.steps, ["8", "20"]);
    v.steps = vec!["-10".into(), "18".into(), "C".into()];
    v.kind = Kind::Utf16;
    v.units = 20;
    v.address = "\"a&b\"+100".into();
    let before = t.configure(2, v.clone()).unwrap().unwrap();
    assert_eq!(before.kind, "Float");
    assert_eq!(t.watch(2).unwrap().bytes, 40);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pointer.ct");
    t.save_copy(&path).unwrap();
    let mut saved = Table::open(&path).unwrap();
    assert_eq!(saved.entries[2].offsets, ["C", "18", "-10"]);
    assert_eq!(saved.entries[2].settings(), Some(v.clone()));
    assert_eq!(saved.watch(2).unwrap(), t.watch(2).unwrap());
    v.kind = Kind::I16;
    v.steps.clear();
    saved.configure(2, v).unwrap();
    let xml = saved.to_xml().unwrap();
    // Lua identifiers such as vtUnicodeString may contain the same words.
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let edited = doc
        .descendants()
        .filter(|n| n.has_tag_name("CheatEntry"))
        .nth(2)
        .unwrap();
    for tag in ["Offsets", "Length", "Unicode", "CodePage", "ZeroTerminate"] {
        assert!(
            !edited.children().any(|n| n.has_tag_name(tag)),
            "Unexpected <{tag}>"
        );
    }
    assert_eq!(Table::parse(xml).unwrap().watch(2).unwrap().kind, Kind::I16);
    t.entries[2].revert();
    assert_eq!(t.to_xml().unwrap(), TOUR);
}

#[test]
fn invalid_pointer_or_length_leaves_all_pending_edits_intact() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    t.entries[2].description.value.push_str(" X");
    let xml = t.to_xml().unwrap();
    let mut value = t.entries[2].settings().unwrap();
    value.kind = Kind::Utf16;
    value.units = 2049;
    assert!(t.configure(2, value.clone()).is_err());
    value.units = 32;
    value.steps.push("xx".into());
    assert!(
        t.configure(2, value.clone())
            .unwrap_err()
            .to_string()
            .contains("step 3")
    );
    value.steps = vec!["0".into(); 33];
    assert!(t.configure(2, value.clone()).is_err());
    value.steps.clear();
    value.address = "[100".into();
    assert!(t.configure(2, value).is_err());
    assert_eq!(t.to_xml().unwrap(), xml);
}

#[test]
fn custom_type_metadata_survives_chain_edits_and_revert() {
    let xml = "<CheatTable><CheatEntries><CheatEntry><Address>1000</Address><VariableType>Custom</VariableType><CustomType>CK3 Whole Number</CustomType><ShowAsHex>1</ShowAsHex><WindowsCustomType>archive</WindowsCustomType><Extra x='y'/></CheatEntry></CheatEntries></CheatTable>";
    let mut t = Table::parse(xml.into()).unwrap();
    let mut v = t.entries[0].settings().unwrap();
    v.steps.push("A".into());
    t.configure(0, v.clone()).unwrap();
    let chained = t.to_xml().unwrap();
    assert_eq!(
        chained,
        xml.replace(
            "</Address>",
            "</Address><Offsets><Offset>A</Offset></Offsets>"
        )
    );
    let mut other = v.clone();
    other.kind = Kind::I8;
    t.configure(0, other).unwrap();
    let converted = t.to_xml().unwrap();
    assert!(!converted.contains("<CustomType>") && !converted.contains("<ShowAsHex>"));
    assert!(converted.contains("<WindowsCustomType>archive</WindowsCustomType><Extra x='y'/>"));
    assert_eq!(
        Table::parse(converted).unwrap().watch(0).unwrap().kind,
        Kind::I8
    );
    t.configure(0, v).unwrap();
    assert_eq!(t.to_xml().unwrap(), chained);
    t.entries[0].revert();
    assert_eq!(t.to_xml().unwrap(), xml);
}

#[test]
fn refuse_overwriting_extensions_inside_changed_fields() {
    for xml in [
        TOUR.replace("<Offset>8", "<Offset mode='x'>8"),
        TOUR.replace("<Offsets>", "<Offsets><!--keep-->"),
        TOUR.replace("<VariableType>Float", "<VariableType info='x'>Float"),
    ] {
        let mut t = Table::parse(xml.clone()).unwrap();
        let mut v = t.entries[2].settings().unwrap();
        v.steps.clear();
        v.kind = Kind::I8;
        assert!(t.configure(2, v).is_err());
        assert_eq!(t.to_xml().unwrap(), xml);
    }
}

#[test]
fn new_records_can_become_symbolic_pointers_before_saving() {
    let mut t = Table::empty();
    t.append(vec![record(Kind::U32)]).unwrap();
    let mut v = t.entries[0].settings().unwrap();
    v.address = "base+8".into();
    v.steps = vec!["10".into(), "-C".into()];
    v.kind = Kind::Utf8;
    v.units = 17;
    t.configure(0, v.clone()).unwrap();
    t.duplicate(&[0]).unwrap();
    t.entries[0].revert();
    let saved = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(
        saved.entries[0].direct_address(),
        Some(record(Kind::U32).address)
    );
    assert_eq!(saved.entries[1].settings(), Some(v));
    assert_eq!(saved.watch(1).unwrap().symbol(), Some("base"));
    assert_eq!(saved.watch(1).unwrap(), t.watch(1).unwrap());
}

#[test]
fn duplicate_group_once_with_selected_descendants_and_other_rows() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    let before = t.outline();
    t.entries[1].description.value = "Pending".into();
    let original = t.to_xml().unwrap();
    assert_eq!(t.duplicate(&[4, 1, 0, 2, 4]).unwrap(), [3, 8]);
    t.entries[4].description.value = "Independent".into();
    t.entries[5].address.value = "1234".into();
    let saved = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(saved.entries[1].description.value, "Pending");
    assert_eq!(saved.entries[4].description.value, "Independent");
    assert_eq!(saved.entries[5].address.value, "1234");
    assert_eq!(saved.entries[5].parent, Some(3));
    assert_eq!(saved.entries[8].parent, Some(6));
    let ids: std::collections::BTreeSet<_> = saved.entries.iter().map(|e| &e.id).collect();
    assert_eq!(ids.len(), 9);
    t.arrange(&[3], Arrange::MoveTo(Some(6))).unwrap();
    let moved = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(moved.entries[8].address.value, "1234");
    t.restore(before, None).unwrap();
    assert_eq!(t.to_xml().unwrap(), original);
}

#[test]
fn duplicate_preserves_opaque_content_and_replaces_only_entry_ids() {
    let extra = "<Hotkeys><Hotkey><ID>9</ID></Hotkey></Hotkeys><Stuff a='x'/><AssemblerScript><![CDATA[<raw>]]></AssemblerScript>";
    let mut t=Table::parse(format!("<CheatTable><CheatEntries><CheatEntry>{extra}</CheatEntry><CheatEntry/></CheatEntries></CheatTable>")).unwrap();
    assert_eq!(t.duplicate(&[0, 1]).unwrap(), [1, 3]);
    assert_eq!(t.duplicate(&[1]).unwrap(), [2]);
    let xml = t.to_xml().unwrap();
    assert_eq!(xml.matches(extra).count(), 3);
    let parsed = Table::parse(xml).unwrap();
    let ids: Vec<_> = parsed.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["", "0", "2", "", "1"]);
    assert!(parsed.entries[1].settings().is_none());
    let mut t = Table::parse(TOUR.replace("<ID>10", "<ID>4294967295")).unwrap();
    assert!(t.duplicate(&[0]).is_err());
    assert!(!t.changed());
}

#[test]
fn conversions_round_trip_across_all_supported_kinds() {
    let mut t = Table::parse(TOUR.into()).unwrap();
    for kind in Kind::ALL {
        let mut v = t.entries[1].settings().unwrap();
        v.kind = kind;
        v.units = 42;
        t.configure(1, v).unwrap();
        let saved = Table::parse(t.to_xml().unwrap()).unwrap();
        assert_eq!(saved.entries[1].settings(), t.entries[1].settings());
        assert_eq!(saved.watch(1).unwrap().kind, kind);
        assert_eq!(saved.watch(1).unwrap(), t.watch(1).unwrap());
        t = saved;
    }
    let mut v = t.entries[1].settings().unwrap();
    v.units = 12;
    t.configure(1, v.clone()).unwrap();
    let saved = Table::parse(t.to_xml().unwrap()).unwrap();
    assert_eq!(saved.watch(1).unwrap().bytes, 24);
    v.address = "FFFFFFFFFFFFFFFF".into();
    assert!(t.configure(1, v).is_err());
    assert_eq!(t.to_xml().unwrap(), saved.to_xml().unwrap());
}

#[test]
fn report_classifies_every_row_and_tracks_transitive_symbols() {
    use cheat_star::compat::{Origin, Status};
    let xml = r#"<CheatTable><CheatEntries>
    <CheatEntry><GroupHeader>1</GroupHeader><Address>pLaYer</Address><CheatEntries>
        <CheatEntry><VariableType>4 Bytes</VariableType><Address>+stride*2</Address>
          <Offsets><Offset>stride+#12</Offset></Offsets></CheatEntry>
    </CheatEntries></CheatEntry>
    <CheatEntry><VariableType>Float</VariableType><Address>[core]+4</Address></CheatEntry>
    <CheatEntry><VariableType>Byte</VariableType><Address>"game.bin"+$10</Address></CheatEntry>
    <CheatEntry><VariableType>Byte</VariableType><Address>#4096</Address></CheatEntry>
    <CheatEntry><VariableType>Byte</VariableType><Address>broken+xyz</Address></CheatEntry>
    <CheatEntry><VariableType>Custom</VariableType><CustomType>Other</CustomType></CheatEntry>
    <CheatEntry><AssemblerScript>ignored</AssemblerScript></CheatEntry>
    </CheatEntries><UserDefinedSymbols>
        <SymbolEntry><Name>Player</Name><Address>[Core]+$10</Address></SymbolEntry>
        <SymbolEntry><Name>Core</Name><Address>base+100</Address></SymbolEntry>
        <SymbolEntry><Name>Stride</Name><Address>#12*2</Address></SymbolEntry>
    </UserDefinedSymbols><LuaScript>ignored</LuaScript></CheatTable>"#;
    let table = Table::parse(xml.into()).unwrap();
    let report = table.compatibility();
    assert!(report.has_lua);
    assert_eq!(report.rows.len(), 8);
    assert_eq!(report.count(Status::Group), 1);
    assert_eq!(report.count(Status::Script), 1);
    assert_eq!(report.count(Status::Unsupported), 2);
    assert_eq!(report.count(Status::Standalone), 1);
    assert_eq!(report.count(Status::External), 3);
    assert!(report.rows[5].detail.contains("xyz"));
    assert!(report.rows[6].detail.contains("Other"));
    for (name, origin, expected) in [
        ("base", Origin::External, vec![1, 2]),
        ("core", Origin::Table, vec![1, 2]),
        ("player", Origin::Table, vec![1]),
        ("stride", Origin::Table, vec![1]),
        ("game.bin", Origin::Module, vec![3]),
    ] {
        let sym = report.symbols.iter().find(|s| s.name == name).unwrap();
        assert_eq!(sym.origin, origin);
        assert!(sym.issue.is_none(), "{:?}", sym.issue);
        assert_eq!(sym.entries, expected);
    }
    assert_eq!(table.watch(1).unwrap().symbol(), Some("base"));
    assert_eq!(table.to_xml().unwrap(), xml);
    assert!(!table.changed());
}

#[test]
fn duplicate_cyclic_and_incomplete_definitions_are_diagnosed_without_fallback() {
    use cheat_star::compat::Status;
    let xml = r#"<CheatTable><CheatEntries>
        <CheatEntry><VariableType>4 Bytes</VariableType><Address>PLAYER</Address></CheatEntry>
        <CheatEntry><VariableType>4 Bytes</VariableType><Address>loopA</Address></CheatEntry>
        <CheatEntry><VariableType>4 Bytes</VariableType><Address>base+cycle</Address></CheatEntry>
        <CheatEntry><VariableType>4 Bytes</VariableType><Address>missing</Address></CheatEntry>
        </CheatEntries><UserdefinedSymbols>
        <SymbolEntry><Name>Player</Name><Address>1000</Address></SymbolEntry>
        <SymbolEntry><Name>loopA</Name><Address>loopB+40</Address></SymbolEntry>
        <SymbolEntry><Name>loopB</Name><Address>[LoopA]</Address></SymbolEntry>
        <SymbolEntry><Name>cycle</Name><Address>10+cycle</Address></SymbolEntry>
        <SymbolEntry><Name>missing</Name></SymbolEntry>
        </UserdefinedSymbols><UserDefinedSymbols>
        <SymbolEntry><Name>player</Name><Address>2000</Address></SymbolEntry>
        </UserDefinedSymbols></CheatTable>"#;
    let table = Table::parse(xml.into()).unwrap();
    let report = table.compatibility();
    assert_eq!(report.count(Status::Unsupported), 4);
    for (row, msg) in report
        .rows
        .iter()
        .zip(["Duplicate", "Cyclic", "Cyclic", "incomplete"])
    {
        assert!(row.detail.contains(msg), "{}", row.detail);
    }
    assert!(report.symbols.iter().all(|s| s.issue.is_some()));
    assert_eq!(table.to_xml().unwrap(), xml);
}

#[test]
fn numeric_offsets_use_checked_precedence_and_preserve_the_expression() {
    let mut table = Table::parse(TOUR.into()).unwrap();
    let mut v = table.entries[1].settings().unwrap();
    v.address = "([#4096+(#12*2+$08)])-(4+2*3)".into();
    v.steps = vec!["(10+#16)*2".into(), "-(#10+6)".into()];
    table.configure(1, v.clone()).unwrap();
    let plan = table.watch(1).unwrap();
    let saved = Table::parse(table.to_xml().unwrap()).unwrap();
    assert_eq!(saved.entries[1].settings().unwrap(), v);
    assert_eq!(saved.watch(1).unwrap(), plan);
    table.entries[1].address.value = "[1000+20]-A".into();
    table.entries[1].offsets = vec!["-10".into(), "40".into()];
    assert_eq!(table.watch(1).unwrap(), plan);
    for expr in [
        "1000+(10",
        "1000+10)",
        "1000+1**4",
        "1000+($1/2)",
        "1000+#FF",
        "1000+(7FFFFFFFFFFFFFFF+1)",
        "1000+4000000000000000*2",
        "[1000]++#12",
        "1000+[base]",
        "1000+2*()",
        "1000+(-)",
        "#0",
        "1000+0xZZ",
        "1000+((2))junk",
    ] {
        table.entries[1].address.value = expr.into();
        assert!(table.watch(1).is_err(), "{expr}");
    }
    table.entries[1].address.value = format!("1000+{}1{}", "(".repeat(40), ")".repeat(40));
    assert!(table.watch(1).is_err());
}

#[test]
fn aa_index_keeps_language_boundaries_and_original_xml() {
    let xml = r#"<CheatTable><CheatEntries><CheatEntry><ID>1</ID>
<AssemblerScript><![CDATA[[EnAbLe] // comment
{ registersymbol(skip)
registersymbol(hidden)
}
registerSymbol ( Player, stats PLAYER ) // first
/* ignore
registersymbol(skip2)
*/
globalalloc(Shared.Count, 8)
{$LUA} -- embedded language
registersymbol(ignored)
local text=[=[
{$asm}
registersymbol(fake)
]=]
--[[
{$asm}
registersymbol(fake2)
]]
{$ASM} // resume
registersymbol(last)
[DISABLE]
unRegisterSymbol(PLAYER Stats)
registersymbol(notEnabled)
]]></AssemblerScript></CheatEntry></CheatEntries>
<LuaScript>registersymbol("ignored",1)</LuaScript></CheatTable>"#;
    let table = Table::parse(xml.into()).unwrap();
    let report = table.compatibility();
    let script = &report.scripts[&0];
    assert!(script.enable && script.disable && script.lua && !script.partial);
    assert_eq!(script.exports.len(), 4);
    assert_eq!(script.exports["player"].line, 5);
    assert_eq!(script.exports["stats"].unregister_line, Some(23));
    assert_eq!(script.exports["shared.count"].line, 9);
    assert_eq!(script.exports["last"].line, 21);
    assert_eq!(report.symbols.len(), 4);
    assert_eq!(report.script_dependents(), 0);
    assert_eq!(table.to_xml().unwrap(), xml);
}

#[test]
fn aa_dependencies_follow_aliases_and_parent_bases_but_keep_module_and_table_precedence() {
    use cheat_star::compat::{Origin, Status};
    let xml = r#"<CheatTable><CheatEntries>
<CheatEntry><ID>1</ID><AssemblerScript>[ENABLE]
registersymbol(player shared)
registersymbol(player)</AssemblerScript></CheatEntry>
<CheatEntry><ID>2</ID><AssemblerScript>registersymbol(PLAYER)</AssemblerScript></CheatEntry>
<CheatEntry><ID>3</ID><GroupHeader>1</GroupHeader><Address>alias</Address><CheatEntries>
<CheatEntry><ID>4</ID><VariableType>4 Bytes</VariableType><Address>+8</Address></CheatEntry>
</CheatEntries></CheatEntry>
<CheatEntry><ID>5</ID><VariableType>Float</VariableType><Address>[player]+8</Address></CheatEntry>
<CheatEntry><ID>6</ID><VariableType>Byte</VariableType><Address>"player"+8</Address></CheatEntry>
<CheatEntry><ID>7</ID><VariableType>Byte</VariableType><Address>shared</Address></CheatEntry>
</CheatEntries><UserdefinedSymbols>
<SymbolEntry><Name>alias</Name><Address>pLaYer+10</Address></SymbolEntry>
<SymbolEntry><Name>Shared</Name><Address>1000</Address></SymbolEntry>
</UserdefinedSymbols></CheatTable>"#;
    let mut table = Table::parse(xml.into()).unwrap();
    let report = table.compatibility();
    assert_eq!(report.script_dependents(), 2);
    assert_eq!(report.rows[3].status, Status::External);
    assert_eq!(report.rows[6].status, Status::Standalone);
    let symbol = |name, origin| {
        report
            .symbols
            .iter()
            .find(|s| s.name == name && s.origin == origin)
            .unwrap()
    };
    assert_eq!(symbol("player", Origin::External).providers, [0, 1]);
    assert_eq!(symbol("player", Origin::External).entries, [3, 4]);
    assert_eq!(symbol("shared", Origin::Table).providers, [0]);
    assert!(symbol("player", Origin::Module).providers.is_empty());
    assert_eq!(table.watch(3).unwrap().symbol(), Some("player"));
    assert_eq!(table.to_xml().unwrap(), xml);
    table.entries[4].address.value = "1000".into();
    assert_eq!(table.compatibility().script_dependents(), 1);
}

#[test]
fn malformed_or_dynamic_aa_declarations_remain_inert() {
    let xml = r#"<CheatTable><CheatEntries><CheatEntry>
<AssemblerScript>// registersymbol(ignored)
'registersymbol(single)'
"registersymbol(double)"
registersymbol(dynamic+foo)
registersymbol(bad,,list)
registersymbol(missing
registersymbol(valid)
registersymbol(1234)
{ comment never closes
registersymbol(hidden)</AssemblerScript>
</CheatEntry></CheatEntries></CheatTable>"#;
    let table = Table::parse(xml.into()).unwrap();
    let report = table.compatibility();
    assert!(report.scripts[&0].partial);
    assert_eq!(report.symbols.len(), 1);
    assert_eq!(report.symbols[0].name, "valid");
    assert_eq!(table.to_xml().unwrap(), xml);
}

#[test]
fn static_lua_index_distinguishes_literals_from_data_and_dynamic_arguments() {
    use cheat_star::compat::{LuaAction, Target};
    let xml = r#"<CheatTable><LuaScript><![CDATA[-- getAddress("comment")
--[==[ registerSymbol("hidden", 2) ]==]
local text = [=[getAddress("hidden")]=]
local text2 = "a \"quoted\" getAddress('hidden')"
local text3 = 'string\
getAddress("hidden")'
getAddressSafe( -- comment
    "[Player]+10")
getAddress('"Player"+A')
registerSymbol('hero', 0)
getAddress("hero" .. suffix)
getAddress(expr)
getAddress("β")
getAddress( [=[literal]=] )
list.getMemoryRecordByID(21)
list:getMemoryRecordByID(21+2)
other.getAddress('ignore')
unregisterSymbol('hero')
]]></LuaScript></CheatTable>"#;
    let t = Table::parse(xml.to_owned()).unwrap();
    let report = t.compatibility();
    assert_eq!(report.lua.calls.len(), 5);
    assert_eq!(report.lua.skipped, 5);
    assert!(!report.lua.partial);
    let list = &report.lua.calls;
    assert_eq!(list[0].line, 7);
    assert_eq!(list[0].entry, None);
    assert_eq!(list[0].action, LuaAction::AddressSafe);
    assert_eq!(list[0].target, Target::Symbol("player".into()));
    assert_eq!(list[1].target, Target::Module("player".into()));
    assert_eq!(list[3].target, Target::Record(21));
    assert_eq!(list[4].action, LuaAction::Unregister);
    assert!(report.graph[&Target::Record(21)].uses.is_empty());
    assert_eq!(t.to_xml().unwrap(), xml);
}

#[test]
fn graph_connects_aa_lua_and_ct_without_resolving_ambiguous_names_or_ids() {
    use cheat_star::compat::{Link, Target};
    let xml = r#"<CheatTable><CheatEntries>
<CheatEntry><ID>10</ID><AssemblerScript>[ENABLE]
registersymbol(player)
{$lua}
--[=[
{$asm}
registersymbol(hidden)
]=]
getAddress('Player')
getAddressSafe('named')
[DISABLE]
registerSymbol('onlyInDisable',1)
{$asm}
unregistersymbol(player)
</AssemblerScript></CheatEntry>
<CheatEntry><ID>20</ID><VariableType>4 Bytes</VariableType><Address>[PLAYER]+8</Address></CheatEntry>
<CheatEntry><ID>20</ID><VariableType>Byte</VariableType><Address>"player"</Address></CheatEntry>
</CheatEntries><UserDefinedSymbols><SymbolEntry><Name>named</Name><Address>1000</Address></SymbolEntry></UserDefinedSymbols>
<LuaScript>registerSymbol('player',0)
registerSymbol('named',0)
getAddressList().getMemoryRecordByID(20)</LuaScript></CheatTable>"#;
    let t = Table::parse(xml.to_owned()).unwrap();
    let r = t.compatibility();
    assert_eq!(r.lua.calls.len(), 6);
    assert_eq!(r.lua.calls[3].entry, Some(0));
    assert_eq!(r.lua.calls[3].line, 8);
    assert!(r.lua.calls[5].disabling);
    let key = Target::Symbol("player".into());
    let l = &r.graph[&key];
    assert!(l.ambiguous(&key));
    assert_eq!(l.sources, [Link::Entry(0), Link::Lua(0)]);
    assert_eq!(l.uses, [Link::Entry(1), Link::Lua(3)]);
    let id = Target::Record(20);
    assert_eq!(r.graph[&id].sources, [Link::Lua(2)]);
    assert_eq!(r.graph[&id].uses, [Link::Entry(1), Link::Entry(2)]);
    assert!(r.graph[&id].ambiguous(&id));
    assert!(r.graph[&Target::Module("player".into())].sources.is_empty());
    assert!(matches!(
        r.graph[&Target::Symbol("named".into())].sources.as_slice(),
        [Link::Definition(_)]
    ));
    assert!(
        r.graph[&Target::Symbol("onlyindisable".into())]
            .sources
            .is_empty()
    );
    assert!(!r.graph.contains_key(&Target::Symbol("hidden".into())));
    assert_eq!(t.watch(1).unwrap().symbol(), Some("player"));
    assert_eq!(t.to_xml().unwrap(), xml);
}

#[test]
fn unfinished_lua_is_local_to_its_script() {
    let xml = r#"<CheatTable><CheatEntries><CheatEntry><AssemblerScript>{$lua}
--[=[ incomplete
getAddress('fake')
</AssemblerScript></CheatEntry><CheatEntry><AssemblerScript>{$lua}
getAddress('seen')
{$asm}</AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#;
    let report = Table::parse(xml.into()).unwrap().compatibility();
    assert!(report.lua.partial);
    assert_eq!(report.lua.calls.len(), 1);
    assert_eq!(report.lua.calls[0].entry, Some(1));
}

#[test]
fn delete_saved_entries_preserves_xml_and_supports_full_undo() {
    let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<CheatTable CheatEngineTableVersion="45">
  <!-- keep comment -->
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Group A"</Description>
      <GroupHeader>1</GroupHeader>
      <CheatEntries>
        <CheatEntry><ID>2</ID><Description>"Child"</Description><VariableType>4 Bytes</VariableType><Address>1000</Address></CheatEntry>
      </CheatEntries>
    </CheatEntry>
    <CheatEntry><ID>3</ID><Description>"Keeper"</Description><VariableType>4 Bytes</VariableType><Address>2000</Address></CheatEntry>
  </CheatEntries>
</CheatTable>"#;
    let mut table = Table::parse(xml.into()).unwrap();
    let before = table.outline();
    let removed = table.delete(&[0]).unwrap();
    assert_eq!(removed.len(), 2);
    assert_eq!(table.entries.len(), 1);
    assert_eq!(table.entries[0].description.value, "Keeper");
    assert!(table.changed());
    let out = table.to_xml().unwrap();
    assert!(out.contains("<!-- keep comment -->"));
    assert!(!out.contains("Group A"));
    assert!(!out.contains("Child"));
    assert!(out.contains("Keeper"));
    let reparsed = Table::parse(out).unwrap();
    assert_eq!(reparsed.entries.len(), 1);
    assert_eq!(reparsed.entries[0].description.value, "Keeper");
    table.restore_entries(before, removed).unwrap();
    assert!(!table.changed());
    assert_eq!(table.to_xml().unwrap(), xml);
}

#[test]
fn edit_and_add_scripts_and_table_lua_roundtrip_xml_and_validate() {
    let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"God Mode"</Description>
      <VariableType>Auto Assembler Script</VariableType>
      <AssemblerScript>[ENABLE]
nop
[DISABLE]
nop</AssemblerScript>
    </CheatEntry>
  </CheatEntries>
  <LuaScript>local x = 1</LuaScript>
</CheatTable>"#;
    let mut table = Table::parse(xml.into()).unwrap();
    assert!(table.can_edit_lua());
    let new_script = "[ENABLE]\n{$lua}\nlocal a = 1 + 2\n{$asm}\n[DISABLE]\n";
    assert!(cheat_star::lua::validate_entry_script(new_script).is_ok());
    assert!(cheat_star::lua::validate_entry_script("{$lua}\nlocal = broken\n").is_err());
    assert!(cheat_star::lua::validate_lua_chunk("return 1 + 2").is_ok());
    assert!(cheat_star::lua::validate_lua_chunk("if then").is_err());

    let prev = table.set_script(0, new_script.into()).unwrap();
    assert!(prev.is_some());
    assert!(table.changed());
    let added = table
        .add_script("Helper".into(), "[ENABLE]\n[DISABLE]\n".into())
        .unwrap();
    assert_eq!(added, 1);
    assert!(table.set_lua(Some("local x = 42".into())).unwrap());

    let saved = Table::parse(table.to_xml().unwrap()).unwrap();
    assert_eq!(saved.entries.len(), 2);
    assert_eq!(saved.entries[0].script.as_deref(), Some(new_script));
    assert_eq!(saved.entries[1].description.value, "Helper");
    assert_eq!(saved.lua.as_deref(), Some("local x = 42"));
}

#[test]
fn aob_binary_and_pointer_entries_watch_encode_and_configure_losslessly() {
    use cheat_star::{Address, Packed, TableRecord, scan::Kind, scan::MemoryImage};
    let xml = r#"<CheatTable CheatEngineTableVersion="45">
  <CheatEntries>
    <CheatEntry>
      <ID>1</ID>
      <Description>"Bytes"</Description>
      <VariableType>Array of byte</VariableType>
      <ByteLength>4</ByteLength>
      <ShowAsHex>1</ShowAsHex>
      <Address>1000</Address>
    </CheatEntry>
    <CheatEntry>
      <ID>2</ID>
      <Description>"Flags"</Description>
      <VariableType>Binary</VariableType>
      <BitStart>2</BitStart>
      <BitLength>3</BitLength>
      <ShowAsBinary>1</ShowAsBinary>
      <Address>1000</Address>
    </CheatEntry>
  </CheatEntries>
</CheatTable>"#;
    let mut table = Table::parse(xml.into()).unwrap();
    let image = MemoryImage::parse(
        br#"{"pointer_size":8,"segments":[{"address":"1000","bytes":"DE AD BE EF"}]}"#,
    )
    .unwrap();
    let w_aob = table.watch(0).unwrap();
    let w_bin = table.watch(1).unwrap();
    assert_eq!(w_aob.packed, Some(Packed::Bytes { size: 4, hex: true }));
    assert_eq!(
        w_bin.packed,
        Some(Packed::Bits {
            start: 2,
            size: 3,
            binary: true,
        })
    );
    let readings = image.observe(&[&w_aob, &w_bin], &Default::default());
    assert_eq!(readings[0].as_ref().unwrap().value, "DE AD BE EF");
    // 0xDE = 0b1101_1110 -> bits 2..5 = 0b111 = "111"
    assert_eq!(readings[1].as_ref().unwrap().value, "111");

    // Encode with wildcard for AOB and read-modify-write for Binary.
    let aob_encoded = w_aob
        .packed
        .unwrap()
        .encode_with_current(&[0xDE, 0xAD, 0xBE, 0xEF], "11 ?? 33 44")
        .unwrap();
    assert_eq!(aob_encoded, vec![0x11, 0xAD, 0x33, 0x44]);
    let bin_encoded = w_bin
        .packed
        .unwrap()
        .encode_with_current(&[0xDE], "010")
        .unwrap();
    // 0b1101_1110 with bits 2..5 set to 0b010 -> 0b1100_1010 = 0xCA
    assert_eq!(bin_encoded, vec![0xCA]);

    // Configure existing AOB entry to Binary and append a new AOB pointer row.
    let mut settings = table.entries[0].settings().unwrap();
    settings.packed = Some(Packed::Bits {
        start: 1,
        size: 4,
        binary: false,
    });
    table.configure(0, settings).unwrap();
    table
        .append(vec![TableRecord {
            description: "Ptr AOB".into(),
            address: Address {
                location: 1,
                kind: Kind::U8,
                bytes: 2,
            },
            base: Some("1000".into()),
            offsets: vec!["10".into()],
            packed: Some(Packed::Bytes { size: 2, hex: true }),
        }])
        .unwrap();
    let reparsed = Table::parse(table.to_xml().unwrap()).unwrap();
    assert_eq!(reparsed.entries.len(), 3);
    assert_eq!(
        reparsed.watch(0).unwrap().packed,
        Some(Packed::Bits {
            start: 1,
            size: 4,
            binary: false,
        })
    );
    assert_eq!(
        reparsed.watch(2).unwrap().packed,
        Some(Packed::Bytes { size: 2, hex: true })
    );
    assert_eq!(reparsed.entries[2].offsets, vec!["10"]);
}

#[test]
fn dropdown_list_direct_and_linked_formatting_and_cycle_guard() {
    let xml = r#"<CheatTable><CheatEntries>
      <CheatEntry>
        <ID>1</ID><Description>"Weapon"</Description><VariableType>4 Bytes</VariableType><Address>1000</Address>
        <DropDownList ReadOnly="1" DescriptionOnly="1" DisplayValueAsItem="1">0:None
1:Sword
*:Unknown
</DropDownList>
      </CheatEntry>
      <CheatEntry>
        <ID>2</ID><Description>"Offhand"</Description><VariableType>4 Bytes</VariableType><Address>1004</Address>
        <DropDownListLink>Weapon</DropDownListLink>
      </CheatEntry>
      <CheatEntry>
        <ID>3</ID><Description>"CycleA"</Description><VariableType>4 Bytes</VariableType><Address>1008</Address>
        <DropDownListLink>CycleB</DropDownListLink>
      </CheatEntry>
      <CheatEntry>
        <ID>4</ID><Description>"CycleB"</Description><VariableType>4 Bytes</VariableType><Address>100C</Address>
        <DropDownListLink>CycleA</DropDownListLink>
      </CheatEntry>
    </CheatEntries></CheatTable>"#;
    let table = Table::parse(xml.into()).unwrap();
    let dd0 = table.dropdown(0).unwrap();
    assert!(dd0.read_only && dd0.description_only && dd0.display_as_item);
    assert_eq!(dd0.format_value("1").as_deref(), Some("Sword"));
    assert_eq!(dd0.format_value("99").as_deref(), Some("Unknown"));
    let dd1 = table.dropdown(1).unwrap();
    assert_eq!(dd1, dd0);
    assert!(table.dropdown(2).is_none());
}

#[test]
fn entry_hotkeys_roundtrip_xml_and_revert() {
    use cheat_star::Hotkey;
    let mut table = Table::parse(TOUR.into()).unwrap();
    let hk = Hotkey {
        id: Some(0),
        keys: vec![17, 112],
        action: Some(5),
        value: "999".into(),
        description: "Max Energy".into(),
    };
    table.set_hotkeys(1, vec![hk.clone()]).unwrap();
    assert!(table.changed());
    let saved = Table::parse(table.to_xml().unwrap()).unwrap();
    assert_eq!(saved.entries[1].hotkeys(), &[hk]);
    table.entries[1].revert();
    assert!(!table.changed());
    assert!(table.entries[1].hotkeys().is_empty());
}
