//! A path-only library. The searchable index lives only while the dialog is open.
mod comparison;
mod ui;

use super::{Settings, paths, read_json, write_json};
use anyhow::{Context, Result, ensure};
use cheat_star::{MAX_BYTES, Table, compat::Status};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

const MAX_JSON: u64 = 4 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const INDEX_BUDGET: usize = 32 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Catalog {
    version: u8,
    #[serde(with = "paths")]
    files: Vec<PathBuf>,
    #[serde(with = "paths")]
    favorites: Vec<PathBuf>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            version: 1,
            files: Vec::new(),
            favorites: Vec::new(),
        }
    }
}

impl Catalog {
    fn load(path: &Path) -> Result<Self> {
        let mut data: Self = read_json(path, MAX_JSON)?;
        ensure!(data.version == 1, "Unknown library format");
        data.files.sort();
        data.files.dedup();
        data.favorites.sort();
        data.favorites.dedup();
        ensure!(
            data.files.len() <= MAX_FILES && data.files.iter().all(|p| p.is_absolute()),
            "Invalid library paths"
        );
        ensure!(
            data.favorites
                .iter()
                .all(|p| data.files.binary_search(p).is_ok()),
            "Invalid favorite"
        );
        Ok(data)
    }

    fn import(&mut self, files: Vec<PathBuf>) -> Result<()> {
        for file in files {
            self.files.push(std::path::absolute(file)?);
        }
        self.files.sort();
        self.files.dedup();
        ensure!(
            self.files.len() <= MAX_FILES,
            "Library limit: {MAX_FILES} files"
        );
        Ok(())
    }

    fn favorite(&self, path: &PathBuf) -> bool {
        self.favorites.binary_search(path).is_ok()
    }
}

fn discover(root: PathBuf) -> Result<Vec<PathBuf>> {
    let mut dirs = vec![root];
    let mut files = Vec::new();
    let mut visited = 0;
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).with_context(|| dir.display().to_string())? {
            let entry = entry?;
            visited += 1;
            ensure!(visited <= 100_000, "Folder too large");
            let ty = entry.file_type()?;
            if ty.is_dir() {
                dirs.push(entry.path());
            } else if ty.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("ct"))
            {
                files.push(entry.path());
                ensure!(files.len() <= MAX_FILES, "Too many tables");
            }
        }
    }
    Ok(files)
}

type Fingerprint = [u8; 32];

struct Summary {
    counts: [usize; 5],
    lua: bool,
    terms: String,
    titles: String,
    partial: bool,
}

impl Summary {
    fn matching_entries<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a str> {
        let term = query.trim().to_lowercase();
        self.terms
            .split_terminator('\0')
            .zip(self.titles.split_terminator('\0'))
            .filter_map(move |(fields, title)| {
                (!term.is_empty() && fields.contains(&term)).then_some(title)
            })
    }

    fn analyze(table: Table, remaining: &mut usize) -> Self {
        let report = table.compatibility();
        let counts = Status::ALL.map(|status| report.count(status));
        let limit = (*remaining).min(512 * 1024);
        // XML fields cannot contain NUL. Keep the two streams in the same row order.
        let mut terms = String::new();
        let mut titles = String::new();
        let mut partial = false;
        for row in &table.entries {
            let start = terms.len();
            for field in [
                row.description.value.as_str(),
                &row.kind,
                row.custom_type.as_deref().unwrap_or_default(),
                &row.address.value,
                &row.id,
            ] {
                if field.len() > limit.saturating_sub(terms.len() + titles.len()) {
                    partial = true;
                    break;
                }
                terms.push_str(&field.to_lowercase());
                terms.push('\n');
            }
            if partial
                || terms.len() + titles.len() + row.id.len() + row.description.value.len() + 5
                    > limit
            {
                partial = true;
                terms.truncate(start);
                break;
            }
            terms.push('\0');
            titles.push('#');
            titles.push_str(&row.id);
            titles.push_str("  ");
            titles.push_str(&row.description.value);
            titles.push('\0');
        }
        *remaining -= terms.len() + titles.len();
        Self {
            counts,
            lua: report.has_lua || report.scripts.values().any(|s| s.lua),
            terms,
            titles,
            partial,
        }
    }
}

struct Row {
    path: PathBuf,
    projects: Vec<String>,
    key: String,
    hash: Option<Fingerprint>,
    summary: Option<Result<Summary, String>>,
}

impl Row {
    fn new(path: PathBuf, projects: Vec<String>) -> Self {
        let key = format!("{}\n{}", path.display(), projects.join("\n")).to_lowercase();
        Self {
            path,
            projects,
            key,
            hash: None,
            summary: None,
        }
    }

    fn matches(&self, term: &str) -> bool {
        self.key.contains(term) || matches!(&self.summary,Some(Ok(s)) if s.terms.contains(term))
    }
}

fn analyze(path: &Path, remaining: &mut usize, hash: &mut Option<Fingerprint>) -> Result<Summary> {
    let metadata = fs::metadata(path)?;
    ensure!(metadata.is_file(), "Expected a regular file");
    ensure!(metadata.len() <= MAX_BYTES as u64, "File exceeds 64 MiB");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_BYTES, "File exceeds 64 MiB");
    *hash = Some(Sha256::digest(&bytes).into());
    let source = String::from_utf8(bytes).context("Expected a UTF-8 XML table")?;
    Ok(Summary::analyze(Table::parse(source)?, remaining))
}

enum Event {
    Files(Result<Vec<PathBuf>>),
    Report(usize, Option<Fingerprint>, Result<Summary, String>),
    Done,
}

#[derive(Default, PartialEq, Eq, Copy, Clone, Debug)]
enum Filter {
    #[default]
    All,
    Favorites,
    Duplicates,
    Errors,
}

#[derive(Default)]
pub(crate) struct Dialog {
    path: Option<PathBuf>,
    catalog: Catalog,
    links: BTreeMap<PathBuf, Vec<String>>,
    rows: Vec<Row>,
    comparison: Option<comparison::View>,
    groups: BTreeMap<Fingerprint, Vec<usize>>,
    task: Option<Receiver<Event>>,
    completed: usize,
    selected: Option<usize>,
    query: String,
    filter: Filter,
    focus: bool,
    message: Option<String>,
    read_error: Option<String>,
}

impl Dialog {
    pub(crate) fn new(settings: &Settings) -> Self {
        let path = settings
            .path
            .as_ref()
            .map(|p| p.with_file_name("library.json"));
        let mut dialog = Self {
            path,
            links: settings.projects.library_links(),
            focus: true,
            ..Default::default()
        };
        if let Some(path) = &dialog.path {
            match Catalog::load(path) {
                Ok(data) => dialog.catalog = data,
                Err(err) => dialog.read_error = Some(format!("{} — {err:#}", path.display())),
            }
        }
        dialog.refresh();
        dialog
    }

    // Work on a copy so a failed atomic write cannot leave phantom changes in the UI.
    fn edit(&mut self, change: impl FnOnce(&mut Catalog) -> Result<()>) -> Result<()> {
        ensure!(
            self.read_error.is_none(),
            "Cannot modify an unreadable catalog"
        );
        let mut copy = self.catalog.clone();
        change(&mut copy)?;
        if let Some(path) = &self.path {
            write_json(&copy, path, MAX_JSON)?;
        }
        self.catalog = copy;
        Ok(())
    }

    fn add(&mut self, files: Vec<PathBuf>) -> Result<()> {
        if files.is_empty() {
            self.message = Some(crate::desktop::i18n::tr("No .CT files found.").into());
            return Ok(());
        }
        let first = std::path::absolute(&files[0])?;
        self.edit(|c| c.import(files))?;
        self.query.clear();
        self.filter = Filter::All;
        self.refresh();
        self.selected = self.rows.iter().position(|row| row.path == first);
        Ok(())
    }

    fn toggle(&mut self, i: usize) -> Result<()> {
        let path = self.rows[i].path.clone();
        self.edit(|c| {
            if c.favorite(&path) {
                c.favorites.retain(|p| p != &path);
            } else {
                c.import(vec![path.clone()])?;
                c.favorites.push(path);
                c.favorites.sort();
            }
            Ok(())
        })
    }

    fn remove(&mut self, i: usize) -> Result<()> {
        let path = self.rows[i].path.clone();
        self.edit(|c| {
            c.favorites.retain(|p| p != &path);
            c.files.retain(|p| p != &path);
            Ok(())
        })?;
        self.refresh();
        Ok(())
    }

    fn refresh(&mut self) {
        let current = self
            .selected
            .and_then(|i| self.rows.get(i))
            .map(|r| r.path.clone());
        let paths: BTreeSet<_> = self
            .catalog
            .files
            .iter()
            .chain(self.links.keys())
            .cloned()
            .collect();
        self.rows = paths
            .into_iter()
            .map(|p| {
                let projects = self.links.get(&p).cloned().unwrap_or_default();
                Row::new(p, projects)
            })
            .collect();
        self.rows
            .sort_by_cached_key(|r| crate::desktop::filename(&r.path).to_lowercase());
        self.selected = current.and_then(|path| self.rows.iter().position(|r| r.path == path));
        self.completed = 0;
        self.groups.clear();
        self.message = None;
        self.task = None;
        if self.rows.is_empty() {
            return;
        }
        let files: Vec<_> = self.rows.iter().map(|r| r.path.clone()).collect();
        self.spawn(move |sender| {
            let mut remaining = INDEX_BUDGET;
            for (i, path) in files.iter().enumerate() {
                let mut hash = None;
                let report = analyze(path, &mut remaining, &mut hash).map_err(|e| format!("{e:#}"));
                // Closing or refreshing drops the receiver and ends this batch.
                if sender.send(Event::Report(i, hash, report)).is_err() {
                    return;
                }
            }
        });
    }

    fn spawn(&mut self, work: impl FnOnce(&mpsc::SyncSender<Event>) + Send + 'static) {
        let (sender, receiver) = mpsc::sync_channel(16);
        match thread::Builder::new()
            .name("table-library".into())
            .spawn(move || {
                work(&sender);
                let _ = sender.send(Event::Done);
            }) {
            Ok(_) => self.task = Some(receiver),
            Err(err) => self.message = Some(err.to_string()),
        }
    }

    fn folder(&mut self, path: PathBuf) {
        self.spawn(move |sender| {
            let _ = sender.send(Event::Files(discover(path)));
        });
    }

    fn poll(&mut self) {
        while let Some(task) = &self.task {
            match task.try_recv() {
                Ok(Event::Files(result)) => {
                    self.task = None;
                    if let Err(e) = result.and_then(|files| self.add(files)) {
                        self.message = Some(format!("{e:#}"));
                    }
                    break;
                }
                Ok(Event::Report(i, hash, summary)) => {
                    self.rows[i].summary = Some(summary);
                    self.rows[i].hash = hash;
                    if let Some(hash) = hash {
                        self.groups.entry(hash).or_default().push(i);
                    }
                    self.completed += 1;
                }
                Ok(Event::Done) => self.task = None,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.task = None;
                    self.message = Some(crate::desktop::i18n::tr("Analysis interrupted.").into());
                }
            }
        }
    }

    fn copies(&self, i: usize) -> &[usize] {
        self.rows[i]
            .hash
            .and_then(|h| self.groups.get(&h))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn visible(&self) -> Vec<usize> {
        let term = self.query.trim().to_lowercase();
        let mut shown: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let keep = match self.filter {
                    Filter::All => true,
                    Filter::Favorites => self.catalog.favorite(&row.path),
                    Filter::Duplicates => self.copies(i).len() > 1,
                    Filter::Errors => matches!(row.summary, Some(Err(_))),
                };
                (keep && row.matches(&term)).then_some(i)
            })
            .collect();
        if self.filter == Filter::Duplicates {
            shown.sort_by_key(|i| self.rows[*i].hash);
        }
        shown
    }
}

#[cfg(test)]
mod tests;
