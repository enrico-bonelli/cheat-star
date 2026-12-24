//! Reverse lookups are scoped to one Lua run. Reuse resolved definitions
//! until a write, registration change or different set of AA aliases.
use super::{MemoryImage, Offline, OfflineTarget, Table, backend::Backend, identifier};
use mlua::{Error, Lua};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Names {
    registered: BTreeMap<String, String>,
    aliases: BTreeMap<String, String>,
    reverse: Option<BTreeMap<u64, String>>,
    work: usize,
}

impl Names {
    pub fn register(&mut self, key: &str, spelling: Option<String>) {
        if let Some(name) = spelling {
            self.registered.insert(key.to_owned(), name);
        } else {
            self.registered.remove(key);
        }
        self.invalidate();
    }

    pub fn invalidate(&mut self) {
        self.reverse = None;
    }

    fn exact(
        &mut self,
        table: &Table,
        state: &Offline,
        backend: Option<&Backend<'_>>,
        at: u64,
    ) -> mlua::Result<Option<String>> {
        if self.reverse.is_none() || self.aliases != state.aliases {
            // A single call can otherwise do unbounded native work inside
            // the Lua instruction hook. Charge for all candidate names.
            let count = state.symbols.len() + state.aliases.len() + table.symbols.len();
            if count > 131_072 - self.work {
                return Err(Error::runtime("Reverse symbol lookup limit exceeded"));
            }
            self.work += count;
            let mut reverse = BTreeMap::new();
            for (key, value) in &state.symbols {
                reverse
                    .entry(*value)
                    .or_insert_with(|| self.registered.get(key).unwrap_or(key).clone());
            }
            for key in state.aliases.keys().chain(table.symbols.keys()) {
                if !identifier(key) || key.bytes().all(|b| b.is_ascii_hexdigit()) {
                    continue;
                }
                let resolved = match backend {
                    Some(b) => b.resolve(table, OfflineTarget::Expression(key), state),
                    None => table.offline_address(OfflineTarget::Expression(key), state, None),
                };
                if let Ok(value) = resolved {
                    reverse
                        .entry(value)
                        .or_insert_with(|| table.symbol_spellings.get(key).unwrap_or(key).clone());
                }
            }
            self.aliases.clone_from(&state.aliases);
            self.reverse = Some(reverse);
        }
        Ok(self.reverse.as_ref().and_then(|r| r.get(&at)).cloned())
    }

    pub fn describe(
        &mut self,
        table: &Table,
        state: &Offline,
        backend: Option<&Backend<'_>>,
        at: u64,
        modules: bool,
        symbols: bool,
    ) -> mlua::Result<String> {
        if let Some(b) = backend {
            let width = b.width().map_err(Error::external)?;
            if width == 4 && at > u32::MAX as u64 {
                return Err(Error::runtime(if b.is_live() {
                    "Address exceeds target pointer width"
                } else {
                    "Address exceeds image pointer width"
                }));
            }
        }
        if symbols
            && at != 0
            && let Some(name) = self.exact(table, state, backend, at)?
        {
            return Ok(name);
        }
        if modules
            && let Some((mod_name, base)) = backend
                .map(|b| b.module_at(at))
                .transpose()
                .map_err(Error::external)?
                .flatten()
        {
            let key = mod_name.to_ascii_lowercase();
            // Quoting forces module resolution when a name could also be
            // hexadecimal, an expression or a symbol in the current scope.
            let mut name = if !identifier(&key)
                || key.bytes().all(|b| b.is_ascii_hexdigit())
                || table.symbols.contains_key(&key)
                || state.aliases.contains_key(&key)
                || state.symbols.contains_key(&key)
            {
                format!("\"{mod_name}\"")
            } else {
                mod_name
            };
            if at != base {
                name.push_str(&format!("+{:X}", at - base));
            }
            return Ok(name);
        }
        Ok(format!("{at:08X}"))
    }
}

pub(super) fn modules(lua: &Lua, memory: &MemoryImage) -> mlua::Result<mlua::Table> {
    let list = lua.create_table_with_capacity(memory.module_list.len(), 0)?;
    for m in &memory.module_list {
        let row = lua.create_table()?;
        row.set("Name", m.name.as_str())?;
        row.set("Address", m.base)?;
        row.set("Is64Bit", memory.width == 8)?;
        row.set("PathToFile", m.path.as_deref())?;
        row.set("Size", m.size)?;
        list.push(row)?;
    }
    Ok(list)
}

pub(super) fn region(
    lua: &Lua,
    memory: &MemoryImage,
    at: u64,
) -> mlua::Result<Option<mlua::Table>> {
    let Some((base, len, protect, kind)) = memory.region_at(at) else {
        return Ok(None);
    };
    let row = lua.create_table()?;
    row.set("BaseAddress", base)?;
    row.set("RegionSize", len)?;
    row.set("Protect", protect)?;
    row.set("Type", kind)?;
    Ok(Some(row))
}
