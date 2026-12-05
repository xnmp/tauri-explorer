//! `explorer-gpui [PATH]` — the native GPUI shell (ADR 0032, user testing only).

fn main() {
    let start = std::env::args().nth(1).map(|p| {
        std::fs::canonicalize(&p)
            .map(|c| explorer_gpui::domain::wire::to_wire(&c))
            .unwrap_or(p)
    });
    explorer_gpui::ui::run(start);
}
