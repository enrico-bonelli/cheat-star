//! The classes, fields and methods of a Mono or IL2CPP game. Every question
//! goes to the game's own runtime, so a worker asks it and the window waits.
use super::*;
use cheat_star::{
    Address, TableRecord,
    scan::mono::{MonoClass, MonoField, MonoImage, MonoKind, MonoMethod},
};
use std::sync::atomic::{AtomicBool, Ordering};

const POLICY: WritePolicy = WritePolicy::CodePatch;
/// Signatures need several answers each, so very long lists go without.
const MAX_SIGNATURES: usize = 400;

/// What the window wants to know from the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Question {
    Connect,
    Classes(u64),
    Class(u64),
    Compile(u64, Then),
    Instances(u64),
}

/// Who wrote an assembly, so that the game's own code is easy to find.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Game,
    Other,
    Library,
}

impl Group {
    fn of(assembly: &str) -> Self {
        let name = short(assembly);
        let library = ["System.", "Mono.", "Microsoft.", "Unity.", "UnityEngine."];
        if name.starts_with("Assembly-") {
            Self::Game
        } else if ["mscorlib", "netstandard", "System", "UnityEngine"].contains(&name)
            || library.iter().any(|l| name.starts_with(l))
        {
            Self::Library
        } else {
            Self::Other
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Game => tr("Code of the game"),
            Self::Other => tr("Other parts"),
            Self::Library => tr("Unity and .NET"),
        }
    }
}

fn short(assembly: &str) -> &str {
    assembly.trim_end_matches(".dll")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Fields,
    Methods,
}

/// What to do with a method's address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    Copy,
    Show,
}

struct Details {
    class: u64,
    parents: Vec<MonoClass>,
    fields: Vec<MonoField>,
    /// With the types of the parameters, if known.
    methods: Vec<(MonoMethod, Option<String>)>,
    /// Where the static fields are, by the class that declares them.
    statics: Vec<(u64, u64)>,
}

enum Answer {
    Connected(MonoKind, usize, Vec<MonoImage>, u64, Vec<MonoClass>),
    Classes(Vec<MonoClass>),
    Class(Details),
    Code(u64, Then),
    Instances(Vec<u64>, Option<u64>),
}

#[derive(Default)]
pub(super) struct Classes {
    open: bool,
    /// The game that everything below belongs to.
    session: std::sync::Weak<Session>,
    kind: Option<MonoKind>,
    /// Cached pointer width (4 or 8) read once off the GUI thread on connect.
    pointer_width: usize,
    images: Vec<MonoImage>,
    image: u64,
    classes: Vec<MonoClass>,
    /// Positions in `classes` that match the filter.
    shown: Vec<usize>,
    filter: String,
    selected: Option<MonoClass>,
    details: Option<Details>,
    instances: Option<Vec<u64>>,
    /// The object whose fields can be added to the table.
    object: Option<u64>,
    question: Option<Question>,
    cancel: Arc<AtomicBool>,
    worker: crate::desktop::sampling::Pending<Answer>,
    tab: Tab,
    /// Current values of the fields that have an address, in their order.
    values: Vec<Option<String>>,
    sampled: Option<Instant>,
    sampling: crate::desktop::sampling::Pending<Vec<Option<String>>>,
    note: Option<String>,
    error: Option<String>,
}

/// What the window asks of the rest of the program.
#[derive(Default)]
pub(crate) struct Request {
    pub record: Option<TableRecord>,
    pub code: Option<u64>,
    pub dissect: Option<u64>,
}

fn answer(
    session: &Session,
    question: Question,
    static_places: Vec<Address>,
    cancel: &AtomicBool,
) -> Result<Answer> {
    let mut mono = session.mono(POLICY)?;
    Ok(match question {
        Question::Connect => {
            let width = session.pointer_width().unwrap_or(8);
            let images = mono.images()?;
            let of = |group| images.iter().find(|i| Group::of(&i.name) == group);
            // Unity keeps the code of the game itself in this one.
            let main = images.iter().find(|i| short(&i.name) == "Assembly-CSharp");
            let first = main
                .or(of(Group::Game))
                .or(of(Group::Other))
                .or(images.first())
                .map_or(0, |i| i.image);
            let classes = if first == 0 {
                Vec::new()
            } else {
                mono.classes(first)?
            };
            Answer::Connected(mono.kind(), width, images, first, classes)
        }
        Question::Classes(image) => Answer::Classes(mono.classes(image)?),
        Question::Class(class) => {
            let parents = mono.parents(class)?;
            let fields = mono.fields(class, true)?;
            let fields: Vec<_> = fields.into_iter().flat_map(parts).collect();
            let mut statics = Vec::new();
            for field in fields.iter().filter(|f| f.is_static() && !f.is_const()) {
                if !statics.iter().any(|(parent, _)| *parent == field.parent) {
                    // A class that is not ready must not hide the others.
                    let at = mono.static_data(field.parent).ok().flatten();
                    statics.push((field.parent, at.unwrap_or(0)));
                }
            }
            let mut methods = Vec::new();
            for (i, method) in mono.methods(class, false)?.into_iter().enumerate() {
                let types = (i < MAX_SIGNATURES)
                    .then(|| mono.signature(method.method).ok())
                    .flatten()
                    .map(|s| s.types());
                methods.push((method, types));
            }
            Answer::Class(Details {
                class,
                parents,
                fields,
                methods,
                statics,
            })
        }
        Question::Compile(method, then) => Answer::Code(mono.compile(method)?, then),
        Question::Instances(class) => {
            let found = mono.instances(class, &|| {
                anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Search cancelled");
                Ok(())
            })?;
            // Resolve static pointer fields off the GUI thread so huge instance
            // lists never stall repaint frames.
            let named = if static_places.is_empty() || found.is_empty() {
                None
            } else {
                let hit_set: std::collections::HashSet<u64> = found.iter().copied().collect();
                session.sample(&static_places).ok().and_then(|values| {
                    values
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.parse::<u64>().ok())
                        .find(|at| hit_set.contains(at))
                })
            };
            Answer::Instances(found, named)
        }
    })
}

/// How the table should read a field, from its ECMA-335 type number.
fn value_kind(field: &MonoField, width: usize) -> Kind {
    match field.kind {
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

/// Unity's vectors and colors hold several floats: one row for each.
fn parts(field: MonoField) -> Vec<MonoField> {
    let names = match field.type_name.as_str() {
        "UnityEngine.Vector2" => "xy",
        "UnityEngine.Vector3" => "xyz",
        "UnityEngine.Vector4" | "UnityEngine.Quaternion" => "xyzw",
        "UnityEngine.Color" => "rgba",
        _ => return vec![field],
    };
    // Those of one thread have no usual offset, and constants none at all.
    if field.offset < 0 || field.is_const() {
        return vec![field];
    }
    let part = |(i, name): (usize, char)| MonoField {
        name: format!("{}.{name}", field_name(&field)),
        offset: field.offset + 4 * i as i32,
        kind: 12,
        type_name: "System.Single".into(),
        ..field.clone()
    };
    names.chars().enumerate().map(part).collect()
}

/// `System.Collections.Generic.List<System.Int32>` as `List<int>`.
fn short_type(name: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '`');
    let mut out = String::new();
    let mut rest = name;
    while !rest.is_empty() {
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        let (path, after) = rest.split_at(end);
        out.push_str(match path {
            "System.Boolean" => "bool",
            "System.Byte" => "byte",
            "System.SByte" => "sbyte",
            "System.Char" => "char",
            "System.Int16" => "short",
            "System.UInt16" => "ushort",
            "System.Int32" => "int",
            "System.UInt32" => "uint",
            "System.Int64" => "long",
            "System.UInt64" => "ulong",
            "System.Single" => "float",
            "System.Double" => "double",
            "System.String" => "string",
            "System.Object" => "object",
            "System.Void" => "void",
            _ => path.rsplit('.').next().unwrap_or(path),
        });
        let next = after.chars().next().map_or(0, char::len_utf8);
        out.push_str(&after[..next]);
        rest = &after[next..];
    }
    out
}

/// Properties keep their value in a field called `<Name>k__BackingField`.
fn field_name(field: &MonoField) -> &str {
    let inner = field.name.strip_prefix('<');
    inner
        .and_then(|n| n.strip_suffix(">k__BackingField"))
        .unwrap_or(&field.name)
}

/// A sampled value as the program itself would write it.
fn show_value(field: &MonoField, value: &str) -> String {
    match (field.kind, value) {
        (2, "0") => "false".into(),
        (2, "1") => "true".into(),
        (2..=13 | 0x11, _) => value.into(),
        (_, "0") => "null".into(),
        _ => value
            .parse::<u64>()
            .map_or_else(|_| value.into(), |at| format!("→ {at:X}")),
    }
}

/// One column of a list, cut off at its width.
fn cell(ui: &mut Ui, width: f32, text: RichText, hover: &str) {
    let size = vec2(width, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_width(width);
        let label = ui.add(egui::Label::new(text).truncate());
        if !hover.is_empty() {
            label.on_hover_text(hover);
        }
    });
}

/// The name that scripts use for a method.
fn script_name(class: &MonoClass, method: &MonoMethod) -> String {
    format!("{}:{}", class.full_name(), method.name)
}

impl Classes {
    fn bind(&mut self, session: &Arc<Session>) {
        if !std::ptr::eq(self.session.as_ptr(), Arc::as_ptr(session)) {
            self.cancel.store(true, Ordering::Relaxed);
            *self = Self {
                open: self.open,
                session: Arc::downgrade(session),
                ..Default::default()
            };
        }
    }

    fn ask(&mut self, question: Question) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Default::default();
        self.worker.invalidate();
        self.question = Some(question);
        (self.error, self.note) = (None, None);
    }

    pub(super) fn reset(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        *self = Self::default();
    }

    fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.worker.invalidate();
        self.question = None;
    }

    fn static_pointer_places(&self) -> Vec<Address> {
        let width = self.width();
        let Some(details) = self.details.as_ref() else {
            return Vec::new();
        };
        details
            .fields
            .iter()
            .filter(|f| f.is_static())
            .filter_map(|f| self.address(details, f, width))
            .filter(|a| a.bytes == width)
            .collect()
    }

    fn width(&self) -> usize {
        if self.pointer_width == 4 { 4 } else { 8 }
    }

    fn poll(&mut self, ctx: &egui::Context, session: &Arc<Session>, request: &mut Request) {
        let Some(question) = self.question else {
            return;
        };
        let cancel = self.cancel.clone();
        let static_places = if matches!(question, Question::Instances(_)) {
            self.static_pointer_places()
        } else {
            Vec::new()
        };
        let Some(result) = self.worker.poll(ctx, || {
            let session = session.clone();
            move || answer(&session, question, static_places, &cancel)
        }) else {
            return;
        };
        self.question = None;
        match result {
            Ok(Answer::Connected(kind, width, images, image, classes)) => {
                (self.kind, self.pointer_width, self.images, self.image) =
                    (Some(kind), width, images, image);
                self.classes = classes;
                self.search();
            }
            Ok(Answer::Classes(classes)) => {
                self.classes = classes;
                self.search();
            }
            Ok(Answer::Class(details)) => self.details = Some(details),
            Ok(Answer::Code(at, Then::Show)) => request.code = Some(at),
            Ok(Answer::Code(at, Then::Copy)) => {
                ctx.copy_text(format!("{at:X}"));
                self.note = Some(localized_format!("Copied {at:X}", "Copiato {at:X}"));
            }
            Ok(Answer::Instances(found, named)) => {
                // Memory can hold false hits. An object that the class itself
                // points to, such as `instance`, is real.
                self.object = named.or(found.first().copied());
                self.forget_values();
                self.instances = Some(found);
            }
            Err(e) => self.error = Some(crate::desktop::i18n::engine(&e)),
        }
        ctx.request_repaint();
    }

    fn search(&mut self) {
        let wanted = self.filter.trim().to_lowercase();
        let classes = self.classes.iter().enumerate();
        self.shown = classes
            // Compilers add many classes such as `<>c__DisplayClass12`.
            .filter(|(_, c)| wanted.contains('<') || !c.name.contains('<'))
            .filter(|(_, c)| c.full_name().to_lowercase().contains(&wanted))
            .map(|(i, _)| i)
            .collect();
    }

    fn select(&mut self, class: MonoClass) {
        self.ask(Question::Class(class.class));
        self.selected = Some(class);
        (self.details, self.instances, self.object) = (None, None, None);
        self.forget_values();
    }

    fn forget_values(&mut self) {
        self.values.clear();
        self.sampled = None;
        self.sampling.invalidate();
    }

    /// Where a field is now: for one that every object has, in the chosen one.
    fn address(&self, details: &Details, field: &MonoField, width: usize) -> Option<Address> {
        let base = if field.is_const() {
            None
        } else if field.is_static() {
            let found = details.statics.iter().find(|(c, _)| *c == field.parent);
            found.map(|(_, at)| *at).filter(|at| *at != 0)
        } else {
            self.object
        };
        // Fields that belong to one thread have no usual offset.
        let offset = u64::try_from(field.offset).ok()?;
        let kind = value_kind(field, width);
        Some(Address {
            location: base?.checked_add(offset)?,
            kind,
            bytes: kind.width(),
        })
    }

    fn sample(&mut self, ctx: &egui::Context, session: &Arc<Session>, width: usize) {
        const EVERY: Duration = Duration::from_secs(1);
        let Some(details) = &self.details else {
            return;
        };
        if let Some(age) = self.sampled.map(|t| t.elapsed())
            && age < EVERY
        {
            ctx.request_repaint_after(EVERY - age);
            return;
        }
        let fields = details.fields.iter();
        let places: Vec<_> = fields.map(|f| self.address(details, f, width)).collect();
        let result = self.sampling.poll(ctx, || {
            let session = session.clone();
            move || {
                let known: Vec<_> = places.iter().flatten().copied().collect();
                let mut values = session.sample(&known)?.into_iter();
                let place = |p: &Option<Address>| p.and_then(|_| values.next().flatten());
                Ok(places.iter().map(place).collect())
            }
        });
        if let Some(result) = result {
            // A failed reading leaves the column empty until the next one.
            self.values = result.unwrap_or_default();
            self.sampled = Some(Instant::now());
            ctx.request_repaint_after(EVERY);
        }
    }

    fn draw(&mut self, ctx: &egui::Context, session: &Arc<Session>) -> Request {
        let mut request = Request::default();
        self.bind(session);
        self.poll(ctx, session, &mut request);
        if !self.open {
            return request;
        }
        let mut open = true;
        egui::Window::new(tr("Game classes"))
            .id(egui::Id::new("game-classes-window"))
            .open(&mut open)
            .collapsible(false)
            .default_size(vec2(900., 580.))
            .min_size(vec2(480., 300.))
            .show(ctx, |ui| {
                if self.kind.is_none() {
                    self.draw_start(ui, session);
                } else {
                    self.draw_classes(ui, session, &mut request);
                }
            });
        if !open {
            self.open = false;
            self.stop();
        }
        request
    }

    fn draw_messages(&self, ui: &mut Ui) {
        if let Some(error) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, error);
        }
        if let Some(note) = &self.note {
            ui.colored_label(ACCENT, note);
        }
    }

    fn draw_start(&mut self, ui: &mut Ui, session: &Session) {
        ui.label(tr(
            "For games made with Unity or another program that uses Mono or IL2CPP. Cheat Star starts a small helper thread in the game to read its classes.",
        ));
        ui.horizontal(|ui| {
            let ready = session.is_writable() && self.question.is_none();
            if ui
                .add_enabled(ready, Button::new(tr("Read classes")))
                .on_disabled_hover_text(tr("Enable writes to read the classes of the game."))
                .clicked()
            {
                self.ask(Question::Connect);
                ui.ctx().request_repaint();
            }
            if self.question.is_some() {
                ui.spinner();
            }
        });
        self.draw_messages(ui);
    }

    fn draw_classes(&mut self, ui: &mut Ui, session: &Arc<Session>, request: &mut Request) {
        let mut image = self.image;
        ui.horizontal(|ui| {
            ui.label(tr("Look in"));
            let current = self.images.iter().find(|i| i.image == image);
            egui::ComboBox::from_id_salt("game-classes-image")
                .width(210.)
                .height(420.)
                .selected_text(current.map(|i| short(&i.name)).unwrap_or_default())
                .show_ui(ui, |ui| {
                    for group in [Group::Game, Group::Other, Group::Library] {
                        let mut images: Vec<_> = self.images.iter().collect();
                        images.retain(|i| Group::of(&i.name) == group);
                        images.sort_by_key(|i| short(&i.name).to_lowercase());
                        if !images.is_empty() {
                            ui.weak(group.title());
                        }
                        for i in images {
                            ui.selectable_value(&mut image, i.image, short(&i.name));
                        }
                    }
                });
            let edit = TextEdit::singleline(&mut self.filter)
                .hint_text(tr("Find a class"))
                .desired_width(200.);
            if ui.add(edit).changed() {
                self.search();
            }
            if self.question.is_some() {
                ui.spinner();
                if ui.button(tr("Cancel")).clicked() {
                    self.stop();
                }
            }
        });
        if image != self.image {
            self.image = image;
            (self.classes, self.shown) = (Vec::new(), Vec::new());
            (self.selected, self.details) = (None, None);
            self.forget_values();
            self.ask(Question::Classes(image));
        }
        self.draw_messages(ui);
        ui.separator();
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            let list = (ui.available_width() * 0.32).max(150.);
            // The list must not go on sideways like the row that it is in.
            let down = egui::Layout::top_down(egui::Align::Min);
            ui.allocate_ui_with_layout(vec2(list, height), down, |ui| {
                ui.set_width(list);
                self.draw_list(ui);
            });
            ui.separator();
            ui.vertical(|ui| self.draw_details(ui, session, request));
        });
    }

    fn draw_list(&mut self, ui: &mut Ui) {
        ui.strong(format!("{} ({})", tr("Classes"), self.shown.len()));
        if self.shown.is_empty() && self.question.is_none() {
            ui.weak(tr("No class has this name here."));
        }
        let row = ui.spacing().interact_size.y;
        let mut chosen = None;
        ScrollArea::vertical()
            .id_salt("game-classes-list")
            .auto_shrink([false, false])
            .show_rows(ui, row, self.shown.len(), |ui, rows| {
                for &i in &self.shown[rows] {
                    let class = &self.classes[i];
                    let selected = self.selected.as_ref().map(|c| c.class) == Some(class.class);
                    let button = Button::selectable(selected, class.name.as_str())
                        .right_text(RichText::new(&class.namespace).small().color(MUTED))
                        .truncate()
                        .min_size(vec2(ui.available_width(), row));
                    if ui.add(button).on_hover_text(class.full_name()).clicked() {
                        chosen = Some(class.clone());
                    }
                }
            });
        if let Some(class) = chosen {
            self.select(class);
        }
    }

    fn draw_details(&mut self, ui: &mut Ui, session: &Arc<Session>, request: &mut Request) {
        let Some(class) = self.selected.clone() else {
            ui.weak(tr(
                "Choose a class on the left to see its fields and methods.",
            ));
            return;
        };
        let width = self.width();
        self.sample(ui.ctx(), session, width);
        ui.add(egui::Label::new(RichText::new(class.full_name()).heading()).truncate());
        let Some(details) = self.details.take_if(|d| d.class == class.class) else {
            return;
        };
        let mut chosen = None;
        let parents = details.parents.iter().filter(|p| p.class != class.class);
        let parents: Vec<_> = parents
            .filter(|p| p.full_name() != "System.Object")
            .collect();
        if !parents.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak(tr("Based on"));
                for parent in parents {
                    if ui.link(parent.full_name()).clicked() {
                        chosen = Some(parent.clone());
                    }
                }
            });
        }
        let fields = details.fields.iter().filter(|f| !f.is_const()).count();
        ui.horizontal(|ui| {
            for (tab, title, count) in [
                (Tab::Fields, "Fields", fields),
                (Tab::Methods, "Methods", details.methods.len()),
            ] {
                ui.selectable_value(&mut self.tab, tab, format!("{} ({count})", tr(title)));
            }
        });
        let mut question = None;
        ScrollArea::vertical()
            .id_salt(("game-classes-details", class.class, self.tab == Tab::Fields))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tab {
                Tab::Fields => self.draw_fields(ui, &class, &details, width, request),
                Tab::Methods => {
                    ui.weak(tr("Click a method to see its code. Right-click it to copy its address or its name for scripts."));
                    for (method, types) in &details.methods {
                        question = question.or(draw_method(ui, &class, method, types.as_deref()));
                    }
                }
            });
        self.details = Some(details);
        if let Some(question) = question {
            self.ask(question);
        }
        if let Some(parent) = chosen {
            self.select(parent);
        }
    }

    fn draw_fields(
        &mut self,
        ui: &mut Ui,
        class: &MonoClass,
        details: &Details,
        width: usize,
        request: &mut Request,
    ) {
        let rows = || details.fields.iter().enumerate();
        let shared = |f: &MonoField| f.is_static() && !f.is_const();
        if rows().any(|(_, f)| shared(f)) {
            ui.colored_label(ACCENT, tr("Shared by the whole game"));
            for (i, field) in rows().filter(|(_, f)| shared(f)) {
                self.draw_field(ui, class, details, i, field, width, request);
            }
            ui.add_space(8.);
        }
        if rows().any(|(_, f)| !f.is_static()) {
            ui.colored_label(ACCENT, tr("In every object of this class"));
            self.draw_objects(ui, class, request);
            for (i, field) in rows().filter(|(_, f)| !f.is_static()) {
                self.draw_field(ui, class, details, i, field, width, request);
            }
            ui.add_space(8.);
        }
        let constants: Vec<_> = rows().filter(|(_, f)| f.is_const()).collect();
        if !constants.is_empty() {
            let title = format!("{} ({})", tr("Constants"), constants.len());
            ui.collapsing(title, |ui| {
                for (_, field) in constants {
                    ui.label(&field.name);
                }
            });
        }
    }

    fn draw_objects(&mut self, ui: &mut Ui, class: &MonoClass, request: &mut Request) {
        let before = self.object;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.question.is_none(), Button::new(tr("Find objects")))
                .on_hover_text(tr(
                    "Searches the memory for objects of exactly this class. Some may no longer be in use, and some games move them.",
                ))
                .clicked()
            {
                (self.instances, self.object) = (None, None);
                self.ask(Question::Instances(class.class));
            }
            let Some(found) = &self.instances else {
                ui.weak(tr("The values appear when you choose an object."));
                return;
            };
            if found.is_empty() {
                ui.weak(tr("No objects found"));
                return;
            }
            let count = found.len();
            let place = self.object.and_then(|o| found.iter().position(|at| *at == o));
            let place = place.unwrap_or(0);
            if ui.add_enabled(place > 0, Button::new("◀")).clicked() {
                self.object = Some(found[place - 1]);
            }
            let text = format!("{} / {count} · {:X}", place + 1, found[place]);
            egui::ComboBox::from_id_salt("game-classes-object")
                .width(190.)
                .selected_text(text)
                .show_ui(ui, |ui| {
                    let row = ui.spacing().interact_size.y;
                    ScrollArea::vertical().max_height(240.).show_rows(
                        ui,
                        row,
                        count,
                        |ui, rows| {
                            for &at in &found[rows] {
                                ui.selectable_value(&mut self.object, Some(at), format!("{at:X}"));
                            }
                        },
                    );
                });
            if ui.add_enabled(place + 1 < count, Button::new("▶")).clicked() {
                self.object = Some(found[place + 1]);
            }
            if let Some(at) = self.object
                && ui.button(tr("Dissect structure")).clicked()
            {
                request.dissect = Some(at);
            }
        });
        if self.object != before {
            self.forget_values();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_field(
        &self,
        ui: &mut Ui,
        class: &MonoClass,
        details: &Details,
        index: usize,
        field: &MonoField,
        width: usize,
        request: &mut Request,
    ) {
        let address = self.address(details, field, width);
        ui.horizontal(|ui| {
            let add = tr("Add to table");
            let room = ui.available_width() - 150.;
            let name = field_name(field);
            let about = format!("{} · +{:X}", field.name, field.offset);
            cell(ui, room * 0.38, RichText::new(name), &about);
            let kind = RichText::new(short_type(&field.type_name)).color(MUTED);
            cell(ui, room * 0.28, kind, &field.type_name);
            let value = self.values.get(index).cloned().flatten();
            let value = value.map_or("—".to_owned(), |v| show_value(field, &v));
            cell(ui, room * 0.28, RichText::new(value).monospace(), "");
            let button = ui.add_enabled(address.is_some(), Button::new(add).small());
            let button = button.on_disabled_hover_text(if field.is_static() {
                tr("The game has not used this class yet.")
            } else {
                tr("Find an object first.")
            });
            if let Some(address) = address
                && button.clicked()
            {
                let name = format!("{}.{name}", class.full_name());
                request.record = Some(cheat_star::Record::direct(name, address).into());
            }
        });
    }
}

fn draw_method(
    ui: &mut Ui,
    class: &MonoClass,
    method: &MonoMethod,
    types: Option<&str>,
) -> Option<Question> {
    let mut question = None;
    let types = types.map_or("…".to_owned(), short_type);
    let text = format!("{}({types})", method.name);
    let button = Button::selectable(false, text).truncate();
    let response = ui.add(button).on_hover_text(tr("Show the code"));
    if response.clicked() {
        question = Some(Question::Compile(method.method, Then::Show));
    }
    response.context_menu(|ui| {
        if ui.button(tr("Show the code")).clicked() {
            question = Some(Question::Compile(method.method, Then::Show));
            ui.close();
        }
        if ui.button(tr("Copy address")).clicked() {
            question = Some(Question::Compile(method.method, Then::Copy));
            ui.close();
        }
        if ui.button(tr("Copy name for scripts")).clicked() {
            ui.ctx().copy_text(script_name(class, method));
            ui.close();
        }
    });
    question
}

impl Scanner {
    pub(super) fn open_classes(&mut self) {
        self.classes.open = true;
    }

    pub(crate) fn classes_dialog(&mut self, ctx: &egui::Context) -> Option<TableRecord> {
        let session = self.session.clone()?;
        let request = self.classes.draw(ctx, &session);
        if let Some(at) = request.code {
            self.viewer.browse_disasm(at);
        }
        if let Some(at) = request.dissect {
            self.structure.open_at(at);
        }
        request.record
    }

    pub(crate) fn classes_open(&self) -> bool {
        self.classes.open && self.session.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::tests::{click, frame, label};
    use crate::desktop::{App, style};
    use cheat_star::scan::Launched;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    fn until(ctx: &egui::Context, app: &mut App, what: &str, done: impl Fn(&App) -> bool) {
        let started = Instant::now();
        while !done(app) {
            let error = &app.scanner.classes.error;
            assert!(error.is_none(), "{what}: {error:?}");
            assert!(started.elapsed() < Duration::from_secs(20), "{what}");
            frame(ctx, app, vec![]);
            thread::sleep(Duration::from_millis(5));
        }
        // The last answer changes what the next frames show.
        for _ in 0..3 {
            frame(ctx, app, vec![]);
        }
    }

    #[test]
    fn a_static_field_and_a_method_are_found_with_the_mouse() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("game.exe");
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mono.cs");
        let out = format!("-out:{}", program.display());
        let compiled = Command::new("mcs").args([&out, source]).status();
        if !compiled.is_ok_and(|s| s.success()) {
            eprintln!("skipped: needs mono and mcs");
            return;
        }
        let mut command = Command::new("mono");
        command.arg(&program).stdout(Stdio::piped());
        let mut game = Launched::spawn(&mut command).unwrap();
        let out = game.child_mut().stdout.take().unwrap();
        BufReader::new(out).lines().next().unwrap().unwrap();

        let ctx = egui::Context::default();
        style(&ctx);
        let mut app = App::default();
        app.scanner.selected = Some(game.process().clone());
        let session = game.attach_writable_with_policy(POLICY).unwrap();
        app.scanner.session = Some(Arc::new(session));
        click(&ctx, &mut app, "Game classes");
        click(&ctx, &mut app, "Read classes");
        until(&ctx, &mut app, "connect", |a| {
            a.scanner.classes.kind.is_some()
        });
        assert_eq!(app.scanner.classes.kind, Some(MonoKind::Mono));
        let output = frame(&ctx, &mut app, vec![]);
        let list = ["Player", "Player+Bag", "Unit", "Program"];
        let mut places = list.map(|name| label(&output, name).unwrap().y);
        places.sort_by(f32::total_cmp);
        assert!(places.windows(2).all(|p| p[1] - p[0] > 15.), "{places:?}");
        click(&ctx, &mut app, "Player");
        until(&ctx, &mut app, "class", |a| {
            a.scanner.classes.details.is_some()
        });

        // `coins` is the second field, after `instance`.
        let output = frame(&ctx, &mut app, vec![]);
        assert!(label(&output, "Arena.Unit").is_some());
        let coins = label(&output, "coins").unwrap();
        let details = app.scanner.classes.details.as_ref().unwrap();
        let field = details.fields.iter().find(|f| f.name == "coins").unwrap();
        let at = details.statics[0].1 + field.offset as u64;
        let session = app.scanner.session.clone().unwrap();
        assert_eq!(session.read_bytes(at, 4).unwrap(), 77i32.to_le_bytes());
        let plus = output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Add to table" => {
                let center = t.pos + t.galley.size() * 0.5;
                ((center.y - coins.y).abs() < 6.).then_some(center)
            }
            _ => None,
        });
        crate::desktop::tests::click_primary(&ctx, &mut app, plus.unwrap());
        let table = &app.doc.as_ref().unwrap().table;
        let entry = table.entries.last().unwrap();
        assert_eq!(
            entry.description.value.trim_matches('"'),
            "Arena.Player.coins"
        );
        assert_eq!(entry.direct_address().unwrap().location, at);

        app.scanner.classes.ask(Question::Instances(
            app.scanner.classes.selected.as_ref().unwrap().class,
        ));
        until(&ctx, &mut app, "objects", |a| {
            a.scanner.classes.instances.is_some()
        });
        until(&ctx, &mut app, "values", |a| {
            let classes = &a.scanner.classes;
            let details = classes.details.as_ref().unwrap();
            let speed = details.fields.iter().position(|f| f.name == "speed");
            classes.values.get(speed.unwrap()).cloned().flatten() == Some("2.5".into())
        });
        assert!(app.scanner.classes.object.is_some());

        let spend = app.scanner.classes.details.as_ref().unwrap();
        let spend = spend.methods.iter().find(|(m, _)| m.name == "Spend");
        let (method, types) = spend.unwrap().clone();
        assert_eq!(types.as_deref(), Some("System.Int32"));
        app.scanner
            .classes
            .ask(Question::Compile(method.method, Then::Show));
        until(&ctx, &mut app, "code", |a| a.scanner.viewer.is_open());
    }

    #[test]
    fn a_vector_is_shown_as_its_numbers() {
        let field = MonoField {
            field: 1,
            name: "<Position>k__BackingField".into(),
            offset: 0x18,
            flags: 0,
            mono_type: 2,
            kind: 0x11,
            type_name: "UnityEngine.Vector3".into(),
            parent: 3,
        };
        let rows = parts(field.clone());
        let found: Vec<_> = rows.iter().map(|f| (f.name.as_str(), f.offset)).collect();
        let expected = [
            ("Position.x", 0x18),
            ("Position.y", 0x1C),
            ("Position.z", 0x20),
        ];
        assert_eq!(found, expected);
        assert!(rows.iter().all(|f| value_kind(f, 8) == Kind::F32));
        let other = MonoField {
            type_name: "Game.Team".into(),
            ..field
        };
        assert_eq!(parts(other.clone()), [other]);
    }

    #[test]
    fn names_are_shown_as_a_programmer_writes_them() {
        let list = "System.Collections.Generic.List<System.Int32>";
        assert_eq!(short_type(list), "List<int>");
        assert_eq!(
            short_type("System.Single[],Game.Player&"),
            "float[],Player&"
        );
        assert_eq!(Group::of("Assembly-CSharp.dll"), Group::Game);
        assert_eq!(Group::of("System"), Group::Library);
        assert_eq!(Group::of("Sentry.System.Text.Json"), Group::Other);
    }
}
