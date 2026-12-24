//! Record conversions run before committing a batch to the private image.
use super::{DisplayMode, Kind, MemoryImage, Packed, read_layout};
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
    memory: &MemoryImage,
    at: u64,
    input: &str,
    numerical: bool,
) -> Result<Vec<u8>> {
    if let Some(packed) = Packed::from_row(row)? {
        return packed
            .encode(memory, at, input, numerical)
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
    if matches!(kind, Kind::F32 | Kind::F64) || kind.fixed_decimals().is_some() {
        return Err(Error::runtime(
            "Hexadecimal input requires an integer record",
        ));
    }
    let raw = input.trim();
    let hex = raw
        .strip_prefix("0x")
        .or_else(|| raw.strip_prefix("0X"))
        .or_else(|| raw.strip_prefix('$'))
        .unwrap_or(raw);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::runtime("Invalid hexadecimal value"));
    }
    let n = u64::from_str_radix(hex, 16).map_err(Error::external)?;
    let width = kind.width();
    if width < 8 && n >= 1u64 << (width * 8) {
        return Err(Error::runtime("Hexadecimal value exceeds record width"));
    }
    Ok(n.to_le_bytes()[..width].to_vec())
}
