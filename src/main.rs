mod cli;
mod lua_batch;
mod terminal;

// Keep the desktop modules at the crate root while CLI-only builds omit
// the entire UI, including its window system and graphics dependencies.
#[cfg(feature = "gui")]
include!("desktop.rs");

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
