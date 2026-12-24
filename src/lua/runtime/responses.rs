//! Optional, explicit per-run inputs. Paths in responses are strings only.
use anyhow::{Result, ensure};
use mlua::Lua;
use serde::Deserialize;
use std::{fs::File, io::Read, path::Path};

const LIMIT: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Responses {
    #[serde(default)]
    clipboard: String,
    #[serde(default)]
    dialogs: Vec<Reply>,
    #[serde(default)]
    pub(super) keys: Vec<KeyEvent>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeyEvent {
    pub at_ms: u32,
    pub key: std::num::NonZeroU8,
    pub down: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Cancel,
    Input(String),
    Message(String),
    Selection(u32),
    Open(String),
    Save(String),
}

impl Responses {
    pub fn open(path: &Path) -> Result<Self> {
        let mut contents = Vec::new();
        File::open(path)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut contents)?;
        Self::parse(&contents)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= LIMIT, "Lua responses exceed 1 MiB");
        let value: Self = serde_json::from_slice(bytes)?;
        ensure!(value.dialogs.len() <= 256, "Too many dialog responses");
        ensure!(value.keys.len() <= 4096, "Too many keyboard events");
        ensure!(
            value.keys.is_sorted_by_key(|event| event.at_ms),
            "Keyboard events must be ordered by at_ms"
        );
        Ok(value)
    }

    pub(super) fn install(&self, lua: &Lua, host: &mlua::Table) -> mlua::Result<()> {
        let replies = lua.create_table_with_capacity(self.dialogs.len(), 0)?;
        for (i, response) in self.dialogs.iter().enumerate() {
            let item = lua.create_table()?;
            match response {
                Reply::Cancel => item.set("cancel", true)?,
                Reply::Input(text) => item.set("input", text.as_str())?,
                Reply::Message(button) => item.set("message", button.as_str())?,
                Reply::Selection(index) => item.set("selection", *index)?,
                Reply::Open(filename) => item.set("open", filename.as_str())?,
                Reply::Save(filename) => item.set("save", filename.as_str())?,
            }
            replies.raw_set(i + 1, item)?;
        }
        host.set("responses", replies)?;
        host.set("clipboard", self.clipboard.as_str())
    }
}
