//! Runs the window, and answers agents even while it is hidden.
//!
//! Wayland asks a window for a picture only while it can be seen, and eframe
//! runs the program only then. A game in full screen hides the window, so
//! agents are answered between the events instead. For this, showing a picture
//! must not wait for the screen: with vsync it would wait until the window can
//! be seen again. winit then keeps the pace, by asking for the next picture
//! only when Wayland wants one.
use crate::desktop::{App, i18n};
use eframe::{UserEvent, egui};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
    sync::{Mutex, PoisonError},
};
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    platform::wayland::EventLoopExtWayland,
    window::WindowId,
};

type Shared = Rc<RefCell<App>>;

/// eframe only logs why it stops when it does not own the event loop.
static FAILURE: Mutex<Option<String>> = Mutex::new(None);

const STOPPED: &str = "Exiting because of error";

struct Failures;

impl log::Log for Failures {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() == log::Level::Error && metadata.target().starts_with("eframe")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let mut failure = FAILURE.lock().unwrap_or_else(PoisonError::into_inner);
            let text = record.args().to_string();
            // The reason to stop matters most.
            if failure.is_none() || text.starts_with(STOPPED) {
                *failure = Some(text);
            }
        }
    }

    fn flush(&self) {}
}

/// The part of the program that eframe owns.
struct Window {
    app: Shared,
    wayland: bool,
}

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.app.borrow_mut().logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.borrow_mut().ui(ui, frame);
        if self.wayland
            && let Some(window) = frame.winit_window()
        {
            window.pre_present_notify();
        }
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.app.borrow_mut().on_exit(gl);
    }
}

struct Handler<'a> {
    eframe: eframe::EframeWinitApplication<'a>,
    app: Rc<OnceCell<(egui::Context, Shared)>>,
}

impl ApplicationHandler<UserEvent> for Handler<'_> {
    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.eframe.user_event(event_loop, event);
        if let Some((ctx, app)) = self.app.get()
            && let Ok(mut app) = app.try_borrow_mut()
        {
            i18n::with_language(app.settings.language(), || app.serve_agents(ctx));
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.eframe.new_events(event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.resumed(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.eframe.window_event(event_loop, id, event);
    }

    fn device_event(&mut self, event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.eframe.device_event(event_loop, id, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.about_to_wait(event_loop);
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.suspended(event_loop);
    }

    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.exiting(event_loop);
    }

    fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
        self.eframe.memory_warning(event_loop);
    }
}

pub(super) fn run(
    mut options: eframe::NativeOptions,
    create: impl FnOnce(&egui::Context) -> App + 'static,
) -> eframe::Result {
    if log::set_logger(&Failures).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let wayland = event_loop.is_wayland();
    options.glow_options.vsync = !wayland;
    let proxy = event_loop.create_proxy();
    let slot = Rc::new(OnceCell::new());
    let created = slot.clone();
    let eframe = eframe::create_native(
        "Cheat Star",
        options,
        Box::new(move |cc| {
            let mut app = create(&cc.egui_ctx);
            app.agent.wake_with(move || {
                // Too late to repaint anything, so this only wakes the loop.
                let _ = proxy.send_event(UserEvent::RequestRepaint {
                    viewport_id: egui::ViewportId::ROOT,
                    when: std::time::Instant::now(),
                    cumulative_pass_nr: u64::MAX - 1,
                });
            });
            let app = Rc::new(RefCell::new(app));
            let _ = created.set((cc.egui_ctx.clone(), app.clone()));
            Ok(Box::new(Window { app, wayland }))
        }),
        &event_loop,
    );
    let mut handler = Handler { eframe, app: slot };
    event_loop.run_app(&mut handler)?;
    let failure = FAILURE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    match failure {
        // Errors of a window that has worked and was closed are no failure.
        Some(failure) if failure.starts_with(STOPPED) => {
            Err(eframe::Error::AppCreation(failure.into()))
        }
        _ => Ok(()),
    }
}
