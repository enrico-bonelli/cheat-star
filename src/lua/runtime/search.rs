//! Only the built-in adapter handles the private result userdata. Its samples
//! remain immutable while FoundList.Value reads the current bytes.
use crate::scan::{
    Matches,
    offline::{Request, Results},
};
use mlua::{Error, Table, UserData, UserDataMethods};
use std::fmt::Write;

pub(super) enum ScanHits {
    Offline(Results),
    Live(Matches),
}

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

impl UserData for ScanHits {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("count", |_, r, ()| {
            Ok(match r {
                Self::Offline(hits) => hits.addresses.len(),
                Self::Live(hits) => hits.len(),
            })
        });
        methods.add_method("first", |_, r, ()| {
            Ok(match r {
                Self::Offline(hits) => hits.addresses.first().copied(),
                Self::Live(hits) => hits.first(),
            })
        });
        methods.add_method("address", |_, r, i: usize| match r {
            Self::Offline(hits) => {
                let at = hits
                    .addresses
                    .get(i)
                    .ok_or_else(|| Error::runtime("FoundList index out of range"))?;
                Ok(format!("{at:08X}"))
            }
            Self::Live(hits) => hits.address_hex(i).map_err(Error::external),
        });
        methods.add_method("bit", |_, r, i: usize| match r {
            Self::Offline(hits) => hits.bit(i).map_err(Error::external),
            Self::Live(hits) => hits.bit(i).map_err(Error::external),
        });
        methods.add_method("text", |_, r, ()| {
            Ok(match r {
                Self::Offline(hits) => {
                    let mut s = String::new();
                    for at in &hits.addresses {
                        writeln!(s, "{at:08X}").unwrap()
                    }
                    s
                }
                Self::Live(hits) => hits.text(),
            })
        });
    }
}
