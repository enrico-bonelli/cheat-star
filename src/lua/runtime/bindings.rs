//! XML actions are selected by stable record slot, never by display order.
use super::{DisplayMode, Kind, MemoryImage};
use crate::record::{Hotkey, Layout};
use anyhow::{Context, Result, ensure};

pub(super) fn validate(
    bindings: &[Hotkey],
    script: bool,
    simulate: bool,
    layout: Option<Layout>,
) -> Result<()> {
    ensure!(!bindings.is_empty(), "No XML hotkeys");
    for binding in bindings {
        ensure!(
            !binding.keys.is_empty()
                && binding
                    .keys
                    .iter()
                    .enumerate()
                    .all(|(i, k)| !binding.keys[..i].contains(k)),
            "Invalid XML key combination"
        );
        match binding.action {
            Some(0 | 3 | 4) => ensure!(script, "Activation requires a Lua script"),
            Some(5..=7) => {
                ensure!(
                    simulate,
                    "Value hotkeys require --memory and --simulate-writes"
                );
                ensure!(!script, "Cannot write a script record");
                let layout = layout.context("Missing numeric layout")?;
                numeric(layout)?;
                operand(binding, layout)?;
            }
            _ => anyhow::bail!("Unsupported XML hotkey action"),
        }
    }
    Ok(())
}

fn numeric(layout: Layout) -> Result<()> {
    ensure!(
        !layout.kind.text() && layout.kind.fixed_decimals().is_none(),
        "Expected an integer or float hotkey target"
    );
    ensure!(
        layout.display != DisplayMode::Hex || !matches!(layout.kind, Kind::F32 | Kind::F64),
        "Hexadecimal float hotkeys are unsupported"
    );
    Ok(())
}

fn operand(binding: &Hotkey, layout: Layout) -> Result<String> {
    let value = binding.value.trim();
    let number = if layout.display == DisplayMode::Hex {
        let hex = value
            .strip_prefix("0x")
            .or_else(|| value.strip_prefix('$'))
            .unwrap_or(value);
        i128::from_str_radix(hex, 16)?.to_string()
    } else {
        value.to_owned()
    };
    if binding.action == Some(5) {
        layout.kind.encode(&number)?;
    } else if matches!(layout.kind, Kind::F32 | Kind::F64) {
        ensure!(
            number.parse::<f64>()?.is_finite(),
            "Invalid hotkey increment"
        );
    } else {
        number.parse::<i128>()?;
    }
    Ok(number)
}

pub(super) fn encode(
    binding: &Hotkey,
    layout: Layout,
    memory: &MemoryImage,
    at: u64,
) -> Result<Vec<u8>> {
    numeric(layout)?;
    let value = operand(binding, layout)?;
    let kind = layout.kind;
    if binding.action == Some(5) {
        return kind.encode(&value);
    }
    let bytes = memory
        .bytes(at, kind.width())
        .context("Missing hotkey value")?;
    let old = kind.format(bytes);
    let add = binding.action == Some(6);
    let next = if matches!(kind, Kind::F32 | Kind::F64) {
        let x = old.parse::<f64>()?;
        let delta = value.parse::<f64>()?;
        (if add { x + delta } else { x - delta }).to_string()
    } else {
        let x = old.parse::<i128>()?;
        let delta = value.parse::<i128>()?;
        (if add {
            x.checked_add(delta)
        } else {
            x.checked_sub(delta)
        })
        .context("Hotkey arithmetic overflow")?
        .to_string()
    };
    kind.encode(&next)
}
