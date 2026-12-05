//! `explorer-gpui [PATH]` — the native GPUI shell (ADR 0032, user testing only).

fn main() {
    let start = std::env::args().nth(1).map(|p| {
        std::fs::canonicalize(&p).map(|c| c.to_string_lossy().into_owned()).unwrap_or(p)
    });
    explorer_gpui::ui::run(start);
}
