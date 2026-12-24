//! Only the built-in adapter handles the private result userdata. Its samples
//! remain immutable while FoundList.Value reads the current simulated bytes.
use crate::scan::offline::{Request, Results};
use mlua::{Error, Table, UserData, UserDataMethods};
use std::fmt::Write;

pub(super) fn request(params: Table) -> mlua::Result<Request> {
    let field = |key: &str| -> mlua::Result<String> {
        let s = params.raw_get::<mlua::String>(key)?;
        if s.as_bytes().len() > 16384 {
            return Err(Error::runtime("Offline scan argument too long"));
        }
        Ok(s.to_str()?.to_owned())
    };
    let end = params.raw_get::<i64>("stop")?;
    let end = if end == -1 {
        u64::MAX
    } else {
        u64::try_from(end).map_err(Error::external)?
    };
    Ok(Request {
        option: params.raw_get("option")?,
        rounding: params
            .raw_get::<Option<u8>>("rounding")?
            .unwrap_or_default(),
        decimal: params.raw_get("decimal")?,
        vartype: params.raw_get("kind")?,
        low: field("low")?,
        high: field("high")?,
        range: params.raw_get::<u64>("start")?..end,
        flags: field("flags")?,
        mode: params.raw_get("mode")?,
        param: field("param")?,
        hex: params.raw_get("hex")?,
        wide: params.raw_get("wide")?,
        case_sensitive: params.raw_get("sensitive")?,
        first_only: params.raw_get("only")?,
    })
}

impl UserData for Results {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("count", |_, r, ()| Ok(r.addresses.len()));
        methods.add_method("first", |_, r, ()| Ok(r.addresses.first().copied()));
        methods.add_method("address", |_, r, i: usize| {
            let at = r
                .addresses
                .get(i)
                .ok_or_else(|| Error::runtime("FoundList index out of range"))?;
            Ok(format!("{at:08X}"))
        });
        methods.add_method("bit", |_, r, i: usize| r.bit(i).map_err(Error::external));
        methods.add_method("text", |_, r, ()| {
            let mut s = String::new();
            for at in &r.addresses {
                writeln!(s, "{at:08X}").unwrap()
            }
            Ok(s)
        });
    }
}
