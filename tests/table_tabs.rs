//! Synthetic CE metadata and separate Lua initializer chunks.
use cheat_star::{Table, compare::Comparison, compat::Phase};

fn tabs(first: &str, second: &str) -> String {
    format!(
        r#"<CheatTable><CheatEntries><CheatEntry><ID>41</ID><Description>"old"</Description>
<Options moHideChildren="1" moActivateChildrenAsWell="1" moDeactivateChildrenAsWell="0" future="x"/>
</CheatEntry></CheatEntries><LuaScript>
<LuaScriptEntry Name="Init &amp; Setup"><![CDATA[{first}]]></LuaScriptEntry>
<LuaScriptEntry Name="Second"><![CDATA[{second}]]></LuaScriptEntry>
</LuaScript></CheatTable>"#
    )
}

#[test]
fn separate_tabs_share_globals_but_not_locals_and_keep_xml() {
    let source = tabs(
        "local hidden=1\nshared=42\nreturn",
        "assert(hidden==nil)\nprint(shared)",
    );
    let mut t = Table::parse(source.clone()).unwrap();
    assert_eq!(t.to_xml().unwrap(), source);
    assert_eq!(t.lua_tabs().len(), 2);
    assert_eq!(t.lua_tabs()[0].name.as_deref(), Some("Init & Setup"));
    assert_eq!(t.lua_tabs()[1].first_line, 4);
    let r = t.run_lua(None).unwrap();
    assert_eq!(r.output, ["42"]);
    assert_eq!(r.chunks, 2);
    t.entries[0].description.value = "new".into();
    let xml = t.to_xml().unwrap();
    assert!(xml.contains(r#"<Options moHideChildren="1" moActivateChildrenAsWell="1" moDeactivateChildrenAsWell="0" future="x"/>"#));
    assert_eq!(
        source.split_once("<LuaScript>").unwrap().1,
        xml.split_once("<LuaScript>").unwrap().1
    );
    let copy = Table::parse(xml).unwrap();
    assert_eq!(copy.lua_tabs(), t.lua_tabs());
    assert_eq!(copy.run_lua(None).unwrap().output, ["42"]);
}

#[test]
fn later_tab_compile_error_blocks_every_initializer() {
    let t = Table::parse(tabs("error('must not execute')", "print(1)\nlocal =")).unwrap();
    let syntax = t.check_lua().unwrap();
    assert_eq!(syntax.table_chunks, 2);
    assert_eq!(syntax.errors.len(), 1);
    assert_eq!(
        (syntax.errors[0].first_line, syntax.errors[0].line),
        (2, Some(3))
    );
    let finding = t.check_mixed().unwrap().initializer_error.unwrap();
    assert_eq!((finding.phase, finding.line), (Phase::Table, 3));
    assert!(
        t.check_hotkeys()
            .unwrap()
            .initializer_error
            .unwrap()
            .contains("line 2")
    );
    let error = format!("{:#}", t.run_lua(None).unwrap_err());
    assert!(
        error.contains("line 2") && !error.contains("must not execute"),
        "{error}"
    );
}

#[test]
fn audit_and_graph_use_preview_lines_without_joining_tab_syntax() {
    let t = Table::parse(tabs(
        "function helper() end\nreturn",
        "helper()\ngetMemoryRecordByID(41)",
    ))
    .unwrap();
    let a = t.audit_lua().unwrap();
    assert_eq!(a.syntax.table_chunks, 2);
    assert_eq!(a.calls, 2);
    assert_eq!(a.unresolved_calls, 0);
    assert_eq!(a.record_references[&41].examples[0].line, 4);
    let r = t.compatibility();
    assert!(r.has_lua);
    assert_eq!(r.lua.calls[0].line, 4);
    let broken = Table::parse(tabs("getAddress(", "'x')")).unwrap();
    assert!(broken.compatibility().lua.calls.is_empty());
    assert_eq!(broken.check_lua().unwrap().errors.len(), 2);
}

#[test]
fn empty_tabs_and_legacy_binding_flags_are_preserved() {
    let t = Table::parse(tabs("", "print(1)")).unwrap();
    assert_eq!(t.lua_tabs().len(), 2);
    assert_eq!(t.check_lua().unwrap().table_chunks, 1);
    assert_eq!(t.run_lua(None).unwrap().output, ["1"]);
    let options = t.entries[0].options();
    assert!(options.hide_children && options.activate_children && !options.deactivate_children);
    let source = r#"<CheatTable><CheatEntries><CheatEntry><Options moBindActivation="1" moRecursiveSetValue="1" moAllowManualCollapseAndExpand="1" moManualExpandCollapse="1" moAlwaysHideChildren="1"/></CheatEntry><CheatEntry/></CheatEntries></CheatTable>"#;
    let legacy = Table::parse(source.into()).unwrap();
    let options = legacy.entries[0].options();
    assert!(
        options.activate_children && options.deactivate_children && options.recursive_set_value
    );
    assert!(
        options.allow_manual_collapse_and_expand
            && options.manual_expand_collapse
            && options.always_hide_children
    );
    assert_eq!(legacy.entries[1].options(), Default::default());
    assert_eq!(legacy.to_xml().unwrap(), source);
}

#[test]
fn compare_detects_tab_rename_and_runtime_identifies_failing_tab() {
    let source = tabs("print(1)", "error('tab two')");
    let dir = tempfile::tempdir().unwrap();
    let one = dir.path().join("a.ct");
    let two = dir.path().join("b.ct");
    std::fs::write(&one, &source).unwrap();
    std::fs::write(&two, source.replace("Second", "New")).unwrap();
    assert_eq!(Comparison::open(&one, &two).unwrap().changes.len(), 1);
    let err = Table::parse(source).unwrap().run_lua(None).unwrap_err();
    assert!(format!("{err:#}").contains("Table block at line 2"));
}
