//! Exercise import, byte-for-byte export and a reversible edit using temporary copies.
use anyhow::{Context, Result, ensure};
use cheat_star::compat::Status;
use cheat_star::{Address, Arrange, Record, Table, scan::Kind};
use std::{env, fs, path::PathBuf};

#[derive(Default)]
struct Counts {
    categories: [usize; 5],
    registrations: usize,
    lua_calls: usize,
    lua_skipped: usize,
    graph_targets: usize,
    graph_ambiguous: usize,
    missing_ids: usize,
    linked: usize,
    lua_blocks: usize,
    partial: usize,
    copied: usize,
    configured: usize,
    disk_edits: usize,
    plans: usize,
    with_offsets: usize,
    fixed: usize,
    fixed_custom: usize,
}

fn check(path: &std::path::Path, counts: &mut Counts) -> Result<usize> {
    let mut table = Table::open(path)?;
    let bytes = fs::read(path)?;
    let report = table.compatibility();
    ensure!(report.rows.len() == table.entries.len());
    for (count, status) in counts.categories.iter_mut().zip(Status::ALL) {
        *count += report.count(status);
    }
    for (i, row) in report.rows.iter().enumerate() {
        ensure!(
            matches!(row.status, Status::Standalone | Status::External) == table.watch(i).is_ok(),
            "Inconsistent compatibility for entry {i}"
        );
    }
    ensure!(report.scripts.len() == report.count(Status::Script));
    counts.lua_calls += report.lua.calls.len();
    counts.lua_skipped += report.lua.skipped;
    counts.graph_targets += report.graph.len();
    for (key, links) in &report.graph {
        use cheat_star::compat::{Link, Target};
        counts.graph_ambiguous += usize::from(links.ambiguous(key));
        counts.missing_ids +=
            usize::from(matches!(key, Target::Record(_)) && links.uses.is_empty());
        for link in links.sources.iter().chain(&links.uses) {
            match *link {
                Link::Lua(i) => ensure!(&report.lua.calls[i].target == key),
                Link::Entry(i) => ensure!(i < table.entries.len()),
                Link::Definition(i) => ensure!(links.symbol == Some(i)),
            }
        }
    }
    for call in &report.lua.calls {
        ensure!(report.graph.contains_key(&call.target));
        ensure!(
            call.entry
                .map_or(report.has_lua, |i| report.scripts[&i].lua)
        );
    }
    counts.linked += report.script_dependents();
    let mut declarations = 0;
    for (&index, script) in &report.scripts {
        ensure!(report.rows[index].status == Status::Script);
        counts.lua_blocks += usize::from(script.lua);
        counts.partial += usize::from(script.partial);
        declarations += script.exports.len();
    }
    counts.registrations += declarations;
    for symbol in &report.symbols {
        ensure!(symbol.providers.windows(2).all(|pair| pair[0] < pair[1]));
        for provider in &symbol.providers {
            ensure!(report.scripts[provider].exports.contains_key(&symbol.name));
            declarations -= 1;
        }
        ensure!(symbol.entries.windows(2).all(|pair| pair[0] < pair[1]));
        ensure!(symbol.entries.iter().all(|&i| i < table.entries.len()));
    }
    ensure!(declarations == 0);
    ensure!(
        table.to_xml()?.as_bytes() == bytes,
        "Export changed the original"
    );
    let folder = tempfile::tempdir()?;
    let original = folder.path().join("original.CT");
    table.save_copy(&original)?;
    ensure!(fs::read(&original)? == bytes);
    ensure!(Table::open(&original)?.to_xml()?.as_bytes() == bytes);
    if let Some(i) = table.entries.iter().position(|e| e.description.editable()) {
        let old = table.entries[i].description.value.clone();
        table.entries[i].description.value.push_str(" & <test>");
        ensure!(table.save_copy(&original).is_err());
        ensure!(fs::read(&original)? == bytes);
        let copy = folder.path().join("edited.CT");
        table.save_copy(&copy)?;
        let mut edited = Table::open(&copy)?;
        ensure!(edited.to_xml()? == table.to_xml()?);
        counts.disk_edits += 1;
        ensure!(edited.entries[i].description.value == table.entries[i].description.value);
        ensure!(edited.lua == table.lua && edited.entries.len() == table.entries.len());
        for (a, b) in table.entries.iter().zip(&edited.entries) {
            ensure!(a.script == b.script && a.offsets == b.offsets && a.id == b.id);
        }
        edited.entries[i].description.value = old.clone();
        let restored = Table::parse(edited.to_xml()?)?;
        ensure!(restored.entries[i].description.value == old);
        table.entries[i].description.reset();
    }
    let original_count = table.entries.len();
    let roots: Vec<_> = (0..original_count)
        .filter(|&i| table.entries[i].parent.is_none())
        .collect();
    if !roots.is_empty() {
        let before = table.outline();
        let copies = table.duplicate(&roots)?;
        let duplicated = Table::parse(table.to_xml()?)?;
        ensure!(duplicated.entries.len() == original_count * 2 && duplicated.lua == table.lua);
        for copy in copies {
            let size = duplicated.entries[copy].end - copy;
            for i in copy..copy + size {
                let a = &duplicated.entries[i - size];
                let b = &duplicated.entries[i];
                ensure!(
                    a.id != b.id
                        && a.kind == b.kind
                        && a.custom_type == b.custom_type
                        && a.description.value == b.description.value
                        && a.address.value == b.address.value
                        && a.offsets == b.offsets
                        && a.script == b.script
                        && a.parent.map(|p| p + size) == b.parent
                        && duplicated.watch(i - size).ok() == duplicated.watch(i).ok(),
                    "Copy mismatch at row {i}"
                );
                counts.copied += 1;
            }
        }
        table.restore(before, None)?;
    }
    if let Some(i) =
        (0..original_count).find(|&i| table.entries[i].can_configure() && table.watch(i).is_ok())
    {
        let mut v = table.entries[i].settings().unwrap();
        v.kind = Kind::Utf16;
        v.units = 11;
        v.address = "1000".into();
        v.steps = vec!["8".into(), "-10".into()];
        table.configure(i, v.clone())?;
        let edited = Table::parse(table.to_xml()?)?;
        ensure!(edited.entries[i].settings() == Some(v) && edited.watch(i)? == table.watch(i)?);
        table.entries[i].revert();
        counts.configured += 1;
    }
    ensure!(
        table.to_xml()?.as_bytes() == bytes,
        "Editor undo changed the original"
    );
    let address = Address::parse("1234", Kind::Utf16, 6)?;
    table.append(vec![Record {
        description: "Test <record>".into(),
        address,
    }])?;
    let reopened = Table::parse(table.to_xml()?)?;
    ensure!(reopened.entries.len() == original_count + 1);
    ensure!(reopened.entries[original_count].direct_address() == Some(address));
    ensure!(reopened.lua == table.lua);
    for (a, b) in table.entries.iter().zip(&reopened.entries) {
        ensure!(
            a.id == b.id
                && a.description.value == b.description.value
                && a.kind == b.kind
                && a.custom_type == b.custom_type
                && a.script == b.script
                && a.offsets == b.offsets
                && a.parent == b.parent
        );
    }
    for i in 0..original_count {
        let plan = table.watch(i).ok();
        ensure!(plan == reopened.watch(i).ok(), "Address changed at row {i}");
        if let Some(plan) = plan {
            counts.plans += 1;
            counts.with_offsets += usize::from(!table.entries[i].offsets.is_empty());
            if plan.kind.fixed_decimals().is_some() {
                counts.fixed += 1;
                counts.fixed_custom += usize::from(table.entries[i].custom_type.is_some());
            }
        }
    }
    let before = table.outline();
    let roots: Vec<_> = table
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.parent.is_none())
        .map(|(i, _)| i)
        .collect();
    if roots.len() > 1 {
        ensure!(table.arrange(&[roots[0]], Arrange::Down)?);
    }
    let top: Vec<_> = table
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.parent.is_none())
        .map(|(i, _)| i)
        .collect();
    table.arrange(&top, Arrange::Group)?;
    let organized = Table::parse(table.to_xml()?)?;
    ensure!(organized.entries.len() == original_count + 2 && organized.lua == table.lua);
    for (i, (a, b)) in table.entries.iter().zip(&organized.entries).enumerate() {
        ensure!(
            a.id == b.id
                && a.description.value == b.description.value
                && a.address.value == b.address.value
                && a.kind == b.kind
                && a.custom_type == b.custom_type
                && a.script == b.script
                && a.offsets == b.offsets
                && a.parent == b.parent
                && a.end == b.end
                && a.depth == b.depth
                && table.watch(i).ok() == organized.watch(i).ok(),
            "Grouped row {i} changed during export"
        );
    }
    table.restore(before, None)?;
    table.discard_new(original_count);
    ensure!(
        table.to_xml()?.as_bytes() == bytes,
        "Undo did not restore original bytes"
    );
    Ok(original_count)
}
fn main() -> Result<()> {
    let mut files = 0;
    let mut total = 0;
    let mut counts = Counts::default();
    for path in env::args_os().skip(1).map(PathBuf::from) {
        let count = check(&path, &mut counts).with_context(|| path.display().to_string())?;
        println!("{count:5}  {}", path.display());
        files += 1;
        total += count;
    }
    ensure!(files > 0, "Provide one or more .CT files");
    ensure!(counts.categories.iter().sum::<usize>() == total);
    for (status, count) in Status::ALL.into_iter().zip(counts.categories) {
        println!("{count:5}  {}", status.label());
    }
    println!(
        "{} AA declarations, {} potential dependent entries, {} scripts with Lua, {} partial indexes.",
        counts.registrations, counts.linked, counts.lua_blocks, counts.partial
    );
    println!(
        "{} literal Lua calls, {} skipped arguments. {} graph targets, {} ambiguous, {} missing IDs.",
        counts.lua_calls,
        counts.lua_skipped,
        counts.graph_targets,
        counts.graph_ambiguous,
        counts.missing_ids
    );
    println!(
        "{} temporary edits reopened with overwrite refusal verified.",
        counts.disk_edits
    );
    println!("{files} tables, {total} entries. Grouping and undo verified.");
    println!(
        "{} entries duplicated, {} tables with a type and pointer edit verified.",
        counts.copied, counts.configured
    );
    println!(
        "{} address expressions parsed, including {} rows with XML offsets. No live reads.",
        counts.plans, counts.with_offsets
    );
    println!(
        "{} fixed-point entries ({} native, {} custom).",
        counts.fixed,
        counts.fixed - counts.fixed_custom,
        counts.fixed_custom
    );
    Ok(())
}
