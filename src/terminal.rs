//! One JSON command and one answer per line. A failed operation never commits
//! a replacement snapshot or changes the open document.
use anyhow::{Context, Result, ensure};
use cheat_star::{
    Table,
    scan::{Filter, Kind, Matches, MemoryImage, Process, Progress, Request, Session, Snapshot},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::PathBuf,
};

enum Target {
    Image(MemoryImage),
    Linux(Session),
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Open {
        path: PathBuf,
    },
    First {
        kind: Kind,
        value: Option<String>,
        high: Option<String>,
    },
    Next {
        filter: String,
        value: Option<String>,
        high: Option<String>,
    },
    Query {
        request: Request,
        #[serde(default)]
        refine: bool,
    },
    Add {
        row: usize,
        name: String,
    },
    Watch {
        entry: usize,
    },
    Save {
        path: PathBuf,
    },
    Disconnect,
    Quit,
}
#[derive(Default)]
struct State {
    target: Option<Target>,
    table: Option<Table>,
    snapshot: Option<Snapshot>,
    matches: Option<Matches>,
}
impl State {
    fn run(&mut self, cmd: Command) -> Result<Value> {
        use Command::*;
        let progress = Progress::default();
        let data = self.target.as_ref();
        let target = || data.context("Disconnected");
        let context = match data {
            Some(Target::Linux(_)) => "linux",
            Some(Target::Image(_)) => "image",
            None => "disconnected",
        };
        let scan = |before, filter| match target()? {
            Target::Linux(s) => s.run(before, filter, &progress),
            Target::Image(m) => m.scan(before, filter, &progress, 512),
        };
        let document = || self.table.as_ref().context("No open table");
        let snapshot = match cmd {
            Open { path } => {
                ensure!(
                    !self.table.as_ref().is_some_and(Table::changed),
                    "Unsaved changes"
                );
                let t = Table::open(&path)?;
                let n = t.entries.len();
                self.table = Some(t);
                return Ok(json!({"entries":n}));
            }
            First { kind, value, high } => {
                let filter = match (value, high) {
                    (Some(lo), Some(hi)) => Filter::between(kind, &lo, &hi)?,
                    (Some(lo), None) => Filter::exact(kind, &lo)?,
                    (None, None) => Filter::Unknown(kind),
                    _ => anyhow::bail!("Missing lower bound"),
                };
                scan(None, filter)?
            }
            Next {
                filter,
                value,
                high,
            } => {
                let prior = self.snapshot.as_ref().context("Run first")?;
                let kind = prior.kind();
                let filter = match filter.as_str() {
                    "exact" => Filter::exact(kind, &value.context("Missing value")?)?,
                    "between" => Filter::between(
                        kind,
                        &value.context("Missing value")?,
                        &high.context("Missing upper bound")?,
                    )?,
                    "changed" => Filter::Changed,
                    "unchanged" => Filter::Unchanged,
                    "increased" => Filter::Increased,
                    "decreased" => Filter::Decreased,
                    _ => anyhow::bail!("Unknown filter"),
                };
                scan(Some(prior), filter)?
            }
            Query { request, refine } => {
                let before = if refine {
                    Some(self.matches.as_ref().context("Run query first")?)
                } else {
                    None
                };
                let hits = match target()? {
                    Target::Image(m) => m.query(request, before, &progress)?,
                    Target::Linux(s) => s.query(request, before, &progress)?,
                };
                let response = json!({"context":context,"count":hits.rows.len(),"matches":hits.rows.iter().take(256).collect::<Vec<_>>()});
                self.snapshot = None;
                self.matches = Some(hits);
                return Ok(response);
            }
            Add { row, name } => {
                if let Target::Linux(s) = target()? {
                    s.process().check()?;
                }
                let hit = self
                    .snapshot
                    .as_ref()
                    .context("Run first")?
                    .record(row, name)
                    .context("Unknown row")?;
                let entry = self
                    .table
                    .get_or_insert_with(Table::empty)
                    .append(vec![hit])?;
                return Ok(json!({"entry":entry}));
            }
            Watch { entry } => {
                let plan = document()?.watch(entry)?;
                let reading = match target()? {
                    Target::Image(m) => m.observe(&[&plan], &Default::default()),
                    Target::Linux(s) => s.observe(&[&plan], &Default::default())?,
                }
                .remove(0)?;
                return Ok(
                    json!({"context":context,"address":reading.location,"value":reading.value}),
                );
            }
            Save { path } => {
                self.table = Some(document()?.save_copy(&path)?);
                return Ok(json!({"saved":true}));
            }
            Disconnect => {
                self.target = None;
                self.snapshot = None;
                self.matches = None;
                return Ok(json!({"context":"disconnected"}));
            }
            Quit => return Ok(json!({"quit":true})),
        };
        let rows: Vec<_> = snapshot
            .hits()
            .iter()
            .take(256)
            .enumerate()
            .map(|(i, h)| {
                let (previous, value) = snapshot.display(i);
                json!({"address":h.address,"previous":previous,"value":value})
            })
            .collect();
        let answer = json!({"context":context,"count":snapshot.count(),"rows":rows,"lost":snapshot.lost,"skipped":snapshot.skipped_bytes});
        self.matches = None;
        self.snapshot = Some(snapshot);
        Ok(answer)
    }
}
pub fn session(mode: &str, arg: PathBuf) -> Result<()> {
    let target = match mode {
        "--image" => Target::Image(MemoryImage::open(&arg)?),
        "--pid" => Target::Linux(
            Process::by_pid(arg.to_str().context("Expected PID")?.parse()?)?.attach()?,
        ),
        _ => anyhow::bail!("Expected --pid PID or --image IMAGE.json"),
    };
    let mut state = State {
        target: Some(target),
        ..Default::default()
    };
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    loop {
        let mut line = vec![];
        if input.by_ref().take(65537).read_until(b'\n', &mut line)? == 0 {
            break;
        }
        ensure!(line.len() <= 65536, "Command exceeds 64 KiB");
        let cmd = serde_json::from_slice::<Command>(&line);
        let done = matches!(cmd, Ok(Command::Quit));
        let result = cmd.map_err(anyhow::Error::from).and_then(|c| state.run(c));
        let reply = result.unwrap_or_else(|e| json!({"error":format!("{e:#}")}));
        writeln!(out, "{reply}")?;
        out.flush()?;
        if done {
            break;
        }
    }
    Ok(())
}
