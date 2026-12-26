//! `host.mono(question, ...)`, the only way from `mono.lua` to the game.
use super::*;
use crate::scan::{
    Session,
    mono::{Mono, MonoClass, MonoKind, MonoSignature},
};
use mlua::{IntoLua, Value};

fn class_row(lua: &Lua, class: MonoClass) -> mlua::Result<mlua::Table> {
    let row = lua.create_table()?;
    row.set("fullname", class.full_name())?;
    row.set("class", class.class)?;
    row.set("classname", class.name)?;
    row.set("namespace", class.namespace)?;
    Ok(row)
}

fn signature_row(lua: &Lua, signature: MonoSignature) -> mlua::Result<mlua::Table> {
    let list = lua.create_table()?;
    for (typename, name) in signature.parameters {
        let row = lua.create_table()?;
        row.set("typename", typename)?;
        row.set("name", name)?;
        list.push(row)?;
    }
    let row = lua.create_table()?;
    row.set("returntype", signature.result)?;
    row.set("parameters", list)?;
    Ok(row)
}

fn rows<T>(
    lua: &Lua,
    items: Vec<T>,
    mut row: impl FnMut(&Lua, T) -> mlua::Result<mlua::Table>,
) -> mlua::Result<Value> {
    let list = lua.create_table_with_capacity(items.len(), 0)?;
    for item in items {
        list.raw_push(row(lua, item)?)?;
    }
    list.into_lua(lua)
}

type Arguments = (Value, Value, Value);

fn number(value: &Value) -> mlua::Result<u64> {
    match value {
        Value::Integer(n) => Ok(*n as u64),
        _ => Err(Error::runtime("Expected an address from a mono function")),
    }
}

fn text(value: &Value) -> mlua::Result<String> {
    match value {
        Value::String(s) => Ok(s.to_str()?.to_owned()),
        _ => Err(Error::runtime("Expected a name")),
    }
}

/// Answers `question` about the game's classes.
pub(super) fn answer(
    lua: &Lua,
    session: &Session,
    policy: crate::scan::WritePolicy,
    progress: &Progress,
    question: &str,
    (a, b, _): Arguments,
) -> mlua::Result<Value> {
    if question == "launch" && session.mono_kind().is_none() {
        return Ok(Value::Boolean(false));
    }
    let mut mono: Mono<'_> = session.mono(policy).map_err(Error::external)?;
    let wrong = Error::external::<anyhow::Error>;
    match question {
        "launch" => Ok(Value::Boolean(true)),
        "il2cpp" => (mono.kind() == MonoKind::Il2Cpp).into_lua(lua),
        "domains" => {
            let domains = mono.domains().map_err(wrong)?;
            let list: Vec<u64> = domains.into_iter().map(|(domain, _)| domain).collect();
            list.into_lua(lua)
        }
        "setDomain" => {
            mono.set_domain(number(&a)?).map_err(wrong)?;
            Ok(Value::Nil)
        }
        "images" => rows(lua, mono.images().map_err(wrong)?, |lua, image| {
            let row = lua.create_table()?;
            row.set("image", image.image)?;
            row.set("assembly", image.assembly)?;
            row.set("name", image.name)?;
            Ok(row)
        }),
        "classes" => rows(lua, mono.classes(number(&a)?).map_err(wrong)?, class_row),
        "findClass" => mono
            .find_class(&text(&a)?, &text(&b)?)
            .map_err(wrong)?
            .into_lua(lua),
        "class" => class_row(lua, mono.class(number(&a)?).map_err(wrong)?)?.into_lua(lua),
        "ask" => mono
            .ask(&text(&b)?, number(&a)?)
            .map_err(wrong)?
            .into_lua(lua),
        "header" => mono
            .object_header(number(&a)?)
            .map_err(wrong)?
            .into_lua(lua),
        "static" => mono.static_data(number(&a)?).map_err(wrong)?.into_lua(lua),
        "fields" => {
            let fields = mono.fields(number(&a)?, b == Value::Boolean(true));
            rows(lua, fields.map_err(wrong)?, |lua, field| {
                let row = lua.create_table()?;
                row.set("field", field.field)?;
                row.set("isStatic", field.is_static())?;
                row.set("isConst", field.is_const())?;
                row.set("name", field.name)?;
                row.set("offset", field.offset)?;
                row.set("flags", field.flags)?;
                row.set("type", field.mono_type)?;
                row.set("monotype", field.kind)?;
                row.set("typename", field.type_name)?;
                row.set("parent", field.parent)?;
                Ok(row)
            })
        }
        "methods" => {
            let methods = mono.methods(number(&a)?, b == Value::Boolean(true));
            rows(lua, methods.map_err(wrong)?, |lua, method| {
                let row = lua.create_table()?;
                row.set("method", method.method)?;
                row.set("name", method.name)?;
                row.set("flags", method.flags)?;
                Ok(row)
            })
        }
        "findMethod" => mono
            .find_method(number(&a)?, &text(&b)?)
            .map_err(wrong)?
            .into_lua(lua),
        "methodName" => mono.method_name(number(&a)?).map_err(wrong)?.into_lua(lua),
        "signature" => {
            signature_row(lua, mono.signature(number(&a)?).map_err(wrong)?)?.into_lua(lua)
        }
        "compile" => mono.compile(number(&a)?).map_err(wrong)?.into_lua(lua),
        "code" => match mono.code_at(number(&a)?).map_err(wrong)? {
            Some(code) => {
                let row = lua.create_table()?;
                row.set("method", code.method)?;
                row.set("code_start", code.start)?;
                row.set("code_size", code.size)?;
                row.into_lua(lua)
            }
            None => Ok(Value::Nil),
        },
        "objectClass" => mono.object_class(number(&a)?).ok().into_lua(lua),
        "instances" => mono
            .instances(number(&a)?, &|| progress.check())
            .map_err(wrong)?
            .into_lua(lua),
        _ => Err(Error::runtime("Unknown question about the game's classes")),
    }
}
