//! Classes, fields and methods of games that run on Mono or IL2CPP (Unity).
//!
//! The game's own runtime answers all questions, through the functions it
//! exports for programs that embed it. IL2CPP offers nearly the same ones.
use super::Kind;
use super::{
    AccessError, Session, WritePolicy, elf,
    modules::ModuleFormat,
    threads::{self, Export},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard},
};

mod bridge;
use bridge::{Call, Worker};

/// Exported without the prefix `mono_` or `il2cpp_`.
const FUNCTIONS: [&str; 50] = [
    "thread_attach",
    "thread_detach",
    "free",
    "get_root_domain",
    "domain_get",
    "domain_set",
    "domain_foreach",
    "domain_get_friendly_name",
    "domain_get_assemblies",
    "assembly_foreach",
    "assembly_get_image",
    "image_get_name",
    "image_get_filename",
    "image_get_class_count",
    "image_get_class",
    "image_get_table_rows",
    "image_get_table_info",
    "table_info_get_rows",
    "class_get",
    "class_from_name",
    "class_get_name",
    "class_get_namespace",
    "class_get_parent",
    "class_get_nesting_type",
    "class_get_declaring_type",
    "class_get_nested_types",
    "class_get_image",
    "class_get_fields",
    "class_get_methods",
    "class_is_valuetype",
    "class_is_enum",
    "class_instance_size",
    "class_vtable",
    "vtable_get_static_field_data",
    "class_get_static_field_data",
    "field_get_name",
    "field_get_offset",
    "field_get_flags",
    "field_get_type",
    "type_get_type",
    "type_get_name",
    "method_get_name",
    "method_get_flags",
    "method_get_class",
    "method_signature",
    "compile_method",
    "jit_info_table_find",
    "object_get_class",
    "method_get_return_type",
    "method_get_param_count",
];
const MORE: [&str; 12] = [
    "threads_enter_gc_safe_region_unbalanced",
    "threads_exit_gc_safe_region_unbalanced",
    "method_get_param",
    "method_get_param_name",
    "method_get_param_names",
    "signature_get_param_count",
    "signature_get_params",
    "signature_get_return_type",
    "jit_info_get_method",
    "jit_info_get_code_start",
    "jit_info_get_code_size",
    "runtime_class_init",
];
const MAX_NAME: usize = 512;
const MAX_CLASSES: usize = 1 << 20;
const MAX_INSTANCES: usize = 100_000;
const FIELD_STATIC: u32 = 0x10;
const FIELD_LITERAL: u32 = 0x40;
const METHOD_STATIC: u32 = 0x10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum MonoKind {
    Mono,
    Il2Cpp,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MonoImage {
    pub image: u64,
    pub assembly: u64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MonoClass {
    pub class: u64,
    pub namespace: String,
    /// Nested classes include the outer ones: `Outer+Inner`.
    pub name: String,
}

impl MonoClass {
    pub fn full_name(&self) -> String {
        if self.namespace.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.namespace, self.name)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MonoField {
    pub field: u64,
    pub name: String,
    /// From the start of the object, or of the class's static data.
    pub offset: i32,
    pub flags: u32,
    pub mono_type: u64,
    /// Number of the type in the ECMA-335 standard, such as 8 for `int`.
    pub kind: u32,
    pub type_name: String,
    /// The class that declares it, which can be a parent.
    pub parent: u64,
}

impl MonoField {
    pub fn is_static(&self) -> bool {
        self.flags & FIELD_STATIC != 0
    }
    pub fn is_const(&self) -> bool {
        self.flags & FIELD_LITERAL != 0
    }
    /// A structure or an enumeration.
    pub fn is_value_type(&self) -> bool {
        self.kind == 0x11
    }
    /// A pointer to another object, such as a text or a list.
    pub fn is_reference(&self) -> bool {
        !matches!(self.kind, 2..=13 | 0x11)
    }

    /// How to read the field in a game with pointers of `width` bytes.
    pub fn value_kind(&self, width: usize) -> Kind {
        match self.kind {
            2 | 5 => Kind::U8,
            4 => Kind::I8,
            3 | 7 => Kind::U16,
            6 => Kind::I16,
            9 => Kind::U32,
            10 => Kind::I64,
            11 => Kind::U64,
            12 => Kind::F32,
            13 => Kind::F64,
            // Numbers and value types, of which enumerations are the common ones.
            8 | 0x11 => Kind::I32,
            _ if width == 4 => Kind::U32,
            _ => Kind::U64,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MonoMethod {
    pub method: u64,
    pub name: String,
    pub flags: u32,
}

impl MonoMethod {
    pub fn is_static(&self) -> bool {
        self.flags & METHOD_STATIC != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MonoSignature {
    pub result: String,
    /// Type and name of each parameter.
    pub parameters: Vec<(String, String)>,
}

impl MonoSignature {
    pub fn types(&self) -> String {
        let types: Vec<_> = self.parameters.iter().map(|(t, _)| t.as_str()).collect();
        types.join(",")
    }
}

/// Compiled code and the method it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MonoCode {
    pub method: u64,
    pub start: u64,
    pub size: u32,
}

/// The connection to the runtime of one game.
#[derive(Debug)]
pub struct Bridge {
    kind: MonoKind,
    functions: BTreeMap<&'static str, u64>,
    worker: Worker,
    domain: u64,
    assemblies: Vec<u64>,
    images: Vec<MonoImage>,
    /// Classes by image, which stay loaded as long as the game runs.
    classes: BTreeMap<u64, Vec<MonoClass>>,
}

/// Exclusive use of the game's Mono or IL2CPP runtime.
pub struct Mono<'a> {
    session: &'a Session,
    slot: MutexGuard<'a, Option<Bridge>>,
}

fn lock(slot: &Mutex<Option<Bridge>>) -> MutexGuard<'_, Option<Bridge>> {
    slot.lock().unwrap_or_else(|p| p.into_inner())
}

/// The runtime of the game, and where its functions are.
fn runtime(session: &Session) -> Result<(MonoKind, BTreeMap<&'static str, u64>)> {
    let names: Vec<&'static str> = FUNCTIONS.into_iter().chain(MORE).collect();
    let mut modules = session.modules()?;
    let likely = |name: &str| {
        let name = name.to_ascii_lowercase();
        ["mono", "gameassembly", "il2cpp"]
            .iter()
            .any(|part| name.contains(part))
    };
    // The runtime can also be a part of the program itself.
    let first = modules.first().map(|m| m.base);
    modules.retain(|m| likely(&m.name) || Some(m.base) == first);
    modules.sort_by_key(|m| !likely(&m.name));
    for (kind, prefix) in [(MonoKind::Mono, "mono_"), (MonoKind::Il2Cpp, "il2cpp_")] {
        let full: Vec<String> = names.iter().map(|n| format!("{prefix}{n}")).collect();
        let full: Vec<&str> = full.iter().map(String::as_str).collect();
        for module in &modules {
            let found: Vec<Option<u64>> = match module.format {
                ModuleFormat::Pe => match threads::exports(session, module.base, &full) {
                    Ok(list) => list
                        .into_iter()
                        .map(|e| match e {
                            Some(Export::Code(at)) => Some(at),
                            _ => None,
                        })
                        .collect(),
                    Err(_) => continue,
                },
                _ => match elf::functions(session, module.base, &full) {
                    Ok(list) => list.into_iter().map(|l| l.first().copied()).collect(),
                    Err(_) => continue,
                },
            };
            let functions: BTreeMap<_, _> = names
                .iter()
                .zip(found)
                .filter_map(|(name, at)| Some((*name, at?)))
                .collect();
            if functions.contains_key("thread_attach") && functions.contains_key("class_from_name")
            {
                return Ok((kind, functions));
            }
        }
    }
    anyhow::bail!(AccessError::Unsupported(
        "This game does not use Mono or IL2CPP, or hides its functions".into()
    ))
}

impl Session {
    /// Replace every `Class:Method` in a line of a script or in an address by
    /// the address of its code. Other text stays as it is.
    ///
    /// Connects to the runtime if the text may contain such a name.
    pub(crate) fn expand_mono_names(&self, text: &str, policy: WritePolicy) -> Result<String> {
        let names = names_in(text);
        if names.is_empty()
            || !self.is_writable()
            || policy != WritePolicy::CodePatch
            || self.mono_kind().is_none()
        {
            return Ok(text.to_owned());
        }
        let mut mono = self.mono(policy)?;
        let mut out = String::new();
        let mut rest = 0;
        for span in names {
            let name = text[span.clone()].trim_matches('"');
            if let Some(code) = mono.symbol(name)? {
                out.push_str(&text[rest..span.start]);
                out.push_str(&format!("{code:016X}"));
                rest = span.end;
            }
        }
        out.push_str(&text[rest..]);
        Ok(out)
    }

    /// Whether the game has loaded a Mono or IL2CPP runtime. Changes nothing.
    pub fn mono_kind(&self) -> Option<MonoKind> {
        if let Some(bridge) = lock(&self.mono).as_ref() {
            return Some(bridge.kind);
        }
        runtime(self).ok().map(|(kind, _)| kind)
    }

    /// Whether [`Session::mono`] has been used, so that names can be looked up.
    pub fn mono_connected(&self) -> bool {
        lock(&self.mono).is_some()
    }

    /// Connect to the runtime of the game, which starts a helper thread there.
    ///
    /// Requires `AccessMode::ReadWrite` and `WritePolicy::CodePatch`.
    pub fn mono(&self, policy: WritePolicy) -> Result<Mono<'_>> {
        self.require_code_patch(policy)?;
        self.process.check()?;
        let mut slot = lock(&self.mono);
        if slot.as_ref().is_some_and(|b| b.worker.gone(self)) {
            // It ended after a quiet time. What it told stays true.
            let old = slot.take().expect("checked above");
            let started = Bridge::start(self, policy, Some((old.kind, old.functions)));
            old.worker.free(self);
            let mut bridge = started?;
            bridge.classes = old.classes;
            if let Err(err) = bridge.use_domain(self, old.domain) {
                bridge.worker.stop(self);
                bridge.worker.free(self);
                return Err(err);
            }
            *slot = Some(bridge);
        } else if slot.is_none() {
            let mut bridge = Bridge::start(self, policy, None)?;
            if let Err(err) = bridge.choose_domain(self) {
                bridge.worker.stop(self);
                bridge.worker.free(self);
                return Err(err);
            }
            *slot = Some(bridge);
        }
        Ok(Mono {
            session: self,
            slot,
        })
    }
}

impl Bridge {
    fn start(
        session: &Session,
        policy: WritePolicy,
        known: Option<(MonoKind, BTreeMap<&'static str, u64>)>,
    ) -> Result<Self> {
        let (kind, functions) = match known {
            Some(known) => known,
            None => runtime(session)?,
        };
        let worker = Worker::start(session, policy)?;
        let mut bridge = Self {
            kind,
            functions,
            worker,
            domain: 0,
            assemblies: Vec::new(),
            images: Vec::new(),
            classes: BTreeMap::new(),
        };
        let initialized = (|| -> Result<()> {
            let root = match kind {
                MonoKind::Mono => bridge.call(session, "get_root_domain", &[])?,
                MonoKind::Il2Cpp => bridge.call(session, "domain_get", &[])?,
            };
            ensure!(
                root != 0,
                AccessError::Busy("the game is still starting. Try again in a moment".into())
            );
            // A known thread has to say that it can be paused. Otherwise the next
            // garbage collection waits for it, and the whole game with it. Both
            // calls are in one list, so nothing can come between them.
            let stack = bridge.worker.stack(session)?;
            let mut calls = vec![Call::new(bridge.function("thread_attach")?, &[root])];
            let enter = "threads_enter_gc_safe_region_unbalanced";
            let leave = "threads_exit_gc_safe_region_unbalanced";
            let pause = bridge.functions.get(enter).zip(bridge.functions.get(leave));
            let leave = pause.map(|(&enter, &leave)| {
                calls.push(Call::new(enter, &[stack]));
                leave
            });
            let done = bridge.worker.run(session, &calls)?;
            ensure!(done[0] != 0, "The game's runtime refused the helper thread");
            let state = done.get(1).copied().unwrap_or(0);
            bridge.worker.on_exit(
                session,
                [
                    [leave.unwrap_or(0), state, stack],
                    [bridge.function("thread_detach")?, done[0], 0],
                ],
            )?;
            bridge.domain = root;
            Ok(())
        })();
        if let Err(err) = initialized {
            bridge.worker.stop(session);
            bridge.worker.free(session);
            return Err(err);
        }
        Ok(bridge)
    }

    fn function(&self, name: &str) -> Result<u64> {
        self.functions.get(name).copied().with_context(|| {
            AccessError::Unsupported(format!("The game's runtime has no function '{name}'"))
        })
    }

    fn call(&mut self, session: &Session, name: &str, args: &[u64]) -> Result<u64> {
        let call = Call::new(self.function(name)?, args);
        Ok(self.worker.run(session, &[call])?[0])
    }

    /// `name(object)` for each object.
    fn each(&mut self, session: &Session, name: &str, objects: &[u64]) -> Result<Vec<u64>> {
        let function = self.function(name)?;
        let calls: Vec<_> = objects
            .iter()
            .map(|&object| Call::new(function, &[object]))
            .collect();
        self.worker.run(session, &calls)
    }

    fn strings(&mut self, session: &Session, name: &str, objects: &[u64]) -> Result<Vec<String>> {
        let pointers = self.each(session, name, objects)?;
        Ok(pointers.into_iter().map(|at| string(session, at)).collect())
    }

    /// Like `strings`, for text that the caller has to free.
    fn owned_strings(
        &mut self,
        session: &Session,
        name: &str,
        objects: &[u64],
    ) -> Result<Vec<String>> {
        let pointers = self.each(session, name, objects)?;
        let text = pointers.iter().map(|&at| string(session, at)).collect();
        if self.functions.contains_key("free") {
            let used: Vec<u64> = pointers.into_iter().filter(|p| *p != 0).collect();
            self.each(session, "free", &used)?;
        }
        Ok(text)
    }

    fn domains(&mut self, session: &Session) -> Result<Vec<u64>> {
        if self.kind == MonoKind::Il2Cpp {
            return Ok(vec![self.domain]);
        }
        let function = self.function("domain_foreach")?;
        self.worker.callback(session, function)
    }

    /// Unity runs the game's code in a domain of its own, not in the first.
    fn choose_domain(&mut self, session: &Session) -> Result<()> {
        let root = self.domain;
        let own = self.domains(session)?.into_iter().rfind(|d| *d != root);
        self.use_domain(session, own.unwrap_or(root))
    }

    fn use_domain(&mut self, session: &Session, domain: u64) -> Result<()> {
        if self.kind == MonoKind::Mono && domain != self.domain {
            let set = self.call(session, "domain_set", &[domain, 0])?;
            ensure!(set as u32 != 0, "The game has unloaded this domain");
        }
        self.domain = domain;
        self.assemblies.clear();
        self.images.clear();
        Ok(())
    }

    fn images(&mut self, session: &Session) -> Result<Vec<MonoImage>> {
        let assemblies = match self.kind {
            MonoKind::Mono => {
                let function = self.function("assembly_foreach")?;
                self.worker.callback(session, function)?
            }
            MonoKind::Il2Cpp => {
                let count = self.worker.stage(session, &[0; 8])?;
                let list = self.call(session, "domain_get_assemblies", &[self.domain, count])?;
                let width = self.worker.width;
                let count = session.read_bytes(count, 4)?;
                let count = u32::from_le_bytes(count.as_slice().try_into()?) as usize;
                ensure!(count <= 1 << 16, "The game's assembly list is damaged");
                if count == 0 {
                    Vec::new()
                } else {
                    session
                        .read_bytes(list, count * width)?
                        .chunks_exact(width)
                        .map(pointer)
                        .collect()
                }
            }
        };
        if !self.assemblies.is_empty() && self.assemblies == assemblies {
            return Ok(self.images.clone());
        }
        let raw_assemblies = assemblies.clone();
        let images = self.each(session, "assembly_get_image", &assemblies)?;
        let pairs = images.into_iter().zip(assemblies).filter(|(i, _)| *i != 0);
        let (images, assemblies): (Vec<u64>, Vec<u64>) = pairs.unzip();
        let names = self.strings(session, "image_get_name", &images)?;
        let rows = images.into_iter().zip(assemblies).zip(names);
        let mut images: Vec<_> = rows
            .map(|((image, assembly), name)| MonoImage {
                image,
                assembly,
                // IL2CPP adds the extension.
                name: name.strip_suffix(".dll").unwrap_or(&name).to_owned(),
            })
            .collect();
        images.sort_by_cached_key(|i| i.name.to_lowercase());
        images.dedup_by_key(|i| i.image);
        self.assemblies = raw_assemblies;
        self.images = images.clone();
        Ok(images)
    }

    /// Names of `classes`, with those of the classes around them.
    fn describe(&mut self, session: &Session, classes: &[u64]) -> Result<Vec<MonoClass>> {
        let names = self.strings(session, "class_get_name", classes)?;
        let spaces = self.strings(session, "class_get_namespace", classes)?;
        let outer = match self.kind {
            MonoKind::Mono => "class_get_nesting_type",
            MonoKind::Il2Cpp => "class_get_declaring_type",
        };
        let mut out: Vec<_> = classes
            .iter()
            .zip(names.into_iter().zip(spaces))
            .map(|(&class, (name, namespace))| MonoClass {
                class,
                namespace,
                name,
            })
            .collect();
        if !self.functions.contains_key(outer) {
            return Ok(out);
        }
        // (position in `out`, class whose surrounding one is wanted)
        let mut open: Vec<(usize, u64)> = classes.iter().copied().enumerate().collect();
        for _ in 0..8 {
            let inner: Vec<u64> = open.iter().map(|(_, class)| *class).collect();
            let around = self.each(session, outer, &inner)?;
            open = open
                .iter()
                .zip(around)
                .filter(|(_, class)| *class != 0)
                .map(|((i, _), class)| (*i, class))
                .collect();
            if open.is_empty() {
                break;
            }
            let around: Vec<u64> = open.iter().map(|(_, class)| *class).collect();
            let names = self.strings(session, "class_get_name", &around)?;
            let spaces = self.strings(session, "class_get_namespace", &around)?;
            for ((i, _), (name, space)) in open.iter().zip(names.iter().zip(spaces)) {
                out[*i].name = format!("{name}+{}", out[*i].name);
                if out[*i].namespace.is_empty() {
                    out[*i].namespace = space;
                }
            }
        }
        Ok(out)
    }

    fn classes(&mut self, session: &Session, image: u64) -> Result<Vec<MonoClass>> {
        if let Some(known) = self.classes.get(&image) {
            return Ok(known.clone());
        }
        let handles = match self.kind {
            MonoKind::Il2Cpp => {
                let count = self.call(session, "image_get_class_count", &[image])? as u32;
                self.numbered(session, "image_get_class", image, 0..u64::from(count))?
            }
            MonoKind::Mono => {
                // Table 2 of an image lists its classes. The first is `<Module>`.
                let rows = if self.functions.contains_key("image_get_table_rows") {
                    self.call(session, "image_get_table_rows", &[image, 2])?
                } else {
                    let table = self.call(session, "image_get_table_info", &[image, 2])?;
                    self.call(session, "table_info_get_rows", &[table])?
                };
                let token = 0x0200_0000;
                let rows = u64::from(rows as u32);
                self.numbered(session, "class_get", image, token + 1..token + rows + 1)?
            }
        };
        let mut classes = self.describe(session, &handles)?;
        classes.sort_by_cached_key(|c| (c.namespace.to_lowercase(), c.name.to_lowercase()));
        self.classes.insert(image, classes.clone());
        Ok(classes)
    }

    /// `name(object, number)` for each number, without the empty results.
    fn numbered(
        &mut self,
        session: &Session,
        name: &str,
        object: u64,
        numbers: std::ops::Range<u64>,
    ) -> Result<Vec<u64>> {
        ensure!(
            numbers.end - numbers.start <= MAX_CLASSES as u64,
            "The game's class list is damaged"
        );
        let function = self.function(name)?;
        let calls: Vec<_> = numbers.map(|i| Call::new(function, &[object, i])).collect();
        let mut found = self.worker.run(session, &calls)?;
        found.retain(|class| *class != 0);
        Ok(found)
    }

    /// `class_from_name` in each image, for a class that is not nested.
    fn named(&mut self, session: &Session, space: &str, name: &str) -> Result<Option<u64>> {
        let images = self.images(session)?;
        let mut text = space.as_bytes().to_vec();
        text.push(0);
        let at = text.len() as u64;
        text.extend(name.as_bytes());
        text.push(0);
        let space = self.worker.stage(session, &text)?;
        let function = self.function("class_from_name")?;
        let calls: Vec<_> = images
            .iter()
            .map(|i| Call::new(function, &[i.image, space, space + at]))
            .collect();
        let found = self.worker.run(session, &calls)?;
        Ok(found.into_iter().find(|class| *class != 0))
    }

    fn find_class(&mut self, session: &Session, space: &str, name: &str) -> Result<Option<u64>> {
        let name = name.replace('/', "+");
        if name.is_empty() {
            return Ok(None);
        }
        let mut parts = name.split('+');
        let outer = parts.next().unwrap_or_default();
        if let Some(mut class) = self.named(session, space, outer)? {
            let mut complete = true;
            for part in parts {
                let function = self.function("class_get_nested_types")?;
                let inner = self.worker.iterate(session, function, &[class])?.remove(0);
                let names = self.strings(session, "class_get_name", &inner)?;
                match names.iter().position(|n| n == part) {
                    Some(i) => class = inner[i],
                    None => complete = false,
                }
            }
            if complete {
                return Ok(Some(class));
            }
        }
        // Scripts often leave the namespace out or change the case.
        for exact in [true, false] {
            for image in self.images(session)? {
                let same = |a: &str, b: &str| {
                    if exact {
                        a == b
                    } else {
                        a.eq_ignore_ascii_case(b)
                    }
                };
                let classes = self.classes(session, image.image)?;
                let mut fitting = classes.iter().filter(|c| {
                    same(&c.name, &name) && (space.is_empty() || same(&c.namespace, space))
                });
                if let Some(class) = fitting.next() {
                    return Ok(Some(class.class));
                }
            }
        }
        Ok(None)
    }

    fn parents(&mut self, session: &Session, class: u64) -> Result<Vec<u64>> {
        let mut chain = vec![class];
        for _ in 0..64 {
            let parent = self.call(session, "class_get_parent", &[chain[chain.len() - 1]])?;
            if parent == 0 || chain.contains(&parent) {
                break;
            }
            chain.push(parent);
        }
        Ok(chain)
    }

    fn fields(&mut self, session: &Session, classes: &[u64]) -> Result<Vec<MonoField>> {
        let function = self.function("class_get_fields")?;
        let lists = self.worker.iterate(session, function, classes)?;
        let (parents, fields): (Vec<u64>, Vec<u64>) = classes
            .iter()
            .zip(lists)
            .flat_map(|(&class, list)| list.into_iter().map(move |f| (class, f)))
            .unzip();
        let names = self.strings(session, "field_get_name", &fields)?;
        let offsets = self.each(session, "field_get_offset", &fields)?;
        let flags = self.each(session, "field_get_flags", &fields)?;
        let types = self.each(session, "field_get_type", &fields)?;
        let kinds = self.each(session, "type_get_type", &types)?;
        let type_names = self.owned_strings(session, "type_get_name", &types)?;
        Ok(names
            .into_iter()
            .zip(type_names)
            .enumerate()
            .map(|(i, (name, type_name))| MonoField {
                field: fields[i],
                name,
                offset: offsets[i] as i32,
                flags: flags[i] as u32 & 0xFFFF,
                mono_type: types[i],
                kind: kinds[i] as u32 & 0xFF,
                type_name,
                parent: parents[i],
            })
            .collect())
    }

    fn methods(&mut self, session: &Session, classes: &[u64]) -> Result<Vec<MonoMethod>> {
        let function = self.function("class_get_methods")?;
        let methods = self.worker.iterate(session, function, classes)?.concat();
        let names = self.strings(session, "method_get_name", &methods)?;
        // The second parameter receives flags that nobody needs.
        let function = self.function("method_get_flags")?;
        let unused = self.worker.scratch();
        let calls: Vec<_> = methods
            .iter()
            .map(|&m| Call::new(function, &[m, unused]))
            .collect();
        let flags = self.worker.run(session, &calls)?;
        let rows = methods.into_iter().zip(names).zip(flags);
        Ok(rows
            .map(|((method, name), flags)| MonoMethod {
                method,
                name,
                flags: flags as u32 & 0xFFFF,
            })
            .collect())
    }

    fn signature(&mut self, session: &Session, method: u64) -> Result<MonoSignature> {
        let (types, result, names) = match self.kind {
            MonoKind::Mono => {
                let signature = self.call(session, "method_signature", &[method])?;
                ensure!(signature != 0, "The method has no signature");
                let function = self.function("signature_get_params")?;
                let types = self
                    .worker
                    .iterate(session, function, &[signature])?
                    .remove(0);
                let result = self.call(session, "signature_get_return_type", &[signature])?;
                let mut names = Vec::new();
                if !types.is_empty() {
                    let list = self
                        .worker
                        .stage(session, &vec![0; types.len() * self.worker.width])?;
                    self.call(session, "method_get_param_names", &[method, list])?;
                    let width = self.worker.width;
                    names = session
                        .read_bytes(list, types.len() * width)?
                        .chunks_exact(width)
                        .map(|at| string(session, pointer(at)))
                        .collect();
                }
                (types, result, names)
            }
            MonoKind::Il2Cpp => {
                let count = self.call(session, "method_get_param_count", &[method])? as u32;
                let numbers = 0..u64::from(count.min(256));
                let types = self.numbered(session, "method_get_param", method, numbers.clone())?;
                let names = self.numbered(session, "method_get_param_name", method, numbers)?;
                let names = names.into_iter().map(|at| string(session, at)).collect();
                let result = self.call(session, "method_get_return_type", &[method])?;
                (types, result, names)
            }
        };
        let mut all = types;
        all.push(result);
        let mut all = self.owned_strings(session, "type_get_name", &all)?;
        let result = all.pop().unwrap_or_default();
        let mut names = names.into_iter();
        Ok(MonoSignature {
            result,
            parameters: all
                .into_iter()
                .map(|t| (t, names.next().unwrap_or_default()))
                .collect(),
        })
    }

    fn compile(&mut self, session: &Session, method: u64) -> Result<u64> {
        let code = match self.kind {
            MonoKind::Mono => self.call(session, "compile_method", &[method])?,
            // The first field of the method's description.
            MonoKind::Il2Cpp => pointer(&session.read_bytes(method, self.worker.width)?),
        };
        ensure!(code != 0, "The method has no code");
        Ok(code)
    }
}

fn pointer(bytes: &[u8]) -> u64 {
    let mut word = [0; 8];
    word[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(word)
}

/// A C string of the game. Damaged or missing text is empty.
fn string(session: &Session, at: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let mut out = Vec::new();
    // Most names are short, and the next page may not exist.
    for len in [64, MAX_NAME - 64] {
        let from = at + out.len() as u64;
        let Ok(Some(bytes)) = session.read_available(from, len) else {
            break;
        };
        if let Some(end) = bytes.iter().position(|b| *b == 0) {
            out.extend(&bytes[..end]);
            break;
        }
        out.extend(bytes);
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Mono<'_> {
    fn bridge(&mut self) -> (&Session, &mut Bridge) {
        (
            self.session,
            self.slot.as_mut().expect("connected in Session::mono"),
        )
    }

    /// The runtime reads such an address without any check of its own.
    fn known(&self, handle: u64) -> Result<()> {
        ensure!(
            handle.is_multiple_of(4) && self.session.read_bytes(handle, 8).is_ok(),
            "{handle:X} is not a class, field or method of this game"
        );
        Ok(())
    }

    pub fn kind(&self) -> MonoKind {
        self.slot.as_ref().expect("connected").kind
    }

    pub fn domain(&self) -> u64 {
        self.slot.as_ref().expect("connected").domain
    }

    /// All domains with their names.
    pub fn domains(&mut self) -> Result<Vec<(u64, String)>> {
        let (session, bridge) = self.bridge();
        let domains = bridge.domains(session)?;
        let names = if bridge.functions.contains_key("domain_get_friendly_name") {
            bridge.strings(session, "domain_get_friendly_name", &domains)?
        } else {
            vec![String::new(); domains.len()]
        };
        Ok(domains.into_iter().zip(names).collect())
    }

    pub fn set_domain(&mut self, domain: u64) -> Result<()> {
        let (session, bridge) = self.bridge();
        ensure!(
            bridge.domains(session)?.contains(&domain),
            "{domain:X} is not a domain of this game"
        );
        bridge.use_domain(session, domain)
    }

    pub fn images(&mut self) -> Result<Vec<MonoImage>> {
        let (session, bridge) = self.bridge();
        bridge.images(session)
    }

    pub fn classes(&mut self, image: u64) -> Result<Vec<MonoClass>> {
        self.known(image)?;
        let (session, bridge) = self.bridge();
        bridge.classes(session, image)
    }

    pub fn find_class(&mut self, namespace: &str, name: &str) -> Result<Option<u64>> {
        let (session, bridge) = self.bridge();
        bridge.find_class(session, namespace, name)
    }

    pub fn class(&mut self, class: u64) -> Result<MonoClass> {
        self.known(class)?;
        let (session, bridge) = self.bridge();
        Ok(bridge.describe(session, &[class])?.remove(0))
    }

    /// The class itself and then its parents, up to `System.Object`.
    pub fn parents(&mut self, class: u64) -> Result<Vec<MonoClass>> {
        self.known(class)?;
        let (session, bridge) = self.bridge();
        let chain = bridge.parents(session, class)?;
        bridge.describe(session, &chain)
    }

    /// The answer of a function that takes one class, image or method.
    pub fn ask(&mut self, function: &str, object: u64) -> Result<u64> {
        self.known(object)?;
        let (session, bridge) = self.bridge();
        bridge.call(session, function, &[object])
    }

    /// Fields in the order of their declaration, with `inherited` ones last.
    pub fn fields(&mut self, class: u64, inherited: bool) -> Result<Vec<MonoField>> {
        self.known(class)?;
        let (session, bridge) = self.bridge();
        let classes = if inherited {
            bridge.parents(session, class)?
        } else {
            vec![class]
        };
        bridge.fields(session, &classes)
    }

    pub fn methods(&mut self, class: u64, inherited: bool) -> Result<Vec<MonoMethod>> {
        self.known(class)?;
        let (session, bridge) = self.bridge();
        let classes = if inherited {
            bridge.parents(session, class)?
        } else {
            vec![class]
        };
        bridge.methods(session, &classes)
    }

    /// The first method with this name in the class or its parents.
    pub fn find_method(&mut self, class: u64, name: &str) -> Result<Option<u64>> {
        let methods = self.methods(class, true)?;
        let exact = methods.iter().find(|m| m.name == name);
        let method = exact.or_else(|| {
            let mut loose = methods.iter();
            loose.find(|m| m.name.eq_ignore_ascii_case(name))
        });
        Ok(method.map(|m| m.method))
    }

    pub fn method_name(&mut self, method: u64) -> Result<String> {
        self.known(method)?;
        let (session, bridge) = self.bridge();
        Ok(bridge
            .strings(session, "method_get_name", &[method])?
            .remove(0))
    }

    pub fn signature(&mut self, method: u64) -> Result<MonoSignature> {
        self.known(method)?;
        let (session, bridge) = self.bridge();
        bridge.signature(session, method)
    }

    /// Where the machine code of a method is. Mono compiles it if needed.
    pub fn compile(&mut self, method: u64) -> Result<u64> {
        self.known(method)?;
        let (session, bridge) = self.bridge();
        bridge.compile(session, method)
    }

    /// Where the static fields of a class are, if the game has used it already.
    pub fn static_data(&mut self, class: u64) -> Result<Option<u64>> {
        self.known(class)?;
        let (session, bridge) = self.bridge();
        let at = match bridge.kind {
            MonoKind::Mono => {
                let domain = bridge.domain;
                let table = bridge.call(session, "class_vtable", &[domain, class])?;
                if table == 0 {
                    return Ok(None);
                }
                bridge.call(session, "vtable_get_static_field_data", &[table])?
            }
            MonoKind::Il2Cpp => bridge.call(session, "class_get_static_field_data", &[class])?,
        };
        Ok(Some(at).filter(|at| *at != 0))
    }

    /// What the first word of every object of this class points to.
    pub fn object_header(&mut self, class: u64) -> Result<u64> {
        self.known(class)?;
        let (session, bridge) = self.bridge();
        match bridge.kind {
            MonoKind::Mono => {
                let domain = bridge.domain;
                bridge.call(session, "class_vtable", &[domain, class])
            }
            MonoKind::Il2Cpp => Ok(class),
        }
    }

    /// The class of the object at `address`.
    pub fn object_class(&mut self, address: u64) -> Result<u64> {
        self.known(address)?;
        let (session, bridge) = self.bridge();
        let width = bridge.worker.width;
        // Objects start with a pointer to a table that starts with the class.
        let mut class = pointer(&session.read_bytes(address, width)?);
        if bridge.kind == MonoKind::Mono {
            // The garbage collector marks objects in the lowest bits.
            class &= !7;
            class = session
                .read_bytes(class, width)
                .map(|b| pointer(&b))
                .unwrap_or(0);
        }
        let Ok(Some(probe)) = session.read_available(class, 128) else {
            anyhow::bail!("No object starts at {address:X}");
        };
        ensure!(
            class != 0 && class.is_multiple_of(4) && probe.len() >= 64,
            "No object starts at {address:X}"
        );
        // Never hand an unvalidated pointer to `mono_class_get_name`: verify
        // that the class struct references a loaded image of this runtime
        // (both `MonoClass` and `Il2CppClass` store their image pointer in the
        // first 128 bytes) or matches a previously enumerated class handle.
        let known_class = bridge
            .classes
            .values()
            .any(|list| list.iter().any(|c| c.class == class));
        if !known_class {
            let images = bridge.images(session)?;
            let has_image = probe
                .chunks_exact(width)
                .map(pointer)
                .any(|word| images.iter().any(|img| img.image == word));
            ensure!(has_image, "No object starts at {address:X}");
        }
        Ok(class)
    }

    /// The method whose compiled code contains `address`.
    pub fn code_at(&mut self, address: u64) -> Result<Option<MonoCode>> {
        let (session, bridge) = self.bridge();
        let domain = bridge.domain;
        let info = bridge.call(session, "jit_info_table_find", &[domain, address])?;
        if info == 0 {
            return Ok(None);
        }
        let ask = ["method", "code_start", "code_size"]
            .map(|what| bridge.call(session, &format!("jit_info_get_{what}"), &[info]));
        let [method, start, size] = ask;
        Ok(Some(MonoCode {
            method: method?,
            start: start?,
            size: size? as u32,
        }))
    }

    /// Objects of exactly this class. Some may be garbage that the game has not
    /// collected yet.
    pub fn instances(&mut self, class: u64, check: &dyn Fn() -> Result<()>) -> Result<Vec<u64>> {
        const CHUNK: u64 = 1 << 20;
        let header = self.object_header(class)?;
        if header == 0 {
            return Ok(Vec::new());
        }
        let width = self.slot.as_ref().expect("connected").worker.width;
        // A garbage collection marks objects in the two lowest bits for a moment.
        let is_header = |word: &[u8]| {
            word[0] & !3 == header.to_le_bytes()[0] && word[1..] == header.to_le_bytes()[1..width]
        };
        let own = self.slot.as_ref().expect("connected").worker.span();
        let mut found = Vec::new();
        for region in self.session.readable_regions()? {
            // Objects live in anonymous memory.
            if !region.permissions.starts_with("rw") || !region.name.is_empty() {
                continue;
            }
            let mut at = region.span.start;
            while at < region.span.end {
                check()?;
                let len = CHUNK.min(region.span.end - at);
                // The game may free memory in the meantime.
                if let Ok(bytes) = self.session.read_bytes(at, len as usize) {
                    let words = bytes.chunks_exact(width).enumerate();
                    let hits = words.filter(|(_, word)| is_header(word));
                    found.extend(hits.map(|(i, _)| at + (i * width) as u64));
                }
                ensure!(
                    found.len() <= MAX_INSTANCES,
                    "Too many objects of this class"
                );
                at += len;
            }
        }
        found.retain(|at| !own.contains(at));
        Ok(found)
    }

    /// The code of `Namespace.Class:Method`, `Namespace:Class:Method` or
    /// `Class.Method`, as Cheat Engine writes them.
    pub fn symbol(&mut self, text: &str) -> Result<Option<u64>> {
        let Some((class, method)) = split_symbol(text) else {
            return Ok(None);
        };
        let (space, class) = class.rsplit_once([':', '.']).unwrap_or(("", class));
        let Some(class) = self.find_class(space, class)? else {
            return Ok(None);
        };
        let Some(method) = self.find_method(class, method)? else {
            return Ok(None);
        };
        self.compile(method).map(Some)
    }
}

/// Class and method. Constructors start with a dot: `Class:.ctor`.
fn split_symbol(text: &str) -> Option<(&str, &str)> {
    let at = match text.rsplit_once(':') {
        Some((class, _)) => class.len(),
        None => text
            .trim_end_matches(".ctor")
            .trim_end_matches(".cctor")
            .rfind('.')?,
    };
    let (class, method) = (&text[..at], &text[at + 1..]);
    (!class.is_empty() && !method.is_empty()).then_some((class, method))
}

/// Where `text` may name a method. Labels such as `code: nop` do not count,
/// and neither do segments such as `fs:[30]`.
fn names_in(text: &str) -> Vec<std::ops::Range<usize>> {
    let part = |b: u8| b.is_ascii_alphanumeric() || b"_.<>`+/@$?".contains(&b) || b >= 0x80;
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        if bytes[i] == b'\'' {
            let end = text[i + 1..].find('\'').map(|n| i + n + 2);
            i = end.unwrap_or(bytes.len());
            continue;
        }
        if bytes[i] == b'"' {
            let end = text[i + 1..].find('"').map(|n| i + n + 2);
            i = end.unwrap_or(bytes.len());
        } else if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' || bytes[i] >= 0x80 {
            while i < bytes.len() && (part(bytes[i]) && bytes[i] != b'+' || bytes[i] == b':') {
                i += 1;
            }
        } else {
            i += 1;
            continue;
        }
        let name = text[start..i].trim_end_matches(':');
        let quoted = name.trim_matches('"');
        if quoted.contains(':')
            && !quoted.contains("::")
            && split_symbol(quoted).is_some()
            && quoted.bytes().all(|b| part(b) || b == b':')
        {
            found.push(start..start + name.len());
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_methods_are_told_from_other_colons() {
        let found = |text: &str| {
            let names = names_in(text).into_iter();
            names.map(|r| text[r].to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(found("Player:Update+10:"), ["Player:Update"]);
        assert_eq!(found("jmp Game.Player:Update"), ["Game.Player:Update"]);
        assert_eq!(found("Player:Update:"), ["Player:Update"]);
        assert_eq!(found("\"Outer+Inner:Run\"+5:"), ["\"Outer+Inner:Run\""]);
        assert_eq!(found("aobscanregion(a,A:B,A:B+100,48 8B)"), ["A:B", "A:B"]);
        for text in [
            "newmem:",
            "code: nop",
            "mov rax,fs:[30]",
            "db 'a:b'",
            "\"game.exe\"+10:",
            "loadbinary(x,C:\\a)",
        ] {
            assert_eq!(found(text), [""; 0], "{text}");
        }
    }

    #[test]
    fn symbols_split_like_in_cheat_engine() {
        for (text, expected) in [
            ("Player:Update", Some(("Player", "Update"))),
            ("Game.Player:Update", Some(("Game.Player", "Update"))),
            ("Game:Player:Update", Some(("Game:Player", "Update"))),
            ("Player.Update", Some(("Player", "Update"))),
            ("Player:.ctor", Some(("Player", ".ctor"))),
            ("Player", None),
            (":Update", None),
            ("Player:", None),
        ] {
            assert_eq!(split_symbol(text), expected, "{text}");
        }
    }
}
