#![forbid(unsafe_code)]

mod cli;
mod lua_batch;
mod terminal;

#[cfg(feature = "gui")]
#[path = "desktop.rs"]
mod desktop;

#[cfg(feature = "gui")]
fn main() -> eframe::Result {
    desktop::run()
}

#[cfg(not(feature = "gui"))]
fn main() {
    if let cli::Action::Open(path) = cli::dispatch() {
        if let Some(path) = path {
            eprintln!(
                "Opening a window requires the gui feature. Use --check-table {} to inspect the file.",
                path.display()
            );
        } else {
            eprintln!("This CLI build has no GUI. Use --help for available commands.");
        }
        std::process::exit(2);
    }
}
