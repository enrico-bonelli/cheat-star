use super::*;

fn compare(a: &str, b: &str) -> Comparison {
    let parse = |rows: &str| {
        Snapshot::parse(format!(
            "<CheatTable><CheatEntries>{rows}</CheatEntries></CheatTable>"
        ))
        .unwrap()
    };
    Comparison::between(parse(a), parse(b))
}

fn entry(id: &str, name: &str, address: &str) -> String {
    format!(
        "<CheatEntry><ID>{id}</ID><Description>{name}</Description><VariableType>4 Bytes</VariableType><Address>{address}</Address></CheatEntry>"
    )
}

fn group(id: &str, name: &str, children: &str) -> String {
    format!(
        "<CheatEntry><ID>{id}</ID><Description>{name}</Description><GroupHeader>1</GroupHeader><CheatEntries>{children}</CheatEntries></CheatEntry>"
    )
}

#[test]
fn unique_ids_survive_reordering_and_renames() {
    let a = entry("1", "Gold", "10");
    let b = entry("2", "Silver", "20");
    let c = entry("3", "Gems", "30");
    let reverse = compare(&format!("{a}{b}"), &format!("{b}{a}"));
    assert_eq!(reverse.unchanged, 2);
    assert!(reverse.changes.is_empty());
    let renamed = entry("1", "Treasure", "22").replace("4 Bytes", "Float");
    let diff = compare(&format!("{a}{b}"), &format!("{c}{renamed}"));
    let kinds: Vec<_> = diff.changes.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [Kind::Modified, Kind::Removed, Kind::Added]);
    let change = &diff.changes[0];
    assert_eq!(change.title, "#1  Treasure");
    assert!(!change.matched_by_name);
    let fields: Vec<_> = change.fields.iter().map(|f| f.field).collect();
    assert_eq!(fields, ["Address", "Description", "Type"]);
    assert_eq!(change.fields[0].before.as_deref(), Some("10"));
    assert_eq!(change.fields[0].after.as_deref(), Some("22"));
}

#[test]
fn moving_an_entry_changes_only_its_parent_field() {
    let player = entry("33", "Gold", "ABC");
    let old = group("1", "A", &player) + &group("2", "B", "");
    let new = group("1", "A", "") + &group("2", "B", &player);
    let diff = compare(&old, &new);
    assert_eq!(diff.unchanged, 2);
    assert_eq!(diff.changes.len(), 1);
    let change = &diff.changes[0];
    assert_eq!(change.fields.len(), 1);
    assert_eq!(change.fields[0].field, "Parent group");
    assert_eq!(change.fields[0].before.as_deref(), Some("#1  A"));
    assert_eq!(change.fields[0].after.as_deref(), Some("#2  B"));
}

#[test]
fn sibling_names_resolve_missing_or_duplicate_ids_but_not_ambiguous_names() {
    let l = entry("7", "Gold", "123");
    let r = entry("7", "Gold", "456");
    let old = group("", "One", &l) + &group("", "Two", &r);
    let new = group("", "Two", &r) + &group("", "One", &entry("99", "Gold", "123"));
    let diff = compare(&old, &new);
    assert_eq!(diff.unchanged, 3);
    assert_eq!(diff.changes.len(), 1);
    assert!(diff.changes[0].matched_by_name);
    assert_eq!(diff.changes[0].fields[0].field, "ID");
    let diff = compare(&format!("{l}{r}"), &format!("{r}{l}"));
    assert_eq!(diff.changes.len(), 4);
    assert!(diff.changes.iter().all(|c| c.kind == Kind::Review));
    let same = compare(&format!("{l}{r}"), &format!("{l}{r}"));
    assert_eq!(same.unchanged, 2);
}

#[test]
fn scripts_offsets_options_and_root_metadata_are_reported_separately() {
    let prefix = "à".repeat(1500);
    let xml = format!(
        "<CheatTable CheatEngineTableVersion='44'><CheatEntries><CheatEntry><ID>1</ID><Offsets><Offset>18</Offset><Offset>20</Offset></Offsets><Options x='yes'/><AssemblerScript>{prefix}old</AssemblerScript></CheatEntry></CheatEntries><LuaScript>print('test')</LuaScript></CheatTable>"
    );
    let other = xml
        .replace("44", "45")
        .replace("18", "30")
        .replace("yes", "no")
        .replace("old", "new")
        .replace("test", "ok");
    let diff = Comparison::between(
        Snapshot::parse(xml).unwrap(),
        Snapshot::parse(other).unwrap(),
    );
    assert_eq!(diff.changes.len(), 2);
    let entry = &diff.changes[0];
    let fields: Vec<_> = entry.fields.iter().map(|f| f.field).collect();
    assert_eq!(fields, ["Assembler script", "Offsets", "Other XML"]);
    let script = entry.fields[0].after.as_deref().unwrap();
    assert!(script.len() < 800 && script.ends_with("new"));
    let table = &diff.changes[1];
    assert_eq!(table.kind, Kind::Table);
    assert_eq!(table.fields.len(), 2);
}

#[test]
fn runtime_state_and_entry_indentation_do_not_mark_an_edit() {
    let a = "<CheatEntry><ID>1</ID><LastState Value='1'/></CheatEntry>";
    let b = "<CheatEntry>\n   <ID>1</ID>\n<LastState Value='2'/>\n</CheatEntry>";
    let diff = compare(a, b);
    assert_eq!(diff.unchanged, 1);
    assert!(diff.changes.is_empty());
}

#[test]
fn adding_a_second_entry_with_the_same_name_is_not_ambiguous_after_id_matching() {
    let a = entry("1", "Gold", "123");
    let b = entry("2", "Gold", "456");
    let diff = compare(&a, &format!("{a}{b}"));
    assert_eq!(diff.unchanged, 1);
    assert_eq!(diff.changes[0].kind, Kind::Added);
}
