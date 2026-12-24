//! Profile-free desktop. No game-specific code or polling.
#[derive(Default)]
pub(super) struct Live {
    pub open: bool,
}
impl Live {
    pub fn connected(&self, _: &cheat_star::scan::Process) -> bool {
        false
    }
    pub fn label(&self, _: u64) -> Option<&str> {
        None
    }
    pub fn resource(&self, _: &cheat_star::Entry) -> Option<(i32, u64)> {
        None
    }
    pub fn draw(&mut self, _: &mut eframe::egui::Ui) {}
    pub fn toggle(&mut self) {}
}
