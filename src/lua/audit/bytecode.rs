//! Read only unstripped prototypes produced in-process by the pinned Lua 5.3
//! compiler. No external bytecode is loaded. Layout: ldump.c and lopcodes.h.
use anyhow::{Context, Result, bail, ensure};
use std::mem::size_of;

type Visitor<'a> = dyn FnMut(&str, Option<usize>) -> Result<()> + 'a;

pub(super) fn inspect(
    function: &mlua::Function,
    mut visit: impl FnMut(&str, Option<usize>) -> Result<()>,
) -> Result<()> {
    let bytes = function.dump(false);
    let mut dump = Dump(&bytes);
    ensure!(
        dump.take(12)? == b"\x1bLua\x53\x00\x19\x93\r\n\x1a\n"
            && dump.take(5)? == [4, size_of::<usize>() as u8, 4, 8, 8],
        "Unexpected Lua compiler layout"
    );
    dump.take(16)?; // Native integer and number sentinels.
    ensure!(dump.byte()? == 1, "Missing root Lua environment");
    dump.prototype(0, None, &mut visit)?;
    ensure!(dump.0.is_empty(), "Unexpected Lua compiler trailer");
    Ok(())
}

struct Dump<'a>(&'a [u8]);
impl<'a> Dump<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (data, rest) = self
            .0
            .split_at_checked(n)
            .context("Incomplete Lua prototype")?;
        self.0 = rest;
        Ok(data)
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn count(&mut self) -> Result<usize> {
        Ok(u32::from_ne_bytes(self.take(4)?.try_into()?) as usize)
    }
    fn string(&mut self) -> Result<&'a [u8]> {
        let size = match self.byte()? {
            255 => usize::from_ne_bytes(self.take(size_of::<usize>())?.try_into()?),
            n => n as usize,
        };
        self.take(size.saturating_sub(1))
    }
    fn words(&mut self) -> Result<&'a [[u8; 4]]> {
        let count = self.count()?;
        Ok(self
            .take(count.checked_mul(4).context("Lua code size overflow")?)?
            .as_chunks::<4>()
            .0)
    }
    fn prototype(
        &mut self,
        depth: usize,
        parent_env: Option<usize>,
        visit: &mut Visitor<'_>,
    ) -> Result<()> {
        ensure!(depth <= 200, "Lua function nesting limit exceeded");
        self.string()?;
        self.take(11)?; // Line range, parameter count, vararg flag and stack size.
        let code = self.words()?;
        let mut constants = Vec::new();
        for _ in 0..self.count()? {
            constants.push(match self.byte()? {
                0 => None,
                1 => {
                    self.take(1)?;
                    None
                }
                3 | 19 => {
                    self.take(8)?;
                    None
                }
                4 | 20 => std::str::from_utf8(self.string()?).ok(),
                _ => bail!("Unknown Lua constant type"),
            })
        }
        // Follow only captures of the original _ENV. A local environment
        // or a captured table with its own methods isn't the global API.
        let mut env = (depth == 0).then_some(0);
        for i in 0..self.count()? {
            let stack = self.byte()?;
            let index = self.byte()? as usize;
            if stack == 0 && parent_env == Some(index) {
                env = Some(i)
            }
        }
        for _ in 0..self.count()? {
            self.prototype(depth + 1, env, visit)?
        }
        let lines = self.words()?;
        ensure!(lines.len() == code.len(), "Missing Lua line numbers");
        for _ in 0..self.count()? {
            self.string()?;
            self.take(8)?;
        }
        for _ in 0..self.count()? {
            self.string()?;
        }
        if let Some(env) = env {
            calls(code, lines, &constants, env, visit)?;
        }
        Ok(())
    }
}

fn calls(
    code: &[[u8; 4]],
    lines: &[[u8; 4]],
    constants: &[Option<&str>],
    env: usize,
    visit: &mut Visitor<'_>,
) -> Result<()> {
    // Lua puts each callee in the base register of its argument list.
    // Track direct global loads and simple local copies within a basic block.
    let mut globals = [None; 256];
    let mut keys = [None; 256];
    for (&word, &line) in code.iter().zip(lines) {
        let word = u32::from_ne_bytes(word) as usize;
        let (op, a, b, c) = (word & 63, (word >> 6) & 255, word >> 23, (word >> 14) & 511);
        let constant = |index: usize| constants.get(index).copied().flatten();
        let key = |operand: usize| {
            if operand >= 256 {
                constant(operand - 256)
            } else {
                keys[operand]
            }
        };
        match op {
            0 => {
                // MOVE
                globals[a] = globals[b];
                keys[a] = keys[b];
                continue;
            }
            4 => {
                // LOADNIL
                globals[a..=a + b].fill(None);
                keys[a..=a + b].fill(None);
                continue;
            }
            8 => {
                // SETTABUP
                if a == env
                    && let Some(name) = key(b)
                {
                    visit(name, None)?
                }
                continue;
            }
            9 | 10 | 30..=34 | 38 | 43 | 46 => continue, // No assignment to register A.
            36 | 37 => {
                // CALL, TAILCALL
                if let Some(name) = globals[a] {
                    let at = Some(u32::from_ne_bytes(line) as usize);
                    visit(name, at)?;
                    if matches!(name, "pcall" | "xpcall")
                        && b != 1
                        && let Some(target) = globals.get(a + 1).copied().flatten()
                    {
                        visit(target, at)?;
                    }
                }
                globals[a..].fill(None);
                keys[a..].fill(None);
                continue;
            }
            _ => {}
        }
        globals[a] = if op == 6 && b == env { key(c) } else { None }; // GETTABUP
        keys[a] = if op == 1 { constant(word >> 14) } else { None }; // LOADK for keys beyond RK's 8 bits
    }
    Ok(())
}
