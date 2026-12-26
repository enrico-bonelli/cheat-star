use super::*;
pub(super) fn records(lua: &Lua, table: &Table) -> mlua::Result<mlua::Table> {
    let rows = lua.create_table_with_capacity(table.entries.len(), 0)?;
    for (i, e) in table.entries.iter().enumerate() {
        let row = lua.create_table()?;
        row.set("ID", e.id.trim().parse::<u32>().ok())?;
        row.set("Color", e.color)?;
        row.set("NoCheckbox", e.no_checkbox)?;
        row.set(
            "Collapsed",
            e.options().hide_children || e.options().always_hide_children,
        )?;
        let options = e.options();
        row.set("RecursiveSetValue", options.recursive_set_value)?;
        row.set("AlwaysHideChildren", options.always_hide_children)?;
        row.set(
            "ManualFold",
            options.allow_manual_collapse_and_expand || options.manual_expand_collapse,
        )?;
        row.set("Description", e.description.value.as_str())?;
        row.set("Address", e.address.value.as_str())?;
        row.set("AddressString", e.address.value.as_str())?;
        row.set("VarType", e.kind.as_str())?;
        if e.kind == "String" {
            // Editable strings may have been resized or converted since loading.
            let options = e
                .layout
                .map(|l| StringOptions {
                    units: l.units,
                    unicode: l.kind == Kind::Utf16,
                    codepage: false,
                })
                .or(e.source_string);
            if let Some(o) = options {
                let props = lua.create_table()?;
                props.set("Size", o.units)?;
                props.set("Unicode", o.unicode)?;
                props.set("Codepage", o.codepage)?;
                row.set("String", props)?;
            }
        }
        if let Some(d) = &e.dropdown {
            let props = lua.create_table()?;
            props.set("text", d.text.as_str())?;
            props.set("DropDownLinked", d.link.is_some())?;
            props.set(
                "DropDownLinkedMemrec",
                d.link.as_deref().unwrap_or_default(),
            )?;
            props.set("DropDownReadOnly", d.read_only)?;
            props.set("DropDownDescriptionOnly", d.description_only)?;
            props.set("DisplayAsDropDownListItem", d.display)?;
            row.set("dropdown", props)?;
        }
        row.set("CustomTypeName", e.custom_type.as_deref())?;
        row.set("Script", e.script.as_deref())?;
        row.set("Parent", e.parent)?;
        row.set(
            "IsGroupHeader",
            e.kind == "Group" && e.address.value.is_empty(),
        )?;
        row.set(
            "IsAddressGroupHeader",
            e.kind == "Group" && !e.address.value.is_empty(),
        )?;
        if let Some(bindings) = &e.hotkeys {
            let list = lua.create_table_with_capacity(bindings.len(), 0)?;
            for (index, binding) in bindings.iter().enumerate() {
                let info = lua.create_table()?;
                info.set("ID", binding.id)?;
                info.set(
                    "Keys",
                    lua.create_sequence_from(binding.keys.iter().copied())?,
                )?;
                info.set("Action", binding.action)?;
                info.set("Value", binding.value.as_str())?;
                info.set("Description", binding.description.as_str())?;
                list.raw_set(index + 1, info)?;
            }
            row.set("bindings", list)?;
        }
        row.set("OffsetCount", e.offsets.len())?;
        row.set(
            "OffsetText",
            lua.create_sequence_from(e.offsets.iter().map(String::as_str))?,
        )?;
        row.set(
            "ShowAsSigned",
            e.layout
                .is_some_and(|l| matches!(l.kind, Kind::I8 | Kind::I16 | Kind::I32 | Kind::I64)),
        )?;
        row.set(
            "ShowAsHex",
            e.layout.is_some_and(|l| l.display == DisplayMode::Hex),
        )?;
        if let Some(packed) = e.packed {
            packed.install(lua, &row)?;
        }
        rows.raw_set(i + 1, row)?;
    }
    Ok(rows)
}

pub(super) fn read_layout(row: &mlua::Table) -> mlua::Result<record::Layout> {
    let name: String = row.raw_get("VarType")?;
    let custom: Option<String> = row.raw_get("CustomTypeName")?;
    let string = if let Some(props) = row.raw_get::<Option<mlua::Table>>("String")? {
        let codepage = props.get("Codepage")?;
        if codepage {
            return Err(Error::runtime("System code page unavailable offline"));
        }
        Some(StringOptions {
            units: props.get("Size")?,
            unicode: props.get("Unicode")?,
            codepage,
        })
    } else {
        None
    };
    record::value_layout(
        &name,
        custom.as_deref(),
        row.raw_get("ShowAsSigned")?,
        row.raw_get("ShowAsHex")?,
        string,
    )
    .ok_or_else(|| Error::runtime("Unsupported value type"))
}

pub(super) fn environment(
    lua: &Lua,
    host: mlua::Table,
    rows: mlua::Table,
    version: Option<u32>,
    clock: mlua::AnyUserData,
) -> mlua::Result<(mlua::Table, mlua::Function)> {
    if host.contains_key("mono")? {
        let library = lua.load(include_str!("../mono.lua"));
        let library = library.set_name("=Cheat Star mono").into_function()?;
        host.set("monoLibrary", library)?;
    }
    host.set("streams", lua.create_userdata(streams::Streams::default())?)?;
    lua.load(include_str!("../api.lua"))
        .set_name("=Cheat Star")
        .call((
            host,
            rows,
            version,
            lua.load(include_str!("../lifecycle.lua"))
                .set_name("=Cheat Star record lifecycle")
                .into_function()?,
            lua.load(include_str!("../timers.lua"))
                .set_name("=Cheat Star timers")
                .into_function()?,
            clock,
            lua.load(include_str!("../addresses.lua"))
                .set_name("=Cheat Star addresses")
                .into_function()?,
            lua.load(include_str!("../types.lua"))
                .set_name("=Cheat Star types")
                .into_function()?,
            lua.load(include_str!("../list.lua"))
                .set_name("=Cheat Star address list")
                .into_function()?,
            lua.load(include_str!("../dropdowns.lua"))
                .set_name("=Cheat Star lists")
                .into_function()?,
            lua.load(include_str!("../virtual.lua"))
                .set_name("=Cheat Star virtual components")
                .into_function()?,
            lua.load(include_str!("../search.lua"))
                .set_name("=Cheat Star offline scans")
                .into_function()?,
            lua.load(include_str!("../custom.lua"))
                .set_name("=Cheat Star custom types")
                .into_function()?,
            lua.load(include_str!("../hotkeys.lua"))
                .set_name("=Cheat Star hotkeys")
                .into_function()?,
            lua.load(include_str!("../streams.lua"))
                .set_name("=Cheat Star streams")
                .into_function()?,
            lua.load(include_str!("../library.lua"))
                .set_name("=Cheat Star library")
                .into_function()?,
        ))
}
