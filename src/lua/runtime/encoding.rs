//! Record conversions run before committing a batch to the backend.
use super::{DisplayMode, Kind, Packed, backend::Backend, read_layout};
use mlua::{Error, Result, Value};

pub(super) fn input(value: Value) -> Result<String> {
    match value {
        Value::String(s) => Ok(s.to_str()?.to_owned()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Number(n) if n.is_finite() => Ok(n.to_string()),
        _ => Err(Error::runtime("Expected finite number or text")),
    }
}

pub(super) fn encode(
    row: &mlua::Table,
    backend: &Backend<'_>,
    at: u64,
    input: &str,
    numerical: bool,
) -> Result<Vec<u8>> {
    if let Some(packed) = Packed::from_row(row)? {
        return packed
            .encode(backend, at, input, numerical)
            .map_err(Error::external);
    }
    let layout = read_layout(row)?;
    let kind = layout.kind;
    if kind.text() {
        let unit = if kind == Kind::Utf16 { 2 } else { 1 };
        if layout.units > 4096 / unit || input.contains('\0') || input.len() > 4096 * 2 {
            return Err(Error::runtime(
                "Invalid string record length or embedded NUL",
            ));
        }
        let mut bytes = if input.is_empty() {
            vec![]
        } else {
            kind.encode(input).map_err(Error::external)?
        };
        if bytes.len() > layout.units * unit {
            return Err(Error::runtime("String exceeds record length"));
        }
        bytes.resize(layout.units * unit, 0);
        return Ok(bytes);
    }
    if !numerical && layout.display == DisplayMode::Hex {
        return hex(kind, input);
    }
    kind.encode(input).map_err(Error::external)
}

pub(super) fn hex(kind: Kind, input: &str) -> Result<Vec<u8>> {
    kind.encode_hex(input)
        .map_err(|err| Error::runtime(err.to_string()))
}
