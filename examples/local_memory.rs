//! Exercise local data models without running Lua or touching process memory.
use anyhow::{Context, Result, ensure};
use cheat_star::{Table, compat::plan::LocalModel};
use serde::Serialize;

#[derive(Default, Serialize)]
struct Totals {
    tables: usize,
    ready: usize,
    rejected: usize,
    verified_exports: usize,
}

fn main() -> Result<()> {
    let mut totals = Totals::default();
    for file in std::env::args_os().skip(1) {
        let table = Table::open(std::path::Path::new(&file))?;
        let aa = table.check_aa()?;
        totals.tables += 1;
        for row in table.check_mixed()?.records {
            let Some(model) = row.local_model else {
                continue;
            };
            let LocalModel::Ready(layout) = model else {
                totals.rejected += 1;
                continue;
            };
            let record = aa
                .records
                .binary_search_by_key(&row.entry, |r| r.entry)
                .ok()
                .map(|i| &aa.records[i])
                .context("Missing AA record")?;
            let reference = layout.activate();
            let mut copy = layout.activate();
            // The AA inventory supplies the names independently of the model.
            for name in record.exports.keys() {
                let initial = reference.read(name, 0, 1).context("Missing local export")?[0];
                let changed = initial ^ 0xff;
                copy.write(name, 0, &[changed])
                    .context("Inaccessible local export")?;
                ensure!(
                    copy.read(name, 0, 1) == Some(&[changed][..]),
                    "Local write failed"
                );
                ensure!(
                    reference.read(name, 0, 1) == Some(&[initial][..]),
                    "Shared storage"
                );
            }
            copy.release();
            let fresh = layout.activate();
            for name in record.exports.keys() {
                ensure!(copy.read(name, 0, 1).is_none(), "Export survived release");
                ensure!(
                    fresh.read(name, 0, 1) == reference.read(name, 0, 1),
                    "Stale data"
                );
                totals.verified_exports += 1;
            }
            totals.ready += 1;
        }
    }
    ensure!(totals.tables != 0, "Expected one or more table paths");
    println!("{}", serde_json::to_string_pretty(&totals)?);
    Ok(())
}
