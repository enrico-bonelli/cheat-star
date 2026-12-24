//! One explicit tick of a cooperative protocol. The caller owns transport and
//! checks identity. No address, PID or write handle is supplied by the script.
use anyhow::Result;
use cheat_star::{
    Table,
    lua::{RecordSelector, Run},
    scan::MemoryImage,
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Score,
    Reserve,
}
impl std::str::FromStr for Field {
    type Err = anyhow::Error;
    fn from_str(name: &str) -> Result<Self> {
        match name {
            "score" => Ok(Self::Score),
            "reserve" => Ok(Self::Reserve),
            _ => anyhow::bail!("Expected score or reserve"),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Tick {
    pub field: Field,
    pub before: i32,
    pub after: i32,
    pub run: Run,
}

/// Each request receives a new VM and only the active 4-byte field.
/// No result is returned until disable and cleanup have both succeeded.
pub fn cooperative_tick(
    table: &Table,
    id: RecordSelector,
    field: Field,
    before: i32,
    advance_ms: u32,
) -> Result<Tick> {
    let at = match field {
        Field::Score => 0x1000,
        Field::Reserve => 0x2000,
    };
    let address = format!("{at:X}");
    let bytes = before.to_le_bytes().map(|b| format!("{b:02X}")).join(" ");
    let input = serde_json::json!({"pointer_size":8,
            "modules":[{"name":"Current","base":address,"size":"4"}],
            "segments":[{"address":address,"bytes":bytes}]});
    let image = MemoryImage::parse(&serde_json::to_vec(&input)?)?;
    let (run, out) = table.simulate_image(id, &image, advance_ms)?;
    let after = out
        .memory_page(at)?
        .preview(at, cheat_star::scan::Kind::I32)
        .unwrap()
        .0
        .parse()?;
    Ok(Tick {
        field,
        before,
        after,
        run,
    })
}
