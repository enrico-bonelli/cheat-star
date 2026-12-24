//! One explicit tick of a cooperative protocol. The caller owns transport and
//! checks identity. No address, PID or write handle is supplied by the script.
use super::{MemoryImage, RecordSelector, Run, Table};
use anyhow::Result;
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

impl Table {
    /// Each request receives a new VM and only the active 4-byte field.
    /// No result is returned until disable and cleanup have both succeeded.
    pub fn cooperative_tick(
        &self,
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
        let (run, out) = self.simulate_image(id, &image, advance_ms)?;
        let after = i32::from_le_bytes(out.bytes(at, 4).unwrap().try_into()?);
        Ok(Tick {
            field,
            before,
            after,
            run,
        })
    }
}
