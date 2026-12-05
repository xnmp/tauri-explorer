//! `explorer-gpui [--new-tab] [PATH]` — the native GPUI shell (ADR 0032,
//! user testing only).

fn main() {
    let start = explorer_gpui::model::launch::start_path(std::env::args().skip(1));
    explorer_gpui::ui::run(start);
}
