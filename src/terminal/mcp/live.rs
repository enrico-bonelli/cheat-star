//! Tools that change the running game. Only used with `--allow-write`.
use super::{MAX_ROWS, Server, What, module_place, page, shorten, text_part};
use anyhow::{Context, Result, bail, ensure};
use cheat_star::{
    Address, Table,
    compat::{Script, repair::VersionCheck, run_aa_record_session},
    lua::{self, FnUiBridge, PersistentLiveLua, UiAnswer, UiPrompt},
    scan::{
        Freezer, WritePolicy,
        mono::{Mono, MonoImage},
    },
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

const POLICY: WritePolicy = WritePolicy::CodePatch;
const MAX_LOG: usize = 100;

type Log = Arc<Mutex<Vec<String>>>;

fn lock(log: &Log) -> MutexGuard<'_, Vec<String>> {
    log.lock().unwrap_or_else(|e| e.into_inner())
}

/// The Lua engine with the table it was started with.
struct Engine {
    lua: PersistentLiveLua,
    table: Table,
}

/// What the agent has changed in the game.
#[derive(Default)]
pub(super) struct Live {
    /// Keys of active entries, in the order of their activation.
    active: Vec<usize>,
    engine: Option<Engine>,
    log: Log,
}

impl Live {
    pub fn is_active(&self, key: usize) -> bool {
        self.active.contains(&key)
    }

    pub fn set_active(&mut self, keys: Vec<usize>) {
        self.active = keys;
    }

    pub fn any_active(&self) -> bool {
        !self.active.is_empty()
    }

    /// The process is gone, and everything done to it.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// Collect what timers of scripts did in the meantime.
    pub fn update(&mut self) {
        let Some(engine) = &self.engine else { return };
        let mut log = lock(&self.log);
        for report in engine.lua.take_auto_timer_reports() {
            log.extend(report.output);
            log.extend(report.errors);
        }
        let surplus = log.len().saturating_sub(MAX_LOG);
        log.drain(..surplus);
        // Scripts can switch other records.
        for (index, on) in engine.lua.take_entry_changes() {
            let Some(entry) = engine.table.entries.get(index) else {
                continue;
            };
            self.active.retain(|k| *k != entry.key());
            if on {
                self.active.push(entry.key());
            }
        }
    }

    /// Stop the engine with its timers. Scripts must not be active any more.
    pub fn stop_engine(&mut self) {
        self.engine = None;
    }

    pub fn messages(&mut self) -> Vec<String> {
        self.update();
        std::mem::take(&mut lock(&self.log))
    }
}

/// Answer questions of scripts, since nobody sees a window.
fn answer(prompt: UiPrompt, log: &Log) -> Option<UiAnswer> {
    let (note, answer) = match prompt {
        UiPrompt::InputQuery {
            caption,
            prompt,
            default_value,
        } => (
            format!("The script asked “{caption}: {prompt}” and got its default “{default_value}”"),
            Some(UiAnswer::Input(Some(default_value))),
        ),
        UiPrompt::MessageDialog {
            message, buttons, ..
        } if buttons.len() < 2 => (
            format!("The script showed: {message}"),
            Some(UiAnswer::Message(buttons.into_iter().next())),
        ),
        UiPrompt::MessageDialog { message, .. } => (
            format!("The script asked “{message}”, which was cancelled"),
            None,
        ),
        UiPrompt::SelectionList { caption, .. } => (
            format!("The script offered a choice “{caption}”, which was cancelled"),
            None,
        ),
        UiPrompt::ReadClipboard => ("The script read an empty clipboard".into(), None),
        UiPrompt::WriteClipboard(text) => {
            (format!("The script copied: {text}"), Some(UiAnswer::Ack))
        }
    };
    lock(log).push(note);
    answer
}

fn toggleable(table: &Table, index: usize) -> bool {
    let entry = &table.entries[index];
    entry.script.is_some() || entry.options().activate_children || entry.options().hide_children
}

/// The entry and the children that its options switch with it.
fn steps(table: &Table, live: &Live, index: usize, enable: bool, out: &mut Vec<usize>) {
    let entry = &table.entries[index];
    let children = (index + 1..entry.end)
        .filter(|&i| table.entries[i].parent == Some(index) && toggleable(table, i));
    if enable {
        if !live.is_active(entry.key()) {
            out.push(index);
        }
        if entry.options().activate_children {
            children.for_each(|i| steps(table, live, i, enable, out));
        }
    } else {
        if entry.options().deactivate_children {
            children
                .rev()
                .for_each(|i| steps(table, live, i, enable, out));
        }
        if live.is_active(entry.key()) {
            out.push(index);
        }
    }
}

impl Server {
    fn run_step(&mut self, index: usize, enable: bool) -> Result<()> {
        let table = self.state.table.as_ref().context("No table is open")?;
        let entry = table.entries.get(index).context("Missing entry")?;
        let (key, session) = (entry.key(), self.game()?.clone());
        let Some(script) = entry.script.clone() else {
            return Ok(());
        };
        let table_lua = table.lua.is_some() || !table.lua_tabs().is_empty();
        if !Script::has_lua(&script) && !table_lua {
            let before: BTreeSet<String> = self.state.symbols.keys().cloned().collect();
            let symbols = &mut self.state.symbols;
            run_aa_record_session(&session, key, &script, enable, POLICY, symbols)?;
            if let Some(engine) = &self.live.engine {
                let removed: Vec<String> = before
                    .into_iter()
                    .filter(|name| !symbols.contains_key(name))
                    .collect();
                engine.lua.sync_symbol_changes(symbols, &removed)?;
            }
            return Ok(());
        }
        // The engine works on the table as it was when it started.
        let known = |engine: &Engine| {
            engine.table.lua == table.lua
                && engine
                    .table
                    .entries
                    .iter()
                    .any(|e| e.key() == key && e.script.as_ref() == Some(&script))
        };
        if !self.live.engine.as_ref().is_some_and(known) {
            ensure!(
                self.live.engine.is_none() || !self.live.any_active(),
                "This script is new or changed since other scripts with Lua were activated. Deactivate those first"
            );
            self.live.engine = None;
            let log = Arc::clone(&self.live.log);
            let engine = PersistentLiveLua::start(
                table.clone(),
                Arc::clone(&session),
                POLICY,
                super::super::lua_timeout()?,
                Some(Arc::new(FnUiBridge(move |prompt| answer(prompt, &log)))),
            )?;
            let _ = engine.enable_auto_timers(Duration::from_millis(50), || {});
            lock(&self.live.log).extend(engine.init_output().iter().cloned());
            for (name, &address) in engine.init_symbols() {
                self.state.symbols.entry(name.clone()).or_insert(address);
            }
            self.live.engine = Some(Engine {
                lua: engine,
                table: table.clone(),
            });
        }
        let engine = self.live.engine.as_ref().expect("started above");
        let mut entries = engine.table.entries.iter();
        let place = entries
            .position(|e| e.key() == key)
            .context("Missing entry")?;
        let report = engine
            .lua
            .execute_entry(place, enable, &self.state.symbols)?;
        lock(&self.live.log).extend(report.output);
        self.state.symbols = report.symbols;
        match report.error {
            Some(error) => bail!("{error}"),
            None => Ok(()),
        }
    }

    fn step(&mut self, index: usize, enable: bool) -> Result<()> {
        let table = self.state.table.as_ref().context("No table is open")?;
        let key = table.entries.get(index).context("Missing entry")?.key();
        let done = self.run_step(index, enable);
        self.live.update();
        if done.is_ok() {
            self.live.active.retain(|k| *k != key);
            if enable {
                self.live.active.push(key);
            }
        }
        if let Some(freezer) = &self.state.freezer {
            freezer.set_symbols(self.state.symbols.clone());
        }
        done
    }

    /// Entries that scripts have switched on, by their place in the table.
    pub(super) fn active_entries(&self) -> Vec<usize> {
        let entries = self.state.table.iter().flat_map(|t| &t.entries);
        entries
            .enumerate()
            .filter(|(_, e)| self.live.is_active(e.key()))
            .map(|(i, _)| i)
            .collect()
    }

    pub(super) fn switch(&mut self, index: usize, enable: bool, force: bool) -> Result<Value> {
        let session = self.game()?.clone();
        let table = self.state.table.as_ref().context("No table is open")?;
        ensure!(index < table.entries.len(), "Missing entry");
        ensure!(toggleable(table, index), "This entry has no script");
        if let Some(host) = &self.host {
            let key = table.entries[index].key();
            let on = self.live.is_active(key);
            ensure!(
                on != enable,
                "Already {}",
                if on { "active" } else { "inactive" }
            );
            let done = host.switch(key, enable, force, self.seen)?;
            self.seen = done.seen;
            self.live.set_active(done.active);
            return Ok(json!({"active_entries":self.active_entries(),"messages":done.messages}));
        }
        let mut todo = Vec::new();
        steps(table, &self.live, index, enable, &mut todo);
        ensure!(
            !todo.is_empty(),
            "Already {}",
            if enable { "active" } else { "inactive" }
        );
        if enable && !force {
            let scripts = || {
                todo.iter()
                    .filter_map(|&i| table.entries[i].script.as_deref())
            };
            // Without an answer about the game's modules, scripts still run.
            if let Ok(check) = VersionCheck::new(&*session, scripts()) {
                for script in scripts() {
                    if let Some(first) = check.mismatches(script).first() {
                        bail!(
                            "Not activated, because the script seems made for another version of the game. At {} it expects {}, but the game has {}. Try repair_table",
                            first.address,
                            first.expected,
                            first.found
                        );
                    }
                }
            }
        }
        let mut done = Vec::new();
        for &i in &todo {
            let Err(err) = self.step(i, enable) else {
                done.push(i);
                continue;
            };
            let mut err = err.context(format!("Entry {i}"));
            if enable {
                for &i in done.iter().rev() {
                    if let Err(undo) = self.step(i, false) {
                        err = err.context(format!("Entry {i} is still active: {undo:#}"));
                    }
                }
            }
            return Err(err);
        }
        Ok(json!({"active_entries":self.active_entries(),"messages":self.live.messages()}))
    }

    /// Leave the game as it was, apart from single values that were written.
    pub(super) fn restore_game(&mut self) {
        // A watch holds the threads that scripts may have to stop.
        self.stop_watching();
        if let Some(freezer) = self.state.freezer.take() {
            freezer.stop();
        }
        let Ok(session) = self.game().cloned() else {
            return self.live.forget();
        };
        self.live.update();
        for key in self.live.active.clone().into_iter().rev() {
            let entries = self.state.table.iter().flat_map(|t| &t.entries);
            let index = entries.into_iter().position(|e| e.key() == key);
            if let Some(index) = index
                && let Err(err) = self.step(index, false)
            {
                eprintln!("Entry {index} is still active in the game: {err:#}");
            }
        }
        // Scripts and run_lua can change it too.
        if session.is_writable()
            && session.speed().is_ok_and(|speed| speed != 1.)
            && let Err(err) = session.set_speed_with_policy(1., POLICY)
        {
            eprintln!("The speed of the game is not normal: {err:#}");
        }
        self.live.forget();
    }

    pub(super) fn freeze(&mut self, index: usize, value: Option<String>) -> Result<Value> {
        let session = self.game()?.clone();
        let table = self.state.table.as_ref().context("No table is open")?;
        let key = table.entries.get(index).context("Missing entry")?.key();
        let plan = table.watch(index)?;
        let value = match value {
            Some(value) => value,
            None => {
                let now = session.observe(&[&plan], &self.state.symbols)?.remove(0)?;
                now.editable
            }
        };
        if let Some(host) = &self.host {
            let frozen_at = value.clone();
            host.change(What::Freeze { key, value })?;
            return Ok(json!({"entry":index,"frozen_at":frozen_at}));
        }
        let failed = |f: &Freezer| f.status().fatal.is_some();
        if self.state.freezer.as_ref().is_some_and(failed)
            && let Some(old) = self.state.freezer.take()
        {
            old.stop();
        }
        if self.state.freezer.is_none() {
            let freezer = Freezer::new(session, Freezer::DEFAULT_INTERVAL)?;
            freezer.set_symbols(self.state.symbols.clone());
            self.state.freezer = Some(freezer);
        }
        let freezer = self.state.freezer.as_ref().expect("created above");
        freezer.set(key, plan, value.clone())?;
        Ok(json!({"entry":index,"frozen_at":value}))
    }

    pub(super) fn unfreeze(&mut self, index: Option<usize>) -> Result<Value> {
        if let Some(host) = &self.host {
            let table = self.state.table.as_ref().context("No table is open")?;
            let key = match index {
                Some(index) => Some(table.entries.get(index).context("Missing entry")?.key()),
                None => None,
            };
            host.change(What::Unfreeze(key))?;
            match key {
                Some(key) => drop(self.frozen.remove(&key)),
                None => self.frozen.clear(),
            }
        }
        if let Some(freezer) = &self.state.freezer {
            match index {
                Some(index) => {
                    let table = self.state.table.as_ref().context("No table is open")?;
                    freezer.remove(table.entries.get(index).context("Missing entry")?.key());
                }
                None => freezer.clear(),
            }
        }
        Ok(json!({"frozen_entries":self.frozen_entries()}))
    }

    pub(super) fn frozen_entries(&self) -> Vec<Value> {
        let freezer = self.state.freezer.as_ref();
        let errors = freezer.map(|f| f.status().errors).unwrap_or_default();
        let entries = self.state.table.iter().flat_map(|t| &t.entries);
        entries
            .enumerate()
            .filter_map(|(i, e)| {
                let mut row = json!({"entry":i,"value":self.frozen(e.key())?});
                let error = errors.get(&e.key());
                if let Some(error) = error.or_else(|| self.frozen_errors.get(&e.key())) {
                    row["error"] = json!(error);
                }
                Some(row)
            })
            .collect()
    }

    pub(super) fn set_speed(&mut self, speed: f64) -> Result<Value> {
        let session = self.game()?.clone();
        session.set_speed_with_policy(speed, POLICY)?;
        Ok(json!({"speed":session.speed()?}))
    }

    pub(super) fn run_lua(&mut self, code: String) -> Result<Value> {
        let session = self.game()?.clone();
        let mut table = Table::empty();
        table.set_lua(Some(code))?;
        let run = table.run_lua_selected(lua::Session {
            live: Some(&*session),
            extended_stdlib: true,
            timeout: Some(super::super::lua_timeout()?),
            write_policy: Some(POLICY),
            symbols: Some(&self.state.symbols),
            cancel: Some(self.progress.cancel_flag()),
            ..Default::default()
        })?;
        let (output, rest) = text_part(&run.output.join("\n"), 0);
        let mut answer = json!({"output":output});
        if rest.is_some() {
            answer["note"] = json!("The output was cut");
        }
        Ok(answer)
    }

    pub(super) fn list_classes(
        &self,
        filter: Option<String>,
        assembly: Option<String>,
        offset: usize,
    ) -> Result<Value> {
        let session = self.game()?;
        let mut mono = session.mono(POLICY)?;
        let images = mono.images()?;
        let short = |image: &MonoImage| image.name.trim_end_matches(".dll").to_owned();
        let named = |wanted: &str| {
            let wanted = wanted.trim_end_matches(".dll");
            images
                .iter()
                .find(|i| short(i).eq_ignore_ascii_case(wanted))
        };
        // Unity keeps the code of the game itself in this one.
        let image = named(assembly.as_deref().unwrap_or("Assembly-CSharp"));
        let Some(image) = image else {
            let names: Vec<String> = images.iter().map(short).collect();
            return Ok(
                json!({"note":"Call list_classes with one of these assemblies","assemblies":names}),
            );
        };
        let filter = filter.unwrap_or_default().to_lowercase();
        let mut names: Vec<String> = mono
            .classes(image.image)?
            .iter()
            .map(|c| c.full_name())
            .filter(|n| n.to_lowercase().contains(&filter))
            .collect();
        names.sort_unstable();
        let mut answer =
            json!({"assembly":short(image),"count":names.len(),"classes":page(&names, offset)});
        if names.is_empty() {
            answer["assemblies"] = images.iter().map(|i| json!(short(i))).collect();
        }
        Ok(answer)
    }

    pub(super) fn read_class(
        &self,
        class: &str,
        object: Option<String>,
        filter: Option<String>,
        offset: usize,
    ) -> Result<Value> {
        let session = self.game()?;
        let object = object.map(|at| self.address(&at)).transpose()?;
        let width = session.pointer_width()?;
        let mut mono = session.mono(POLICY)?;
        let id = find_class(&mut mono, class)?;
        let parents = mono.parents(id)?;
        if let Some(object) = object {
            let real = mono.object_class(object)?;
            ensure!(
                mono.parents(real)?.iter().any(|c| c.class == id),
                "The object at {object:X} belongs to {}, not to this class",
                mono.class(real)?.full_name()
            );
        }
        let mut statics = std::collections::BTreeMap::new();
        let mut rows = Vec::new();
        let mut places = Vec::new();
        let filter = filter.unwrap_or_default().to_lowercase();
        let wanted = |name: &str| name.to_lowercase().contains(&filter);
        let mut fields = mono.fields(id, true)?;
        fields.retain(|f| wanted(&f.name));
        for field in page(&fields, offset) {
            let mut row = json!({"name":field.name,"type":field.type_name});
            let base = if field.is_const() {
                row["constant"] = json!(true);
                None
            } else if field.is_static() {
                row["static"] = json!(true);
                *statics
                    .entry(field.parent)
                    .or_insert_with(|| mono.static_data(field.parent).ok().flatten())
            } else {
                object
            };
            if !field.is_const() && field.offset >= 0 {
                row["offset"] = json!(format!("{:X}", field.offset));
            }
            let place = base
                .zip(u64::try_from(field.offset).ok())
                .and_then(|(base, offset)| base.checked_add(offset));
            if let Some(at) = place {
                row["address"] = json!(format!("{at:X}"));
                let kind = field.value_kind(width);
                // Structures have no single value.
                if !field.type_name.starts_with("UnityEngine.") || !field.is_value_type() {
                    let place = Address {
                        location: at,
                        kind,
                        bytes: kind.width(),
                    };
                    row["kind"] = json!(kind);
                    places.push((rows.len(), field.is_reference(), place));
                }
            }
            rows.push(row);
        }
        let sampled: Vec<Address> = places.iter().map(|(_, _, place)| *place).collect();
        if !sampled.is_empty() {
            let values = session.sample(&sampled)?;
            for ((row, reference, _), value) in places.into_iter().zip(values) {
                rows[row]["value"] = match value {
                    Some(text) if reference => {
                        json!(text.parse::<u64>().map_or(text, |at| format!("{at:X}")))
                    }
                    other => json!(other),
                };
            }
        }
        let mut methods = mono.methods(id, false)?;
        methods.retain(|m| wanted(&m.name));
        let mut names = Vec::new();
        for method in page(&methods, offset) {
            let types = mono.signature(method.method).map(|s| s.types());
            names.push(format!("{}({})", method.name, types.unwrap_or_default()));
        }
        let mut answer = json!({
            "class": parents.first().map(|c| c.full_name()),
            "parents": parents.iter().skip(1).map(|c| c.full_name()).collect::<Vec<_>>(),
            "fields": rows,
            "fields_count": fields.len(),
            "methods": names,
            "methods_count": methods.len(),
        });
        shorten(&mut answer);
        let shown = offset.saturating_add(MAX_ROWS);
        if shown < fields.len().max(methods.len()) {
            answer["next_offset"] = json!(shown);
        }
        Ok(answer)
    }

    pub(super) fn find_objects(&self, class: &str, offset: usize) -> Result<Value> {
        let mut mono = self.game()?.mono(POLICY)?;
        let id = find_class(&mut mono, class)?;
        let found = mono.instances(id, &|| {
            ensure!(!self.progress.cancelled(), "Cancelled");
            Ok(())
        })?;
        let rows: Vec<String> = page(&found, offset)
            .iter()
            .map(|at| format!("{at:X}"))
            .collect();
        Ok(json!({"count":found.len(),"objects":rows}))
    }

    pub(super) fn method_code(&self, class: &str, method: &str, count: usize) -> Result<Value> {
        let session = self.game()?;
        let at = {
            let mut mono = session.mono(POLICY)?;
            let id = find_class(&mut mono, class)?;
            let found = mono
                .find_method(id, method)?
                .with_context(|| format!("{class} has no method {method}"))?;
            mono.compile(found)?
        };
        let place = module_place(&session.modules()?, at);
        let mut answer = self.code(at, count)?;
        answer["address"] = json!(place.unwrap_or_else(|| format!("{at:X}")));
        Ok(answer)
    }
}

fn find_class(mono: &mut Mono<'_>, name: &str) -> Result<u64> {
    // The outer class ends where the first nested one starts.
    let outer = name.find(['+', '/']).unwrap_or(name.len());
    let (space, class) = match name[..outer].rfind('.') {
        Some(dot) => (&name[..dot], &name[dot + 1..]),
        None => ("", name),
    };
    mono.find_class(space, class)?
        .with_context(|| format!("No class {name}. Look for it with list_classes"))
}
