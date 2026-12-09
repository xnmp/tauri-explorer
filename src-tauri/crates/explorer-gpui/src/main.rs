//! `explorer-gpui [--new-tab] [PATH]` — the native GPUI shell (ADR 0032,
//! user testing only).

fn main() {
    // The Wayland clipboard owner is this binary started with a marker
    // argument (#927): serve it before anything else initializes.
    if let Some(code) = explorer_platform::clipboard::run_owner_mode() {
        std::process::exit(code);
    }
    // So is the SVG rasteriser (`model::svg_raster`, #208).
    if let Some(code) = explorer_gpui::model::svg_raster::child_mode() {
        std::process::exit(code);
    }
    let start = explorer_gpui::model::launch::start_path(std::env::args().skip(1));
    explorer_gpui::ui::run(start);
}
