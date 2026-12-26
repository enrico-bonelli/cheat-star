//! Compile one address base followed by checked offsets and pointer reads.
//! Offset arithmetic accepts numeric definitions and explicit offline Lua bindings.
use super::{Base, MAX_DEPTH, MAX_STEPS, Step, Watch, hex};
use crate::{Address, Table};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;

fn literal(s: &str) -> bool {
    s.starts_with("0x")
        || s.starts_with("0X")
        || s.starts_with(['#', '$'])
        || s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn integer(token: &str) -> Result<u64> {
    if let Some(decimal) = token.strip_prefix('#') {
        ensure!(
            !decimal.is_empty() && decimal.bytes().all(|b| b.is_ascii_digit()),
            "Expected decimal digits after #"
        );
        Ok(decimal.parse()?)
    } else {
        hex(token.strip_prefix('$').unwrap_or(token))
    }
}

fn token(s: &str) -> (&str, &str) {
    let end = s
        .find(['+', '-', ']', ')', '*', '(', '['])
        .unwrap_or(s.len());
    (s[..end].trim(), &s[end..])
}

#[derive(Clone, Copy)]
pub(crate) enum OfflineTarget<'a> {
    Expression(&'a str),
    Record(usize),
    PointerBase(usize),
}

/// Temporary bindings shared by address and value reads within one offline run.
/// Only records whose address was changed need additional storage.
#[derive(Default)]
pub(crate) struct Offline {
    pub symbols: BTreeMap<String, u64>,
    pub exports: BTreeMap<String, usize>,
    pub aliases: BTreeMap<String, String>,
    addresses: BTreeMap<usize, AddressOverride>,
    // Stable slots are independent of Lua's mutable list order. A stored None
    // explicitly detaches an original XML entry from its parent.
    parents: BTreeMap<usize, Option<usize>>,
}

struct AddressOverride {
    address: String,
    offsets: Vec<String>,
}

impl Offline {
    pub fn set_parent(&mut self, slot: usize, parent: Option<usize>) {
        self.parents.insert(slot, parent);
    }

    pub fn remove_record(&mut self, slot: usize) {
        self.parents.remove(&slot);
        self.addresses.remove(&slot);
    }

    pub fn replace_address(
        &mut self,
        index: usize,
        address: String,
        offsets: Vec<String>,
    ) -> Result<()> {
        ensure!(address.len() <= 1024, "Address too long");
        ensure!(offsets.len() <= MAX_STEPS / 2, "Too many pointer offsets");
        ensure!(offsets.iter().all(|v| v.len() <= 64), "Offset too long");
        self.addresses
            .insert(index, AddressOverride { address, offsets });
        Ok(())
    }

    pub fn offset(&self, table: &Table, text: &str) -> Option<i64> {
        if text.len() > 64 {
            return None;
        }
        Compiler::new(table, Some(self)).number(text, 0).ok()
    }
}

struct Compiler<'a> {
    table: &'a Table,
    offline: Option<&'a Offline>,
    aliases: Option<&'a BTreeMap<String, String>>,
    steps: Vec<Step>,
    stack: Vec<String>,
    used: Vec<String>,
    remaining: usize,
}

/// Static expression results never consult a process or an image.
pub(crate) enum StaticExpr {
    Number(i64),
    Relative(String, i64),
    Indirect,
}

impl Table {
    /// Compile only on demand. Unsupported expressions do not affect XML editing.
    pub fn watch(&self, index: usize) -> Result<Watch> {
        self.inspect_address(index).map(|(plan, _)| plan)
    }

    pub(crate) fn inspect_address(&self, index: usize) -> Result<(Watch, Vec<String>)> {
        let entry = self.entries.get(index).context("Missing entry")?;
        if let Some(layout) = entry.layout {
            return self.compile_watch(index, None, layout);
        }
        if let Some(packed) = entry.packed {
            return self.compile_packed_watch(index, None, packed);
        }
        anyhow::bail!("Unsupported value type")
    }

    pub(crate) fn compile_packed_watch(
        &self,
        index: usize,
        offline: Option<&Offline>,
        packed: crate::Packed,
    ) -> Result<(Watch, Vec<String>)> {
        let mut compiler = Compiler::new(self, offline);
        let base = compiler.entry(index, 0)?;
        let bytes = packed.byte_count()?;
        if let Base::Literal(location) = base
            && compiler.steps.is_empty()
        {
            ensure!(
                location.checked_add(bytes as u64).is_some(),
                "Invalid address range"
            );
        }
        Ok((
            Watch {
                base,
                steps: compiler.steps,
                kind: crate::scan::Kind::U8,
                bytes,
                display: crate::scan::DisplayMode::Standard,
                packed: Some(packed),
            },
            compiler.used,
        ))
    }

    pub(crate) fn compile_watch(
        &self,
        index: usize,
        offline: Option<&Offline>,
        layout: crate::record::Layout,
    ) -> Result<(Watch, Vec<String>)> {
        let mut compiler = Compiler::new(self, offline);
        let base = compiler.entry(index, 0)?;
        let bytes = Address::size(layout.kind, layout.units)?;
        if let Base::Literal(location) = base
            && compiler.steps.is_empty()
        {
            ensure!(
                location.checked_add(bytes as u64).is_some(),
                "Invalid address range"
            );
        }
        Ok((
            Watch {
                base,
                steps: compiler.steps,
                kind: layout.kind,
                bytes,
                display: layout.display,
                packed: None,
            },
            compiler.used,
        ))
    }

    // The only optional source of bytes for offline Lua is an explicit image.
    pub(crate) fn offline_address(
        &self,
        target: OfflineTarget<'_>,
        offline: &Offline,
        image: Option<&super::MemoryImage>,
    ) -> Result<u64> {
        let mut compiler = Compiler::new(self, Some(offline));
        let base = match target {
            OfflineTarget::Record(i) => compiler.entry(i, 0)?,
            OfflineTarget::PointerBase(i) => compiler.entry_base(i, 0)?,
            OfflineTarget::Expression(source) => {
                let (base, tail) = compiler.expression(source, 0)?;
                ensure!(tail.is_empty(), "Unexpected address suffix");
                base
            }
        };
        super::location(
            &base,
            &compiler.steps,
            &offline.symbols,
            image.map(|m| &m.modules),
            image.map(|m| m.width),
            |at, buf| {
                image
                    .context("Pointer lookup requires a memory image")?
                    .read(at, buf)
            },
        )
    }

    /// Resolve a record, pointer base, or expression against a live process.
    pub(crate) fn live_address(
        &self,
        target: OfflineTarget<'_>,
        offline: &Offline,
        live: &super::Session,
    ) -> Result<u64> {
        let mut compiler = Compiler::new(self, Some(offline));
        let base = match target {
            OfflineTarget::Record(i) => compiler.entry(i, 0)?,
            OfflineTarget::PointerBase(i) => compiler.entry_base(i, 0)?,
            OfflineTarget::Expression(source) => {
                let (base, tail) = compiler.expression(source, 0)?;
                ensure!(tail.is_empty(), "Unexpected address suffix");
                base
            }
        };
        live.resolve_compiled(&base, &compiler.steps, &offline.symbols)
    }

    pub(crate) fn aa_expression(
        &self,
        input: &str,
        aliases: &BTreeMap<String, String>,
    ) -> Result<StaticExpr> {
        ensure!(input.len() <= 1024, "Oversized AA expression");
        let compiler = || {
            let mut c = Compiler::new(self, None);
            c.aliases = Some(aliases);
            c
        };
        if let Ok(value) = compiler().number(input, 0) {
            return Ok(StaticExpr::Number(value));
        }
        let mut c = compiler();
        let (base, tail) = c.expression(input, 0)?;
        ensure!(tail.is_empty(), "Invalid AA expression");
        let mut offset = 0i64;
        for step in c.steps {
            match step {
                Step::Pointer => return Ok(StaticExpr::Indirect),
                Step::Add(n) => offset = offset.checked_add(n).context("Offset overflow")?,
            }
        }
        match base {
            Base::Literal(n) => {
                let value = i64::try_from(n)?
                    .checked_add(offset)
                    .context("Address overflow")?;
                Ok(StaticExpr::Number(value))
            }
            Base::Name(key) => Ok(StaticExpr::Relative(key, offset)),
            Base::Module(name) => Ok(StaticExpr::Relative(format!("\"{name}\""), offset)),
        }
    }

    pub(crate) fn check_symbol(&self, name: &str) -> Result<()> {
        ensure!(!name.is_empty(), "Missing symbol name");
        ensure!(!literal(name), "Symbol name is interpreted as a number");
        let mut compiler = Compiler::new(self, None);
        compiler.definition(name, |c, input| {
            // An offset-only definition may be zero or a product.
            if Compiler::new(self, None).number(input, 1).is_ok() {
                return Ok(());
            }
            let (_, rest) = c.expression(input, 1)?;
            ensure!(rest.is_empty(), "Invalid symbol definition");
            Ok(())
        })
    }
}

impl<'a> Compiler<'a> {
    fn new(table: &'a Table, offline: Option<&'a Offline>) -> Self {
        Self {
            table,
            offline,
            aliases: offline.map(|o| &o.aliases),
            steps: vec![],
            stack: vec![],
            used: vec![],
            remaining: 128,
        }
    }

    fn spend(&mut self, depth: usize) -> Result<()> {
        ensure!(depth < MAX_DEPTH, "Address nested too deeply");
        self.remaining = self
            .remaining
            .checked_sub(1)
            .context("Address expression too complex")?;
        Ok(())
    }

    fn defined(&self, key: &str) -> bool {
        !self
            .offline
            .is_some_and(|state| state.symbols.contains_key(key))
            && (self.table.symbols.contains_key(key)
                || self.aliases.is_some_and(|m| m.contains_key(key)))
    }

    fn definition<T>(
        &mut self,
        name: &str,
        parse: impl FnOnce(&mut Self, &'a str) -> Result<T>,
    ) -> Result<T> {
        ensure!(
            !self.stack.iter().any(|key| key == name),
            "Cyclic symbol ‘{name}’"
        );
        let def = if let Some(value) = self.table.symbols.get(name) {
            value
                .as_deref()
                .with_context(|| format!("Duplicate or incomplete table symbol ‘{name}’"))?
        } else {
            self.aliases
                .and_then(|m| m.get(name))
                .with_context(|| format!("Unknown numeric symbol ‘{name}’"))?
        }
        .trim();
        ensure!(
            !def.is_empty() && def.len() <= 1024,
            "Missing or oversized definition of ‘{name}’"
        );
        self.stack.push(name.to_owned());
        if !self.used.iter().any(|key| key == name) {
            self.used.push(name.to_owned());
        }
        let result = parse(self, def);
        self.stack.pop();
        result
    }

    fn push(&mut self, step: Step) -> Result<()> {
        ensure!(self.steps.len() < MAX_STEPS, "Address chain too long");
        self.steps.push(step);
        Ok(())
    }

    fn address(&self, index: usize) -> Result<(&'a str, &'a [String])> {
        if let Some(spec) = self.offline.and_then(|o| o.addresses.get(&index)) {
            Ok((&spec.address, &spec.offsets))
        } else {
            let entry = self.table.entries.get(index).context("Missing record")?;
            Ok((&entry.address.value, &entry.offsets))
        }
    }

    fn parent(&self, index: usize) -> Option<usize> {
        if let Some(parent) = self.offline.and_then(|o| o.parents.get(&index)) {
            return *parent;
        }
        self.table.entries.get(index)?.parent
    }

    fn entry_base(&mut self, index: usize, depth: usize) -> Result<Base> {
        ensure!(depth < MAX_DEPTH, "Too many relative entries");
        if let Some(entry) = self.table.entries.get(index) {
            ensure!(entry.script.is_none(), "Script addresses are unsupported");
        }
        let source = self.address(index)?.0.trim();
        ensure!(source.len() <= 1024, "Address too long");
        let base = if source.starts_with(['+', '-']) {
            let mut parent = self.parent(index);
            let mut hops = 0;
            loop {
                let i = parent.context("No parent address")?;
                hops += 1;
                ensure!(hops <= crate::MAX_DEPTH, "Too many parent records");
                if !matches!(self.address(i)?.0.trim(), "" | "0") {
                    let base = self.entry(i, depth + 1)?;
                    let rest = self.additions(source, depth)?;
                    ensure!(rest.is_empty(), "Unexpected relative address suffix");
                    break base;
                }
                parent = self.parent(i);
            }
        } else {
            let (base, rest) = self.expression(source, depth)?;
            ensure!(rest.is_empty(), "Unexpected address suffix");
            base
        };
        Ok(base)
    }

    fn entry(&mut self, index: usize, depth: usize) -> Result<Base> {
        let base = self.entry_base(index, depth)?;
        let (_, offsets) = self.address(index)?;
        // Cheat Engine stores the last offset first.
        for (i, value) in offsets.iter().rev().enumerate() {
            ensure!(value.len() <= 64, "Offset too long");
            self.push(Step::Pointer)?;
            let n = self
                .number(value, depth)
                .with_context(|| format!("Invalid offset at step {}", i + 1))?;
            self.push(Step::Add(n))?;
        }
        Ok(base)
    }

    fn expression<'s>(&mut self, source: &'s str, depth: usize) -> Result<(Base, &'s str)> {
        self.spend(depth)?;
        let input = source.trim();
        ensure!(
            !input.is_empty() && input.len() <= 1024,
            "Missing or oversized address"
        );
        let start = self.steps.len();
        let (base, tail) = if let Some(inner) = input.strip_prefix('[') {
            let (base, rest) = self.expression(inner, depth + 1)?;
            let rest = rest.strip_prefix(']').context("Unclosed pointer bracket")?;
            self.push(Step::Pointer)?;
            (base, rest)
        } else if let Some(inner) = input.strip_prefix('(') {
            let (base, rest) = self.expression(inner, depth + 1)?;
            (
                base,
                rest.strip_prefix(')').context("Unclosed address group")?,
            )
        } else if let Some(quoted) = input.strip_prefix('"') {
            let (name, rest) = quoted.split_once('"').context("Unclosed module name")?;
            ensure!(
                !name.is_empty() && !name.contains('/'),
                "Expected a module filename"
            );
            (Base::Module(name.to_ascii_lowercase()), rest)
        } else {
            let (name, rest) = token(input);
            ensure!(!name.is_empty(), "Missing address base");
            let key = name.to_ascii_lowercase();
            let base = if literal(name) {
                let value = integer(name)?;
                ensure!(value != 0, "Null base address");
                Base::Literal(value)
            } else if self.defined(&key) {
                self.definition(&key, |c, def| {
                    let (base, rest) = c.expression(def, depth + 1)?;
                    ensure!(rest.is_empty(), "Invalid definition of ‘{key}’");
                    Ok(base)
                })?
            } else {
                ensure!(
                    !name.as_bytes()[0].is_ascii_digit()
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.')),
                    "Unsupported address expression"
                );
                Base::Name(key)
            };
            (base, rest)
        };
        // Scale a numeric base using the same precedence as an offset.
        // Never fold through a pointer read or multiply a module address.
        let (base, tail) = if let Some(factors) = tail.trim_start().strip_prefix('*') {
            let at = match base {
                Base::Literal(n) => n,
                Base::Name(ref name) => *self
                    .offline
                    .and_then(|state| state.symbols.get(name))
                    .context("Expected a numeric base for multiplication")?,
                Base::Module(_) => anyhow::bail!("Cannot multiply a module address"),
            };
            ensure!(at != 0, "Null base address");
            let mut initial = i64::try_from(at).context("Base too large for multiplication")?;
            for step in self.steps.drain(start..) {
                let Step::Add(n) = step else {
                    anyhow::bail!("Cannot multiply a pointer read")
                };
                initial = initial.checked_add(n).context("Base overflow")?;
            }
            let (n, rest) = self.multiply(factors, depth, initial)?;
            ensure!(n > 0, "Invalid address product");
            (Base::Literal(n as u64), rest)
        } else {
            (base, tail)
        };
        Ok((base, self.additions(tail, depth)?))
    }

    fn additions<'s>(&mut self, tail: &'s str, depth: usize) -> Result<&'s str> {
        let mut rest = tail.trim_start();
        while rest.starts_with(['+', '-']) {
            let negative = rest.starts_with('-');
            let (value, next) = self.product(&rest[1..], depth)?;
            self.push(Step::Add(if negative {
                value.checked_neg().context("Offset overflow")?
            } else {
                value
            }))?;
            rest = next;
        }
        Ok(rest)
    }

    fn number(&mut self, source: &str, depth: usize) -> Result<i64> {
        let (value, rest) = self.sum(source, depth)?;
        ensure!(rest.is_empty(), "Unexpected offset suffix");
        Ok(value)
    }

    fn sum<'s>(&mut self, source: &'s str, depth: usize) -> Result<(i64, &'s str)> {
        let text = source.trim_start();
        let (mut value, mut rest) =
            self.product(text.strip_prefix(['+', '-']).unwrap_or(text), depth)?;
        if text.starts_with('-') {
            value = value.checked_neg().context("Offset overflow")?;
        }
        while rest.starts_with(['+', '-']) {
            let (rhs, next) = self.product(&rest[1..], depth)?;
            value = if rest.starts_with('-') {
                value.checked_sub(rhs)
            } else {
                value.checked_add(rhs)
            }
            .context("Offset overflow")?;
            rest = next;
        }
        Ok((value, rest))
    }

    fn product<'s>(&mut self, source: &'s str, depth: usize) -> Result<(i64, &'s str)> {
        self.multiply(source, depth, 1)
    }

    fn multiply<'s>(
        &mut self,
        source: &'s str,
        depth: usize,
        mut value: i64,
    ) -> Result<(i64, &'s str)> {
        let mut rest = source.trim_start();
        loop {
            self.spend(depth)?;
            let factor = if let Some(inner) = rest.strip_prefix('(') {
                let (n, tail) = self.sum(inner, depth + 1)?;
                rest = tail
                    .strip_prefix(')')
                    .context("Unclosed numeric group")?
                    .trim_start();
                n
            } else {
                let (name, tail) = token(rest);
                ensure!(!name.is_empty(), "Missing offset");
                rest = tail;
                if literal(name) {
                    i64::try_from(integer(name)?).context("Offset too large")?
                } else {
                    let key = name.to_ascii_lowercase();
                    if !self.defined(&key)
                        && let Some(n) = self.offline.and_then(|o| o.symbols.get(&key))
                    {
                        i64::try_from(*n).context("Offset too large")?
                    } else {
                        self.definition(&key, |c, def| c.number(def, depth + 1))?
                    }
                }
            };
            value = value.checked_mul(factor).context("Offset overflow")?;
            let Some(tail) = rest.strip_prefix('*') else {
                return Ok((value, rest));
            };
            rest = tail.trim_start();
        }
    }
}
